//! Versioned, bounded, offline benchmark snapshots and per-case comparison.
use super::measure::{self, Report};
use super::quote;
use phos::json_mini::{JsonValue, parse_json_strict};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

pub(crate) const SCHEMA: &str = "phos-bench-report-v1";
const MAX_REPORT_BYTES: usize = 1024 * 1024;
const MAX_CASES: usize = 1000;

pub(crate) fn label(s: &str) -> Result<(), String> {
    if s.trim().is_empty() || s.len() > 4096 || s.chars().any(char::is_control) {
        return Err("Ungültiger oder zu langer Berichtsname/Wert".into());
    }
    Ok(())
}

#[derive(Debug)]
pub(crate) struct Metadata {
    pub phos_version: String,
    pub rustc_version: String,
    pub os: String,
    pub arch: String,
    pub profile: String,
    pub metric: String,
    pub unit: String,
    pub direction: String,
}

struct Snapshot {
    meta: Metadata,
    cases: BTreeMap<String, f64>,
}

fn text(v: &JsonValue, key: &str) -> Result<String, String> {
    let value = v
        .get(key)
        .and_then(JsonValue::as_str)
        .ok_or_else(|| format!("Fehlendes oder ungültiges Feld {key}"))?;
    label(value)?;
    Ok(value.to_owned())
}

fn read_snapshot(path: &Path, expected_id: Option<&str>) -> Result<Snapshot, String> {
    // Refuse special files; the comparator needs bounded ordinary local data.
    let metadata = if expected_id.is_some() {
        fs::symlink_metadata(path)
    } else {
        fs::metadata(path)
    };
    if !metadata.map_err(|e| e.to_string())?.is_file() {
        return Err("Bericht muss eine reguläre Datei sein".into());
    }
    let file = File::open(path).map_err(|e| e.to_string())?;
    if !file.metadata().map_err(|e| e.to_string())?.is_file() {
        return Err("Bericht muss eine reguläre Datei sein".into());
    }
    let mut body = String::new();
    file.take((MAX_REPORT_BYTES + 1) as u64)
        .read_to_string(&mut body)
        .map_err(|e| e.to_string())?;
    if body.len() > MAX_REPORT_BYTES {
        return Err("Bericht zu groß (maximal 1 MiB)".into());
    }
    parse_snapshot(&body, expected_id)
}

fn parse_snapshot(body: &str, expected_id: Option<&str>) -> Result<Snapshot, String> {
    let v = parse_json_strict(body)?;
    if text(&v, "schema")? != SCHEMA {
        return Err("Unbekannte Berichtsversion".into());
    }
    if let Some(id) = expected_id
        && v.get("run_id").and_then(JsonValue::as_str) != Some(id)
    {
        return Err("Run-ID stimmt nicht mit Historieneintrag überein".into());
    }
    let meta = Metadata {
        phos_version: text(&v, "phos_version")?,
        rustc_version: text(&v, "rustc_version")?,
        os: text(&v, "os")?,
        arch: text(&v, "arch")?,
        profile: text(&v, "profile")?,
        metric: text(&v, "metric")?,
        unit: text(&v, "unit")?,
        direction: text(&v, "direction")?,
    };
    if !matches!(meta.direction.as_str(), "lower" | "higher") {
        return Err("Richtung muss lower oder higher sein".into());
    }
    let values = v
        .get("cases")
        .and_then(JsonValue::as_array)
        .ok_or("Fehlendes oder ungültiges Feld cases")?;
    if values.is_empty() || values.len() > MAX_CASES {
        return Err("Bericht erwartet 1..=1000 Fälle".into());
    }
    if expected_id.is_some() && values.len() != 1 {
        return Err("Gespeicherter Lauf benötigt genau einen Fall".into());
    }
    let mut cases = BTreeMap::new();
    for case in values {
        let name = text(case, "name")?;
        let value = match case.get("value") {
            Some(JsonValue::Number(n)) if n.is_finite() && *n >= 0.0 => {
                if *n == 0.0 {
                    0.0
                } else {
                    *n
                }
            }
            _ => return Err(format!("Ungültiger Messwert für {}", quote(&name))),
        };
        if expected_id.is_some() {
            validate_measurement(case, &meta, value)?;
        }
        if cases.insert(name.clone(), value).is_some() {
            return Err(format!("Doppelter Fall {}", quote(&name)));
        }
    }
    Ok(Snapshot { meta, cases })
}

// The shared JSON parser represents numbers as f64. Restrict internally
// archived integer nanoseconds to the safe-integer interval; do not pretend
// larger integers can be precisely recovered. Ordinary external comparison
// remains unchanged and accepts finite nonnegative f64 summary values.
const MAX_EXACT_INTEGER: u128 = (1u128 << 53) - 1;
fn integer(v: Option<&JsonValue>, max: u128, field: &str) -> Result<u128, String> {
    match v {
        Some(JsonValue::Number(n))
            if n.is_finite() && *n >= 0.0 && *n <= max as f64 && n.fract() == 0.0 =>
        {
            Ok(*n as u128)
        }
        _ => Err(format!("Ungültiges ganzzahliges Messfeld {field}")),
    }
}
fn validate_measurement(case: &JsonValue, meta: &Metadata, value: f64) -> Result<(), String> {
    let m = case
        .get("measurement")
        .ok_or("Gespeicherter Lauf ohne Messreihe")?;
    if meta.metric != "median_wall_time"
        || meta.unit != "ns"
        || meta.direction != "lower"
        || m.get("schema").and_then(JsonValue::as_str) != Some("phos-bench-v1")
        || m.get("verified").and_then(JsonValue::as_bool) != Some(true)
        || m.get("profile").and_then(JsonValue::as_str) != Some(meta.profile.as_str())
        || m.get("phos_version").and_then(JsonValue::as_str) != Some(meta.phos_version.as_str())
    {
        return Err("Gespeicherte Messreihe ist inkonsistent".into());
    }
    let samples = m
        .get("samples_ns")
        .and_then(JsonValue::as_array)
        .ok_or("Gespeicherte Stichproben fehlen")?;
    let count = integer(m.get("samples"), measure::MAX_SAMPLES as u128, "samples")?;
    if samples.is_empty() || samples.len() as u128 != count {
        return Err("Gespeicherte Stichproben sind ungültig".into());
    }
    let samples_ns = samples
        .iter()
        .map(|v| integer(Some(v), MAX_EXACT_INTEGER, "samples_ns"))
        .collect::<Result<Vec<_>, _>>()?;
    if integer(m.get("reference_runs"), 1, "reference_runs")? != 1 {
        return Err("Genau ein Referenzlauf erwartet".into());
    }
    let warmup_ms = integer(
        m.get("warmup_ms"),
        measure::MAX_WARMUP_MS as u128,
        "warmup_ms",
    )?;
    let warmup_runs = integer(
        m.get("warmup_runs"),
        measure::MAX_WARMUP_RUNS as u128,
        "warmup_runs",
    )?;
    let warmup_ns = integer(m.get("warmup_ns"), MAX_EXACT_INTEGER, "warmup_ns")?;
    if (warmup_ms == 0 && (warmup_runs != 0 || warmup_ns != 0))
        || (warmup_ms != 0 && (warmup_runs == 0 || warmup_ns < warmup_ms * 1_000_000))
    {
        return Err("Gespeicherte Aufwärmwerte sind inkonsistent".into());
    }
    let stdout_bytes = integer(
        m.get("stdout_bytes"),
        measure::MAX_OUTPUT_BYTES as u128,
        "stdout_bytes",
    )?;
    let stderr_bytes = integer(
        m.get("stderr_bytes"),
        measure::MAX_OUTPUT_BYTES as u128,
        "stderr_bytes",
    )?;
    let report = Report {
        samples_ns,
        warmup_runs: warmup_runs as usize,
        warmup_ns,
        stdout_bytes: stdout_bytes as usize,
        stderr_bytes: stderr_bytes as usize,
    };
    let s = report.stats();
    // Compare the exact number obtained with the writer's three-decimal
    // serialization, not a broad arbitrary epsilon. Median uses halves of
    // exact integer nanoseconds and is written with one decimal.
    let stddev = format!("{:.3}", s.stddev_ns)
        .parse::<f64>()
        .map_err(|e| e.to_string())?;
    if s.median_ns != value
        || !matches!(m.get("median_ns"), Some(JsonValue::Number(n)) if *n == s.median_ns)
        || integer(m.get("min_ns"), MAX_EXACT_INTEGER, "min_ns")? != s.min_ns
        || integer(m.get("max_ns"), MAX_EXACT_INTEGER, "max_ns")? != s.max_ns
        || !matches!(m.get("stddev_ns"), Some(JsonValue::Number(n)) if *n == stddev)
    {
        return Err("Gespeicherte Statistik stimmt nicht mit Stichproben überein".into());
    }
    Ok(())
}

/// Validate a new destination before running a benchmark; create_new below
/// still refuses any file created after this check.
pub(crate) fn validate_destination(path: &Path) -> Result<(), String> {
    if path.as_os_str().is_empty() {
        return Err("Leerer Berichtspfad".into());
    }
    match fs::symlink_metadata(path) {
        Ok(_) => return Err("Bericht existiert bereits; neuen Pfad wählen".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.to_string()),
    }
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    if !parent.is_dir() {
        return Err("Elternverzeichnis des Berichts fehlt".into());
    }
    Ok(())
}

/// Save the measured summary and the full #97 machine-readable measurement;
/// only the summary value is consumed by the comparison command.
pub(crate) fn render(
    meta: &Metadata,
    name: &str,
    value: f64,
    measurement: &str,
    run_id: Option<&str>,
) -> Result<String, String> {
    label(name)?;
    for s in [
        &meta.phos_version,
        &meta.rustc_version,
        &meta.os,
        &meta.arch,
        &meta.profile,
        &meta.metric,
        &meta.unit,
        &meta.direction,
    ] {
        label(s)?;
    }
    if !value.is_finite() || value < 0.0 {
        return Err("Ungültiger Messwert".into());
    }
    let run_field = run_id
        .map(|id| format!(",\"run_id\":{}", quote(id)))
        .unwrap_or_default();
    let body = format!(
        "{{\"schema\":{},\"phos_version\":{},\"rustc_version\":{},\"os\":{},\"arch\":{},\"profile\":{},\"metric\":{},\"unit\":{},\"direction\":{}{run_field},\"cases\":[{{\"name\":{},\"value\":{},\"measurement\":{}}}]}}\n",
        quote(SCHEMA),
        quote(&meta.phos_version),
        quote(&meta.rustc_version),
        quote(&meta.os),
        quote(&meta.arch),
        quote(&meta.profile),
        quote(&meta.metric),
        quote(&meta.unit),
        quote(&meta.direction),
        quote(name),
        value,
        measurement,
    );
    if body.len() > MAX_REPORT_BYTES {
        return Err("Bericht zu groß".into());
    }
    if let Some(id) = run_id {
        parse_snapshot(&body, Some(id))?;
    }
    Ok(body)
}

pub(crate) fn history_line(path: &Path, id: &str) -> Result<String, String> {
    let snapshot = read_snapshot(path, Some(id))?;
    let (case, value) = snapshot
        .cases
        .iter()
        .next()
        .ok_or("Gespeicherter Lauf ohne Fall")?;
    Ok(format!(
        "{id}\tFall: {}\tProfil: {}\tMedian: {value} {}",
        quote(case),
        quote(&snapshot.meta.profile),
        snapshot.meta.unit
    ))
}

pub(crate) fn compare(old: &Path, new: &Path) -> Result<(String, bool), String> {
    compare_with_ids(old, None, new, None)
}

pub(crate) fn compare_with_ids(
    old: &Path,
    old_id: Option<&str>,
    new: &Path,
    new_id: Option<&str>,
) -> Result<(String, bool), String> {
    let old = read_snapshot(old, old_id).map_err(|e| format!("Basisbericht: {e}"))?;
    let new = read_snapshot(new, new_id).map_err(|e| format!("Neuer Bericht: {e}"))?;
    let a = &old.meta;
    let b = &new.meta;
    for (field, x, y) in [
        ("os", &a.os, &b.os),
        ("arch", &a.arch, &b.arch),
        ("profile", &a.profile, &b.profile),
        ("metric", &a.metric, &b.metric),
        ("unit", &a.unit, &b.unit),
        ("direction", &a.direction, &b.direction),
    ] {
        if x != y {
            return Err(format!(
                "Berichte inkompatibel: {field} {} != {}",
                quote(x),
                quote(y)
            ));
        }
    }
    let mut out = String::new();
    writeln!(
        out,
        "Metrik: {} | Einheit: {} | Richtung: {}",
        quote(&a.metric),
        quote(&a.unit),
        a.direction
    )
    .unwrap();
    writeln!(
        out,
        "Ziel: {}/{} | Profil: {}",
        quote(&a.os),
        quote(&a.arch),
        quote(&a.profile)
    )
    .unwrap();
    writeln!(
        out,
        "Toolchain Basis: Phos {} | Rustc {}",
        quote(&a.phos_version),
        quote(&a.rustc_version)
    )
    .unwrap();
    writeln!(
        out,
        "Toolchain Neu: Phos {} | Rustc {}",
        quote(&b.phos_version),
        quote(&b.rustc_version)
    )
    .unwrap();
    if a.phos_version != b.phos_version || a.rustc_version != b.rustc_version {
        writeln!(
            out,
            "Hinweis: unterschiedliche Toolchains; keine kausale Aussage über die Änderung."
        )
        .unwrap();
    }
    writeln!(
        out,
        "Fall\tBasis\tNeu\tDelta (Neu-Basis)\tDelta %\tRichtung"
    )
    .unwrap();
    let names: BTreeSet<_> = old.cases.keys().chain(new.cases.keys()).collect();
    let mut complete = true;
    for name in names {
        match (old.cases.get(name), new.cases.get(name)) {
            (Some(x), Some(y)) => {
                let delta = y - x;
                let delta = if delta == 0.0 { 0.0 } else { delta };
                let ratio = delta / x * 100.0;
                let pct = if *x == 0.0 || !ratio.is_finite() {
                    "n/a".to_owned()
                } else {
                    format!("{ratio:.2}%")
                };
                let trend = if delta == 0.0 {
                    "unverändert"
                } else if (delta < 0.0) == (a.direction == "lower") {
                    "verbessert"
                } else {
                    "verschlechtert"
                };
                writeln!(out, "{}\t{x}\t{y}\t{delta}\t{pct}\t{trend}", quote(name)).unwrap();
            }
            (Some(_), None) => {
                complete = false;
                writeln!(out, "{}\tfehlt im neuen Bericht", quote(name)).unwrap();
            }
            (None, Some(_)) => {
                complete = false;
                writeln!(out, "{}\tfehlt im Basisbericht", quote(name)).unwrap();
            }
            (None, None) => unreachable!(),
        }
    }
    Ok((out, complete))
}
