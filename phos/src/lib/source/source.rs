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

/// Pure choice shared by filesystem-backed and supplied-buffer module lookup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModuleCandidate {
    File,
    Package,
    Missing,
    Ambiguous,
}

pub fn choose_module_candidate(file: bool, package: bool) -> ModuleCandidate {
    match (file, package) {
        (true, false) => ModuleCandidate::File,
        (false, true) => ModuleCandidate::Package,
        (false, false) => ModuleCandidate::Missing,
        (true, true) => ModuleCandidate::Ambiguous,
    }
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
    match choose_module_candidate(file.is_file(), include_package && entry.is_file()) {
        ModuleCandidate::Ambiguous => Err(format!(
            "{} — sowohl `{}` als auch `{}` existieren.\n",
            ambiguity(),
            file.display(),
            entry.display()
        )),
        ModuleCandidate::File => Ok(Some(file)),
        ModuleCandidate::Package => Ok(Some(entry)),
        ModuleCandidate::Missing => Ok(None),
    }
}

/// Map an import suffix to the same entry in the compiler and offline tools.
pub fn module_file(
    base: &Path,
    segments: &[String],
    ambiguity: impl FnOnce() -> String,
) -> Result<Option<PathBuf>, String> {
    if segments.is_empty() {
        return Ok(init_file(base));
    }
    let stem = base.join(segments.iter().collect::<PathBuf>());
    select(&stem, true, ambiguity)
}
