//! Read direct dependencies without fetching, building or publishing a lockfile.
use super::{Dependency, Lock, Package, Resolver, manifest, vendor};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

pub fn list() -> Result<Vec<String>, String> {
    let project = crate::manifest::discover_manifest(Path::new("."))?;
    let text = fs::read_to_string(project.manifest_path).map_err(|e| e.to_string())?;
    manifest::dependencies(&text)
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|(alias, dep)| {
            Ok(match dep {
                Dependency::Current => format!("{alias} = current"),
                Dependency::Path(path) => format!("{alias} = {path}"),
                Dependency::Git(request) => format!("{alias} = {request}"),
            })
        })
        .collect()
}

pub fn offline_entries(manifest_path: &Path) -> Result<BTreeMap<String, PathBuf>, String> {
    Ok(offline_entries_with_identity(manifest_path)?
        .into_iter()
        .map(|(alias, entry)| (alias, entry.path))
        .collect())
}

/// Internal CLI inventory: logical Git identity is separate from the source path.
#[doc(hidden)]
pub struct OfflineEntry {
    pub path: PathBuf,
    pub git_context: Option<String>,
}

#[doc(hidden)]
pub fn offline_entries_with_identity(
    manifest_path: &Path,
) -> Result<BTreeMap<String, OfflineEntry>, String> {
    let root = manifest_path.parent().ok_or("Projektpfad fehlt")?;
    let source = fs::read_to_string(manifest_path).map_err(|e| e.to_string())?;
    let deps = manifest::dependencies(&source).map_err(|e| e.to_string())?;
    let cache = crate::dotphos::cache().map_err(|e| e.to_string())?;
    let mut resolver = Resolver::new(&cache, Lock::read(root).map_err(|e| e.to_string())?);
    resolver.offline = true;
    resolver.locked = true;
    resolver.vendored = vendor::root(root).map_err(|e| e.to_string())?;
    let mut entries = BTreeMap::new();
    for (alias, dep) in deps {
        // An unavailable dependency must not hide other usable packages.
        let package = match dep {
            Dependency::Current => super::workspace::local(root, &alias),
            Dependency::Path(path) => Package::load(root.join(path), None, "path", None),
            Dependency::Git(request) => {
                let Ok(mut r) = resolver.exact(request) else {
                    continue;
                };
                let Some((version, _)) = resolver.lock.pins.get(&r.key()) else {
                    continue;
                };
                if super::version::compare(version, &r.version).is_lt() {
                    continue;
                }
                r.version = version.clone();
                resolver.fetch(&r, None)
            }
        };
        if let Ok(pkg) = package
            && let Ok(entry) = pkg.entry.canonicalize()
        {
            entries.insert(
                alias,
                OfflineEntry {
                    path: entry,
                    git_context: pkg.logical_git_context().map(str::to_owned),
                },
            );
        }
    }
    Ok(entries)
}
