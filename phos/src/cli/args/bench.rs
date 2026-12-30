#[path = "bench/history.rs"]
mod bench_history;
#[path = "bench/report.rs"]
mod bench_report;
#[path = "bench/measure.rs"]
mod measure;
use bench_history::History;
use bench_report::Metadata;
use measure::{Options, Report};
use phos::comptime::BuildContext;
use phos::driver::{CompileError, Driver};
use phos::manifest::{discover_manifest, valid_name};
use std::fmt::Write as _;
use std::path::Path;

pub const SKILL: &str = r##"phos bench <datei.phos|--file PFAD|projekt[/modul]> [-p profil] [--samples N] [--warmup-ms N] [--json] [--out DATEI] [--case NAME] [-- argumente...]

Mit --file PFAD ist jede Dateiendung möglich. Fehlt phos.toml, dient bei
--file der Dateiordner als Wurzel für die Benchmark-Historie.

Miss ein lokales Programm mit einem festen, wiederholbaren Ergebnis.
Nutze vertrauenswürdige Testdaten. Jeder Lauf kann Nebenwirkungen haben.
Die Prozesse müssen selbst enden. stdin ist geschlossen.

    phos bench ./main.phos -p prod --samples 20 --warmup-ms 100 --case parse --out vorher.json
    phos bench --history
    phos bench --before ID --after ID
    phos bench --compare vorher.json nachher.json

Phos kompiliert einmal vor der Messung. Ein ungemessener Referenzlauf muss
erfolgreich enden. Jeder weitere Lauf startet einen neuen Prozess und muss
stdout und stderr bytegenau reproduzieren. Jeder Strom darf höchstens 1 MiB
umfassen. Die gemessene Zeit enthält Prozessstart, Ausführung und Erfassung
der Ausgabe. Bei sehr kurzen Programmen kann der Start die Messung dominieren.

--warmup-ms setzt die Mindestdauer aller Aufwärmläufe zusammen (0 bis 60000,
Standard 250). Bei 0 entfallen sie. --samples wählt 1 bis 1000 Messläufe,
Standard 10. Das Ergebnis enthält Median, Minimum, Maximum und die
Populationsstandardabweichung der Messläufe. --json liefert phos-bench-v1
auf stdout, mit Rohwerten samples_ns, median_ns, min_ns, max_ns und stddev_ns.
Die Zeiten sind in Nanosekunden angegeben. Die Run-ID steht auf stderr.

Jeder erfolgreiche Lauf landet in der Historie des kanonischen Projektordners.
--history zeigt pro Lauf die Run-ID, den Fall, das Profil und den Median in ns.
--case benennt die Arbeitslast, standardmäßig mit dem relativen Dateipfad.
--out schreibt zusätzlich eine neue Berichtsdatei im Format phos-bench-report-v1.
Existiert sie schon, bleibt der gespeicherte Lauf über seine ID verfügbar.

Vergleiche bei gleichen Eingaben, Argumenten, Profilen, Aufwärmparametern
und gleicher Hardware. --before und --after verwenden die IDs aus --history,
--compare liest zwei Berichtsdateien. Beide Vergleiche laufen offline.
Das Delta ist der neue Wert abzüglich des alten. Bei Basis null entfällt die
Prozentangabe. Fehlende Fälle ergeben Exit-Code 1. Unterschiede bei Profil,
Plattform, Metrik, Einheit oder Bewertungsrichtung verhindern den Vergleich.
Versionen der Toolchain können abweichen. Ein einzelnes Delta belegt noch
keine reproduzierbare Änderung der Laufzeit."##;

fn error(message: impl std::fmt::Display) -> CompileError {
    CompileError::Frontend(format!("phos bench: {message}\n"))
}
fn unsigned<T: std::str::FromStr>(value: Option<&str>, flag: &str) -> Result<T, CompileError> {
    let value = value
        .filter(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()))
        .ok_or_else(|| error(format!("{flag} benötigt eine nichtnegative Ganzzahl")))?;
    value
        .parse()
        .map_err(|_| error(format!("{flag}: Zahl zu groß")))
}
pub(crate) fn run(args: &[String], forward: &[String]) -> Result<(), CompileError> {
    if forward.is_empty() && (args == ["--help"] || args == ["-h"]) {
        print!("{SKILL}");
        return Ok(());
    }
    if args.first().is_some_and(|s| s == "--compare") {
        if !forward.is_empty()
            || args.len() != 3
            || args[1].starts_with('-')
            || args[2].starts_with('-')
        {
            return Err(error(SKILL));
        }
        let (output, complete) =
            bench_report::compare(Path::new(&args[1]), Path::new(&args[2])).map_err(error)?;
        print!("{output}");
        if !complete {
            return Err(error("Vergleich unvollständig: Fälle fehlen"));
        }
        return Ok(());
    }
    if args
        .first()
        .is_some_and(|s| matches!(s.as_str(), "--history" | "--before" | "--after"))
    {
        if !forward.is_empty() {
            return Err(error(SKILL));
        }
        let manifest = discover_manifest(Path::new(".")).map_err(CompileError::Frontend)?;
        let history = History::open(&manifest.root_dir, false).map_err(error)?;
        if args == ["--history"] {
            if let Some(history) = history {
                for row in history.list().map_err(error)? {
                    println!("{row}");
                }
            }
            return Ok(());
        }
        let (before, after) = match args {
            [a, before, b, after] if a == "--before" && b == "--after" => (before, after),
            [a, after, b, before] if a == "--after" && b == "--before" => (before, after),
            _ => return Err(error(SKILL)),
        };
        let history = history.ok_or_else(|| error("Keine Projekt-Historie"))?;
        let (output, complete) = history.compare(before, after).map_err(error)?;
        print!("{output}");
        if !complete {
            return Err(error("Vergleich unvollständig: Fälle fehlen"));
        }
        return Ok(());
    }
    let mut args = args.iter().map(String::as_str);
    let mut target = None;
    let mut file = false;
    let mut profile = None;
    let mut samples = None;
    let mut warmup_ms = None;
    let mut json = false;
    let mut save = None;
    let mut legacy_save = false;
    let mut case_name = None;
    while let Some(arg) = args.next() {
        match arg {
            "--file" if target.is_none() => {
                target = Some(super::target::file_arg(args.next())?);
                file = true;
            }
            "-p" if profile.is_none() => {
                profile = Some(
                    args.next()
                        .filter(|s| valid_name(s))
                        .ok_or_else(|| error(SKILL))?,
                )
            }
            "--samples" if samples.is_none() => samples = Some(unsigned(args.next(), arg)?),
            "--warmup-ms" if warmup_ms.is_none() => warmup_ms = Some(unsigned(args.next(), arg)?),
            "--json" if !json => json = true,
            "--out" | "--save" if save.is_none() => {
                legacy_save = arg == "--save";
                save = Some(Path::new(
                    args.next()
                        .filter(|s| !s.is_empty() && !s.starts_with('-'))
                        .ok_or_else(|| error(SKILL))?,
                ));
            }
            "--case" if case_name.is_none() => {
                let name = args
                    .next()
                    .filter(|s| !s.starts_with('-'))
                    .ok_or_else(|| error(SKILL))?;
                bench_report::label(name).map_err(error)?;
                case_name = Some(name);
            }
            s if !s.is_empty() && !s.starts_with('-') && target.is_none() => {
                target = Some(Path::new(s))
            }
            _ => {
                return Err(error(format!(
                    "Unerwartetes oder doppeltes Argument `{arg}`. {SKILL}"
                )));
            }
        }
    }
    let target = target.ok_or_else(|| error(SKILL))?;
    if legacy_save && let Some(path) = save {
        bench_report::validate_destination(path).map_err(error)?;
    }

    let options = Options {
        samples: samples.unwrap_or(measure::DEFAULT_SAMPLES),
        warmup_ms: warmup_ms.unwrap_or(measure::DEFAULT_WARMUP_MS),
    };
    options.validate().map_err(error)?;
    if !file
        && target.to_string_lossy().contains('#')
        && !(phos::source::is_source(target) && target.is_file())
    {
        return Err(error(
            "Nur lokale Phos-Ziele; externe Paketquellen werden nicht als Benchmark gestartet.",
        ));
    }
    let source = if file {
        target.canonicalize().map_err(|e| error(e.to_string()))?
    } else {
        Driver::application_source(target)?
    };
    let manifest = if file {
        phos::manifest::discover_file_manifest(&source).map_err(CompileError::Frontend)?
    } else {
        Some(discover_manifest(&source).map_err(CompileError::Frontend)?)
    };
    let root = manifest
        .as_ref()
        .map_or_else(|| source.parent().unwrap(), |m| m.root_dir.as_path());
    let relative = source
        .strip_prefix(root)
        .map_err(|_| error("Quelle liegt außerhalb des Projekts"))?;
    let case = case_name
        .or_else(|| relative.to_str())
        .ok_or_else(|| error("Ungültiger Fallname; --case verwenden"))?;
    bench_report::label(case).map_err(error)?;
    // Fail before running the application if the existing project history is
    // already known to be damaged. The write path checks again after measuring.
    History::open(root, false).map_err(error)?;
    let ctx = BuildContext::for_host(
        profile
            .or(manifest.as_ref().and_then(|m| m.default_profile.as_deref()))
            .unwrap_or("dev"),
    );
    // Exactly one compile/prepare call, outside both warmup and measurement.
    let driver = Driver::new()?.with_file_target(file);
    let rustc_version = driver.rustc_version().to_owned();
    let artifact = driver.leased_executable(&source, None, &ctx, None)?;
    let result = measure::measure(artifact.path(), forward, options).map_err(error)?;
    let metadata = Metadata {
        phos_version: phos::version::display(),
        rustc_version,
        os: ctx.os.clone(),
        arch: ctx.arch.clone(),
        profile: ctx.profile.clone(),
        metric: "median_wall_time".into(),
        unit: "ns".into(),
        direction: "lower".into(),
    };
    let history = History::open(root, true)
        .map_err(error)?
        .ok_or_else(|| error("Historie konnte nicht angelegt werden"))?;
    let (id, body) = history
        .store(
            &metadata,
            case,
            result.stats().median_ns,
            &render_json(&result, options, &ctx.profile),
        )
        .map_err(error)?;
    eprintln!("Run-ID: {id}");
    if let Some(path) = save {
        bench_history::export(path, &body).map_err(|e| {
            error(format!(
                "Run-ID {id} gespeichert; zusätzlicher Export fehlgeschlagen: {e}"
            ))
        })?;
    }
    if json {
        println!("{}", render_json(&result, options, &ctx.profile));
    } else {
        let s = result.stats();
        println!(
            "Benchmark [{}] | {} Messläufe | {} Aufwärmläufe | 1 Referenzlauf",
            ctx.profile, options.samples, result.warmup_runs
        );
        println!(
            "Median: {:.6} ms | Min: {:.6} ms | Max: {:.6} ms | Stdabw: {:.6} ms",
            s.median_ns / 1e6,
            s.min_ns as f64 / 1e6,
            s.max_ns as f64 / 1e6,
            s.stddev_ns / 1e6
        );
        println!(
            "Ergebnis geprüft: stdout ({} Bytes) und stderr ({} Bytes) identisch.",
            result.stdout_bytes, result.stderr_bytes
        );
    }
    Ok(())
}
pub(crate) fn quote(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if c <= '\u{001f}' => write!(out, "\\u{:04x}", c as u32).unwrap(),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}
fn render_json(report: &Report, options: Options, profile: &str) -> String {
    let s = report.stats();
    let raw = report
        .samples_ns
        .iter()
        .map(u128::to_string)
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "{{\"schema\":\"phos-bench-v1\",\"phos_version\":{},\"profile\":{},\"samples\":{},\"reference_runs\":1,\"warmup_ms\":{},\"warmup_runs\":{},\"warmup_ns\":{},\"verified\":true,\"stdout_bytes\":{},\"stderr_bytes\":{},\"samples_ns\":[{}],\"median_ns\":{:.1},\"min_ns\":{},\"max_ns\":{},\"stddev_ns\":{:.3}}}",
        quote(&phos::version::display()),
        quote(profile),
        options.samples,
        options.warmup_ms,
        report.warmup_runs,
        report.warmup_ns,
        report.stdout_bytes,
        report.stderr_bytes,
        raw,
        s.median_ns,
        s.min_ns,
        s.max_ns,
        s.stddev_ns
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn json_quote_control_characters() {
        assert_eq!(quote("a\"b\\c\n"), "\"a\\\"b\\\\c\\u000a\"");
    }
}
