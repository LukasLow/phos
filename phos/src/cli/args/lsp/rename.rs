//! Versioned edit suggestions for an exactly proven ordinary local identity.
use super::{
    analysis, document,
    outline::name_range,
    quote,
    references::{CompleteGroup, Range, complete_proof},
};
use phos::{
    checker::{DefinitionKind, is_lower_name, local_definitions},
    json_mini::JsonValue,
    lexer::{TokenKind, lex},
};

pub(super) const PROVIDER: &str = r#", "renameProvider":{"prepareProvider":true}"#;
const MAX_RESPONSE: usize = 512 * 1024;

pub(super) fn supported(params: &JsonValue) -> bool {
    let Some(caps) = params.get("capabilities") else {
        return false;
    };
    caps.get("workspace")
        .and_then(|w| w.get("workspaceEdit"))
        .and_then(|w| w.get("documentChanges"))
        .and_then(JsonValue::as_bool)
        == Some(true)
        && caps
            .get("textDocument")
            .and_then(|t| t.get("rename"))
            .and_then(|r| r.get("prepareSupport"))
            .and_then(JsonValue::as_bool)
            == Some(true)
}

fn ordinary_name(name: &str) -> bool {
    if name.len() > 128
        || !name.is_ascii()
        || !is_lower_name(name)
        || name.starts_with('_')
        || matches!(name, "main" | "print" | "len")
    {
        return false;
    }
    let Ok(tokens) = lex(name, "buffer.phos") else {
        return false;
    };
    match tokens.as_slice() {
        [token, newline, eof]
            if matches!(&token.kind,TokenKind::Ident(spelling) if spelling==name)
                && matches!(newline.kind, TokenKind::Newline)
                && matches!(eof.kind, TokenKind::Eof) =>
        {
            name_range(name, name, token.span) == Some((0, 0, name.len()))
        }
        _ => false,
    }
}

fn eligible(proof: &CompleteGroup<'_>) -> bool {
    proof.kind == DefinitionKind::Local
        && proof.one_group
        && proof.ranges.len() >= 2
        && proof.name.is_ascii()
        && is_lower_name(proof.name)
}

fn range_json((row, start, end): Range) -> String {
    format!(
        r#"{{"start":{{"line":{row},"character":{start}}},"end":{{"line":{row},"character":{end}}}}}"#
    )
}

fn prepare_run(text: &str, position: (usize, usize)) -> Option<String> {
    let program = analysis::bounded_syntax(text).ok()?;
    let facts = local_definitions(&program, "buffer.phos")?;
    let proof = complete_proof(text, position, &facts)?;
    eligible(&proof).then(|| {
        format!(
            r#"{{"range":{},"placeholder":{}}}"#,
            range_json(proof.selected),
            quote(proof.name)
        )
    })
}

struct Candidate {
    text: String,
    ranges: Vec<Range>,
    declaration: Range,
    selected: Range,
}

fn revised(text: &str, proof: &CompleteGroup<'_>, new_name: &str) -> Option<Candidate> {
    if !eligible(proof) || !ordinary_name(new_name) || new_name == proof.name {
        return None;
    }
    if lex(text, "buffer.phos")
        .ok()?
        .iter()
        .any(|token| matches!(&token.kind,TokenKind::Ident(spelling) if spelling==new_name))
    {
        return None;
    }
    let old_len = proof.name.len();
    let new_len = new_name.len();
    let size = text
        .len()
        .checked_sub(old_len.checked_mul(proof.ranges.len())?)?
        .checked_add(new_len.checked_mul(proof.ranges.len())?)?;
    if size > document::MAX_TEXT {
        return None;
    }
    let mut result = String::with_capacity(size);
    let mut mapped = Vec::with_capacity(proof.ranges.len());
    let (mut declaration, mut selected) = (None, None);
    let mut previous = 0usize;
    let mut previous_row = None;
    let mut line_delta = 0isize;
    for &range @ (row, start, end) in &proof.ranges {
        let lo = document::text_offset(text, (row, start))?;
        let hi = document::text_offset(text, (row, end))?;
        if lo < previous || text.get(lo..hi)? != proof.name || end.checked_sub(start)? != old_len {
            return None;
        }
        if previous_row != Some(row) {
            line_delta = 0;
            previous_row = Some(row);
        }
        let mapped_start = start.checked_add_signed(line_delta)?;
        let next = (row, mapped_start, mapped_start.checked_add(new_len)?);
        line_delta = line_delta.checked_add(
            isize::try_from(new_len)
                .ok()?
                .checked_sub(isize::try_from(old_len).ok()?)?,
        )?;
        result.push_str(text.get(previous..lo)?);
        result.push_str(new_name);
        previous = hi;
        if range == proof.declaration {
            declaration = Some(next);
        }
        if range == proof.selected {
            selected = Some(next);
        }
        mapped.push(next);
    }
    result.push_str(text.get(previous..)?);
    if result.len() != size || !document::valid(&result) {
        return None;
    }
    Some(Candidate {
        text: result,
        ranges: mapped,
        declaration: declaration?,
        selected: selected?,
    })
}

fn rename_run(
    uri: &str,
    version: i32,
    text: &str,
    position: (usize, usize),
    new_name: &str,
) -> Option<String> {
    let program = analysis::bounded_syntax(text).ok()?;
    let facts = local_definitions(&program, "buffer.phos")?;
    let proof = complete_proof(text, position, &facts)?;
    let candidate = revised(text, &proof, new_name)?;
    let program = analysis::bounded_syntax(&candidate.text).ok()?;
    let facts = local_definitions(&program, "buffer.phos")?;
    let after = complete_proof(
        &candidate.text,
        (candidate.selected.0, candidate.selected.1),
        &facts,
    )?;
    if !eligible(&after)
        || after.name != new_name
        || after.declaration != candidate.declaration
        || after.selected != candidate.selected
        || after.ranges != candidate.ranges
    {
        return None;
    }
    let edits = proof
        .ranges
        .iter()
        .map(|&range| {
            format!(
                r#"{{"range":{},"newText":{}}}"#,
                range_json(range),
                quote(new_name)
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let result = format!(
        r#"{{"documentChanges":[{{"textDocument":{{"uri":{},"version":{version}}},"edits":[{edits}]}}]}}"#,
        quote(uri)
    );
    (result.len() <= MAX_RESPONSE).then_some(result)
}

fn worker(f: impl FnOnce() -> Option<String> + Send) -> String {
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .stack_size(32 * 1024 * 1024)
            .spawn_scoped(scope, f)
            .ok()
            .and_then(|thread| thread.join().ok())
            .flatten()
            .unwrap_or_else(|| "null".to_owned())
    })
}

pub(super) fn prepare(text: &str, position: (usize, usize)) -> String {
    worker(|| prepare_run(text, position))
}

pub(super) fn rename(
    uri: &str,
    version: i32,
    text: &str,
    position: (usize, usize),
    new_name: &str,
) -> String {
    worker(|| rename_run(uri, version, text, position, new_name))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = concat!(
        "def choose(item Int) -> Int:\r\n",
        "    value := item\r\n",
        "    other := value + value\r\n",
        "    value = other\r\n",
        "    # value replacement 😀\r\n",
        "    return value\r\n"
    );
    #[test]
    fn reproof_preserves_all_exact_occurrences_and_untouched_text() {
        let program = analysis::bounded_syntax(TEXT).ok().unwrap();
        let facts = local_definitions(&program, "buffer.phos").unwrap();
        let proof = complete_proof(TEXT, (2, 14), &facts).unwrap();
        assert_eq!(
            proof.ranges,
            [(1, 4, 9), (2, 13, 18), (2, 21, 26), (3, 4, 9), (5, 11, 16)]
        );
        assert_eq!(proof.selected, (2, 13, 18));
        for (name, expected) in [
            (
                "replacement",
                [
                    (1, 4, 15),
                    (2, 13, 24),
                    (2, 27, 38),
                    (3, 4, 15),
                    (5, 11, 22),
                ],
            ),
            (
                "xy",
                [(1, 4, 6), (2, 13, 15), (2, 18, 20), (3, 4, 6), (5, 11, 13)],
            ),
        ] {
            let candidate = revised(TEXT, &proof, name).unwrap();
            assert_eq!(candidate.ranges, expected);
            assert_eq!(candidate.selected, expected[1]);
            assert_eq!(candidate.declaration, expected[0]);
            assert!(candidate.text.contains("# value replacement 😀\r\n"));
            assert_eq!(candidate.text.matches("\r\n").count(), 6);
            let result = rename_run("file:///project/main.phos", 7, TEXT, (2, 14), name).unwrap();
            let result = phos::json_mini::parse_json_strict(&result).unwrap();
            let changes = result.get("documentChanges").unwrap().as_array().unwrap();
            assert_eq!(changes.len(), 1);
            assert_eq!(
                changes[0]
                    .get("textDocument")
                    .unwrap()
                    .get("version")
                    .and_then(JsonValue::as_u64),
                Some(7)
            );
            assert_eq!(
                changes[0].get("edits").unwrap().as_array().unwrap().len(),
                5
            );
            assert!(result.get("changes").is_none());
        }
        assert_eq!(
            prepare(TEXT, (1, 4)),
            r#"{"range":{"start":{"line":1,"character":4},"end":{"line":1,"character":9}},"placeholder":"value"}"#
        );
        assert_eq!(prepare(TEXT, (2, 18)), "null");
        assert_ne!(
            rename("file:///project/main.phos", 1, TEXT, (0, 11), "given"),
            "null"
        );
        let source = "def choose(item Int) -> Int:\n    _value := item\n    return _value\n";
        assert_ne!(
            rename("file:///project/main.phos", 1, source, (1, 4), "value"),
            "null"
        );
    }

    #[test]
    fn reject_unsafe_names_collisions_and_incomplete_identity() {
        for name in [
            "_", "_value", "__x", "x", "Int", "VALUE", "if", "main", "print", "len", "éclair",
            "abc def", "abc\n", "abc.def", "abc/def", "abc!", "value", "other", "item", "choose",
        ] {
            assert!(
                rename_run("file:///project/main.phos", 1, TEXT, (1, 4), name).is_none(),
                "{name}"
            );
        }
        assert!(!ordinary_name(&"a".repeat(129)));
        let repeated =
            format!("{TEXT}def sibling() -> Int:\r\n    value := 9\r\n    return value\r\n");
        assert_eq!(prepare(&repeated, (1, 4)), "null");
        let unrelated =
            format!("{TEXT}def sibling() -> Int:\r\n    reserved := 9\r\n    return reserved\r\n");
        assert_eq!(
            rename(
                "file:///project/main.phos",
                1,
                &unrelated,
                (1, 4),
                "reserved"
            ),
            "null"
        );
        for (source, pos) in [
            (
                "def choose(item Int) -> Int:\n    value := value + item\n    return value\n",
                (2, 11),
            ),
            (
                "def choose(item Int) -> Int:\n    item = 2\n    return item\n",
                (2, 11),
            ),
            (
                "def choose() -> Int:\n    unused := 1\n    return 2\n",
                (1, 4),
            ),
            (
                "def choose() -> Int:\n    return helper()\ndef helper() -> Int:\n    return 1\n",
                (1, 11),
            ),
            (
                "import .leaf\ndef choose(item Int) -> Int:\n    return item\n",
                (2, 11),
            ),
        ] {
            assert_eq!(prepare(source, pos), "null", "{source}");
        }
        let text = format!("{TEXT}#{}", "x".repeat(document::MAX_TEXT - TEXT.len() - 1));
        assert_eq!(text.len(), document::MAX_TEXT);
        let program = analysis::bounded_syntax(&text).ok().unwrap();
        let facts = local_definitions(&program, "buffer.phos").unwrap();
        let proof = complete_proof(&text, (1, 4), &facts).unwrap();
        assert!(revised(&text, &proof, "replacement").is_none());
    }
}
