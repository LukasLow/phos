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

/// Check the requested path, not the implementation behind a public include.
/// Only code in the owning package and below the parent of each _internal
/// segment can name it directly. The innermost boundary is the narrowest.
pub fn check_internal(
    segments: &[String],
    base: &Path,
    caller: Option<&Path>,
) -> Result<(), String> {
    let Some(index) = segments.iter().rposition(|part| part == "_internal") else {
        return Ok(());
    };
    let owner = base.join(segments[..index].iter().collect::<PathBuf>());
    if caller.is_some_and(|dir| dir.starts_with(&owner)) {
        return Ok(());
    }
    Err(format!(
        "Interner Modulpfad `{}`: Zugriff nur innerhalb des übergeordneten Ordners im selben Paket",
        segments.join(":")
    ))
}

/// Candidate ID before filtering out a folder module's implementation files.
pub fn stdlib_file_id(relative: &Path) -> Option<String> {
    if !is_source(relative) {
        return None;
    }
    let stem = if is_init(relative) {
        relative.parent()?.to_owned()
    } else {
        relative.with_extension("")
    };
    let parts = stem
        .iter()
        .map(|part| part.to_str())
        .collect::<Option<Vec<_>>>()?;
    // Implementation paths stay private even after file -> folder moves.
    if parts.is_empty() || parts.contains(&"_internal") {
        return None;
    }
    parts
        .iter()
        .all(|s| crate::manifest::valid_name(s) && !s.contains("__"))
        .then(|| parts.join("__"))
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
    module_file_with_policy(base, segments, ambiguity, None)
}

/// Resolve the same aliases while applying the export source admission rule
/// before any entry is opened or returned to the caller.
pub(crate) fn module_file_with_policy(
    base: &Path,
    segments: &[String],
    ambiguity: impl Fn() -> String,
    export_root: Option<&Path>,
) -> Result<Option<PathBuf>, String> {
    let admitted = |entry: Option<PathBuf>| {
        if let (Some(root), Some(path)) = (export_root, &entry) {
            require_export_source(path, root)?;
        }
        Ok::<_, String>(entry)
    };
    if segments.is_empty() {
        return admitted(init_file(base));
    }
    let mut dir = base.to_owned();
    let mut current = init_file(base);
    let mut pending = std::collections::VecDeque::from(segments.to_vec());
    let mut redirects = 0;
    while let Some(name) = pending.pop_front() {
        let mut stem = dir.join(&name);
        if let Some(entry) = &current
            && let Some(route) =
                reexports::file_exports_with_policy(entry, export_root)?.remove(&name)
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
            return admitted(current);
        }
        if current.as_deref().is_some_and(|file| !is_init(file)) {
            dir = stem.parent().unwrap().to_owned();
        } else {
            dir = stem;
        }
    }
    Ok(None)
}

mod export;
mod reexports;
pub(crate) use export::{read_export_text, require_export_source};
pub use reexports::module_exports;
pub(crate) use reexports::{expand_reexports, expand_reexports_with_policy};
