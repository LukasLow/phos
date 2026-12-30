use std::path::Path;
pub const SKILL: &str = r##"phos lint [--fix [--dry-run]] <datei.phos>

Prüft die Importpfade und Modulzugriffe einer einzelnen Quelldatei.
Ohne --fix oder mit --fix --dry-run bekommst du eine Vorschau mit Zeile,
Byte-Spalten ab 1 (Ende exklusiv), altem und neuem Text.

    phos lint --fix --dry-run ./main.phos
    phos lint --fix ./main.phos
    phos check ./main.phos

Liegt helper.phos eindeutig neben der Datei, kann Phos etwa import helper
zu import .helper korrigieren. Nach import .gruss ruft gruss:hallo() eine
Modulfunktion auf. Echte Methoden und Felder behalten den Punkt. Ersetze
Punkte nie pauschal.

Phos lässt mehrdeutige Pfade und interpolierte Zeichenketten aus. In Dateien
mit comptime überspringt es Trennerkorrekturen. Lint prüft weder die Existenz
eines Exports noch seine Signatur. Prüfe auch bei leerer Vorschau mit check.

--fix wendet den frisch ermittelten Plan unter Linux und macOS an.
Bei veränderter Quelle, unklaren Metadaten oder nicht unterstützten
Dateiattributen kann das Schreiben abbrechen. Nutze einen vertrauenswürdigen
Arbeitsbaum ohne parallele Schreibzugriffe. Andere Plattformen unterstützen
nur die Vorschau."##;

pub fn run(args: &[String]) -> Result<(), String> {
    if args == ["--help"] || args == ["-h"] {
        println!("{SKILL}");
        return Ok(());
    }
    let mut fix = false;
    let mut dry = false;
    let mut file = None;
    for arg in args {
        match arg.as_str() {
            "--fix" if !fix => fix = true,
            "--dry-run" if !dry => dry = true,
            s if !s.starts_with('-') && !s.is_empty() && file.is_none() => file = Some(s),
            _ => return Err(SKILL.into()),
        }
    }
    if dry && !fix {
        return Err(SKILL.into());
    }
    let plan = phos::lint::Plan::create(Path::new(file.ok_or(SKILL)?))?;
    if fix && !dry {
        plan.apply()?;
    }
    print!("{}", plan.render());
    Ok(())
}
