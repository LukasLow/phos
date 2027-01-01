//! Collect definitions before expanding calls. Only the resulting Phos enters the backend.
use crate::{
    ast::Program,
    embed,
    lexer::{TokenKind, lex},
    parser::parse,
    span::PhosError,
};
use std::{collections::HashMap, path::Path};

#[path = "template_loader.rs"]
mod loader;
use loader::Loader;

pub(crate) fn ident(s: &str) -> bool {
    s.starts_with(|c: char| c == '_' || c.is_ascii_alphabetic())
        && s.bytes().all(|b| b == b'_' || b.is_ascii_alphanumeric())
}
fn indent(s: &str) -> usize {
    s.len() - s.trim_start_matches(' ').len()
}
pub(crate) fn block_end(lines: &[&str], start: usize, base: usize) -> usize {
    (start..lines.len())
        .find(|&i| !lines[i].trim().is_empty() && indent(lines[i]) <= base)
        .unwrap_or(lines.len())
}
pub(crate) fn dedent(lines: &[&str]) -> String {
    let n = lines
        .iter()
        .filter(|l| !l.trim().is_empty())
        .map(|l| indent(l))
        .min()
        .unwrap_or(0);
    lines
        .iter()
        .map(|l| l.get(n..).unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n")
        .trim_end_matches('\n')
        .to_owned()
}

pub(crate) fn without_comment(line: &str) -> &str {
    unquoted(line)
        .find(|&(_, c)| c == '#')
        .map_or(line, |(i, _)| &line[..i])
}

// Byte offsets outside literals and comments. The body may contain foreign text.
pub(crate) fn symbols(s: &str) -> impl Iterator<Item = (usize, char)> + '_ {
    unquoted(s).take_while(|&(_, c)| c != '#')
}

fn unquoted(s: &str) -> impl Iterator<Item = (usize, char)> + '_ {
    let (mut quote, mut escape) = (false, false);
    s.char_indices().filter(move |&(_, c)| {
        if escape {
            escape = false;
            return false;
        }
        if quote && c == '\\' {
            escape = true;
            return false;
        }
        if c == '"' {
            quote = !quote;
            return false;
        }
        !quote
    })
}
fn word(s: &str) -> &str {
    let end = s
        .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .unwrap_or(s.len());
    &s[..end]
}

struct Call<'a> {
    name: &'a str,
    input: &'a str,
    tail: &'a str,
}
fn call(s: &str) -> Result<Call<'_>, String> {
    let mut name = word(s);
    if let Some(after) = s[name.len()..].strip_prefix(':') {
        let member = word(after);
        if !member.is_empty() && after[member.len()..].starts_with(['(', ':']) {
            name = &s[..name.len() + 1 + member.len()];
        }
    }
    let mut tail = &s[name.len()..];
    let mut input = "";
    if let Some(rest) = tail.strip_prefix('(') {
        let mut depth = 0;
        let end = symbols(rest)
            .find_map(|(i, c)| {
                match c {
                    '(' => depth += 1,
                    ')' if depth == 0 => return Some(i),
                    ')' => depth -= 1,
                    _ => {}
                }
                None
            })
            .ok_or("Fehlende ) im @-Aufruf")?;
        input = &rest[..end];
        tail = &rest[end + 1..];
    }
    Ok(Call { name, input, tail })
}

// An inner one-liner ends before its enclosing delimiter.
fn inline_body(s: &str) -> (&str, &str) {
    let mut depth = 0;
    for (i, c) in symbols(s) {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' if depth == 0 => return s.split_at(i),
            ')' | ']' => depth -= 1,
            _ => {}
        }
    }
    (s, "")
}

#[derive(Clone, Copy)]
struct Site<'a> {
    scope: &'a Path,
    depth: usize,
    origin: Option<usize>,
    direct: bool,
}

struct Expander<'a> {
    loader: &'a Loader,
    registry: &'a crate::registry::Registry,
    module: &'a Path,
    used: u64,
    assets: HashMap<String, embed::Asset>,
    serial: usize,
    prefix: String,
}

impl Expander<'_> {
    fn expand(
        &mut self,
        src: &str,
        site: Site<'_>,
        notes: &mut HashMap<usize, String>,
    ) -> Result<Vec<(usize, String)>, String> {
        let Site {
            scope,
            depth,
            origin,
            direct,
        } = site;
        if depth > 32 || self.serial > 10000 {
            return Err("Rekursive oder zu große Template-Expansion".into());
        }
        let lines: Vec<_> = src.lines().collect();
        let code = (src.contains('@') && (src.contains("docs") || src.contains("\"\"\"")))
            .then(|| crate::api::code_lines(src).collect::<Vec<_>>());
        let mut result = Vec::new();
        let mut i = 0;
        while i < lines.len() {
            let line = lines[i];
            let number = origin.unwrap_or(i + 1);
            i += 1;
            let visible = code.as_ref().map_or(line, |lines| lines[i - 1]);
            let Some((at, _)) = symbols(visible).find(|&(_, c)| c == '@') else {
                result.push((number, line.to_owned()));
                continue;
            };
            let prefix = &line[..at];
            let Call { name, input, tail } = call(&line[at + 1..])
                .map_err(|e| format!("{}:{number}: {e}", self.module.display()))?;
            if name == "embed" {
                if !direct {
                    return Err("@embed ist nur direkt im Quelltext erlaubt".into());
                }
                let asset = embed::load(self.module, input, &mut self.used)
                    .map_err(|e| format!("{}:{number}: {e}", self.module.display()))?;
                // Keep paths out of generated Phos. Only these eagerly validated
                // placeholders can become an Embed token during final lexing.
                let key = format!("{}asset{}", self.prefix, self.assets.len());
                self.assets.insert(key.clone(), asset);
                let replaced = format!("{prefix}{key}{tail}");
                if symbols(tail).any(|(_, c)| c == '@') {
                    result.extend(self.expand(
                        &replaced,
                        Site {
                            origin: Some(number),
                            depth: depth + 1,
                            ..site
                        },
                        notes,
                    )?);
                } else {
                    result.push((number, replaced));
                }
                continue;
            }
            let d = self.loader.modules[scope]
                .scope
                .get(name)
                .ok_or_else(|| {
                    format!(
                        "{}:{number}: unbekanntes Template @{name}",
                        self.module.display()
                    )
                })?
                .clone();
            let note = format!(
                "bei @{name} [{}:{number}], templ {} [{}:{}]",
                self.module.display(),
                d.name,
                d.file.display(),
                d.line
            );
            notes
                .entry(number)
                .and_modify(|s| {
                    s.push_str(", ");
                    s.push_str(&note)
                })
                .or_insert(note.clone());
            let base = indent(line);
            let tail = tail.trim_start();
            let mut decorated = None;
            let (body, suffix) = if let Some(rest) = tail.strip_prefix(':') {
                if rest.trim().is_empty() || rest.trim_start().starts_with('#') {
                    let end = block_end(&lines, i, base);
                    if end == i {
                        return Err(format!("{note}: eingerückter Block fehlt"));
                    }
                    let b = dedent(&lines[i..end]);
                    i = end;
                    (b, "")
                } else {
                    let (text, tail) = inline_body(rest.trim_start());
                    (text.to_owned(), tail)
                }
            } else if prefix.trim().is_empty()
                && (tail.is_empty() || tail.starts_with('#'))
                && i < lines.len()
                && indent(lines[i]) == base
                && matches!(
                    lines[i].split_whitespace().next(),
                    Some("def" | "type" | "struct" | "enum")
                )
            {
                let end = block_end(&lines, i + 1, base);
                let b = dedent(&lines[i..end]);
                // A decorated definition may itself contain macro calls. Parse
                // its expanded form for introspection and header-only renames.
                if b.contains('@') {
                    decorated = Some(
                        self.expand(
                            &b,
                            Site {
                                depth: depth + 1,
                                origin: Some(number),
                                ..site
                            },
                            notes,
                        )
                        .map_err(|e| format!("{note}: {e}"))?
                        .into_iter()
                        .map(|(_, l)| l)
                        .collect::<Vec<_>>()
                        .join("\n"),
                    );
                }
                i = end;
                (b, "")
            } else {
                (String::new(), tail)
            };
            self.serial += 1;
            let id = format!("{}{}_", self.prefix, self.serial);
            let output = crate::interpreter::run(
                &d.body,
                self.registry,
                input,
                &body,
                decorated.as_deref(),
                &id,
                |text, pasted| {
                    let nested = self.expand(
                        text,
                        Site {
                            scope,
                            depth: depth + 1,
                            origin: Some(number),
                            direct: direct && pasted,
                        },
                        notes,
                    )?;
                    Ok(nested
                        .into_iter()
                        .map(|(_, l)| l)
                        .collect::<Vec<_>>()
                        .join("\n"))
                },
            )
            .map_err(|e| format!("{note}: {e}"))?;
            let code = format!(
                "{prefix}{}{suffix}",
                output.replace('\n', &format!("\n{}", " ".repeat(base)))
            );
            result.extend(
                self.expand(
                    &code,
                    Site {
                        scope: &d.file,
                        depth: depth + 1,
                        origin: Some(number),
                        direct: false,
                    },
                    notes,
                )
                .map_err(|e| format!("{note}: {e}"))?,
            );
        }
        Ok(result)
    }
}

pub fn compile(path: &Path, src: &str) -> Result<Program, String> {
    let mut registry = crate::registry::Registry::default();
    let program = expand_module(path, src, &registry, false)?;
    if registry.take_query() {
        registry.freeze();
        return expand_module(path, src, &registry, false);
    }
    Ok(program)
}

pub(crate) fn expand_module(
    path: &Path,
    src: &str,
    registry: &crate::registry::Registry,
    include_tests: bool,
) -> Result<Program, String> {
    let _timing = crate::timings::span("source-expansion");
    let file = path.display().to_string();
    let root = path.canonicalize().map_err(|e| e.to_string())?;
    let mut loader = Loader::default();
    loader.load(&root, src)?;
    // Never expand a test's @calls into a regular build or the shared registry.
    if src.contains('@') && src.contains("test") {
        let lines = &mut loader.modules.get_mut(&root).unwrap().lines;
        omit_test_macros(lines, include_tests);
    }
    // The loader has already validated and rewritten definitions/imports. If
    // the remaining text has no @ at all, the expander would only enumerate and
    // copy its lines; no call, note, or embedded asset can be produced.
    let input = loader.modules[&root].lines.join("\n");
    let mut notes = HashMap::new();
    let (expanded, text, plain_lines, mut assets) = if input.contains('@') {
        let mut prefix = "__hl_t".to_owned();
        while src.contains(&prefix)
            || loader
                .modules
                .values()
                .any(|m| m.lines.iter().any(|l| l.contains(&prefix)))
        {
            prefix.push('_');
        }
        let mut engine = Expander {
            loader: &loader,
            registry,
            module: path,
            used: 0,
            assets: HashMap::new(),
            serial: 0,
            prefix,
        };
        let expanded = engine.expand(
            &input,
            Site {
                scope: &root,
                depth: 0,
                origin: None,
                direct: true,
            },
            &mut notes,
        )?;
        let text = expanded
            .iter()
            .map(|(_, l)| l.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        (Some(expanded), text, 0, engine.assets)
    } else {
        let (text, lines) = plain_expansion(input);
        (None, text, lines, HashMap::new())
    };
    // Translate token spans before parsing, so all subsequent AST nodes, including
    // generated code in a combined prod bundle, retain the original call line.
    let original = |n: usize| original_line(src, expanded.as_deref(), plain_lines, n);
    let render = |e: PhosError| {
        let mut msg = e.render(src);
        if let Some(note) = notes.get(&e.span.line) {
            msg.push_str(note);
        }
        msg
    };
    let mut tokens = lex(&text, &file).map_err(|mut e| {
        e.span.line = original(e.span.line);
        render(e)
    })?;
    for tok in &mut tokens {
        tok.span.line = original(tok.span.line);
        if let TokenKind::Ident(key) = &tok.kind
            && let Some(asset) = assets.remove(key)
        {
            tok.kind = TokenKind::Embed(asset);
        }
    }
    let mut program = parse(tokens, &file).map_err(render)?;
    for api in program
        .apis
        .iter()
        .filter(|a| a.template && a.removed.is_none())
    {
        if !loader.modules[&root]
            .scope
            .get(&api.name)
            .is_some_and(|d| d.file == root)
        {
            return Err(render(PhosError::new(
                &file,
                api.span,
                format!("API benötigt ein lokales templ {}", api.name),
            )));
        }
    }
    program.origins = notes;
    Ok(program)
}

// Match the old lines().enumerate()/join("\n") representation exactly:
// strip CRLF separators and omit precisely one trailing LF. On the common
// LF-only path reuse the already joined buffer instead of copying each line.
fn plain_expansion(mut input: String) -> (String, usize) {
    if input.contains("\r\n") {
        let lines: Vec<_> = input.lines().collect();
        return (lines.join("\n"), lines.len());
    }
    let count = input.lines().count();
    if input.ends_with('\n') {
        input.truncate(input.len() - 1);
    }
    (input, count)
}

fn original_line(
    src: &str,
    expanded: Option<&[(usize, String)]>,
    plain_lines: usize,
    line: usize,
) -> usize {
    let index = line.saturating_sub(1);
    let mapped = match expanded {
        Some(lines) => lines.get(index).map(|x| x.0),
        None => (index < plain_lines).then_some(index + 1),
    };
    mapped.unwrap_or_else(|| src.lines().count().max(1))
}

// Preserve line numbers when excluding examples containing template invocations.
// A removed contract can have its migration fields after its last example.
fn omit_test_macros(lines: &mut [String], include_tests: bool) {
    let mut ignored = Vec::new();
    let text = lines.join("\n");
    let src: Vec<_> = crate::api::code_lines(&text).collect();
    let mut active = include_tests;
    for (i, line) in src.iter().enumerate() {
        let text = without_comment(line);
        if text.trim().is_empty() {
            continue;
        }
        let depth = indent(text);
        if depth == 0 {
            active = include_tests;
            if word(text) == "api" {
                let end = block_end(&src, i + 1, 0);
                if src[i + 1..end]
                    .iter()
                    .any(|field| indent(field) == 4 && word(field.trim_start()) == "removed")
                {
                    active = false;
                }
            }
        }
        if !active
            && matches!(depth, 0 | 4)
            && word(text.trim_start()) == "test"
            && text.trim_end().ends_with(':')
        {
            let end = block_end(&src, i + 1, depth);
            if src[i + 1..end]
                .iter()
                .any(|l| symbols(l).any(|(_, c)| c == '@'))
            {
                ignored.push(i..end);
            }
        }
    }
    for range in ignored {
        lines[range].fill(String::new());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_expansion_matches_identity_expansion_and_token_line_mapping() {
        // The helper sees the loader's joined text, which may contain blank
        // lines where declarations/imports were removed.
        for input in [
            "",
            "\n",
            "\n\n",
            "def main():\n    print(1)",
            "def main():\n    print(1)\n\n",
            "\n\ndef main():\n    print(\"Grüße\")\n",
            "def main():\r\n    print(1)\r\n\r\n",
            "one\rtwo\n",
            "\r",
        ] {
            let previous: Vec<_> = input
                .lines()
                .enumerate()
                .map(|(i, line)| (i + 1, line.to_owned()))
                .collect();
            let old_text = previous
                .iter()
                .map(|(_, line)| line.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            let (new_text, count) = plain_expansion(input.to_owned());
            assert_eq!(new_text, old_text, "{input:?}");
            assert_eq!(count, previous.len());
            // Use more original source lines than transformed lines and also
            // ask beyond EOF, covering clamped diagnostic/token positions.
            let source = format!("{input}\n# omitted declaration\n# tail\n");
            for n in 0..=previous.len() + 2 {
                let expected = previous
                    .get(n.saturating_sub(1))
                    .map_or_else(|| source.lines().count().max(1), |x| x.0);
                assert_eq!(
                    original_line(&source, None, count, n),
                    expected,
                    "{input:?} at {n}",
                );
                assert_eq!(original_line(&source, Some(&previous), 0, n), expected,);
            }
        }
    }
}
