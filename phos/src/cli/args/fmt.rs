use phos::{fmt::format_source, source::is_source};
use std::{collections::HashSet, fs, path::Path};

pub const SKILL: &str = r##"phos fmt [--check] <datei.phos> [weitere.phos ...]

Formatiert explizit angegebene Dateien in Argumentreihenfolge. Verzeichnisse
werden nicht rekursiv durchsucht. Doppelte kanonische Pfade und unter Unix
auch Hardlink-Aliase werden abgelehnt. Große Dateimengen können parallel
vorbereitet werden, die Ausgabe und Schreibreihenfolge bleiben geordnet.
Prüfe mit phos fmt --check ./main.phos, ob sich die Einrückung ändern würde.
phos fmt ./main.phos schreibt die Anpassungen.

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
    let mut files = Vec::new();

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
            s => files.push(s),
        }
    }

    match files.as_slice() {
        [] => Err(format!("Expliziter Dateipfad erwartet (.phos).\n{SKILL}")),
        [raw_path] => format_single(raw_path, check),
        _ => format_many(&files, check),
    }
}

fn read_target(raw_path: &str) -> Result<(fs::Metadata, String), String> {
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
    Ok((meta, source))
}

fn format_single(raw_path: &str, check: bool) -> Result<bool, String> {
    let path = Path::new(raw_path);
    let (_, source) = read_target(raw_path)?;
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

fn format_many(files: &[&str], check: bool) -> Result<bool, String> {
    let mut paths = HashSet::new();
    #[cfg(unix)]
    let mut identities = HashSet::new();
    let mut sources = Vec::with_capacity(files.len());
    // Resolve duplicates and complete reads before any output or write.
    for &raw_path in files {
        let (_meta, source) = read_target(raw_path)?;
        let canonical =
            fs::canonicalize(raw_path).map_err(|e| format!("`{raw_path}` nicht lesbar: {e}"))?;
        let duplicate = !paths.insert(canonical);
        #[cfg(unix)]
        let duplicate = {
            use std::os::unix::fs::MetadataExt;
            duplicate || !identities.insert((_meta.dev(), _meta.ino()))
        };
        if duplicate {
            return Err(format!("Doppelter Dateipfad: `{raw_path}`"));
        }
        sources.push(source);
    }

    let available = std::thread::available_parallelism().map_or(1, |n| n.get());
    let plans = format_plans(&sources, format_worker_count(&sources, available));
    let mut unchanged = true;
    drop(sources);
    for (&raw_path, formatted) in files.iter().zip(plans) {
        if let Some(formatted) = formatted {
            if check {
                println!("{}: Formatierung weicht ab", Path::new(raw_path).display());
                unchanged = false;
            } else {
                // A failed read cannot leave a partial update. A later write
                // failure is not transactional, but writes remain ordered.
                fs::write(raw_path, formatted)
                    .map_err(|e| format!("`{raw_path}` nicht schreibbar: {e}"))?;
            }
        }
    }
    Ok(unchanged)
}

fn format_worker_count(sources: &[String], available: usize) -> usize {
    // Avoid thread startup for small files or an essentially single-file workload.
    let total = sources
        .iter()
        .fold(0usize, |total, source| total.saturating_add(source.len()));
    let large = sources
        .iter()
        .filter(|source| source.len() >= 64 * 1024)
        .count();
    if total >= 1024 * 1024 && large >= 4 {
        available.clamp(1, 4)
    } else {
        1
    }
}

fn format_plans(sources: &[String], workers: usize) -> Vec<Option<String>> {
    fn plan(source: &str) -> Option<String> {
        let formatted = format_source(source);
        (formatted != source).then_some(formatted)
    }
    fn part(sources: &[String]) -> Vec<Option<String>> {
        sources.iter().map(|source| plan(source)).collect()
    }

    let workers = workers.clamp(1, 4);
    if sources.len() < 4 || workers == 1 {
        return part(sources);
    }
    // Format independent chunks in parallel; the caller applies plans in order.
    std::thread::scope(|scope| {
        let mut chunks = sources.chunks(sources.len().div_ceil(workers));
        let first = chunks.next().expect("nonempty sources");
        let mut tasks = Vec::new();
        for chunk in chunks {
            match std::thread::Builder::new().spawn_scoped(scope, move || part(chunk)) {
                Ok(task) => tasks.push(Ok(task)),
                Err(_) => tasks.push(Err(part(chunk))),
            }
        }
        let mut result = part(first);
        for task in tasks {
            let mut plans = match task {
                Ok(task) => task
                    .join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
                Err(plans) => plans,
            };
            result.append(&mut plans);
        }
        result
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multi_workers_require_substantial_independent_sources() {
        assert_eq!(format_worker_count(&vec!["x".repeat(152); 128], 9), 1);
        assert_eq!(
            format_worker_count(&vec!["x".repeat(256 * 1024 - 1); 4], 9),
            1
        );
        let large = vec!["x".repeat(256 * 1024); 4];
        assert_eq!(format_worker_count(&large, 9), 4);
        assert_eq!(format_worker_count(&large, 2), 2);
        assert_eq!(format_worker_count(&large, 1), 1);
        let skewed = vec!["x".repeat(1024 * 1024), "".into(), "".into(), "".into()];
        assert_eq!(format_worker_count(&skewed, 9), 1);
    }

    #[test]
    fn multi_plans_preserve_order_with_four_workers() {
        let sources: Vec<_> = (0..17)
            .map(|index| {
                if index % 3 == 0 {
                    format!("x := {index}\n")
                } else {
                    format!("value := if ready:\n    {index}\nelse:\n    0\n")
                }
            })
            .collect();
        let serial = format_plans(&sources, 1);
        assert!(serial.iter().any(Option::is_none));
        assert!(serial.iter().any(Option::is_some));
        assert_eq!(format_plans(&sources, 4), serial);
    }
}
