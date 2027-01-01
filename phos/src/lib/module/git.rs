//! Read Git objects directly. No checkout hooks, smudge filters or submodules.
use super::{Request, Result, manifest, store, version};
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
// Resolve the advertised default branch once. Every subsequent fetch uses
// the full object id, even if HEAD moves during dependency resolution.
pub(super) fn head(cache: &Path, id: &str) -> Result<String> {
    let source = id.split('#').next().unwrap();
    fs::create_dir_all(cache)?;
    let output = git(
        cache,
        &[
            "ls-remote",
            "--exit-code",
            &format!("https://{source}"),
            "HEAD",
        ],
    )?;
    std::str::from_utf8(&output)?
        .lines()
        .find_map(|line| line.strip_suffix("\tHEAD"))
        .filter(|sha| valid_sha(sha))
        .map(str::to_owned)
        .ok_or_else(|| format!("Kein gültiger HEAD für {source}").into())
}

pub(super) fn latest(cache: &Path, id: &str) -> Result<String> {
    let (source, name) = id.split_once('#').unwrap_or((id, ""));
    fs::create_dir_all(cache)?;
    let prefix = if name.is_empty() {
        "refs/tags/v".into()
    } else {
        format!("refs/tags/{name}@v")
    };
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
    request: &Request,
    pin: Option<&str>,
    offline: bool,
) -> Result<store::Snapshot> {
    let id = &request.id;
    let v = &request.version;
    let (source, name) = id.split_once('#').unwrap_or((id, ""));
    let relative = Path::new(source).join(request.directory());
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
        if !name.is_empty() && legacy.is_dir() {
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
        git(
            &tmp,
            &["remote", "add", "origin", &format!("https://{source}")],
        )?;
        git(&tmp, &["config", "remote.origin.promisor", "true"])?;
        git(
            &tmp,
            &["config", "remote.origin.partialclonefilter", "blob:none"],
        )?;
        let tag = if name.is_empty() {
            format!("refs/tags/v{v}")
        } else {
            format!("refs/tags/{name}@v{v}")
        };
        git(
            &tmp,
            &[
                "fetch",
                "--quiet",
                "--no-tags",
                "--depth=1",
                "--filter=blob:none",
                "origin",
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

// Read the root manifest before requesting library blobs.
fn extract(repo: &Path, sha: &str, name: &str, tree: &Path) -> Result<u64> {
    use std::io::Write;
    let listing = git(repo, &["ls-tree", "-rz", sha])?;
    let mut entries = std::collections::BTreeMap::new();
    for row in listing.split(|b| *b == 0).filter(|r| !r.is_empty()) {
        let (meta, path) = std::str::from_utf8(row)?
            .split_once('\t')
            .ok_or("Git-Baum ungültig")?;
        // Filter before requesting any blobs, including nested development files.
        if path.split('/').any(|part| part.starts_with('.')) {
            continue;
        }
        if !super::safe_path(path) {
            return Err(format!("Unsicherer Git-Pfad: {path}").into());
        }
        entries.insert(Path::new(path), meta);
    }
    let legacy = !name.is_empty();
    let index = Path::new(if legacy { "phos.mod.toml" } else { "phos.toml" });
    let blob = |meta: &str| -> Result<String> {
        Ok(meta
            .strip_prefix("100644 blob ")
            .or_else(|| meta.strip_prefix("100755 blob "))
            .ok_or("Symlinks und Submodule sind nicht erlaubt")?
            .to_owned())
    };
    let oid = blob(
        entries
            .get(index)
            .ok_or_else(|| format!("{} fehlt im Git-Baum", index.display()))?,
    )?;
    let data = git(repo, &["cat-file", "blob", &oid])?;
    fs::File::create_new(tree.join(index))?.write_all(&data)?;
    let target = if legacy {
        PathBuf::from(manifest::mapping(std::str::from_utf8(&data)?, name)?)
    } else {
        crate::manifest::parse_manifest(&tree.join(index))?;
        PathBuf::new()
    };
    let target: PathBuf = target
        .components()
        .filter(|c| !matches!(c, std::path::Component::CurDir))
        .collect();
    let root = if legacy && entries.contains_key(target.as_path()) {
        target.parent().ok_or("Paketpfad fehlt")?
    } else {
        target.as_path()
    };
    let mut files = Vec::new();
    for (path, meta) in entries {
        if path == index {
            continue;
        }
        if path.starts_with(root) {
            files.push((path, blob(meta)?));
        }
    }
    // Batch the missing objects instead of spawning one network request per file.
    for chunk in files.chunks(256) {
        let mut args = vec![
            "fetch",
            "--quiet",
            "--no-write-fetch-head",
            "--no-tags",
            "--no-recurse-submodules",
            "origin",
        ];
        args.extend(chunk.iter().map(|(_, oid)| oid.as_str()));
        git(repo, &args)?;
    }
    let mut bytes = data.len() as u64;
    for (relative, oid) in files {
        let dest = tree.join(relative);
        fs::create_dir_all(dest.parent().unwrap())?;
        let data = git(repo, &["cat-file", "blob", &oid])?;
        fs::File::create_new(dest)?.write_all(&data)?;
        bytes += data.len() as u64;
    }
    let entry = if legacy {
        tree.join(target)
    } else {
        tree.to_owned()
    };
    if legacy && !entry.join("main.phos").is_file() {
        super::package_entry(&entry)?;
    }
    Ok(bytes)
}
