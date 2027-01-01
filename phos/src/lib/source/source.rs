//! Shared file naming for CLI targets, ordinary imports and templates.
use std::path::{Path, PathBuf};

const EXTENSION: &str = "phos";
pub const INIT_FILE: &str = "__init__.phos";

pub fn is_source(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext == EXTENSION)
}

pub fn is_init(path: &Path) -> bool {
    path.file_name().is_some_and(|name| name == INIT_FILE)
}

/// A single file directly inside a stdlib namespace defines its own module.
/// Files inside an existing module stay private unless explicitly re-exported.
pub fn stdlib_file_id(relative: &Path) -> Option<String> {
    if !is_source(relative) || relative.components().count() != 2 {
        return None;
    }
    let lib = relative.parent()?.file_name()?.to_str()?;
    let name = relative.file_stem()?.to_str()?;
    [lib, name]
        .iter()
        .all(|s| crate::manifest::valid_name(s) && !s.contains("__"))
        .then(|| format!("{lib}__{name}"))
}

pub(crate) fn init_file(dir: &Path) -> Option<PathBuf> {
    let path = dir.join(INIT_FILE);
    path.is_file().then_some(path)
}

pub(crate) fn named(dir: &Path, stem: &str) -> Result<Option<PathBuf>, String> {
    select(&dir.join(stem), false, || {
        format!("Mehrdeutige Quelldatei `{stem}`")
    })
}

/// Look at every candidate before choosing. An explicit file path bypasses this
/// lookup, so a developer can still address either file during a migration.
pub fn select(
    stem: &Path,
    include_package: bool,
    ambiguity: impl FnOnce() -> String,
) -> Result<Option<PathBuf>, String> {
    let file = stem.with_extension(EXTENSION);
    let entry = stem.join(INIT_FILE);
    match (file.is_file(), include_package && entry.is_file()) {
        (true, true) => Err(format!(
            "{} — sowohl `{}` als auch `{}` existieren.\n",
            ambiguity(),
            file.display(),
            entry.display()
        )),
        (true, false) => Ok(Some(file)),
        (false, true) => Ok(Some(entry)),
        (false, false) => Ok(None),
    }
}

/// Map an import suffix to the same entry in the compiler and offline tools.
pub fn module_file(
    base: &Path,
    segments: &[String],
    ambiguity: impl Fn() -> String,
) -> Result<Option<PathBuf>, String> {
    if segments.is_empty() {
        return Ok(init_file(base));
    }
    let mut dir = base.to_owned();
    let mut current = init_file(base);
    let mut pending = std::collections::VecDeque::from(segments.to_vec());
    let mut redirects = 0;
    while let Some(name) = pending.pop_front() {
        let mut stem = dir.join(&name);
        if let Some(entry) = &current
            && let Some(route) = reexports::file_exports(entry)?.remove(&name)
        {
            // The first segment of an include is relative to its declaring
            // file. The remaining segments may themselves be re-exports.
            stem = dir.join(&route[0]);
            for segment in route.into_iter().skip(1).rev() {
                pending.push_front(segment);
            }
            redirects += 1;
            if redirects > 128 {
                return Err("Zu tief verschachtelter Modul-Reexport".into());
            }
        } else if current.as_deref().is_some_and(|file| !is_init(file)) {
            return Ok(None);
        }
        current = select(&stem, true, &ambiguity)?;
        if pending.is_empty() {
            return Ok(current);
        }
        if current.as_deref().is_some_and(|file| !is_init(file)) {
            dir = stem.parent().unwrap().to_owned();
        } else {
            dir = stem;
        }
    }
    Ok(None)
}

mod reexports;
pub(crate) use reexports::expand_reexports;
pub use reexports::module_exports;
