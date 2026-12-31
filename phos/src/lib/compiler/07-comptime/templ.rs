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
    allow_embed: bool,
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
                if !self.allow_embed {
                    return Err("@embed wird beim Rust-Export noch nicht unterstützt.".into());
                }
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
    expand_module_with_policy(path, src, registry, include_tests, None, false)
}

/// Resolve the canonical source path before opening it when Rust export
/// restricts project reads to its own root. Not a sandbox for mutable trees.
pub(crate) fn require_export_source(
    path: &Path,
    root: &Path,
) -> Result<std::path::PathBuf, String> {
    let canonical = path.canonicalize().map_err(|e| e.to_string())?;
    if !canonical.starts_with(root) {
        return Err(
            "Beim Rust-Export sind nur Quelldateien unterhalb des Projekts erlaubt.".into(),
        );
    }
    let metadata = std::fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if metadata.is_symlink() || !metadata.is_file() || metadata.len() > 1024 * 1024 {
        return Err("Export erwartet reguläre Quelldateien ohne Symlink bis 1 MiB.".into());
    }
    Ok(canonical)
}

/// Read an export input with a fixed maximum even if it grows while read.
pub(crate) fn read_export_text(path: &Path, root: &Path) -> Result<String, String> {
    use std::io::Read;
    let canonical = require_export_source(path, root)?;
    let mut text = String::new();
    std::fs::File::open(canonical)
        .map_err(|e| e.to_string())?
        .take(1024 * 1024 + 1)
        .read_to_string(&mut text)
        .map_err(|e| e.to_string())?;
    if text.len() > 1024 * 1024 {
        return Err("Export-Eingabe überschreitet 1 MiB.".into());
    }
    Ok(text)
}

pub(crate) fn expand_module_with_policy(
    path: &Path,
    src: &str,
    registry: &crate::registry::Registry,
    include_tests: bool,
    export_root: Option<&Path>,
    ordinary_export: bool,
) -> Result<Program, String> {
    let _timing = crate::timings::span("source-expansion");
    let file = path.display().to_string();
    let root = match export_root {
        Some(project) => require_export_source(path, project)?,
        None => path.canonicalize().map_err(|e| e.to_string())?,
    };
    let mut loader = Loader::default();
    loader.ordinary_export = ordinary_export;
    loader.load(&root, src, export_root)?;
    // Never expand a test's @calls into a regular build or the shared registry.
    if src.contains('@') && src.contains("test") {
        let lines = &mut loader.modules.get_mut(&root).unwrap().lines;
        omit_test_macros(lines, include_tests);
    }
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
        allow_embed: export_root.is_none(),
        assets: HashMap::new(),
        serial: 0,
        prefix,
    };
    let mut notes = HashMap::new();
    let expanded = engine.expand(
        &loader.modules[&root].lines.join("\n"),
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
        .map(|(_, l)| l.to_string())
        .collect::<Vec<_>>()
        .join("\n");
    // Translate token spans before parsing, so all subsequent AST nodes, including
    // generated code in a combined prod bundle, retain the original call line.
    let original = |n: usize| {
        expanded
            .get(n.saturating_sub(1))
            .map_or_else(|| src.lines().count().max(1), |x| x.0)
    };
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
            && let Some(asset) = engine.assets.remove(key)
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
