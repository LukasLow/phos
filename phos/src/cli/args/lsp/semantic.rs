//! Positive semantic tokens in an exact, ordinary, import-free editor buffer.
use super::{analysis, outline::name_range, references::complete_group};
use phos::{
    ast::Item,
    checker::{DefinitionKind, local_definitions, ordinary_imported_call_target},
    json_mini::JsonValue,
};
use std::collections::{BTreeMap, BTreeSet};

pub(super) const PROVIDER: &str = r#", "semanticTokensProvider":{"legend":{"tokenTypes":["function","variable","parameter"],"tokenModifiers":["declaration"]},"full":true}"#;
const MAX_TOKENS: usize = 512;
const MAX_RESPONSE: usize = 512 * 1024;
type Range = (usize, usize, usize);
type Token = (usize, usize, usize, usize, usize);

pub(super) fn supported(params: &JsonValue) -> bool {
    let Some(caps) = params
        .get("capabilities")
        .and_then(|c| c.get("textDocument"))
        .and_then(|c| c.get("semanticTokens"))
    else {
        return false;
    };
    let full = caps.get("requests").and_then(|r| r.get("full"));
    let full = match full {
        Some(JsonValue::Bool(true)) => true,
        Some(v @ JsonValue::Object(_)) => v.get("delta").is_none_or(|d| d.as_bool().is_some()),
        _ => false,
    };
    let contains = |key: &str, required: &[&str]| {
        caps.get(key)
            .and_then(JsonValue::as_array)
            .is_some_and(|values| {
                values.iter().all(|v| v.as_str().is_some())
                    && required
                        .iter()
                        .all(|r| values.iter().any(|v| v.as_str() == Some(*r)))
            })
    };
    full && contains("formats", &["relative"])
        && contains("tokenTypes", &["function", "variable", "parameter"])
        && contains("tokenModifiers", &["declaration"])
}

fn encode(entries: BTreeSet<Token>) -> Option<String> {
    if entries.len() > MAX_TOKENS {
        return None;
    }
    let mut data = Vec::with_capacity(entries.len() * 5);
    let (mut prev_row, mut prev_start, mut prev_end) = (0usize, 0usize, 0usize);
    for (row, start, end, kind, modifier) in entries {
        let delta_line = row.checked_sub(prev_row)?;
        if delta_line == 0 && start < prev_end {
            return None;
        }
        let delta_start = if delta_line == 0 {
            start.checked_sub(prev_start)?
        } else {
            start
        };
        let len = end.checked_sub(start)?;
        if len == 0 || kind > 2 || modifier > 1 {
            return None;
        }
        data.extend([delta_line, delta_start, len, kind, modifier].map(|n| n.to_string()));
        (prev_row, prev_start, prev_end) = (row, start, end);
    }
    let result = format!(r#"{{"data":[{}]}}"#, data.join(","));
    (result.len() <= MAX_RESPONSE).then_some(result)
}

fn run(text: &str) -> Option<String> {
    let program = analysis::bounded_syntax(text).ok()?;
    let facts = local_definitions(&program, "buffer.phos")?;
    let mut entries = BTreeSet::new();
    let mut functions = BTreeMap::<(&str, Range), usize>::new();
    let mut parameters = BTreeSet::<(&str, Range)>::new();
    for item in &program.items {
        let Item::Fn(f) = item else { return None };
        if ordinary_imported_call_target(f, f.params.len()) {
            let range = name_range(text, &f.name, f.name_span)?;
            if functions.insert((&f.name, range), f.params.len()).is_some() {
                return None;
            }
            entries.insert((range.0, range.1, range.2, 0, 1));
        }
        for p in &f.params {
            let range = name_range(text, &p.name, p.name_span?)?;
            if !parameters.insert((&p.name, range)) {
                return None;
            }
        }
    }
    let mut groups = BTreeSet::new();
    for fact in &facts {
        let declaration = name_range(text, &fact.name, fact.declaration_span)?;
        let identity = (
            fact.name.as_str(),
            declaration,
            fact.kind == DefinitionKind::Function,
        );
        let kind = if identity.2 {
            if functions.get(&(identity.0, declaration)).copied()
                != Some(fact.call.as_ref()?.argument_spans.len())
            {
                return None;
            }
            0
        } else if parameters.contains(&(identity.0, declaration)) {
            2
        } else {
            1
        };
        if !groups.insert(identity) {
            continue;
        }
        // Unlike coloring by textual spelling, omit groups without a complete
        // current exact checker and lexer certificate.
        let Some(ranges) = complete_group(text, (declaration.0, declaration.1), &facts, true)
        else {
            continue;
        };
        for range in ranges {
            entries.insert((
                range.0,
                range.1,
                range.2,
                kind,
                usize::from(range == declaration),
            ));
        }
    }
    encode(entries)
}

pub(super) fn tokens(text: &str) -> String {
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .stack_size(32 * 1024 * 1024)
            .spawn_scoped(scope, || run(text))
            .ok()
            .and_then(|t| t.join().ok())
            .flatten()
            .unwrap_or_else(|| "null".to_owned())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn capability_requires_fixed_full_relative_legend() {
        let params = |requests: &str, formats: &str, types: &str, modifiers: &str| {
            phos::json_mini::parse_json_strict(&format!(r#"{{"capabilities":{{"textDocument":{{"semanticTokens":{{"requests":{requests},"formats":{formats},"tokenTypes":{types},"tokenModifiers":{modifiers}}}}}}}}}"#)).unwrap()
        };
        let types = r#"["function","variable","parameter"]"#;
        let formats = r#"["relative"]"#;
        let modifiers = r#"["declaration"]"#;
        for requests in [
            r#"{"full":true}"#,
            r#"{"full":{}}"#,
            r#"{"full":{"delta":false}}"#,
        ] {
            assert!(supported(&params(requests, formats, types, modifiers)));
        }
        for requests in [
            r#"{"range":true}"#,
            r#"{"full":false}"#,
            r#"{"full":{"delta":1}}"#,
        ] {
            assert!(!supported(&params(requests, formats, types, modifiers)));
        }
        for (formats, types, modifiers) in [
            ("[]", types, modifiers),
            (formats, r#"["function","variable"]"#, modifiers),
            (formats, types, "[]"),
            (formats, types, r#"["declaration",1]"#),
        ] {
            assert!(!supported(&params(
                r#"{"full":true}"#,
                formats,
                types,
                modifiers
            )));
        }
    }

    #[test]
    fn encoding_preserves_relative_starts_and_rejects_overlap_or_limit() {
        assert_eq!(
            encode(BTreeSet::from([
                (0, 2, 5, 0, 1),
                (0, 7, 9, 2, 1),
                (1, 3, 7, 1, 0)
            ]))
            .unwrap(),
            r#"{"data":[0,2,3,0,1,0,5,2,2,1,1,3,4,1,0]}"#
        );
        assert!(encode(BTreeSet::from([(0, 2, 5, 0, 1), (0, 4, 9, 2, 1)])).is_none());
        assert!(encode((0..513).map(|row| (row, 0, 1, 0, 0)).collect()).is_none());
    }
}
