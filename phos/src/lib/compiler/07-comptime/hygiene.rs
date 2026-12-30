//! Rename only identifiers contributed by the template. Caller fragments are opaque.
use crate::templ::{ident, symbols};
use std::collections::HashMap;

pub fn substitute(
    src: &str,
    id: &str,
    vars: &HashMap<&str, &str>,
    expand: &mut dyn FnMut(&str, bool) -> Result<String, String>,
) -> Result<String, String> {
    let mut locals = HashMap::new();
    for line in src.lines() {
        let mut words = line.split_whitespace();
        let name = if words.next() == Some("for") {
            words.next()
        } else if let Some((i, _)) =
            symbols(line).find(|&(i, c)| c == ':' && line[i..].starts_with(":="))
        {
            line[..i].split_whitespace().next()
        } else {
            None
        };
        if let Some(n) = name.filter(|n| ident(n)) {
            locals.insert(n, format!("{id}{n}"));
        }
    }
    let lines = src
        .lines()
        .map(|line| {
            let pad = &line[..line.len() - line.trim_start().len()];
            if let Some(code) = vars.get(line.trim()) {
                let text = if matches!(line.trim(), "__input__" | "__body__") && code.contains('@')
                {
                    expand(code, true)?
                } else {
                    code.to_string()
                };
                return Ok(text
                    .lines()
                    .map(|l| format!("{pad}{l}"))
                    .collect::<Vec<_>>()
                    .join("\n"));
            }
            let mut out = String::new();
            let mut iter = line.char_indices().peekable();
            let (mut quote, mut format, mut inside) = (false, false, false);
            while let Some((i, c)) = iter.next() {
                if quote && c == '\\' {
                    out.push(c);
                    if let Some((_, next)) = iter.next() {
                        out.push(next);
                    }
                    continue;
                }
                if c == '"' {
                    quote = !quote;
                    format = quote && line[..i].ends_with('f');
                    inside = false;
                }
                if !quote && c == '#' {
                    out.push_str(&line[i..]);
                    break;
                }
                if format && c == '{' {
                    inside = true;
                }
                if format && c == '}' {
                    inside = false;
                }
                if (!quote || inside) && (c.is_ascii_alphabetic() || c == '_') {
                    while iter
                        .peek()
                        .is_some_and(|(_, ch)| ch.is_ascii_alphanumeric() || *ch == '_')
                    {
                        iter.next();
                    }
                    let end = iter.peek().map_or(line.len(), |x| x.0);
                    let name = &line[i..end];
                    let after = line[end..].trim_start();
                    let named_arg = line[..i].trim_end().ends_with(['(', ','])
                        && after.starts_with('=')
                        && !after.starts_with("==");
                    let replacement = if line[..i].ends_with(['.', ':'])
                        || named_arg
                        || (name == "f" && line[end..].starts_with('"'))
                    {
                        name
                    } else if matches!(name, "__input__" | "__body__") {
                        let raw = vars[name];
                        if raw.contains('@') {
                            out.push_str(&expand(raw, true)?);
                            continue;
                        }
                        raw
                    } else {
                        locals.get(name).map_or(name, String::as_str)
                    };
                    out.push_str(replacement);
                } else {
                    out.push(c);
                }
            }
            Ok(out)
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok(lines.join("\n"))
}
