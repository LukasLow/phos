//! Bounded plain-text completion suggestions from exact observed source.
use super::{analysis, outline::name_range, quote, references::Range};
use phos::{
    ast::ModulePath,
    lexer::{TokenKind, lex},
    span::Span,
};
use std::collections::BTreeSet;

pub(super) const EMPTY: &str = r#"{"isIncomplete":true,"items":[]}"#;
const MAX_COMPLETIONS: usize = 128;
const MAX_RESPONSE: usize = 512 * 1024;

pub(super) fn module_range(
    text: &str,
    path: &ModulePath,
    position: (usize, usize),
) -> Option<Range> {
    if path.relative_dots == 0 || path.root.is_some() {
        return None;
    }
    let leaf = path.segments.last()?;
    let (row, _, end) = name_range(text, &path.display_str(), path.span)?;
    if position != (row, end) {
        return None;
    }
    let start = path.span.col_end.checked_sub(leaf.len())?;
    if start < path.span.col_start {
        return None;
    }
    name_range(
        text,
        leaf,
        Span::new(path.span.line, start, path.span.col_end),
    )
}

pub(super) fn module_leaf(path: &[String], parent: &[String]) -> Option<String> {
    let suffix = path.strip_prefix(parent)?;
    match suffix {
        [file] => file.strip_suffix(".phos").map(str::to_owned),
        [directory, file] if file == phos::source::INIT_FILE => Some(directory.clone()),
        _ => None,
    }
}

pub(super) fn valid_leaf(name: &str) -> bool {
    let Ok(tokens) = lex(name, "buffer.phos") else {
        return false;
    };
    matches!(tokens.as_slice(),[token,newline,eof] if matches!(&token.kind,TokenKind::Ident(id) if id==name) && matches!(newline.kind,TokenKind::Newline) && matches!(eof.kind,TokenKind::Eof) && name_range(name,name,token.span).is_some())
}

/// Binding-only proof on the parsed in-memory program, even when the path
/// prefix itself is unresolved. No provider lookup or backend execution.
pub(super) fn binding_ready(text: &str, import: Option<&ModulePath>) -> bool {
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .stack_size(32 * 1024 * 1024)
            .spawn_scoped(scope, || {
                let Ok(program) = analysis::bounded_syntax(text) else {
                    return false;
                };
                if let Some(import) = import {
                    let count = program
                        .imports
                        .iter()
                        .map(|i| &i.path)
                        .chain(program.from_imports.iter().map(|i| &i.path))
                        .filter(|candidate| *candidate == import)
                        .count();
                    if count != 1 {
                        return false;
                    }
                }
                phos::checker::check_program(&program, "buffer.phos").is_ok()
            })
            .ok()
            .and_then(|thread| thread.join().ok())
            .unwrap_or(false)
    })
}

pub(super) fn items(
    names: &BTreeSet<String>,
    (row, start, end): Range,
    kind: usize,
) -> Option<String> {
    if names.len() > MAX_COMPLETIONS {
        return None;
    }
    let mut result = String::from(r#"{"isIncomplete":true,"items":["#);
    for (index, name) in names.iter().enumerate() {
        let label = quote(name);
        let item = format!(
            r#"{{"label":{label},"kind":{kind},"textEdit":{{"range":{{"start":{{"line":{row},"character":{start}}},"end":{{"line":{row},"character":{end}}}}},"newText":{label}}}}}"#
        );
        let extra = item
            .len()
            .checked_add(usize::from(index != 0))?
            .checked_add(2)?;
        if result.len().checked_add(extra)? > MAX_RESPONSE {
            return None;
        }
        if index != 0 {
            result.push(',');
        }
        result.push_str(&item);
    }
    result.push_str("]}");
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bare_call_prefix_uses_actual_active_checker_scopes_and_caps() {
        let source = concat!(
            "def choose(item Int) -> Int:\n",
            "    if item > 0:\n",
            "        helper := 2\n",
            "        hel(item)\n",
            "    helper := hel(item)\n",
            "    return hel(item)\n",
            "def hidden(hel Int) -> Int:\n",
            "    return hel(1)\n",
            "def _hidden(item Int) -> Int:\n",
            "    return hel(item)\n",
            "def helper(item Int) -> Int:\n",
            "    return item\n"
        );
        let program = analysis::bounded_syntax(source).ok().unwrap();
        let facts = phos::checker::bare_call_completions(&program, "buffer.phos").unwrap();
        assert_eq!(facts.len(), 3);
        assert_eq!(
            facts.iter().map(|f| f.shadows.clone()).collect::<Vec<_>>(),
            [vec!["helper".to_owned()], vec![], vec!["helper".to_owned()]]
        );
        for (fact, line) in facts.iter().zip([4, 5, 6]) {
            assert_eq!(fact.span.line, line);
            assert_eq!(fact.name, "hel");
            assert_eq!(fact.arity, 1);
        }
        assert!(phos::checker::local_definitions(&program, "buffer.phos").is_none());
        for invalid in [
            "import .leaf\ndef call_it() -> Int:\n    return hel(1)\n",
            "def call_it() -> Int:\n    return hel(1 + 2)\n",
            "def call_it() -> Int:\n    return hel(leaf(1))\n",
            "def call_it() -> Int:\n    return hel(1) + 1\n",
            "def call_it() -> Int:\n    value := 1\n    value = hel(1)\n    return value\n",
            "def call_it() -> Int:\n    if hel(1):\n        return 2\n    return 3\n",
            "def call_it() -> Int:\n    value := 1\n    value := 2\n    return hel(value)\n",
        ] {
            let program = analysis::bounded_syntax(invalid).ok().unwrap();
            assert!(
                phos::checker::bare_call_completions(&program, "buffer.phos").is_none(),
                "{invalid}"
            );
        }
        let many = format!("def call_it():\n{}", "    hel(1)\n".repeat(129));
        let program = analysis::bounded_syntax(&many).ok().unwrap();
        assert!(phos::checker::bare_call_completions(&program, "buffer.phos").is_none());
    }

    #[test]
    fn local_value_prefix_captures_visible_declarations_and_rejects_unsupported_scope() {
        let source = concat!(
            "def choose(items Int, item_count Int) -> Int:\r\n",
            "    item_total := 3\r\n",
            "    item_temp := it\r\n",
            "    item_total = it\r\n",
            "    return it\r\n",
            "def _hidden(items Int) -> Int:\r\n",
            "    return it\r\n"
        );
        let program = analysis::bounded_syntax(source).ok().unwrap();
        let facts = phos::checker::local_value_prefixes(&program, "buffer.phos").unwrap();
        assert_eq!(facts.len(), 3);
        for (fact, line, expected) in [
            (&facts[0], 3, vec!["item_count", "item_total", "items"]),
            (
                &facts[1],
                4,
                vec!["item_count", "item_temp", "item_total", "items"],
            ),
            (
                &facts[2],
                5,
                vec!["item_count", "item_temp", "item_total", "items"],
            ),
        ] {
            assert_eq!(fact.name, "it");
            assert_eq!(fact.span.line, line);
            let names = fact
                .candidates
                .iter()
                .map(|(name, span)| {
                    assert!(name_range(source, name, *span).is_some());
                    name.as_str()
                })
                .collect::<Vec<_>>();
            assert_eq!(names, expected);
        }
        let source = "def choose(item Str, items Str) -> Str:\n    return item\n";
        let program = analysis::bounded_syntax(source).ok().unwrap();
        let facts = phos::checker::local_value_prefixes(&program, "buffer.phos").unwrap();
        assert_eq!(facts.len(), 1);
        assert_eq!(facts[0].candidates[0].0, "items");
        for invalid in [
            "import .leaf\ndef choose(items Int) -> Int:\n    return it\n",
            "def choose(items Int) -> Int:\n    if true:\n        return it\n    return 0\n",
            "def choose(items Int) -> Int:\n    return helper(it)\ndef helper(item Int) -> Int:\n    return item\n",
            "def choose(items Int) -> Int:\n    items = it\n    return it\n",
            "def choose(items Int) -> Int:\n    unknown = it\n    return it\n",
            "def choose(items Int) -> Int:\n    value := 1\n    value := 2\n    return it\n",
        ] {
            let program = analysis::bounded_syntax(invalid).ok().unwrap();
            assert!(
                phos::checker::local_value_prefixes(&program, "buffer.phos").is_none(),
                "{invalid}"
            );
        }
        let source = "def choose(items Int) -> Int:\n    return it + 1\n";
        let program = analysis::bounded_syntax(source).ok().unwrap();
        assert!(
            phos::checker::local_value_prefixes(&program, "buffer.phos")
                .unwrap()
                .is_empty()
        );
        let many_names = format!(
            "def choose() -> Int:\n{}    return it\n",
            (0..129)
                .map(|i| format!("    item_{i} := 1\n"))
                .collect::<String>()
        );
        let program = analysis::bounded_syntax(&many_names).ok().unwrap();
        assert!(
            phos::checker::local_value_prefixes(&program, "buffer.phos")
                .unwrap()
                .is_empty()
        );
        let many_reads = format!(
            "def choose(items Int) -> Int:\n{}    return it\n",
            (0..65)
                .map(|i| format!("    value_{i} := items + items\n"))
                .collect::<String>()
        );
        let program = analysis::bounded_syntax(&many_reads).ok().unwrap();
        assert!(phos::checker::local_value_prefixes(&program, "buffer.phos").is_none());
        let many = format!(
            "def choose(items Int) -> Int:\n{}",
            "    return it\n".repeat(129)
        );
        let program = analysis::bounded_syntax(&many).ok().unwrap();
        assert!(phos::checker::local_value_prefixes(&program, "buffer.phos").is_none());
    }

    #[test]
    fn final_module_segment_and_valid_leaf_only() {
        let text = "import ..pkg:lea\r\nfrom .sibling import item\r\n";
        let parsed = analysis::bounded_syntax(text).ok().unwrap();
        assert_eq!(
            module_range(text, &parsed.imports[0].path, (0, 16)),
            Some((0, 13, 16))
        );
        assert!(module_range(text, &parsed.imports[0].path, (0, 15)).is_none());
        assert_eq!(
            module_range(text, &parsed.from_imports[0].path, (1, 13)),
            Some((1, 6, 13))
        );
        assert!(valid_leaf("leaf"));
        for name in ["if", "abc.def", "abc def", "abc/def", ""] {
            assert!(!valid_leaf(name), "{name}");
        }
        let parent = vec!["virtual".to_owned(), "project".to_owned()];
        let path = |suffix: &[&str]| {
            parent
                .iter()
                .cloned()
                .chain(suffix.iter().map(|s| s.to_string()))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            module_leaf(&path(&["leaf.phos"]), &parent).as_deref(),
            Some("leaf")
        );
        assert_eq!(
            module_leaf(&path(&["learn", phos::source::INIT_FILE]), &parent).as_deref(),
            Some("learn")
        );
        assert!(module_leaf(&path(&["learn", "sub.phos"]), &parent).is_none());
        assert!(
            items(
                &(0..129).map(|i| format!("leaf{i}")).collect(),
                (0, 0, 1),
                9
            )
            .is_none()
        );
    }
}
