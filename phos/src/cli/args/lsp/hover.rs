//! Syntax-only hover for an exact, explicitly typed declaration name.
use super::{analysis, document, outline::name_range, quote};
use phos::{ast::Item, json_mini::JsonValue, span::Span};

const MAX_HEADER: usize = 4 * 1024;
const LABEL: &str = "Deklaration (Syntax, nicht typgeprüft):";

pub(super) fn supports_plaintext(params: &JsonValue) -> bool {
    let formats = params
        .get("capabilities")
        .and_then(|caps| caps.get("textDocument"))
        .and_then(|document| document.get("hover"))
        .and_then(|hover| hover.get("contentFormat"));
    let Some(formats) = formats else { return false };
    formats.as_array().is_some_and(|formats| {
        formats
            .iter()
            .all(|format| matches!(format.as_str(), Some("plaintext" | "markdown")))
            && formats
                .iter()
                .any(|format| format.as_str() == Some("plaintext"))
    })
}

pub(super) fn exact_header<'a>(
    text: &'a str,
    name: &str,
    name_span: Span,
    first: Span,
    last: Span,
    delimiter: &str,
) -> Option<(&'a str, (usize, usize, usize))> {
    if first.line != name_span.line || last.line != name_span.line {
        return None;
    }
    let range = name_range(text, name, name_span)?;
    let line = text.split('\n').nth(range.0)?;
    let line = line.strip_suffix('\r').unwrap_or(line);
    let start = first.col_start.checked_sub(1)?;
    let first_end = first.col_end.checked_sub(1)?;
    let name_start = name_span.col_start.checked_sub(1)?;
    let name_end = name_span.col_end.checked_sub(1)?;
    let last_start = last.col_start.checked_sub(1)?;
    let end = last.col_end.checked_sub(1)?;
    if start > name_start
        || name_end > last_start
        || last_start >= end
        || end.checked_sub(start)? > MAX_HEADER
    {
        return None;
    }
    if delimiter == ":" {
        // The source start must actually be the ordinary function keyword,
        // followed only by horizontal whitespace before the exact name.
        if !matches!(line.get(start..first_end)?, "def" | "fn")
            || first_end >= name_start
            || !line
                .get(first_end..name_start)?
                .bytes()
                .all(|b| matches!(b, b' ' | b'\t'))
        {
            return None;
        }
    } else if first != name_span {
        return None;
    }
    // Do not search forward for a plausible delimiter or reconstruct a type.
    let annotation = line.get(last_start..end)?;
    if annotation.trim_matches([' ', '\t']) != annotation {
        return None;
    }
    let after = line.get(end..)?.trim_start_matches([' ', '\t']);
    let tail = after
        .strip_prefix(delimiter)?
        .trim_start_matches([' ', '\t']);
    // A qualified type's colon is not the function-header delimiter. In
    // particular, a multiline type span may end at its first token. Never
    // return that truncated prefix: a real function colon ends the line
    // (optional horizontal space/comment only).
    if delimiter == ":" && !tail.is_empty() && !tail.starts_with('#') {
        return None;
    }
    if delimiter == ":=" && (tail.is_empty() || tail.starts_with('#')) {
        return None;
    }
    let header = line.get(start..end)?;
    Some((header, range))
}

fn run(text: &str, position: (usize, usize)) -> Option<String> {
    document::text_offset(text, position)?;
    let program = analysis::bounded_syntax(text).ok()?;
    let mut selected = None;
    for item in &program.items {
        let candidate = match item {
            Item::Fn(f) if f.receiver.is_none() && f.foreign.is_none() && !f.has_self() => f
                .ret
                .as_ref()
                .and_then(|ret| exact_header(text, &f.name, f.name_span, f.span, ret.span, ":")),
            Item::Const(c) => c.ty.as_ref().and_then(|ty| {
                exact_header(text, &c.name, c.name_span, c.name_span, ty.span(), ":=")
            }),
            _ => None,
        };
        if let Some((header, (row, start, end))) = candidate
            && position.0 == row
            && (start..end).contains(&position.1)
        {
            if selected.is_some() {
                return None;
            }
            selected = Some(format!(
                r#"{{"contents":{{"kind":"plaintext","value":{}}},"range":{{"start":{{"line":{row},"character":{start}}},"end":{{"line":{row},"character":{end}}}}}}}"#,
                quote(&format!("{LABEL}\n\n{header}"))
            ));
        }
    }
    selected
}

pub(super) fn declaration(text: &str, position: (usize, usize)) -> String {
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .stack_size(32 * 1024 * 1024)
            .spawn_scoped(scope, || run(text, position))
            .ok()
            .and_then(|thread| thread.join().ok())
            .flatten()
            .unwrap_or_else(|| "null".to_owned())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use phos::json_mini::parse_json_strict;

    #[test]
    fn hover_exact_header_rejects_bad_spans_and_bounds() {
        let text = "😀 TITLE Str := \"ok\"\r\n";
        let name = Span::new(1, 6, 11);
        let ty = Span::new(1, 12, 15);
        assert_eq!(
            exact_header(text, "TITLE", name, name, ty, ":="),
            Some(("TITLE Str", (0, 3, 8)))
        );
        for bad in [
            Span::new(2, 12, 15),
            Span::new(1, 12, 14),
            Span::new(1, 12, 16),
            Span::new(1, 2, 15),
            Span::new(1, 12, 200),
        ] {
            assert_eq!(exact_header(text, "TITLE", name, name, bad, ":="), None);
        }
        assert_eq!(exact_header(text, "WRONG", name, name, ty, ":="), None);
        let first = Span::new(1, 1, 4);
        let name = Span::new(1, 5, 10);
        let ret = Span::new(1, 16, 19);
        assert_eq!(
            exact_header("def label() -> Str:\n", "label", name, first, ret, ":"),
            Some(("def label() -> Str", (0, 4, 9)))
        );
        assert_eq!(
            exact_header("xyz label() -> Str:\n", "label", name, first, ret, ":"),
            None
        );
        let long = format!("TITLE {}Str := 1\n", " ".repeat(MAX_HEADER));
        assert_eq!(
            exact_header(
                &long,
                "TITLE",
                Span::new(1, 1, 6),
                Span::new(1, 1, 6),
                Span::new(1, MAX_HEADER + 7, MAX_HEADER + 10),
                ":="
            ),
            None
        );
        assert_eq!(declaration(&long, (0, 0)), "null");
        let multiline = "def label() -> pkg:Container[\n    Int\n]:\n    return missing\n";
        assert!(
            analysis::bounded_syntax(multiline).is_ok(),
            "fixture must actually parse"
        );
        assert_eq!(declaration(multiline, (0, 4)), "null");
        let qualified = "def label() -> pkg:Container[Int]: # comment\n";
        assert_eq!(
            exact_header(qualified, "label", name, first, Span::new(1, 16, 19), ":"),
            None
        );
        assert_eq!(
            exact_header(qualified, "label", name, first, Span::new(1, 16, 34), ":"),
            Some(("def label() -> pkg:Container[Int]", (0, 4, 9)))
        );
    }

    #[test]
    fn hover_plaintext_negotiation_and_position_boundaries() {
        for (caps, expected) in [
            ("{}", false),
            (
                r#"{"capabilities":{"textDocument":{"hover":{"contentFormat":["markdown"]}}}}"#,
                false,
            ),
            (
                r#"{"capabilities":{"textDocument":{"hover":{"contentFormat":["markdown","plaintext"]}}}}"#,
                true,
            ),
            (
                r#"{"capabilities":{"textDocument":{"hover":{"contentFormat":[]}}}}"#,
                false,
            ),
            (
                r#"{"capabilities":{"textDocument":{"hover":{"contentFormat":"plaintext"}}}}"#,
                false,
            ),
            (
                r#"{"capabilities":{"textDocument":{"hover":{"contentFormat":[true,"plaintext"]}}}}"#,
                false,
            ),
            (
                r#"{"capabilities":{"textDocument":{"hover":{"contentFormat":["unknown","plaintext"]}}}}"#,
                false,
            ),
        ] {
            assert_eq!(
                supports_plaintext(&parse_json_strict(caps).unwrap()),
                expected
            );
        }
        let text = "TITLE Str := \"😀\"\r\n";
        assert_ne!(declaration(text, (0, 0)), "null");
        assert_ne!(declaration(text, (0, 4)), "null");
        for position in [(0, 5), (0, 14), (0, 15), (0, 100), (2, 0)] {
            assert_eq!(declaration(text, position), "null");
        }
    }
}
