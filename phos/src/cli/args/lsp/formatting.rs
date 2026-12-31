//! A suggestion for the currently coherent buffer, never a file write.
use super::{analysis, document, quote};
use phos::{fmt::format_source_bounded, json_mini::JsonValue};

pub(super) fn valid_options(options: &JsonValue) -> bool {
    options
        .get("tabSize")
        .and_then(document::integer)
        .is_some_and(|size| size > 0)
        && options
            .get("insertSpaces")
            .and_then(JsonValue::as_bool)
            .is_some()
}

fn run(source: &str) -> Option<String> {
    if source.len() > document::MAX_TEXT {
        return None;
    }
    // Like diagnostics, decline unexpanded and over-budget syntax. The
    // formatter does not repair malformed source or perform a typecheck.
    analysis::bounded_syntax(source).ok()?;
    let formatted = format_source_bounded(source, document::MAX_TEXT)?;
    if formatted == source {
        return None;
    }
    analysis::bounded_syntax(&formatted).ok()?;
    let row = source.bytes().filter(|byte| *byte == b'\n').count();
    let character = source.rsplit('\n').next()?.encode_utf16().count();
    if document::text_offset(source, (row, character)) != Some(source.len()) {
        return None;
    }
    Some(format!(
        r#"[{{"range":{{"start":{{"line":0,"character":0}},"end":{{"line":{row},"character":{character}}}}},"newText":{}}}]"#,
        quote(&formatted)
    ))
}

pub(super) fn edits(source: &str) -> String {
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .stack_size(32 * 1024 * 1024)
            .spawn_scoped(scope, || run(source))
            .ok()
            .and_then(|thread| thread.join().ok())
            .flatten()
            .unwrap_or_else(|| "[]".to_owned())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use phos::json_mini::parse_json_strict;

    #[test]
    fn exact_formatting_edit_and_native_output_limit() {
        let original = "import:\r\n  math\r\n# 😀";
        let fixed = "import:\r\n    math\r\n# 😀";
        assert_eq!(phos::fmt::format_source(original), fixed);
        assert!(format_source_bounded(original, fixed.len() - 1).is_none());
        assert_eq!(
            format_source_bounded(original, fixed.len()).as_deref(),
            Some(fixed)
        );
        let edit = parse_json_strict(&edits(original)).unwrap();
        let [one] = edit.as_array().unwrap().as_slice() else {
            panic!("one exact edit")
        };
        assert_eq!(one.get("newText").unwrap().as_str(), Some(fixed));
        let end = one.get("range").unwrap().get("end").unwrap();
        assert_eq!(document::position(end), Some((2, 4)));
        assert_eq!(edits(fixed), "[]");
        let trailing = parse_json_strict(&edits("import:\n  math\n")).unwrap();
        let [one] = trailing.as_array().unwrap().as_slice() else {
            panic!("one exact edit")
        };
        assert_eq!(
            document::position(one.get("range").unwrap().get("end").unwrap()),
            Some((2, 0))
        );
        assert_eq!(
            one.get("newText").unwrap().as_str(),
            Some("import:\n    math\n")
        );
        assert_eq!(edits("import:\n  math\ndef missing("), "[]");
        assert_eq!(edits("import:\n  math\nTITLE := f\"{value}\"\n"), "[]");
        assert_eq!(edits(&" ".repeat(document::MAX_TEXT + 1)), "[]");
        let mut at_limit = "import:\n  math\n# ".to_owned();
        at_limit.push_str(&"x".repeat(document::MAX_TEXT - at_limit.len()));
        assert!(analysis::bounded_syntax(&at_limit).is_ok());
        assert_eq!(
            phos::fmt::format_source(&at_limit).len(),
            document::MAX_TEXT + 2
        );
        assert!(format_source_bounded(&at_limit, document::MAX_TEXT).is_none());
        assert_eq!(edits(&at_limit), "[]");
    }

    #[test]
    fn options_require_valid_types_but_preserve_language_style() {
        for options in [
            r#"{"tabSize":2,"insertSpaces":false,"insertFinalNewline":true}"#,
            r#"{"tabSize":4,"insertSpaces":true}"#,
        ] {
            assert!(valid_options(&parse_json_strict(options).unwrap()));
        }
        for options in [
            r#"{"tabSize":0,"insertSpaces":true}"#,
            r#"{"tabSize":1.5,"insertSpaces":true}"#,
            r#"{"tabSize":4,"insertSpaces":"yes"}"#,
            r#"{"tabSize":4}"#,
            r#"[]"#,
        ] {
            assert!(!valid_options(&parse_json_strict(options).unwrap()));
        }
    }
}
