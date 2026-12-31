//! Read Git objects directly. No checkout hooks, smudge filters or submodules.
use super::{Result, version};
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

// The exact requested repository is the cache identity, not a redirected
// transport URL. Encode bytes without case folding or hash collisions.
fn repository_base(cache: &Path, source: &str) -> PathBuf {
    use std::fmt::Write;
    let mut path = cache.join("packages").join(".repository-v1");
    for chunk in source.as_bytes().chunks(60) {
        let mut encoded = String::with_capacity(chunk.len() * 2);
        for byte in chunk {
            write!(encoded, "{byte:02x}").unwrap();
        }
        path.push(encoded);
    }
    path.join("commits")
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
) -> Result<(String, PathBuf)> {
    let (source, name) = id.split_once('#').unwrap();
    let base = repository_base(cache, source);
    if let Some(sha) = pin {
        // New shared snapshots take precedence. Existing exact per-package
        // snapshots remain a read-only fallback for pinned offline use.
        let legacy = cache
            .join("packages")
            .join(source)
            .join(format!("{name}@v{v}"));
        for dir in [base.join(sha), legacy.join(sha)] {
            if dir.is_dir() {
                return Ok((sha.into(), dir.canonicalize()?));
            }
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
        if !dest.exists() {
            let tree = tmp.join("snapshot");
            fs::create_dir(&tree)?;
            let listing = git(&tmp, &["ls-tree", "-rz", &sha])?;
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
                let file = tree.join(path);
                fs::create_dir_all(file.parent().unwrap())?;
                use std::io::Write;
                fs::File::create_new(file)?.write_all(&git(&tmp, &["cat-file", "blob", oid])?)?;
            }
            if let Err(e) = fs::rename(tree, &dest)
                && !dest.is_dir()
            {
                return Err(e.into());
            }
        }
        Ok((sha, dest.canonicalize()?))
    })();
    let _ = fs::remove_dir_all(tmp);
    result
}
