use super::CompileError;
use crate::timings::fs;
use std::path::{Path, PathBuf};

pub(super) fn prepare(dest: &Path) -> Result<PathBuf, CompileError> {
    let error = |msg: &str| {
        CompileError::Frontend(format!("Fehler: Ausgabe `{}`: {msg}\n", dest.display()))
    };
    let name = dest.file_name().ok_or_else(|| error("Dateiname fehlt."))?;
    if dest
        .extension()
        .and_then(|s| s.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "phos" | "lock" | "toml" | "rs" | "h" | "c" | "cpp" | "hpp"
            )
        })
    {
        return Err(error(
            "Quell- und Projektdateien sind als Ausgabe gesperrt.",
        ));
    }
    if let Ok(meta) = fs::symlink_metadata(dest)
        && !meta.is_file()
    {
        return Err(error("Ziel ist keine reguläre Datei."));
    }
    let parent = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent).map_err(|e| error(&e.to_string()))?;
    Ok(parent
        .canonicalize()
        .map_err(|e| error(&e.to_string()))?
        .join(name))
}

pub(super) fn publish(artifact: &Path, dest: &Path) -> Result<(), CompileError> {
    let _timing = crate::timings::span("artifact-publish");
    let dest = prepare(dest)?;
    if artifact.canonicalize().ok().as_ref() == Some(&dest) {
        return Ok(());
    }
    // Replace the directory entry atomically, never truncate a hard-linked source.
    let temp = dest.with_file_name(format!(".phos-output-{}", std::process::id()));
    let error = |e: std::io::Error| CompileError::Io(format!("Ausgabe `{}`: {e}", dest.display()));
    let mut source = fs::File::open(artifact).map_err(error)?;
    let mut output = fs::File::create_new(&temp).map_err(error)?;
    let copy = || -> std::io::Result<()> {
        std::io::copy(&mut source, &mut output)?;
        output.set_permissions(source.metadata()?.permissions())?;
        drop(output);
        fs::rename(&temp, &dest)
    };
    if let Err(e) = copy() {
        let _ = fs::remove_file(temp);
        return Err(error(e));
    }
    Ok(())
}
