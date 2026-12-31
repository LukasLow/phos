//! Positive checker evidence for ordinary local/parameter reads, plain local assignment targets and direct ordinary named calls.
use super::{analysis, document, outline::name_range, quote};

fn run(uri: &str, text: &str, position: (usize, usize)) -> Option<String> {
    document::text_offset(text, position)?;
    let program = analysis::bounded_syntax(text).ok()?;
    let facts = phos::checker::local_definitions(&program, "buffer.phos")?;
    let mut selected = None;
    for fact in facts {
        let (row, start, end) = name_range(text, &fact.name, fact.occurrence_span)?;
        let (decl_row, decl_start, decl_end) = name_range(text, &fact.name, fact.declaration_span)?;
        // A local binding or formal parameter must precede its occurrence. Do not repair
        // synthetic or inconsistent ranges, even when the name matches.
        if fact.kind == phos::checker::DefinitionKind::Local && (decl_row, decl_end) > (row, start)
        {
            return None;
        }
        if position.0 == row && (start..end).contains(&position.1) {
            if selected.is_some() {
                return None;
            }
            selected = Some(format!(
                r#"{{"uri":{},"range":{{"start":{{"line":{decl_row},"character":{decl_start}}},"end":{{"line":{decl_row},"character":{decl_end}}}}}}}"#,
                quote(uri)
            ));
        }
    }
    selected
}

pub(super) fn local(uri: &str, text: &str, position: (usize, usize)) -> String {
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .stack_size(32 * 1024 * 1024)
            .spawn_scoped(scope, || run(uri, text, position))
            .ok()
            .and_then(|thread| thread.join().ok())
            .flatten()
            .unwrap_or_else(|| "null".to_owned())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imported_call_facts_are_separate_exact_and_bounded() {
        let source = concat!(
            "import .leaf as local\n",
            "from .leaf import helper as alias\n",
            "def use_it(item Int) -> Int:\n",
            "    value := local:helper(item)\n",
            "    return alias(value)\n"
        );
        let program = analysis::bounded_syntax(source).ok().unwrap();
        assert!(phos::checker::local_definitions(&program, "buffer.phos").is_none());
        let facts = phos::checker::imported_call_sites(&program, "buffer.phos").unwrap();
        assert_eq!(facts.len(), 2);
        assert_eq!(facts[0].module.as_deref(), Some("local"));
        assert_eq!(facts[0].name, "helper");
        assert_eq!(facts[0].span, phos::span::Span::new(4, 14, 26));
        assert_eq!(facts[0].arity, 1);
        assert_eq!(facts[0].call_span, phos::span::Span::new(4, 14, 32));
        assert_eq!(
            facts[0].argument_spans,
            vec![phos::span::Span::new(4, 27, 31)]
        );
        assert_eq!(facts[1].module, None);
        assert_eq!(facts[1].name, "alias");
        assert_eq!(facts[1].span, phos::span::Span::new(5, 12, 17));
        for count in [128, 129] {
            let calls = std::iter::repeat_n("alias(1)", count)
                .collect::<Vec<_>>()
                .join(" + ");
            let text = format!(
                "from .leaf import helper as alias\ndef use_it() -> Int:\n    return {calls}\n"
            );
            let program = analysis::bounded_syntax(&text).ok().unwrap();
            let facts = phos::checker::imported_call_sites(&program, "buffer.phos");
            if count == 128 {
                assert_eq!(facts.unwrap().len(), count);
            } else {
                assert!(facts.is_none());
            }
        }
        let source = "from .leaf import helper as alias\ndef use_it(alias Int) -> Int:\n    return alias(1)\n";
        let program = analysis::bounded_syntax(source).ok().unwrap();
        assert!(phos::checker::imported_call_sites(&program, "buffer.phos").is_none());
    }

    #[test]
    fn ordinary_facts_bind_actual_scope_and_discard_errors() {
        let text = concat!(
            "def choose(item Int) -> Int:\n",
            "    value := item\n",
            "    other := value + 1\n",
            "    return other\n",
            "def sibling() -> Int:\n",
            "    value Int := 7\n",
            "    return value\n"
        );
        let program = analysis::bounded_syntax(text).ok().unwrap();
        let facts = phos::checker::local_definitions(&program, "buffer.phos").unwrap();
        assert_eq!(facts.len(), 4);
        assert_eq!(facts[0].name, "item");
        assert_eq!(facts[0].declaration_span, phos::span::Span::new(1, 12, 16));
        assert_eq!(facts[0].occurrence_span.line, 2);
        assert_eq!(facts[1].name, "value");
        assert_eq!(facts[1].declaration_span.line, 2);
        assert_eq!(facts[1].occurrence_span.line, 3);
        assert_eq!(facts[2].name, "other");
        assert_eq!(facts[2].declaration_span.line, 3);
        assert_eq!(facts[3].name, "value");
        assert_eq!(facts[3].declaration_span.line, 6);
        for source in [
            "def broken() -> Int:\n    value := 1\n    other := value\n    value := 2\n    return other\n",
            "def unsupported() -> Int:\n    value := 1\n    return call(value)\n",
            "def unsupported() -> Int:\n    value := 1\n    return value.field\n",
            "def unsupported() -> Int:\n    value := 1\n    value += 2\n    return value\n",
            "import .leaf\ndef choose() -> Int:\n    value := 1\n    return value\n",
        ] {
            let program = analysis::bounded_syntax(source).ok().unwrap();
            assert!(phos::checker::local_definitions(&program, "buffer.phos").is_none());
        }
    }

    #[test]
    fn ordinary_facts_never_guess_unknown_or_synthetic_declarations() {
        let source = concat!(
            "def choose(item Int) -> Int:\n",
            "    value := value + item\n",
            "    return value\n",
        );
        let program = analysis::bounded_syntax(source).ok().unwrap();
        let normal = phos::checker::check_program(&program, "buffer.phos").unwrap();
        assert!(normal.warnings.is_empty());
        let facts = phos::checker::local_definitions(&program, "buffer.phos").unwrap();
        assert_eq!(facts.len(), 2);
        assert_eq!(facts[0].name, "item");
        assert_eq!(facts[0].declaration_span, phos::span::Span::new(1, 12, 16));
        assert_eq!(facts[1].name, "value");
        assert_eq!(facts[1].occurrence_span.line, 3);
        assert_eq!(facts[1].declaration_span.line, 2);
        // No guessed resolution of the initializer's same spelling.
        assert_eq!(local("file:///work/main.phos", source, (1, 13)), "null");
        assert_ne!(local("file:///work/main.phos", source, (1, 21)), "null");
        let mut synthetic = program.clone();
        let phos::ast::Item::Fn(function) = &mut synthetic.items[0] else {
            panic!("function")
        };
        function.params[0].name_span = None;
        let facts = phos::checker::local_definitions(&synthetic, "buffer.phos").unwrap();
        assert_eq!(facts.len(), 1);
        assert_eq!(facts[0].name, "value");

        let collision = concat!(
            "def choose() -> Int:\n",
            "    value := 1\n",
            "    return value\n",
            "def value() -> Int:\n",
            "    return 2\n",
        );
        let program = analysis::bounded_syntax(collision).ok().unwrap();
        assert!(phos::checker::local_definitions(&program, "buffer.phos").is_none());
    }

    #[test]
    fn parameter_facts_are_exact_and_use_the_shared_limit() {
        let uri = "file:///work/main.phos";
        let source = concat!(
            "def choose(item Int) -> Int:\n",
            "    return item\n",
            "def sibling(item Int) -> Int:\n",
            "    return item\n",
        );
        let program = analysis::bounded_syntax(source).ok().unwrap();
        let facts = phos::checker::local_definitions(&program, "buffer.phos").unwrap();
        assert_eq!(facts.len(), 2);
        assert_eq!(facts[0].declaration_span, phos::span::Span::new(1, 12, 16));
        assert_eq!(facts[1].declaration_span, phos::span::Span::new(3, 13, 17));
        for position in [(0, 11), (1, 15), (3, 15)] {
            assert_eq!(local(uri, source, position), "null");
        }
        let reads = std::iter::repeat_n("item", 127)
            .collect::<Vec<_>>()
            .join(" + ");
        let text =
            format!("def choose(item Int) -> Int:\n    value := 1\n    return value + {reads}\n");
        let program = analysis::bounded_syntax(&text).ok().unwrap();
        assert_eq!(
            phos::checker::local_definitions(&program, "buffer.phos")
                .unwrap()
                .len(),
            128
        );
        let text = format!(
            "def choose(item Int) -> Int:\n    value := 1\n    return value + {reads} + item\n"
        );
        let program = analysis::bounded_syntax(&text).ok().unwrap();
        assert!(phos::checker::local_definitions(&program, "buffer.phos").is_none());
        for source in [
            "def choose(item Int) -> Int:\n    value := item\n    item := 1\n    return value\n",
            "def choose(item Int) -> Int:\n    return item\ndef item() -> Int:\n    return 0\n",
            "def choose(item Int!read) -> Int:\n    return item\n",
            "def choose(item List[Int]) -> Int:\n    return item\n",
        ] {
            let program = analysis::bounded_syntax(source).ok().unwrap();
            assert!(phos::checker::local_definitions(&program, "buffer.phos").is_none());
        }
    }

    #[test]
    fn ordinary_if_facts_follow_separate_lexical_scopes() {
        let uri = "file:///work/main.phos";
        let source = concat!(
            "def choose(flag Bool) -> Int:\n",
            "    outer := 1\n",
            "    if flag:\n",
            "        value := outer\n",
            "        return value\n",
            "    else:\n",
            "        value := 2\n",
            "        return value\n",
            "    return value\n",
        );
        let program = analysis::bounded_syntax(source).ok().unwrap();
        let facts = phos::checker::local_definitions(&program, "buffer.phos").unwrap();
        assert_eq!(facts.len(), 4);
        assert_eq!(facts[0].name, "flag");
        assert_eq!(facts[1].declaration_span.line, 2);
        assert_eq!(facts[2].name, "value");
        assert_eq!(facts[2].declaration_span.line, 4);
        assert_eq!(facts[3].name, "value");
        assert_eq!(facts[3].declaration_span.line, 7);
        assert_eq!(local(uri, source, (8, 11)), "null");
        for unsupported in [
            "def choose(flag Bool) -> Int:\n    value := 1\n    if flag:\n        value := 2\n        return value\n    return value\n",
            "def choose(flag Bool) -> Int:\n    value := 1\n    if flag:\n        return value\n    else:\n        return call(value)\n",
            "def choose(flag Bool) -> Int:\n    value := 1\n    while flag:\n        return value\n    return value\n",
        ] {
            let program = analysis::bounded_syntax(unsupported).ok().unwrap();
            assert!(phos::checker::local_definitions(&program, "buffer.phos").is_none());
        }
    }

    #[test]
    fn plain_local_assignments_collect_proven_target_without_marking_it_used() {
        let uri = "file:///work/main.phos";
        let source = concat!(
            "def choose(item Int) -> Int:\n",
            "    value := 1\n",
            "    value = value + item\n",
            "    item = 2\n",
            "    return value\n",
        );
        let program = analysis::bounded_syntax(source).ok().unwrap();
        let facts = phos::checker::local_definitions(&program, "buffer.phos").unwrap();
        assert_eq!(facts.len(), 4);
        assert_eq!(facts[0].name, "value"); // RHS read
        assert_eq!(facts[1].name, "item");
        assert_eq!(facts[2].name, "value"); // actual checked LHS
        assert_eq!(facts[2].occurrence_span, phos::span::Span::new(3, 5, 10));
        assert_eq!(facts[2].declaration_span, phos::span::Span::new(2, 5, 10));
        assert_ne!(local(uri, source, (2, 4)), "null");
        assert_eq!(local(uri, source, (3, 4)), "null"); // parameter write unsupported
        let unused = "def choose() -> Int:\n    value := 1\n    value = 2\n    return 0\n";
        let program = analysis::bounded_syntax(unused).ok().unwrap();
        let normal = phos::checker::check_program(&program, "buffer.phos").unwrap();
        assert_eq!(normal.warnings.len(), 1);
        assert!(normal.warnings[0].message.contains("Ungenutzte Variable"));
        assert_eq!(
            phos::checker::local_definitions(&program, "buffer.phos")
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            phos::checker::check_program(&program, "buffer.phos")
                .unwrap()
                .warnings
                .len(),
            1
        );
        let writes = "    value = 2\n".repeat(128);
        let source = format!("def choose() -> Int:\n    value := 1\n{writes}    return 0\n");
        let program = analysis::bounded_syntax(&source).ok().unwrap();
        assert_eq!(
            phos::checker::local_definitions(&program, "buffer.phos")
                .unwrap()
                .len(),
            128
        );
        let source = format!("def choose() -> Int:\n    value := 1\n{writes}    return value\n");
        let program = analysis::bounded_syntax(&source).ok().unwrap();
        assert!(phos::checker::local_definitions(&program, "buffer.phos").is_none());
        for source in [
            "def choose() -> Int:\n    value := 1\n    value = value + 1\n    missing = 2\n    return value\n",
            "def choose() -> Int:\n    value := 1\n    value Int = 2\n    return value\n",
            "def choose() -> Int:\n    VALUE := 1\n    VALUE = 2\n    return VALUE\n",
            "def choose() -> Int:\n    value := 1\n    value += 2\n    return value\n",
            "def choose() -> Int:\n    value := 1\n    value.field = 2\n    return value\n",
        ] {
            let program = analysis::bounded_syntax(source).ok().unwrap();
            assert!(phos::checker::local_definitions(&program, "buffer.phos").is_none());
        }
    }

    #[test]
    fn ordinary_facts_over_limit_discard_the_entire_set() {
        let reads = std::iter::repeat_n("value", 128)
            .collect::<Vec<_>>()
            .join(" + ");
        let text = format!("def choose() -> Int:\n    value := 1\n    return {reads}\n");
        let program = analysis::bounded_syntax(&text).ok().unwrap();
        assert_eq!(
            phos::checker::local_definitions(&program, "buffer.phos")
                .unwrap()
                .len(),
            128
        );
        let text = format!("def choose() -> Int:\n    value := 1\n    return {reads} + value\n");
        let program = analysis::bounded_syntax(&text).ok().unwrap();
        assert!(phos::checker::local_definitions(&program, "buffer.phos").is_none());
    }
}

#[cfg(test)]
mod call_tests {
    use super::*;
    use phos::{checker::DefinitionKind, json_mini::parse_json_strict};

    #[test]
    fn direct_named_calls_prove_forward_identity_and_keep_local_argument_facts() {
        let uri = "file:///virtual/work/main.phos";
        let source = concat!(
            "def use_it(item Int) -> Int:\r\n",
            "    return answer(item)\r\n",
            "def answer(value Int) -> Int:\r\n",
            "    return value\r\n"
        );
        let program = analysis::bounded_syntax(source).ok().unwrap();
        let facts = phos::checker::local_definitions(&program, "buffer.phos").unwrap();
        assert_eq!(facts.len(), 3);
        assert_eq!(facts[0].name, "answer");
        assert_eq!(facts[0].kind, DefinitionKind::Function);
        let call = facts[0].call.as_ref().unwrap();
        assert_eq!(call.call_span, phos::span::Span::new(2, 12, 24));
        assert_eq!(call.argument_spans, vec![phos::span::Span::new(2, 19, 23)]);
        assert!(facts[1..].iter().all(|fact| fact.call.is_none()));
        assert_eq!(facts[0].occurrence_span, phos::span::Span::new(2, 12, 18));
        assert_eq!(facts[0].declaration_span, phos::span::Span::new(3, 5, 11));
        assert_eq!(facts[1].name, "item");
        assert_eq!(facts[1].kind, DefinitionKind::Local);
        let result = parse_json_strict(&local(uri, source, (1, 11))).unwrap();
        let start = result.get("range").unwrap().get("start").unwrap();
        assert_eq!(document::position(start), Some((2, 4)));
        assert_eq!(local(uri, source, (1, 17)), "null");
        let argument = parse_json_strict(&local(uri, source, (1, 18))).unwrap();
        assert_eq!(
            document::position(argument.get("range").unwrap().get("start").unwrap()),
            Some((0, 11))
        );
        let reversed = "def answer(value Int) -> Int:\n    return value\ndef use_it(item Int) -> Int:\n    return answer(item)\n";
        let result = parse_json_strict(&local(uri, reversed, (3, 11))).unwrap();
        assert_eq!(
            document::position(result.get("range").unwrap().get("start").unwrap()),
            Some((0, 4))
        );
        let bare = "def answer(value Int) -> Int:\n    return value\ndef use_it():\n    callback := answer\n";
        assert_eq!(local(uri, bare, (3, 16)), "null");
    }

    #[test]
    fn direct_call_facts_decline_unknown_ambiguous_or_unsupported_calls_and_share_limit() {
        let ordinary = "def answer(value Int) -> Int:\n    return value\n";
        for body in [
            "return answer()",
            "return answer(value=1)",
            "return answer(answer(1))",
            "return missing(1)",
            "return len(1)",
            "return print(1)",
            "return answer.value(1)",
            "answer := 1\n    return answer(1)",
        ] {
            let code = format!("{ordinary}def use_it() -> Int:\n    {body}\n");
            let program = analysis::bounded_syntax(&code).ok().unwrap();
            assert!(
                phos::checker::local_definitions(&program, "buffer.phos").is_none(),
                "{code}"
            );
        }
        let shadow = format!("{ordinary}def use_it(answer Int) -> Int:\n    return answer(1)\n");
        let program = analysis::bounded_syntax(&shadow).ok().unwrap();
        assert!(phos::checker::local_definitions(&program, "buffer.phos").is_none());
        for (extra, expected) in [(125, Some(128)), (126, None)] {
            let reads = std::iter::repeat_n("item", extra)
                .collect::<Vec<_>>()
                .join(" + ");
            let code = format!(
                "def use_it(item Int) -> Int:\n    return answer(item) + {reads}\n{ordinary}"
            );
            let program = analysis::bounded_syntax(&code).ok().unwrap();
            assert_eq!(
                phos::checker::local_definitions(&program, "buffer.phos").map(|facts| facts.len()),
                expected
            );
        }
    }
}
