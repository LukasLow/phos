//! Positive checker evidence for ordinary local binding reads only.
use super::{analysis, document, outline::name_range, quote};

fn run(uri: &str, text: &str, position: (usize, usize)) -> Option<String> {
    document::text_offset(text, position)?;
    let program = analysis::bounded_syntax(text).ok()?;
    let facts = phos::checker::local_definitions(&program, "buffer.phos")?;
    let mut selected = None;
    for fact in facts {
        let (row, start, end) = name_range(text, &fact.name, fact.read_span)?;
        let (decl_row, decl_start, decl_end) = name_range(text, &fact.name, fact.declaration_span)?;
        // An ordinary := binding must precede its read. Do not repair
        // synthetic or inconsistent ranges, even when the name matches.
        if (decl_row, decl_end) > (row, start) {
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
        assert_eq!(facts.len(), 3);
        assert_eq!(facts[0].name, "value");
        assert_eq!(facts[0].declaration_span.line, 2);
        assert_eq!(facts[0].read_span.line, 3);
        assert_eq!(facts[1].name, "other");
        assert_eq!(facts[1].declaration_span.line, 3);
        assert_eq!(facts[2].name, "value");
        assert_eq!(facts[2].declaration_span.line, 6);
        for source in [
            "def broken() -> Int:\n    value := 1\n    other := value\n    value := 2\n    return other\n",
            "def unsupported() -> Int:\n    value := 1\n    return call(value)\n",
            "def unsupported() -> Int:\n    value := 1\n    return value.field\n",
            "def unsupported() -> Int:\n    value := 1\n    value = 2\n    return value\n",
            "import .leaf\ndef choose() -> Int:\n    value := 1\n    return value\n",
        ] {
            let program = analysis::bounded_syntax(source).ok().unwrap();
            assert!(phos::checker::local_definitions(&program, "buffer.phos").is_none());
        }
    }

    #[test]
    fn ordinary_facts_never_guess_unknown_or_parameter_declarations() {
        let source = concat!(
            "def choose(item Int) -> Int:\n",
            "    value := value + item\n",
            "    return value\n",
        );
        let program = analysis::bounded_syntax(source).ok().unwrap();
        let normal = phos::checker::check_program(&program, "buffer.phos").unwrap();
        assert!(normal.warnings.is_empty());
        let facts = phos::checker::local_definitions(&program, "buffer.phos").unwrap();
        assert_eq!(facts.len(), 1);
        assert_eq!(facts[0].name, "value");
        assert_eq!(facts[0].read_span.line, 3);
        assert_eq!(facts[0].declaration_span.line, 2);
        // No guessed resolution of the initializer's same spelling or the
        // formal parameter's broader source span.
        assert_eq!(local("file:///work/main.phos", source, (1, 13)), "null");
        assert_eq!(local("file:///work/main.phos", source, (1, 21)), "null");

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
