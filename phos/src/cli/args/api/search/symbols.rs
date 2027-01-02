//! Only inspect declaration headers and direct API fields. Bodies may be incomplete.
use std::collections::BTreeMap;

pub(in super::super) struct Symbol {
    pub kind: &'static str,
    pub name: String,
    pub line: usize,
    pub description: String,
}

fn ident(input: &mut &str) -> Option<String> {
    let end = input
        .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .unwrap_or(input.len());
    let word = &input[..end];
    if word.is_empty() || word.as_bytes()[0].is_ascii_digit() {
        return None;
    }
    *input = input[end..].trim_start();
    Some(word.to_owned())
}

fn header(mut text: &str) -> Option<(&'static str, String, bool)> {
    let mut keyword = ident(&mut text)?;
    let api = keyword == "api";
    if api {
        keyword = ident(&mut text)?;
    }
    let kind = match keyword.as_str() {
        "enum" | "struct" | "type" if !api => "type",
        "contract" if !api => "contract",
        "fn" | "def" => "def",
        "templ" => "templ",
        "const" if !api => return Some(("const", ident(&mut text)?, false)),
        _ if !api
            && keyword.bytes().any(|b| b.is_ascii_uppercase())
            && !keyword.bytes().any(|b| b.is_ascii_lowercase()) =>
        {
            let (ty, _) = text.split_once(":=")?;
            if ty.contains(['#', '"', '\'', '=']) {
                return None;
            }
            return Some(("const", keyword, false));
        }
        _ => return None,
    };
    if kind == "def"
        && let Some(rest) = text.strip_prefix('!')
    {
        text = rest;
        if !matches!(ident(&mut text)?.as_str(), "rs" | "c") {
            return None;
        }
    }
    let mut name = ident(&mut text)?;
    if keyword == "type"
        && text
            .strip_prefix("contract")
            .is_some_and(|rest| rest.trim_start().starts_with(':'))
    {
        // A legacy contract header must not turn into a type search result.
        return None;
    }
    if kind == "def"
        && let Some(rest) = text.strip_prefix('.')
    {
        text = rest.trim_start();
        name.push('.');
        name.push_str(&ident(&mut text)?);
    }
    if api && text.starts_with('[') {
        text = text.split_once(']')?.1.trim_start();
    }
    if api || matches!(kind, "templ" | "contract") {
        text.strip_prefix(':')?;
    } else if kind == "def" && !text.starts_with(['(', '[']) {
        return None;
    }
    Some((kind, name, api))
}

// A partially written contract may still have a useful summary. Stay out of
// nested examples and tests even when the full contract cannot yet be parsed.
fn description<'a>(
    lines: impl Iterator<Item = (&'a str, &'a str)>,
    parent: usize,
) -> Option<String> {
    let mut indent = None;
    let mut docs = false;
    let mut docs_indent = None;
    let mut summary = String::new();
    let mut result = String::new();
    for (line, visible) in lines {
        let field = line.trim_start();
        if field.is_empty() || field.starts_with('#') {
            continue;
        }
        let depth = line.len() - field.len();
        if depth <= parent {
            break;
        }
        let direct = *indent.get_or_insert(depth) == depth;
        if direct {
            docs = visible.trim() == "docs:";
        } else if !docs || *docs_indent.get_or_insert(depth) != depth {
            continue;
        }
        let Some((key, value)) = field.split_once(char::is_whitespace) else {
            continue;
        };
        let mut value = value.trim_start();
        if !value.starts_with('"') {
            continue;
        }
        if let Ok(s) = super::quoted(&mut value) {
            match key {
                "removed" if direct => return None,
                "summary" if !direct => summary = s,
                "description" => result = s,
                _ => {}
            }
        }
    }
    if !summary.is_empty() {
        if !result.is_empty() {
            summary.push(' ');
            summary.push_str(&result);
        }
        return Some(summary);
    }
    Some(result)
}

pub(in super::super) fn scan(
    data: &str,
    apis: &[phos::api::Contract],
) -> impl Iterator<Item = Symbol> {
    let mut found = BTreeMap::new();
    let mut receiver = None;
    let mut body_indent = None;
    let mut has_indent = None;
    // Keep the tolerant header scan for unfinished code.
    let contracts: BTreeMap<_, _> = apis.iter().map(|api| (api.span.line, api)).collect();
    let mut lines = data.lines().zip(phos::api::code_lines(data));
    let mut line = 0;
    while let Some((_, raw)) = lines.next() {
        line += 1;
        let text = raw.trim_start();
        if text.is_empty() || text.starts_with('#') {
            continue;
        }
        let indent = raw.len() - text.len();
        if indent == 0 {
            receiver = None;
            body_indent = None;
            has_indent = None;
        } else if let Some((_, "contract")) = receiver {
            // Keep Contract.method searchable even without a def keyword.
            if has_indent.is_none_or(|level| indent <= level) {
                has_indent = text
                    .strip_prefix("has")
                    .filter(|tail| tail.trim_start().starts_with(':'))
                    .map(|_| indent);
                body_indent = None;
                continue;
            }
        } else if receiver.is_none() {
            continue;
        }
        if indent > 0 && *body_indent.get_or_insert(indent) != indent {
            continue;
        }
        let entry = if has_indent.is_some() {
            let mut rest = text;
            ident(&mut rest)
                .filter(|_| rest.starts_with('('))
                .map(|name| ("def", name, false))
        } else {
            header(text)
        };
        let Some((kind, mut name, api)) = entry else {
            continue;
        };
        if let Some((owner, _)) = &receiver {
            if kind != "def" || name.contains('.') {
                continue;
            }
            name = format!("{owner}.{name}");
        } else if matches!(kind, "type" | "contract") {
            receiver = Some((name.clone(), kind));
        }
        let description = if let Some(contract) = contracts.get(&line) {
            if contract.removed.is_some() {
                continue;
            }
            contract.docs.searchable_text()
        } else if api {
            let Some(s) = description(lines.clone(), indent) else {
                continue;
            };
            s
        } else {
            String::new()
        };
        let key = (kind, name.clone());
        if api || !found.contains_key(&key) {
            found.insert(
                key,
                Symbol {
                    kind,
                    name,
                    description,
                    line,
                },
            );
        }
    }
    found.into_values()
}
