//! Inspect a conventional local compiler candidate, without executing it.
use phos::manifest::{declared_compiler_version, discover_manifest_path};
use std::path::{Component, Path, PathBuf};

pub const SKILL: &str = "phos toolchain resolve [PFAD]

Liest den optionalen Versionshinweis phos = \"0.0.2\" in [package] der
nächsten phos.toml. Gewöhnliche Builds bleiben davon unabhängig.
Bei gleicher Basisversion zeigt der Befehl den aktuellen Compiler-Pfad.
Sonst sucht er genau <PHOS_VERSIONS>/<Version>/bin/phos (unter Windows
phos.exe); ohne PHOS_VERSIONS gilt PHOS_HOME/versions (Standard ~/.phos/versions).
Der Pfad muss absolut sein und darf keine Elternsegmente enthalten.

Die Ausgabe ist ausschließlich der Pfad eines NICHT verifizierten lokalen
Kandidaten. Name und Dateirechte beweisen weder Version noch Herkunft oder
Authentizität. Nur vertrauenswürdige, manuell verwaltete Verzeichnisse nutzen.
Kein Start, Versionsprobe, Download, Installation oder globaler Wechsel.";

pub fn run(args: &[String]) -> Result<(), String> {
    let target = match args {
        [] => Path::new("."),
        [path] if !path.is_empty() && !path.starts_with('-') => Path::new(path),
        _ => return Err(SKILL.into()),
    };
    let manifest = discover_manifest_path(target)?;
    let declared = declared_compiler_version(&manifest)?;
    let executable = if declared == phos::version::VERSION {
        std::env::current_exe()
            .map_err(|e| format!("Aktuellen Compiler-Pfad nicht ermittelbar: {e}"))?
    } else {
        installed_candidate(&manifest, &declared)?
    };
    let path = executable
        .to_str()
        .filter(|s| !s.chars().any(char::is_control))
        .ok_or("Compiler-Pfad nicht eindeutig als Text darstellbar")?;
    println!("{path}");
    Ok(())
}

fn versions_dir() -> Result<PathBuf, String> {
    let root = match std::env::var_os("PHOS_VERSIONS") {
        Some(value) => PathBuf::from(value),
        None => phos::dotphos::home()
            .map_err(|e| format!("PHOS_VERSIONS: {e}"))?
            .join("versions"),
    };
    if !root.is_absolute() || root.components().any(|c| c == Component::ParentDir) {
        return Err(
            "PHOS_VERSIONS (oder PHOS_HOME/versions) muss absolut und ohne Elternsegmente sein."
                .into(),
        );
    }
    if root
        .to_str()
        .is_none_or(|s| s.chars().any(char::is_control))
    {
        return Err("PHOS_VERSIONS ist nicht eindeutig als Text darstellbar.".into());
    }
    // Remove redundant terminal slash/dot without following directory links.
    Ok(root.components().collect())
}

fn installed_candidate(manifest: &Path, declared: &str) -> Result<PathBuf, String> {
    // The parser permits only canonical numeric base versions, so joining
    // this single component cannot introduce a path separator.
    let root = versions_dir()?;
    let release = root.join(declared);
    let bin = release.join("bin");
    let file = bin.join(if cfg!(windows) { "phos.exe" } else { "phos" });
    let invalid = |path: &Path, reason: &str| {
        format!(
            "Fehler [{}]: Versionshinweis {declared}, lokaler Kandidat {:?}: {reason}. Keine automatische Auswahl.",
            manifest.display(),
            path
        )
    };
    let metadata =
        |path: &Path| std::fs::symlink_metadata(path).map_err(|e| invalid(path, &e.to_string()));
    // The user-supplied absolute root's ancestors are normal OS path
    // resolution in a trusted, manually managed directory tree. These
    // metadata checks do not authenticate files or prevent concurrent changes.
    for dir in [&root, &release, &bin] {
        let info = metadata(dir)?;
        if info.is_symlink() || !info.is_dir() {
            return Err(invalid(
                dir,
                "reguläres Installationsverzeichnis erwartet (kein Symlink)",
            ));
        }
    }
    let info = metadata(&file)?;
    if info.is_symlink() || !info.is_file() {
        return Err(invalid(
            &file,
            "reguläre Compiler-Datei erwartet (kein Symlink)",
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if info.permissions().mode() & 0o111 == 0 {
            return Err(invalid(&file, "keine Ausführungsbits gesetzt"));
        }
    }
    Ok(file)
}
