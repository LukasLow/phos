use std::path::{Path, PathBuf};

use super::{CompileError, local_module_file};
use crate::manifest::parse_manifest;

pub(super) fn resolve(target: &Path, command: &str) -> Result<PathBuf, CompileError> {
    if crate::source::is_source(target) {
        if target.is_file() {
            return Ok(target.to_path_buf());
        }
        return Err(CompileError::Frontend(format!(
            "Fehler: Keine .phos-Datei unter `{}` gefunden.\n",
            target.display()
        )));
    }

    let name = target.to_string_lossy();
    if command == "build" && name == "." {
        let dir = if target.join("phos.toml").is_file() {
            parse_manifest(&target.join("phos.toml"))
                .map_err(CompileError::Frontend)?
                .lib_dir
        } else {
            target.to_owned()
        };
        return crate::source::init_file(&dir)
            .ok_or_else(|| CompileError::Frontend(
                "Fehler: `phos build .` benötigt im aktuellen Ordner eine `__init__.phos`. Gib alternativ eine Quelldatei oder ein Projektmodul an.\n".into(),
            ));
    }
    let separator = if command == "build" { ':' } else { '/' };
    let mut parts = name.split(separator);
    let project = parts.next().unwrap_or_default();
    let segments: Vec<String> = parts.map(String::from).collect();
    if std::iter::once(project)
        .chain(segments.iter().map(String::as_str))
        .any(|part| part.is_empty() || part.contains(['.', '/', ':', '\\']))
    {
        let expected = if command == "build" {
            "Quelldatei, projekt[:modul] oder . für __init__.phos"
        } else {
            ".phos-Datei oder projekt[/modul]"
        };
        return Err(CompileError::Frontend(format!(
            "Fehler: Ungültiges {command}-Ziel `{name}`. Erwartet: {expected}.\n"
        )));
    }
    let manifest = parse_manifest(Path::new("phos.toml")).map_err(CompileError::Frontend)?;
    if project != manifest.name {
        return Err(CompileError::Frontend(format!(
            "Fehler: Modul `{name}` gehört nicht zum Projekt `{}`.\n",
            manifest.name
        )));
    }
    local_module_file(&manifest.lib_dir, &segments, || {
        format!("Fehler: Mehrdeutiges {command}-Ziel `{name}`")
    })?
    .filter(|file| file.is_file())
    .ok_or_else(|| {
        CompileError::Frontend(format!(
            "Fehler: Modul `{name}` nicht gefunden. Ordner benötigen eine `__init__.phos`.\n"
        ))
    })
}
