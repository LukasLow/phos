//! Bounded, syntax-only outline of a single coherent editor buffer.
use super::{analysis, document, quote};
use phos::{ast::Item, json_mini::JsonValue, span::Span};

const MAX_SYMBOLS: usize = 128;
const MAX_JSON: usize = 512 * 1024;

#[derive(Clone, Copy)]
pub(super) struct Kinds(u32);

impl Default for Kinds {
    fn default() -> Self {
        // LSP's default symbol kind set is File (1) through Array (18).
        Self((1 << 19) - 2)
    }
}

impl Kinds {
    pub(super) fn from_initialize(params: &JsonValue) -> Self {
        let values = params
            .get("capabilities")
            .and_then(|caps| caps.get("textDocument"))
            .and_then(|text| text.get("documentSymbol"))
            .and_then(|symbol| symbol.get("symbolKind"))
            .and_then(|kind| kind.get("valueSet"));
        let Some(values) = values else {
            return Self::default();
        };
        let mut bits = 0u32;
        for value in values.as_array().into_iter().flatten() {
            if let Some(kind) = document::integer(value)
                && (1..=26).contains(&kind)
            {
                bits |= 1 << kind;
            }
        }
        Self(bits)
    }

    fn compatible(self, kind: u32) -> Option<u32> {
        if self.0 & (1 << kind) != 0 {
            return Some(kind);
        }
        let fallback = match kind {
            23 => 5, // Struct -> Class, both describe a declared product type.
            6 => 12, // A method is also a function, with containerName retained.
            _ => return None,
        };
        (self.0 & (1 << fallback) != 0).then_some(fallback)
    }
}

// Unlike diagnostic ranges, a symbol must point to the exact source name.
// A malformed or synthetic span must never be repaired by clamping/searching.
pub(super) fn name_range(text: &str, name: &str, span: Span) -> Option<(usize, usize, usize)> {
    let row = span.line.checked_sub(1)?;
    let line = text.split('\n').nth(row)?;
    let line = line.strip_suffix('\r').unwrap_or(line);
    let start = span.col_start.checked_sub(1)?;
    let end = span.col_end.checked_sub(1)?;
    if name.is_empty() || start >= end || line.get(start..end)? != name {
        return None;
    }
    Some((
        row,
        line.get(..start)?.encode_utf16().count(),
        line.get(..end)?.encode_utf16().count(),
    ))
}

fn run(uri: &str, text: &str, kinds: Kinds) -> Option<String> {
    let program = analysis::bounded_syntax(text).ok()?;
    let mut entries = Vec::new();
    for item in &program.items {
        let (name, span, kind, container) = match item {
            Item::Fn(f) => (
                &f.name,
                f.name_span,
                if f.receiver.is_some() { 6 } else { 12 },
                f.receiver.as_ref().map(|receiver| receiver.join(":")),
            ),
            Item::TypeAll(t) => (&t.name, t.name_span, 23, None),
            Item::TypeOne(t) => (&t.name, t.name_span, 10, None),
            Item::Const(c) => (&c.name, c.name_span, 14, None),
            // No exact AST name span for other top-level declaration forms.
            _ => continue,
        };
        let Some(kind) = kinds.compatible(kind) else {
            continue;
        };
        if entries.len() == MAX_SYMBOLS {
            return None;
        }
        let (row, start, end) = name_range(text, name, span)?;
        entries.push((row, start, end, name, kind, container));
    }
    entries.sort_by_key(|(row, start, ..)| (*row, *start));
    let uri = quote(uri);
    let mut json = String::from("[");
    for (row, start, end, name, kind, container) in entries {
        let container = container.map_or_else(String::new, |name| {
            format!(",\"containerName\":{}", quote(&name))
        });
        let entry = format!(
            r#"{{"name":{},"kind":{kind},"location":{{"uri":{uri},"range":{{"start":{{"line":{row},"character":{start}}},"end":{{"line":{row},"character":{end}}}}}}}{container}}}"#,
            quote(name)
        );
        let separator = usize::from(json.len() > 1);
        if json
            .len()
            .checked_add(separator)?
            .checked_add(entry.len())?
            .checked_add(1)?
            > MAX_JSON
        {
            return None;
        }
        if separator != 0 {
            json.push(',');
        }
        json.push_str(&entry);
    }
    json.push(']');
    Some(json)
}

pub(super) fn symbols(uri: &str, text: &str, kinds: Kinds) -> String {
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .stack_size(32 * 1024 * 1024)
            .spawn_scoped(scope, || run(uri, text, kinds))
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

    fn symbols(uri: &str, text: &str) -> String {
        super::symbols(uri, text, Kinds::default())
    }

    #[test]
    fn symbol_kind_capabilities_use_only_supported_kinds() {
        let kinds = |value_set: &str| {
            let json = r#"{"capabilities":{"textDocument":{"documentSymbol":{"symbolKind":{"valueSet":VALUE}}}}}"#.replace("VALUE", value_set);
            Kinds::from_initialize(&parse_json_strict(&json).unwrap())
        };
        assert_eq!(Kinds::default().compatible(23), Some(5));
        assert_eq!(kinds("[23]").compatible(23), Some(23));
        assert_eq!(kinds("[5]").compatible(23), Some(5));
        assert_eq!(kinds("[12]").compatible(6), Some(12));
        assert_eq!(kinds("[12]").compatible(23), None);
        assert_eq!(kinds("[23.5]").compatible(23), None);
        assert_eq!(kinds("[]").compatible(12), None);
        assert_eq!(kinds("null").compatible(12), None);
    }

    #[test]
    fn exact_name_ranges_do_not_guess_utf16_positions() {
        let text = "😀 name\r\nnext\n";
        assert_eq!(
            name_range(text, "name", Span::new(1, 6, 10)),
            Some((0, 3, 7))
        );
        assert_eq!(
            name_range(text, "next", Span::new(2, 1, 5)),
            Some((1, 0, 4))
        );
        for (name, span) in [
            ("name", Span::new(1, 2, 10)),
            ("name", Span::new(1, 5, 10)),
            ("name", Span::new(0, 6, 10)),
            ("name", Span::new(1, 6, 11)),
            ("wrong", Span::new(1, 6, 10)),
            ("", Span::default()),
        ] {
            assert_eq!(name_range(text, name, span), None);
        }
    }

    #[test]
    fn outline_limits_never_return_partial_results() {
        let source = |count: usize| {
            (0..count)
                .map(|i| format!("VALUE_{i} := 1\n"))
                .collect::<String>()
        };
        let ok = symbols("file:///outline.phos", &source(MAX_SYMBOLS));
        assert_eq!(
            parse_json_strict(&ok).unwrap().as_array().unwrap().len(),
            MAX_SYMBOLS
        );
        assert_eq!(
            symbols("file:///outline.phos", &source(MAX_SYMBOLS + 1)),
            "[]"
        );
        assert_eq!(symbols(&"\\".repeat(4096), &source(MAX_SYMBOLS)), "[]");
        assert_eq!(symbols("file:///outline.phos", &source(300)), "[]");
        let deep = format!("VALUE := {}1{}\n", "(".repeat(33), ")".repeat(33));
        assert_eq!(symbols("file:///outline.phos", &deep), "[]");
    }
}
