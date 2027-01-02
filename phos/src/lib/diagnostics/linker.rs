use super::MappedDiagnostic;
use crate::json_mini::{JsonValue, parse_json_strict};

/// Only classify a single, structured, spanless native linker failure.
/// Ambiguous output keeps the ordinary diagnostic mapper and its fallback.
pub(crate) fn native_linker_diagnostic(stderr: &str) -> Option<MappedDiagnostic> {
    let mut diagnostic = None;
    let mut warnings = 0usize;
    let mut summary_seen = false;
    for line in stderr.lines().filter(|line| !line.trim().is_empty()) {
        let value = parse_json_strict(line).ok()?;
        if let Some(kind) = value.get("$message_type")
            && kind.as_str()? != "diagnostic"
        {
            return None;
        }
        let level = value.get("level")?.as_str()?;
        let message = value.get("message")?.as_str()?;
        if level == "warning" {
            if summary_seen {
                return None;
            }
            warnings += 1;
            continue;
        }
        if level == "failure-note" {
            continue;
        }
        if level != "error" {
            return None;
        }
        if !spanless(&value) {
            return None;
        }
        if message.starts_with("aborting due to") {
            if diagnostic.is_none()
                || summary_seen
                || !single_error_summary(message, warnings)
                || !value.get("children")?.as_array()?.is_empty()
            {
                return None;
            }
            summary_seen = true;
            continue;
        }
        if summary_seen || diagnostic.is_some() || !linker_headline(message) {
            return None;
        }
        let children = value.get("children")?.as_array()?;
        let mut notes = Vec::new();
        let mut conflict = None;
        for child in children {
            if !spanless(child) || !child.get("children")?.as_array()?.is_empty() {
                return None;
            }
            let child_level = child.get("level")?.as_str()?;
            if !matches!(child_level, "note" | "help") {
                return None;
            }
            let detail = child.get("message")?.as_str()?;
            notes.push(detail.to_owned());
            if child_level == "note" && conflict.is_none() {
                conflict = detail.lines().find_map(llvm_conflict);
            }
        }
        if let Some((producer, reader)) = conflict {
            notes.push(format!(
                "LLD meldet ein unbekanntes LLVM-Attribut (Erzeuger {producer}, Leser {reader}). Prüfe den tatsächlich verwendeten lokalen Linker und erzeuge die Eingaben mit kompatiblen LLVM-Werkzeugen neu."
            ));
        }
        diagnostic = Some(MappedDiagnostic {
            level: "error".into(),
            code: None,
            message: format!("Natives Linken fehlgeschlagen: {message}"),
            file: String::new(),
            line: 0,
            col_start: 0,
            col_end: 0,
            source_line: None,
            labels: Vec::new(),
            notes,
        });
    }
    diagnostic
}

// Rustc reports non-fatal warnings in the same abort summary. Match the
// exact singular/plural count observed in the records, not arbitrary prose.
fn single_error_summary(message: &str, warnings: usize) -> bool {
    match warnings {
        0 => message == "aborting due to 1 previous error",
        1 => message == "aborting due to 1 previous error; 1 warning emitted",
        count => message == format!("aborting due to 1 previous error; {count} warnings emitted"),
    }
}

fn spanless(value: &JsonValue) -> bool {
    value
        .get("spans")
        .and_then(JsonValue::as_array)
        .is_some_and(Vec::is_empty)
}

fn linker_headline(message: &str) -> bool {
    let Some(rest) = message.strip_prefix("linking with `") else {
        return false;
    };
    let Some((driver, status)) = rest.split_once("` failed: exit status: ") else {
        return false;
    };
    !driver.is_empty() && status.parse::<i32>().is_ok_and(|code| code != 0)
}

/// Require a concrete LLD unsupported-attribute error and both LLVM versions
/// on that same diagnostic line, not merely two versions mentioned in prose.
fn llvm_conflict(line: &str) -> Option<(&str, &str)> {
    let (linker, detail) = line.trim().split_once(": error: ")?;
    let basename = linker.rsplit(['/', '\\']).next()?;
    if !matches!(basename, "ld.lld" | "rust-lld" | "lld-link" | "ld64.lld") {
        return None;
    }
    let (prefix, attribute) = detail.split_once("Unknown attribute kind (")?;
    if !prefix.is_empty() {
        let input = prefix.strip_suffix(": ")?;
        if input.is_empty()
            || input.contains(char::is_whitespace)
            || input.contains(':')
            || ![".o", ".obj", ".bc", ".a", ".rlib", ".o)", ".obj)", ".bc)"]
                .iter()
                .any(|suffix| input.ends_with(suffix))
        {
            return None;
        }
    }
    let (kind, versions) = attribute.split_once(") (Producer: 'LLVM")?;
    if kind.is_empty() || !kind.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let (producer, reader) = versions.split_once("' Reader: 'LLVM")?;
    let reader = reader.strip_suffix("')")?;
    let producer = producer.trim_start();
    let reader = reader.trim_start();
    (llvm_version(producer)? != llvm_version(reader)?).then_some((producer, reader))
}

fn llvm_version(value: &str) -> Option<[u32; 3]> {
    let numeric = value.split_once('-').map_or(value, |(number, _)| number);
    let mut pieces = numeric.split('.');
    let mut component = || {
        let piece = pieces.next()?;
        if piece.is_empty() || !piece.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        piece.parse().ok()
    };
    let result = [component()?, component()?, component()?];
    pieces.next().is_none().then_some(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONFLICT: &str = "ld.lld: error: input.o: Unknown attribute kind (86) (Producer: 'LLVM20.1.8-rust' Reader: 'LLVM 19.1.7')";

    fn record(message: &str, note: &str) -> String {
        format!(
            r#"{{"$message_type":"diagnostic","level":"error","message":"{message}","spans":[],"children":[{{"level":"note","message":"{note}","spans":[],"children":[]}}]}}"#
        )
    }

    #[test]
    fn exact_linker_evidence_is_required() {
        for driver in ["ld.lld", "rust-lld", "lld-link", "ld64.lld"] {
            let line = CONFLICT.replace("ld.lld", driver);
            assert_eq!(llvm_conflict(&line), Some(("20.1.8-rust", "19.1.7")));
        }
        for line in [
            CONFLICT.replace("19.1.7", "20.1.8"),
            CONFLICT.replace("Unknown attribute kind", "undefined symbol"),
            CONFLICT.replace("(86)", "(x)"),
            CONFLICT.replace("ld.lld", "gcc"),
            CONFLICT.replace("19.1.7", "19.1"),
            CONFLICT.replace("Reader:", "Version:"),
            format!("ld.lld: error: undefined symbol: {CONFLICT}"),
        ] {
            assert_eq!(llvm_conflict(&line), None, "{line}");
        }
    }

    #[test]
    fn single_linker_error_with_warning_summary() {
        let error = record("linking with `cc` failed: exit status: 1", CONFLICT);
        let warning = r#"{"$message_type":"diagnostic","level":"warning","message":"unused variable","spans":[{}],"children":[]}"#;
        let summary = |message: &str| {
            format!(
                r#"{{"$message_type":"diagnostic","level":"error","message":"{message}","spans":[],"children":[]}}"#
            )
        };
        let no_warnings = summary("aborting due to 1 previous error");
        let one_warning = summary("aborting due to 1 previous error; 1 warning emitted");
        let two_warnings = summary("aborting due to 1 previous error; 2 warnings emitted");
        for valid in [
            format!("{error}\n{no_warnings}"),
            format!("{warning}\n{error}\n{one_warning}"),
            format!("{warning}\n{warning}\n{error}\n{two_warnings}"),
        ] {
            let rendered = native_linker_diagnostic(&valid).unwrap().render();
            assert!(rendered.contains(CONFLICT) && !rendered.contains("[:0]"));
        }
        for invalid in [
            format!("{error}\n{one_warning}"),
            format!("{warning}\n{error}\n{two_warnings}"),
            format!("{warning}\n{error}\n{one_warning}\n{one_warning}"),
            format!("{warning}\n{error}\n{one_warning}\n{warning}"),
            format!(
                "{error}\n{}",
                no_warnings.replace("\"children\":[]", "\"children\":[{}]")
            ),
            format!(
                "{error}\n{}",
                no_warnings.replace("\"spans\":[]", "\"spans\":[{}]")
            ),
            format!("{no_warnings}\n{error}"),
            format!("{error}\n{}", summary("aborting due to 2 previous errors")),
        ] {
            assert!(native_linker_diagnostic(&invalid).is_none(), "{invalid}");
        }
    }

    #[test]
    fn single_spanless_record_preserves_child_and_avoids_source_position() {
        let message = "linking with `cc` failed: exit status: 1";
        let record = record(message, CONFLICT);
        let rendered = native_linker_diagnostic(&record).unwrap().render();
        assert!(rendered.contains(CONFLICT) && rendered.contains("LLD meldet"));
        assert!(!rendered.contains("[:0]"));
        let ordinary = record.replace(CONFLICT, "ld.lld: error: undefined symbol: missing");
        let text = native_linker_diagnostic(&ordinary).unwrap().render();
        assert!(text.contains("undefined symbol: missing") && !text.contains("LLD meldet"));
        for invalid in [
            record.replace("exit status: 1", "exit status: 0"),
            record.replace("linking with", "compiling with"),
            record.replace("\"spans\":[]", "\"spans\":[{}]"),
            format!("{record}\nnot json"),
            format!("{record}\n{record}"),
            format!("{record} junk"),
        ] {
            assert!(native_linker_diagnostic(&invalid).is_none(), "{invalid}");
        }
    }
}
