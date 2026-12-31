use phos::driver::{CompileError, Driver};
use std::path::Path;

pub const SKILL: &str = r##"phos rustify <datei.phos|projekt[:modul]|.> -o ORDNER [--local-library-root ORDNER]

Exportiert eine lokale Phos-Bibliothek als experimentelles Cargo-Quellpaket
mit der Phos-Runtime. Die Rust-API ist noch nicht stabil. Das Paket ist nicht
zur Veröffentlichung vorgesehen.

    phos rustify ./library.phos -o ./exported

Die Zieldatei darf keine def main() enthalten, das Projekt benötigt phos.toml.
Das Manifest muss eine reguläre Datei ohne Symlink sein.
Relative Module innerhalb desselben Projekts werden einbezogen. Mit
--local-library-root sind ausdrücklich deklarierte lokale path-Pakete
unter dieser Bibliothekswurzel möglich. Jedes Paket braucht phos.toml und
__init__.phos; weitere path-Abhängigkeiten müssen ebenfalls unter der
gewählten Bibliothekswurzel liegen. Begrenzter azyklischer Paketgraph mit
eindeutigen Aliasnamen pro Besitzer. Die Quelle und LICENSE (Paket
oder ausdrücklich gewählte Bibliothekswurzel) und bekannte NOTICE/COPYRIGHT-
Dateien werden paketbezogen erhalten; keine Änderung der Lizenz.
Nur vertrauenswürdige lokale Quellen; kein Git, Download, Cache- oder
Vendor-Paketbezug. Externe Templates/Comptime,
Stdlib-Abhängigkeiten, native Fremdfunktionen und eingebettete Dateien werden
noch nicht unterstützt. Der neue Ausgabeordner darf nicht existieren.

Der Export erzeugt Rust-Code für den aktuellen Host im Prod-Profil. Der Compiler
prüft ihn mit rustc als Bibliothek. Der Rust-Aufrufer kann das Ergebnis offline
mit Cargo bauen, ohne Phos oder die ursprünglichen Quelldateien zu benötigen.
phos-export.json enthält die aufgelösten lokalen Importkanten, Inline-Module
und genau eine Runtime-Abhängigkeit, mit paketbezogenen Quellpfaden und
bei transitiven Paketen separat deren deklarierten Paketkanten. Die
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
    let mut allowed = None;
    let usage =
        || CompileError::Frontend("Ungültige Argumente. Hilfe mit phos rustify --help.\n".into());
    while let Some(arg) = args.next() {
        match arg {
            "--local-library-root" if allowed.is_none() => {
                allowed = Some(
                    args.next()
                        .filter(|s| !s.is_empty() && !s.starts_with('-'))
                        .ok_or_else(usage)?,
                );
            }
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
    Driver::new()?.rustify_with_local_libraries(
        Path::new(target),
        Path::new(dest),
        allowed.map(Path::new),
    )?;
    println!("Rust-Quellpaket: {dest}");
    Ok(())
}
