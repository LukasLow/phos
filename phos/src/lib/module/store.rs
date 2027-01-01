//! Published source trees are immutable. Usage data and locks live outside them.
use super::{Request, Result, git};
use std::{
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

const TTL: u64 = 30 * 86_400;
pub(super) struct Snapshot {
    pub sha: String,
    pub tree: PathBuf,
    pub lease: Option<Arc<File>>,
}

pub(super) fn root(cache: &Path) -> PathBuf {
    let home = if cache.ends_with("cache") {
        cache.parent().unwrap_or(cache)
    } else {
        cache
    };
    home.join("external-modules-v0.1")
}

fn now() -> Result<u64> {
    Ok(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs())
}

struct Meta {
    created: u64,
    used: u64,
    bytes: u64,
}

impl Meta {
    fn read(dir: &Path, spec: &str) -> Result<Self> {
        let text = fs::read_to_string(dir.join("meta.toml"))?;
        let mut lines = text.lines();
        if lines.next() != Some(&format!("source = \"{spec}\"")) {
            return Err("Paketquelle im Store stimmt nicht überein".into());
        }
        let mut field = |key: &str| -> Result<u64> {
            Ok(lines
                .next()
                .and_then(|line| line.strip_prefix(key))
                .ok_or("Ungültige Paketmetadaten")?
                .parse()?)
        };
        let meta = Self {
            created: field("created_at = ")?,
            used: field("last_used = ")?,
            bytes: field("size_bytes = ")?,
        };
        if lines.next().is_some() || meta.used < meta.created {
            return Err("Ungültige Paketmetadaten".into());
        }
        Ok(meta)
    }

    fn write(&self, dir: &Path, spec: &str) -> Result<()> {
        let tmp = dir.join(".usage");
        let mut file = File::create(&tmp)?;
        writeln!(
            file,
            "source = \"{spec}\"\ncreated_at = {}\nlast_used = {}\nsize_bytes = {}",
            self.created, self.used, self.bytes
        )?;
        drop(file);
        fs::rename(tmp, dir.join("meta.toml"))?;
        Ok(())
    }
}

pub(super) fn prepare(dir: &Path, spec: &str, bytes: u64) -> Result<()> {
    File::create_new(dir.join("lease"))?;
    let time = now()?;
    Meta {
        created: time,
        used: time,
        bytes,
    }
    .write(dir, spec)
}

// A short per-version lock closes the gap between looking up a commit
// and acquiring its lease. No network or compilation work under this lock.
pub(super) fn guard(base: &Path) -> Result<File> {
    let file = File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(base.join(".lock"))?;
    file.lock()?;
    Ok(file)
}

pub(super) fn open(dir: &Path, spec: &str, sha: &str) -> Result<Snapshot> {
    let lease = File::open(dir.join("lease"))?;
    lease.lock_shared()?;
    let tree = dir.join("package").canonicalize()?;
    let mut meta = Meta::read(dir, spec)?;
    let time = now()?;
    if time > meta.used {
        meta.used = time;
        meta.write(dir, spec)?;
    }
    Ok(Snapshot {
        sha: sha.into(),
        tree,
        lease: Some(Arc::new(lease)),
    })
}

// Only visit the store namespace. Never descend into package contents, even
// when the downloaded sources themselves resemble store entries.
pub(crate) fn collect(cache: &Path, time: u64) {
    let root = root(cache);
    if !root.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return;
    }
    let mut pending = vec![root.clone()];
    while let Some(parent) = pending.pop() {
        let Ok(entries) = fs::read_dir(&parent) else {
            continue;
        };
        for entry in entries.flatten() {
            if !entry.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            let dir = entry.path();
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            let Some((package, version)) = name.split_once('@') else {
                if !name.contains('@') {
                    pending.push(dir);
                }
                continue;
            };
            let Ok(source) = parent.strip_prefix(&root) else {
                continue;
            };
            let source = source
                .to_string_lossy()
                .replace(std::path::MAIN_SEPARATOR, "/");
            let id = if package.is_empty() {
                source
            } else {
                format!("{source}#{package}")
            };
            if Request::parse(&id).is_err() {
                continue;
            }
            let Ok(commits) = fs::read_dir(dir) else {
                continue;
            };
            for commit in commits.flatten() {
                let sha = commit.file_name();
                let Some(sha) = sha.to_str() else { continue };
                if !git::valid_sha(sha) || !commit.file_type().is_ok_and(|t| t.is_dir()) {
                    continue;
                }
                let selector = match version {
                    "commit" => sha,
                    other => {
                        let Some(v) = other
                            .strip_prefix('v')
                            .filter(|v| super::version::group(v).is_some())
                        else {
                            continue;
                        };
                        v
                    }
                };
                let _ = expire(&commit.path(), &format!("{id}@{selector}"), time);
            }
        }
    }
}

fn expire(dir: &Path, spec: &str, time: u64) -> Result<()> {
    let base = dir.parent().ok_or("Paketpfad fehlt")?;
    if !base.join(".lock").symlink_metadata()?.is_file() {
        return Ok(());
    }
    let guard = guard(base)?;
    if !dir.join("lease").symlink_metadata()?.is_file()
        || !dir.join("meta.toml").symlink_metadata()?.is_file()
    {
        return Ok(());
    }
    let lease = File::open(dir.join("lease"))?;
    if lease.try_lock().is_err() || dir.join("keep").try_exists()? {
        return Ok(());
    }
    let meta = Meta::read(dir, spec)?;
    if time.saturating_sub(meta.used) >= TTL && dir.join("package").symlink_metadata()?.is_dir() {
        // Detach the entire snapshot before releasing its lease.
        let trash = dir.with_file_name(format!(".gc-{}", std::process::id()));
        fs::rename(dir, &trash)?;
        drop(lease);
        drop(guard);
        fs::remove_dir_all(trash)?;
    }
    Ok(())
}

#[test]
fn collection_respects_leases_keep_usage_and_invalid_metadata() {
    let home = std::env::temp_dir().join(format!("phos-store-{}", std::process::id()));
    let cache = home.join("cache");
    let base = root(&cache).join("example.org/org/repo/lib@v1.0.0");
    let sha = "a".repeat(40);
    let dir = base.join(&sha);
    let spec = "example.org/org/repo#lib@1.0.0";
    fs::create_dir_all(dir.join("package")).unwrap();
    prepare(&dir, spec, 42).unwrap();
    let guard = guard(&base).unwrap();
    Meta {
        created: 1,
        used: 1,
        bytes: 42,
    }
    .write(&dir, spec)
    .unwrap();
    let active = open(&dir, spec, &sha).unwrap();
    drop(guard);
    let meta = Meta::read(&dir, spec).unwrap();
    assert!(meta.used > 1);
    assert_eq!((meta.created, meta.bytes), (1, 42));
    let deadline = meta.used + TTL;
    collect(&cache, deadline);
    assert!(dir.is_dir());
    drop(active);
    collect(&cache, deadline - 1);
    assert!(dir.is_dir());
    fs::write(dir.join("keep"), "").unwrap();
    collect(&cache, deadline);
    fs::remove_file(dir.join("keep")).unwrap();
    fs::write(dir.join("meta.toml"), "broken").unwrap();
    collect(&cache, deadline);
    assert!(dir.is_dir());
    meta.write(&dir, spec).unwrap();
    collect(&cache, deadline);
    assert!(!dir.exists());
    fs::remove_dir_all(home).unwrap();
}
