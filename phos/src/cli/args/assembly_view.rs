use phos::driver::{CompileError, Driver};
use std::path::Path;

pub const SKILL: &str = r#"phos asm ZIEL --fn MODUL::FUNKTION [-p dev|prod]

Zeigt die von rustc bei einem gewöhnlichen lokalen nativen Build erzeugte
Assembler-Ausgabe einer eindeutigen freien Funktion. Nur Linux x86_64 GNU,
flache .phos-Module ohne Symlinks, externe Abhängigkeiten, Fremdcode oder
Templates. Das Manifest muss im gewählten Quellordner liegen.
Die üblichen Profilvorgaben (einschließlich ThinLTO für lokale Prod-Programme)
bleiben erhalten; keine Optionen für fremde Ziele oder andere Optimierungen.

    phos asm main.phos --fn main::calculate
    phos asm meinproj:main --fn helper::calculate -p prod

Das Programm wird nicht gestartet. Verwende vertrauenswürdige lokale Projekte
und eine vertrauenswürdige Toolchain; der Compiler ist keine Sandbox. Ein
privater temporärer Cache wird nach dem Build entfernt. Optimierte oder
nicht eindeutig ausgegebene Funktionen liefern einen Fehler statt einer
vermuteten Ausgabe. Die Ausgabe ist keine Disassemblierung der endgültigen
Datei und kein Linker-, Größen- oder Laufzeitversprechen."#;

fn usage() -> CompileError {
    CompileError::Frontend("Erwartet phos asm ZIEL --fn MODUL::FUNKTION [-p dev|prod].\n".into())
}

pub fn run(args: &[String]) -> Result<(), CompileError> {
    let mut target = None;
    let mut requested = None;
    let mut profile = None;
    let mut explicit_file = false;
    let mut input = args.iter();
    while let Some(arg) = input.next() {
        match arg.as_str() {
            "--fn" if requested.is_none() => {
                requested = input
                    .next()
                    .filter(|value| !value.is_empty() && !value.starts_with('-'));
                if requested.is_none() {
                    return Err(usage());
                }
            }
            "-p" if profile.is_none() => {
                profile = Some(
                    input
                        .next()
                        .map(String::as_str)
                        .filter(|value| matches!(*value, "dev" | "prod"))
                        .ok_or_else(usage)?,
                );
            }
            "--file" if target.is_none() => {
                target = input
                    .next()
                    .filter(|value| !value.is_empty() && !value.starts_with('-'));
                if target.is_none() {
                    return Err(usage());
                }
                explicit_file = true;
            }
            value if target.is_none() && !value.starts_with('-') && !value.is_empty() => {
                target = Some(arg);
            }
            _ => return Err(usage()),
        }
    }
    let target = target.ok_or_else(usage)?;
    let requested = requested.ok_or_else(usage)?;
    let view = Driver::assembly_view(Path::new(target), explicit_file, profile, requested)?;
    print!("{view}");
    Ok(())
}
