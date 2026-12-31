use phos::driver::{CompileError, Driver};
use std::path::Path;

pub const SKILL: &str = r##"phos rustify <datei.phos|projekt[:modul]|.> -o ORDNER

Exportiert eine lokale Phos-Bibliothek als experimentelles Cargo-Quellpaket
mit der Phos-Runtime. Die Rust-API ist noch nicht stabil. Das Paket ist nicht
zur Veröffentlichung vorgesehen.

    phos rustify ./library.phos -o ./exported

Die Zieldatei darf keine def main() enthalten, das Projekt benötigt phos.toml.
Das Manifest muss eine reguläre Datei ohne Symlink sein.
Relative Module innerhalb desselben Projekts werden einbezogen. Paket- und
Stdlib-Abhängigkeiten, native Fremdfunktionen und eingebettete Dateien werden
noch nicht unterstützt. Der neue Ausgabeordner darf nicht existieren.

Der Export erzeugt Rust-Code für den aktuellen Host im Prod-Profil. Der Compiler
prüft ihn mit rustc als Bibliothek. Der Rust-Aufrufer kann das Ergebnis offline
mit Cargo bauen, ohne Phos oder die ursprünglichen Quelldateien zu benötigen.
phos-export.json enthält die aufgelösten lokalen Importkanten, Inline-Module
und genau eine Runtime-Abhängigkeit, mit projektbezogenen Quellpfaden. Die
Fingerabdrücke sind keine Echtheitsprüfung. Das Wurzel-Cargo.toml wird erst
zuletzt exklusiv per Hardlink veröffentlicht (unterstütztes Dateisystem nötig).
Bei Fehlern darf ein unvollständiger Ordner ohne Wurzelmanifest verbleiben.
Kein Schutz gegen parallele Änderungen am Projekt- oder Ausgabebaum.
Die bestehende Runtime kann bei einem fatalen Fehler den gesamten Rust-Prozess
beenden. Verwende nur vertrauenswürdige Projekte."##;

pub fn run(args: &[String]) -> Result<(), CompileError> {
    let mut args = args.iter().map(String::as_str);
    let mut target = None;
    let mut dest = None;
    let usage =
        || CompileError::Frontend("Ungültige Argumente. Hilfe mit phos rustify --help.\n".into());
    while let Some(arg) = args.next() {
        match arg {
            "-o" if dest.is_none() => {
                dest = Some(
                    args.next()
                        .filter(|s| !s.is_empty() && !s.starts_with('-'))
                        .ok_or_else(usage)?,
                );
            }
            s if target.is_none() && !s.is_empty() && !s.starts_with('-') => target = Some(s),
            _ => return Err(usage()),
        }
    }
    let (Some(target), Some(dest)) = (target, dest) else {
        return Err(usage());
    };
    Driver::new()?.rustify(Path::new(target), Path::new(dest))?;
    println!("Rust-Quellpaket: {dest}");
    Ok(())
}
