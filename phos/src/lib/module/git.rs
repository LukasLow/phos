//! Read Git objects directly. No checkout hooks, smudge filters or submodules.
use super::{Dependency, Result, manifest, store, version};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicU64, Ordering},
};

fn git(dir: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let output = Command::new("git")
        .current_dir(dir)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "http.followRedirects=true",
            "-c",
            "protocol.allow=never",
            "-c",
            "protocol.https.allow=always",
        ])
        .args(args)
        .output()?;
    if !output.status.success() {
        return Err(format!(
            "git {}: {}",
            args[0],
            String::from_utf8_lossy(&output.stderr)
        )
        .into());
    }
    Ok(output.stdout)
}
pub(super) fn latest(cache: &Path, id: &str) -> Result<String> {
    let (source, name) = id.split_once('#').unwrap();
    fs::create_dir_all(cache)?;
    let prefix = format!("refs/tags/{name}@v");
    let output = git(
        cache,
        &[
            "ls-remote",
            "--tags",
            "--refs",
            &format!("https://{source}"),
            &format!("{prefix}*"),
        ],
    )?;
    String::from_utf8_lossy(&output)
        .lines()
        .filter_map(|s| s.split_once('\t')?.1.strip_prefix(&prefix))
        .filter(|s| version::stable(s))
        .max_by(|a, b| version::compare(a, b))
        .map(String::from)
        .ok_or_else(|| format!("Keine stabile Version für {id}").into())
}
pub(super) fn valid_sha(s: &str) -> bool {
    matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn owned_stage(base: &Path) -> Result<PathBuf> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    loop {
        let path = base.join(format!(
            ".fetch-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        match fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    }
}

pub(super) fn snapshot(
    cache: &Path,
    id: &str,
    v: &str,
    pin: Option<&str>,
    offline: bool,
) -> Result<store::Snapshot> {
    let (source, name) = id.split_once('#').unwrap();
    let relative = Path::new(source).join(format!("{name}@v{v}"));
    let base = store::root(cache).join(&relative);
    let spec = format!("{id}@{v}");
    if let Some(sha) = pin {
        let dir = base.join(sha);
        if dir.is_dir() {
            let _guard = store::guard(&base)?;
            if dir.is_dir() {
                return store::open(&dir, &spec, sha);
            }
        }
        let legacy = cache.join("packages").join(relative).join(sha);
        if legacy.is_dir() {
            return Ok(store::Snapshot {
                sha: sha.into(),
                tree: legacy.canonicalize()?,
                lease: None,
            });
        }
    }
    if offline {
        return Err("Paket nicht im Cache".into());
    }
    fs::create_dir_all(&base)?;
    let tmp = owned_stage(&base)?;
    let result = (|| {
        git(&tmp, &["init", "--bare", "--quiet"])?;
        let tag = format!("refs/tags/{name}@v{v}");
        git(
            &tmp,
            &[
                "fetch",
                "--quiet",
                "--no-tags",
                "--depth=1",
                &format!("https://{source}"),
                pin.unwrap_or(&tag),
            ],
        )?;
        let sha = String::from_utf8(git(&tmp, &["rev-parse", "FETCH_HEAD^{commit}"])?)?
            .trim()
            .to_owned();
        if !valid_sha(&sha) || pin.is_some_and(|s| s != sha) {
            return Err("Commit stimmt nicht mit phos.lock überein".into());
        }
        let dest = base.join(&sha);
        {
            let _guard = store::guard(&base)?;
            if dest.is_dir() {
                return store::open(&dest, &spec, &sha);
            }
        }
        {
            let tree = tmp.join("snapshot");
            let package = tree.join("package");
            fs::create_dir_all(&package)?;
            let bytes = extract(&tmp, &sha, name, &package)?;
            store::prepare(&tree, &spec, bytes)?;
            let _guard = store::guard(&base)?;
            if !dest.is_dir() {
                fs::rename(tree, &dest)?;
            }
            store::open(&dest, &spec, &sha)
        }
    })();
    let _ = fs::remove_dir_all(tmp);
    result
}

// Resolve paths in the Git tree, before writing any package files.
fn relative(mut base: PathBuf, path: &str) -> Result<PathBuf> {
    for component in Path::new(path).components() {
        use std::path::Component::*;
        match component {
            Normal(part) => base.push(part),
            CurDir => (),
            ParentDir if base.pop() => (),
            _ => return Err("path-Abhängigkeit verlässt das Repository".into()),
        }
    }
    Ok(base)
}

fn extract(repo: &Path, sha: &str, name: &str, tree: &Path) -> Result<u64> {
    use std::collections::{BTreeMap, BTreeSet};
    use std::io::Write;
    let listing = git(repo, &["ls-tree", "-rz", sha])?;
    let mut blobs = BTreeMap::new();
    for row in listing.split(|b| *b == 0).filter(|r| !r.is_empty()) {
        let (meta, path) = std::str::from_utf8(row)?
            .split_once('\t')
            .ok_or("Git-Baum ungültig")?;
        let oid = meta
            .strip_prefix("100644 blob ")
            .or_else(|| meta.strip_prefix("100755 blob "))
            .ok_or("Symlinks und Submodule sind nicht erlaubt")?;
        if !super::safe_path(path) {
            return Err(format!("Unsicherer Git-Pfad: {path}").into());
        }
        blobs.insert(Path::new(path), oid);
    }
    let read = |path: &Path| -> Result<Vec<u8>> {
        let oid = blobs
            .get(path)
            .ok_or_else(|| format!("{} fehlt im Git-Baum", path.display()))?;
        git(repo, &["cat-file", "blob", oid])
    };
    let index = Path::new("phos.mod.toml");
    let target = manifest::mapping(std::str::from_utf8(&read(index)?)?, name)?;
    let entry = relative(PathBuf::new(), &target)?;
    let mut pending = vec![entry.clone()];
    let mut seen = BTreeSet::new();
    let mut files = BTreeSet::from([index]);
    while let Some(target) = pending.pop() {
        if !seen.insert(target.clone()) {
            continue;
        }
        let root = if blobs.contains_key(target.as_path()) {
            target.parent().ok_or("Paketpfad fehlt")?
        } else {
            &target
        };
        // Keep sibling modules and assets in the package, plus any inherited
        // manifest for standalone tools. Do not copy unrelated repo directories.
        files.extend(blobs.keys().copied().filter(|path| path.starts_with(root)));
        for dir in root.ancestors() {
            let Some((&path, _)) = blobs.get_key_value(dir.join("phos.toml").as_path()) else {
                continue;
            };
            files.insert(path);
            if let Some((&lock, _)) = blobs.get_key_value(dir.join("phos.lock").as_path()) {
                files.insert(lock);
            }
            for dep in manifest::dependencies(std::str::from_utf8(&read(path)?)?)?.into_values() {
                if let Dependency::Path(child) = dep {
                    pending.push(relative(dir.to_owned(), &child)?);
                }
            }
            break;
        }
    }
    // A self-contained directory can sit directly at package/. Preserve
    // repository-relative paths for tools, inherited manifests and path edges.
    let flat = seen.len() == 1
        && !entry.as_os_str().is_empty()
        && !blobs.contains_key(entry.as_path())
        && !blobs.contains_key(entry.join(index).as_path())
        && files.iter().all(|p| *p == index || p.starts_with(&entry));
    let mut bytes = 0;
    if flat {
        files.remove(index);
        let mapping = format!("{name} = \".\"\n");
        fs::File::create_new(tree.join(index))?.write_all(mapping.as_bytes())?;
        bytes += mapping.len() as u64;
    }
    for path in files {
        let file = tree.join(if flat {
            path.strip_prefix(&entry)?
        } else {
            path
        });
        fs::create_dir_all(file.parent().unwrap())?;
        let data = read(path)?;
        fs::File::create_new(file)?.write_all(&data)?;
        bytes += data.len() as u64;
    }
    let target = tree.join(entry);
    super::package_entry(if flat { tree } else { &target })?;
    Ok(bytes)
}
