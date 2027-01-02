//! Bounded source admission for trusted, stable Rust export trees.
use std::path::Path;

/// Resolve the canonical source path before opening it when Rust export
/// restricts project reads to its own root. Not a sandbox for mutable trees.
pub(crate) fn require_export_source(
    path: &Path,
    root: &Path,
) -> Result<std::path::PathBuf, String> {
    let canonical = path.canonicalize().map_err(|e| e.to_string())?;
    if !canonical.starts_with(root) {
        return Err(
            "Beim Rust-Export sind nur Quelldateien unterhalb des Projekts erlaubt.".into(),
        );
    }
    let metadata = std::fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if metadata.is_symlink() || !metadata.is_file() || metadata.len() > 1024 * 1024 {
        return Err("Export erwartet reguläre Quelldateien ohne Symlink bis 1 MiB.".into());
    }
    Ok(canonical)
}

/// Read an export input with a fixed maximum even if it grows while read.
pub(crate) fn read_export_text(path: &Path, root: &Path) -> Result<String, String> {
    use std::io::Read;
    let canonical = require_export_source(path, root)?;
    let mut text = String::new();
    std::fs::File::open(canonical)
        .map_err(|e| e.to_string())?
        .take(1024 * 1024 + 1)
        .read_to_string(&mut text)
        .map_err(|e| e.to_string())?;
    if text.len() > 1024 * 1024 {
        return Err("Export-Eingabe überschreitet 1 MiB.".into());
    }
    Ok(text)
}
