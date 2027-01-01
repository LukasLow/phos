use std::{
    collections::hash_map::DefaultHasher,
    fs,
    hash::{Hash, Hasher},
    path::Path,
    process::Command,
};

fn git(args: &[&str]) -> Option<String> {
    let output = Command::new("git").args(args).output().ok()?;
    let value = std::str::from_utf8(&output.stdout).ok()?.trim();
    (output.status.success() && !value.is_empty() && !value.contains(['\r', '\n']))
        .then(|| value.to_owned())
}

fn revision() -> Option<String> {
    // Source archives and Nix builds can provide their own revision.
    let path = Path::new("build/revision.txt");
    if path.is_file() {
        println!("cargo:rerun-if-changed={}", path.display());
        return Some(fs::read_to_string(path).ok()?.trim().to_owned());
    }
    if !Path::new("../.git").exists() {
        return None;
    }
    // A linked worktree has its own HEAD and shares its branch refs.
    for name in [
        Some("HEAD".to_owned()),
        git(&["symbolic-ref", "-q", "HEAD"]),
        Some("packed-refs".to_owned()),
    ]
    .into_iter()
    .flatten()
    {
        if let Some(path) = git(&["rev-parse", "--git-path", &name]) {
            let path = Path::new(&path);
            if path.is_file() {
                println!("cargo:rerun-if-changed={}", path.display());
            } else if name.starts_with("refs/")
                && let Some(parent) = path.parent()
            {
                // A commit on a packed branch creates a new loose ref.
                println!("cargo:rerun-if-changed={}", parent.display());
            }
        }
    }
    git(&["rev-parse", "--verify", "HEAD"])
}

// Include uncommitted edits and builds from source archives without Git.
// Hash only at build time and in deterministic relative-path order.
fn fingerprint(path: &Path, hash: &mut DefaultHasher) {
    if path.is_dir() {
        let mut files: Vec<_> = fs::read_dir(path)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        files.sort();
        for file in files {
            if !file.is_symlink()
                && (file.is_dir() || file.extension().is_some_and(|s| s == "rs" || s == "phos"))
            {
                fingerprint(&file, hash);
            }
        }
    } else {
        path.to_str().unwrap().replace('\\', "/").hash(hash);
        fs::read(path).unwrap().hash(hash);
    }
}

pub fn configure() {
    let dev = std::env::var("PROFILE").as_deref() != Ok("release");
    let mut hash = DefaultHasher::new();
    for dir in ["src", "build", "build.rs", "Cargo.toml"] {
        println!("cargo:rerun-if-changed={dir}");
        fingerprint(Path::new(dir), &mut hash);
    }
    let rev = revision()
        .filter(|s| matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .unwrap_or_default();
    println!("cargo:rustc-env=PHOS_DEV_BUILD={dev}");
    println!("cargo:rustc-env=PHOS_BUILD_REVISION={rev}");
    println!("cargo:rustc-env=PHOS_SOURCE_ID={:016x}", hash.finish());
}
