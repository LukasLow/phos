//! Project-local, append-only benchmark history. No toolchain required to read.
use super::bench_report;
use phos::cache::{hash_hex, resolve_cache_dir};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static SEQUENCE: AtomicU64 = AtomicU64::new(0);
fn next_id() -> Result<String, String> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    Ok(format!(
        "{now:032x}{:08x}{:016x}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ))
}
fn valid_id(id: &str) -> bool {
    id.len() == 56
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn directory(path: &Path, create: bool) -> Result<bool, String> {
    if create {
        match fs::create_dir(path) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.to_string()),
        }
    }
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() => Ok(true),
        Ok(_) => Err("Historienpfad ist kein reguläres Verzeichnis".into()),
        Err(e) if e.kind() == io::ErrorKind::NotFound && !create => Ok(false),
        Err(e) => Err(e.to_string()),
    }
}
fn present(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.to_string()),
    }
}
fn regular(path: &Path) -> Result<File, String> {
    if !fs::symlink_metadata(path)
        .map_err(|e| e.to_string())?
        .is_file()
    {
        return Err("Historieneintrag ist keine reguläre Datei".into());
    }
    let file = File::open(path).map_err(|e| e.to_string())?;
    if !file.metadata().map_err(|e| e.to_string())?.is_file() {
        return Err("Historieneintrag ist keine reguläre Datei".into());
    }
    Ok(file)
}

/// Publish fully synced bytes atomically without replacing a preexisting file.
/// Hard-linking a same-directory staging file makes only complete runs visible.
fn publish(path: &Path, body: &[u8]) -> io::Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let id = next_id().map_err(io::Error::other)?;
    let temp = parent.join(format!(".pending-{id}"));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&temp)?;
    let result = file.write_all(body).and_then(|_| file.sync_all());
    drop(file);
    let result = result.and_then(|_| fs::hard_link(&temp, path));
    let _ = fs::remove_file(&temp);
    result
}

pub(crate) struct History {
    dir: PathBuf,
}
impl History {
    pub(crate) fn open(root: &Path, create: bool) -> Result<Option<Self>, String> {
        let identity = fs::canonicalize(root).map_err(|e| e.to_string())?;
        let bytes = identity.as_os_str().as_encoded_bytes();
        let key = hash_hex(&[bytes]);
        let cache = resolve_cache_dir().map_err(|e| e.to_string())?;
        if create {
            fs::create_dir_all(&cache).map_err(|e| e.to_string())?;
        }
        if !cache.exists() && !create {
            return Ok(None);
        }
        // Explicit cache root may itself be a user's symlink. Resolve it once;
        // all managed descendants reject symlinks/non-directories.
        let cache = fs::canonicalize(cache).map_err(|e| e.to_string())?;
        let mut dir = cache;
        for part in ["runs", "v1", key.as_str()] {
            dir.push(part);
            if !directory(&dir, create)? {
                return Ok(None);
            }
        }
        let marker = dir.join("project-root");
        let bench = dir.join("bench");
        if !present(&marker)? {
            if present(&bench)? {
                // A competing legitimate first writer must publish the marker
                // before creating bench/. Recheck it rather than misclassifying
                // this transition as a damaged restore. A pre-existing bench/
                // without the matching marker must never be silently claimed.
                if !present(&marker)? {
                    return Err("Projekt-Historie ohne project-root: vollständigen ursprünglichen Cache samt project-root wiederherstellen oder einen neuen PHOS_HOME wählen; bestehende Historie bleibt unverändert".into());
                }
            } else if create {
                match publish(&marker, bytes) {
                    Ok(()) => {}
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                    Err(e) => return Err(e.to_string()),
                }
            } else {
                // An absent history, including one not yet initialized by a
                // concurrent writer, is an empty read, not a reason to create.
                return Ok(None);
            }
        }
        // The hash is only a namespace locator, not a proof of identity.
        let mut actual = Vec::new();
        regular(&marker)?
            .take(bytes.len() as u64 + 1)
            .read_to_end(&mut actual)
            .map_err(|e| e.to_string())?;
        if actual != bytes {
            return Err("Projekt-Historienkennung stimmt nicht überein".into());
        }
        if !directory(&bench, create)? {
            return Ok(None);
        }
        Ok(Some(Self { dir: bench }))
    }
    pub(crate) fn store(
        &self,
        meta: &bench_report::Metadata,
        name: &str,
        value: f64,
        measurement: &str,
    ) -> Result<(String, String), String> {
        for _ in 0..16 {
            let id = next_id()?;
            let body = bench_report::render(meta, name, value, measurement, Some(&id))?;
            match publish(&self.dir.join(format!("{id}.json")), body.as_bytes()) {
                Ok(()) => return Ok((id, body)),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e.to_string()),
            }
        }
        Err("Keine freie Run-ID gefunden".into())
    }
    fn snapshot_path(&self, id: &str) -> Result<PathBuf, String> {
        if !valid_id(id) {
            return Err("Ungültige Run-ID".into());
        }
        Ok(self.dir.join(format!("{id}.json")))
    }
    pub(crate) fn list(&self) -> Result<Vec<String>, String> {
        let mut ids = Vec::new();
        for entry in fs::read_dir(&self.dir).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                return Err("Ungültiger Historieneintrag".into());
            };
            if name.starts_with(".pending-") {
                continue;
            }
            let Some(id) = name.strip_suffix(".json") else {
                return Err("Ungültiger Historieneintrag".into());
            };
            ids.push(bench_report::history_line(&self.snapshot_path(id)?, id)?);
        }
        ids.sort_unstable();
        Ok(ids)
    }
    pub(crate) fn compare(&self, before: &str, after: &str) -> Result<(String, bool), String> {
        bench_report::compare_with_ids(
            &self.snapshot_path(before)?,
            Some(before),
            &self.snapshot_path(after)?,
            Some(after),
        )
    }
}

pub(crate) fn export(path: &Path, body: &str) -> Result<(), String> {
    bench_report::validate_destination(path)?;
    publish(path, body.as_bytes()).map_err(|e| e.to_string())
}
