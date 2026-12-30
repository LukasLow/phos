//! Shared file naming for CLI targets, ordinary imports and templates.
use std::path::{Path, PathBuf};

const EXTENSION: &str = "phos";

pub fn is_source(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext == EXTENSION)
}

pub fn is_init(path: &Path) -> bool {
    is_source(path) && path.file_stem().is_some_and(|s| s == "module")
}

pub(crate) fn has_init(dir: &Path) -> bool {
    dir.join("module.phos").is_file()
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
    let entry = stem.join("module.phos");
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
    ambiguity: impl FnOnce() -> String,
) -> Result<Option<PathBuf>, String> {
    let stem = if segments.is_empty() {
        base.join("module")
    } else {
        base.join(segments.iter().collect::<PathBuf>())
    };
    select(&stem, !segments.is_empty(), ambiguity)
}
