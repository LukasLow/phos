//! Display the optional project compiler version hint, without enforcement.
use phos::manifest::{declared_compiler_version, discover_manifest_path};
use std::path::Path;

pub const SKILL: &str = "phos toolchain version [PFAD]

Zeigt nur den optionalen Versionshinweis phos = \"0.0.2\" in [package] der
nächsten phos.toml an. Fehlt der Hinweis, meldet der Befehl einen Fehler.
Die Ausgabe ist die deklarierte Basisversion, nicht die Version eines
laufenden oder installierten Compilers. phos --version zeigt dagegen die
Version des laufenden Compilers. Gewöhnliche Builds bleiben davon unabhängig.
Keine Auswahl, Prüfung, Installation oder Ausführung eines Compilers.";

pub fn run(args: &[String]) -> Result<(), String> {
    let target = match args {
        [] => Path::new("."),
        [path] if !path.is_empty() && !path.starts_with('-') => Path::new(path),
        _ => return Err(SKILL.into()),
    };
    let manifest = discover_manifest_path(target)?;
    let declared = declared_compiler_version(&manifest)?;
    println!("{declared}");
    Ok(())
}
