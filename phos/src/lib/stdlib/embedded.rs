use crate::timings::fs;
use crate::{cache::hash_hex, stdlib_files};
use std::{
    env, io,
    path::{Path, PathBuf},
};

const FILES: &[(&str, &str)] = include!(concat!(env!("OUT_DIR"), "/stdlib.rs"));

/// Read catalogue metadata without extracting hundreds of source files.
pub fn bundled_files() -> &'static [(&'static str, &'static str)] {
    FILES
}

pub(crate) fn bundle_id() -> String {
    let parts: Vec<_> = FILES
        .iter()
        .flat_map(|(path, src)| [path.as_bytes(), src.as_bytes()])
        .collect();
    format!(
        "{}-{}-{}",
        crate::version::VERSION,
        crate::version::build_tag(),
        hash_hex(&parts)
    )
}

pub fn resolve(cache: &Path) -> io::Result<PathBuf> {
    if let Some(path) = env::var_os("PHOS_STDLIB").filter(|p| !p.is_empty()) {
        return fs::canonicalize(&path)
            .map_err(|e| io::Error::other(format!("PHOS_STDLIB {path:?}: {e}")));
    }
    let parent = cache.join("stdlib");
    fs::create_dir_all(&parent)?;
    if !parent.symlink_metadata()?.is_dir() {
        return Err(io::Error::other("Ungültiges Stdlib-Cacheverzeichnis"));
    }
    let root = parent.join(bundle_id());
    let exists = crate::timings::measure("cache-validation", || root.try_exists())?;
    if !exists {
        crate::timings::cache_event(
            "stdlib-source",
            "embedded",
            "miss",
            "matching-bundle-directory-missing",
        );
        // Publish only complete trees. A concurrent process may win the rename.
        let temp = parent.join(format!(
            ".tmp-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        fs::create_dir(&temp)?;
        let result = populate(&temp).and_then(|()| match fs::rename(&temp, &root) {
            Err(_) if root.is_dir() => Ok(()),
            other => other,
        });
        let _ = fs::remove_dir_all(&temp);
        result?;
    }
    let actual = match crate::timings::measure("filesystem", || stdlib_files::files(&root)) {
        Ok(actual) => actual,
        Err(error) => {
            if exists {
                crate::timings::cache_event(
                    "stdlib-source",
                    "embedded",
                    "invalidated",
                    "matching-bundle-content-unreadable",
                );
            }
            return Err(error);
        }
    };
    let _validation = crate::timings::span("cache-validation");
    if !actual
        .iter()
        .map(|(p, s)| (p.as_str(), s.as_str()))
        .eq(FILES.iter().copied())
    {
        if exists {
            crate::timings::cache_event(
                "stdlib-source",
                "embedded",
                "invalidated",
                "matching-bundle-content-invalid",
            );
        }
        return Err(io::Error::other(format!(
            "Stdlib-Cache beschädigt: {}. Bitte diesen Ordner entfernen.",
            root.display()
        )));
    }
    if exists {
        crate::timings::cache_event(
            "stdlib-source",
            "embedded",
            "hit",
            "matching-bundle-content-validated",
        );
    }
    Ok(root)
}

fn populate(root: &Path) -> io::Result<()> {
    for (name, source) in FILES {
        let path = root.join(name);
        fs::create_dir_all(path.parent().unwrap())?;
        fs::write(path, source)?;
    }
    Ok(())
}

/// Give offline inspection commands a private source tree without touching build caches.
pub struct Inspection {
    pub root: PathBuf,
    temporary: Option<PathBuf>,
}

impl Inspection {
    pub fn open() -> io::Result<Self> {
        if let Some(path) = env::var_os("PHOS_STDLIB").filter(|p| !p.is_empty()) {
            return Ok(Self {
                root: fs::canonicalize(path)?,
                temporary: None,
            });
        }
        let root = env::temp_dir().join(format!(
            "phos-inspect-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(io::Error::other)?
                .as_nanos()
        ));
        fs::create_dir(&root)?;
        let mut view = Self {
            temporary: Some(root.clone()),
            root,
        };
        // TMPDIR may be relative or a symlink. Resolve the newly created
        // private directory before graph identity comparisons and retain
        // that same absolute path for cleanup, including after cwd changes.
        let canonical = fs::canonicalize(&view.root)?;
        view.root = canonical.clone();
        view.temporary = Some(canonical);
        populate(&view.root)?;
        Ok(view)
    }
}

impl Drop for Inspection {
    fn drop(&mut self) {
        if let Some(temp) = &self.temporary {
            let _ = fs::remove_dir_all(temp);
        }
    }
}
