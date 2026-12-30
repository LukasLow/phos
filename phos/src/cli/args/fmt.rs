use phos::{fmt::format_source, source::is_source};
use std::{fs, path::Path};

pub const SKILL: &str = r##"phos fmt [--check] <datei.phos>

Formatiert genau eine Datei. Prüfe mit phos fmt --check ./main.phos, ob sich
die Einrückung ändern würde. phos fmt ./main.phos schreibt die Anpassungen.

In einem mehrzeiligen Ausdruck richtet Phos die Zweige am Schlüsselwort aus.
Bei if, elseif und else stehen alle drei Schlüsselwörter in derselben Spalte.
Der Inhalt eines Zweigs beginnt vier Leerzeichen weiter rechts.

    display := if ready:
                   title
               else:
                   fallback

Dasselbe Prinzip gilt für match und || match err: sowie eindeutige Blöcke
mit comptime, start, wait, for und while in Ausdrucksposition. Einträge in
einem import:-Block stehen vier Leerzeichen weiter rechts als import.

Der Formatter passt führende Leerzeichen an und erhält die Zeilenenden.
Strings, Kommentare, eingebettetes Rust oder C sowie mehrdeutige Blöcke
bleiben unberührt. Für Importpfade und Modulzugriffe siehe phos skill lint.

Exit-Code 0 bei Erfolg, 1 bei Abweichung mit --check und 2 bei Aufruf-
oder Dateifehlern."##;

pub fn run(args: &[String]) -> Result<bool, String> {
    if args == ["--help"] || args == ["-h"] {
        println!("{SKILL}");
        return Ok(true);
    }

    let mut check = false;
    let mut file: Option<&str> = None;

    for arg in args {
        match arg.as_str() {
            "--check" if !check => check = true,
            "--check" => return Err("Option `--check` mehrfach angegeben.".into()),
            "-h" | "--help" => {
                return Err(
                    "`--help` kann nicht mit weiteren Argumenten kombiniert werden.".into(),
                );
            }
            s if s.starts_with('-') => {
                return Err(format!("Unbekannte Option `{s}`.\n{SKILL}"));
            }
            "" => return Err("Leerer Dateipfad.".into()),
            s if file.is_none() => file = Some(s),
            s => {
                return Err(format!(
                    "Unerwartetes weiteres Argument `{s}` — erwartet genau einen expliziten Dateipfad."
                ));
            }
        }
    }

    let Some(raw_path) = file else {
        return Err(format!("Expliziter Dateipfad erwartet (.phos).\n{SKILL}"));
    };

    let path = Path::new(raw_path);
    let meta = fs::metadata(path).map_err(|e| format!("`{raw_path}` nicht lesbar: {e}"))?;
    if meta.is_dir() {
        return Err(format!(
            "`{raw_path}` ist ein Verzeichnis — bitte expliziten Dateipfad (.phos) angeben."
        ));
    }
    if !meta.is_file() {
        return Err(format!("`{raw_path}` ist keine reguläre Datei."));
    }
    if !is_source(path) {
        return Err(format!("`{raw_path}` ist keine Phos-Quelldatei (.phos)."));
    }

    let source = fs::read_to_string(path).map_err(|e| format!("`{raw_path}` nicht lesbar: {e}"))?;
    let formatted = format_source(&source);

    if check {
        if formatted == source {
            return Ok(true);
        }
        println!("{}: Formatierung weicht ab", path.display());
        return Ok(false);
    }

    if formatted != source {
        fs::write(path, formatted).map_err(|e| format!("`{raw_path}` nicht schreibbar: {e}"))?;
    }
    Ok(true)
}
