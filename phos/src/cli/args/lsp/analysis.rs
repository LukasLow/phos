use super::quote;
use phos::{
    ast::{ModulePath, Program},
    lexer::{TokenKind, lex},
    parser::parse,
    span::Span,
};

const MAX_TOKENS: usize = 1024;
const MAX_DEPTH: usize = 32;

fn line_position(text: &str, line: usize, column: usize, end_bias: bool) -> (usize, usize) {
    let mut lines = text.split('\n');
    let row = line.saturating_sub(1);
    let Some(value) = lines.nth(row) else {
        let last = text
            .split('\n')
            .next_back()
            .unwrap_or("")
            .trim_end_matches('\r');
        return (
            text.bytes().filter(|b| *b == b'\n').count(),
            last.encode_utf16().count(),
        );
    };
    let value = value.strip_suffix('\r').unwrap_or(value);
    let mut byte = column.saturating_sub(1).min(value.len());
    while !value.is_char_boundary(byte) {
        if end_bias {
            byte += 1;
        } else {
            byte -= 1;
        }
    }
    (row, value[..byte].encode_utf16().count())
}

pub(super) fn diagnostic(text: &str, span: Span, severity: usize, message: &str) -> String {
    let (line, start) = line_position(text, span.line, span.col_start, false);
    let (_, end) = line_position(text, span.line, span.col_end.max(span.col_start), true);
    let message = if message.len() > 1024 {
        let mut end = 1024;
        while !message.is_char_boundary(end) {
            end -= 1;
        }
        &message[..end]
    } else {
        message
    };
    format!(
        r#"{{"range":{{"start":{{"line":{line},"character":{start}}},"end":{{"line":{line},"character":{end}}}}},"severity":{severity},"source":"phos (vorläufig)","message":{}}}"#,
        quote(message)
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Status {
    Parsed,
    Invalid,
    Limited,
}

pub(super) struct Snapshot {
    pub status: Status,
    pub diagnostics: Vec<String>,
    pub imports: Vec<ModulePath>,
}

fn result(status: Status, diagnostics: Vec<String>) -> Snapshot {
    Snapshot {
        status,
        diagnostics,
        imports: Vec::new(),
    }
}

fn limited(text: &str) -> Snapshot {
    result(
        Status::Limited,
        vec![diagnostic(
            text,
            Span::point(1, 1),
            3,
            "Vorläufige Analyse wegen Umfang oder Struktur begrenzt",
        )],
    )
}

pub(super) fn bounded_syntax(text: &str) -> Result<Program, Snapshot> {
    // The full compiler expands templates/assets before lexing. Do not
    // diagnose unexpanded source or synthetic interpolation coordinates as
    // raw syntax errors in the provisional, file-free server.
    if text.contains('@')
        || text.contains("f\"")
        || text.contains("f'")
        || text
            .split(|c: char| !c.is_alphanumeric() && c != '_')
            .any(|word| word == "templ")
    {
        return Err(limited(text));
    }
    let tokens = match lex(text, "buffer.phos") {
        Ok(tokens) => tokens,
        Err(error) => {
            return Err(result(
                Status::Invalid,
                vec![diagnostic(text, error.span, 1, &error.message)],
            ));
        }
    };
    if tokens.len() > MAX_TOKENS {
        return Err(limited(text));
    }
    let mut depth = 0usize;
    let mut indentation = 0usize;
    let mut ordinary = true;
    for token in &tokens {
        match &token.kind {
            TokenKind::Indent => indentation += 1,
            TokenKind::Dedent => indentation = indentation.saturating_sub(1),
            TokenKind::LParen | TokenKind::LBracket | TokenKind::LBrace => depth += 1,
            TokenKind::RParen | TokenKind::RBracket | TokenKind::RBrace => {
                depth = depth.saturating_sub(1)
            }
            TokenKind::Format(value, _) if value.len() > 512 => return Err(limited(text)),
            TokenKind::RawForeignBlock { .. }
            | TokenKind::Embed(_)
            | TokenKind::Comptime
            | TokenKind::Extern
            | TokenKind::Format(..) => ordinary = false,
            TokenKind::Ident(name) if name == "templ" => ordinary = false,
            _ => {}
        }
        if depth > MAX_DEPTH || indentation > MAX_DEPTH {
            return Err(limited(text));
        }
    }
    if !ordinary {
        return Err(limited(text));
    }
    parse(tokens, "buffer.phos").map_err(|error| {
        result(
            Status::Invalid,
            vec![diagnostic(text, error.span, 1, &error.message)],
        )
    })
}

fn run(text: &str) -> Snapshot {
    let program = match bounded_syntax(text) {
        Ok(program) => program,
        Err(snapshot) => return snapshot,
    };
    if !program.imports.is_empty() || !program.from_imports.is_empty() {
        let imports = program
            .imports
            .into_iter()
            .map(|import| import.path)
            .chain(program.from_imports.into_iter().map(|import| import.path))
            .collect();
        // Never feed an incomplete imported program to the binding checker.
        return Snapshot {
            status: Status::Parsed,
            diagnostics: Vec::new(),
            imports,
        };
    }
    match phos::checker::check_program(&program, "buffer.phos") {
        Ok(output) => result(
            Status::Parsed,
            output
                .warnings
                .iter()
                .take(64)
                .map(|warning| diagnostic(text, warning.span, 2, &warning.message))
                .collect(),
        ),
        Err(error) => result(
            Status::Invalid,
            vec![diagnostic(text, error.span, 1, &error.message)],
        ),
    }
}

pub(super) fn snapshot(text: &str) -> Snapshot {
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .stack_size(32 * 1024 * 1024)
            .spawn_scoped(scope, || run(text))
            .ok()
            .and_then(|thread| thread.join().ok())
            .unwrap_or_else(|| limited(text))
    })
}

pub(super) fn diagnostics(text: &str) -> Vec<String> {
    snapshot(text).diagnostics
}

#[cfg(test)]
mod tests {
    use super::*;
    use phos::json_mini::{JsonValue, parse_json_strict};

    #[test]
    fn diagnostic_utf16_scalar_range_and_provisional_constructs() {
        let raw = diagnostic("a😀b\r\n", Span::point(1, 2), 1, "sample");
        let value = parse_json_strict(&raw).unwrap();
        let range = value.get("range").unwrap();
        assert_eq!(
            range
                .get("start")
                .unwrap()
                .get("character")
                .unwrap()
                .as_u64(),
            Some(1)
        );
        assert_eq!(
            range.get("end").unwrap().get("character").unwrap().as_u64(),
            Some(3)
        );
        for text in [
            "def main():\n    value := @embed(\"nonexistent.bin\")\n",
            "def main():\n    print(f\"{;}\")\n",
            "templ example:\n    invalid raw template body\n",
        ] {
            let result = diagnostics(text);
            assert_eq!(result.len(), 1);
            let record = parse_json_strict(&result[0]).unwrap();
            assert!(matches!(record.get("severity"), Some(JsonValue::Number(n)) if *n == 3.0));
        }
    }
}
