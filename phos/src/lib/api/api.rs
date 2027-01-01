//! Explicit promises are independent of module exports.
use crate::{
    ast::*,
    fingerprint::canonical_type,
    span::{PhosError, Span},
};
use std::collections::{BTreeSet, HashSet};

/// Documentation belongs to the source contract, never to its ABI.
#[derive(Debug, Clone, Default)]
pub struct Documentation {
    pub summary: Option<String>,
    pub description: Option<String>,
    /// Inclusive source lines for each example, in declaration order.
    pub examples: Vec<std::ops::RangeInclusive<usize>>,
    pub see: Vec<String>,
}

impl Documentation {
    pub fn searchable_text(&self) -> String {
        self.summary
            .iter()
            .chain(&self.description)
            .flat_map(|text| text.lines())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// A module overview is independent of function versions and signatures.
#[derive(Debug, Clone)]
pub struct ModuleDocs {
    pub docs: Documentation,
    pub span: Span,
    pub last_line: usize,
}

#[derive(Debug, Clone)]
pub struct Test {
    pub name: String,
    pub span: Span,
    pub body: Vec<Stmt>,
}

#[derive(Debug, Clone)]
pub struct Contract {
    pub template: bool,
    pub docs: Documentation,
    pub name: String,
    pub version: String,
    pub signature: String,
    pub errors: String,
    pub permissions: BTreeSet<String>,
    pub removed: Option<String>,
    pub migration: Option<String>,
    pub span: Span,
    pub last_line: usize,
}

pub(crate) fn annotated(ty: &TypeExpr, mode: Option<AttachKind>, input: bool) -> String {
    format!("{}{}", canonical_type(ty), attachment(mode, input))
}

pub(crate) fn attachment(mode: Option<AttachKind>, input: bool) -> &'static str {
    match mode {
        None => "",
        Some(AttachKind::Read) if input => "",
        Some(AttachKind::Read) => "!read",
        Some(AttachKind::Mut) => "!mut",
        Some(AttachKind::Copy) => "!copy",
        Some(AttachKind::Take) => "!take",
        Some(AttachKind::Drop) => "!drop",
        Some(AttachKind::Sub) => "!sub",
        Some(AttachKind::Pub) => "!pub",
    }
}

pub(crate) fn signature(
    name: &str,
    generics: &[String],
    inputs: &[String],
    result: &str,
) -> String {
    let params = if generics.is_empty() {
        String::new()
    } else {
        format!("[{}]", generics.join(", "))
    };
    format!("{name}{params}({}) -> {result}", inputs.join(", "))
}

fn full_name(f: &FnDecl) -> String {
    match &f.receiver {
        Some(receiver) => format!("{}.{}", receiver.join(":"), f.name),
        None => f.name.clone(),
    }
}

fn implementation(f: &FnDecl) -> String {
    let inputs = f
        .params
        .iter()
        .map(|p| {
            if p.is_self {
                return format!("self{}", attachment(p.attach, true));
            }
            let ty =
                p.ty.as_ref()
                    .map(|t| annotated(t, p.attach, true))
                    .unwrap_or_default();
            format!("{} {ty}", p.name)
        })
        .collect::<Vec<_>>();
    let result = f
        .ret
        .as_ref()
        .map(|r| annotated(&r.ty, r.attach, false))
        .unwrap_or_else(|| "None".into());
    signature(&full_name(f), &f.generics, &inputs, &result)
}

pub(crate) fn validate_entries(apis: &[Contract], file: &str) -> Result<(), PhosError> {
    let mut active = HashSet::new();
    let mut versions = HashSet::new();
    for a in apis {
        if !versions.insert((&a.name, &a.version))
            || (a.removed.is_none() && !active.insert(&a.name))
        {
            return Err(PhosError::new(
                file,
                a.span,
                format!("Doppelte API für {}", a.name),
            ));
        }
    }
    Ok(())
}

pub(crate) fn validate(program: &Program, file: &str) -> Result<(), PhosError> {
    for api in program
        .apis
        .iter()
        .filter(|a| !a.template && a.removed.is_none())
    {
        let mut defs = program.items.iter().filter_map(|i| match i {
            Item::Fn(f) if full_name(f) == api.name => Some(f),
            _ => None,
        });
        let Some(f) = defs.next().filter(|_| defs.next().is_none()) else {
            return Err(PhosError::new(
                file,
                api.span,
                format!("API {} benötigt genau eine lokale Definition.", api.name),
            ));
        };
        let actual = implementation(f);
        if actual != api.signature {
            return Err(PhosError::new(
                file,
                f.name_span,
                format!("API erwartet `{}`, gefunden `{actual}`.", api.signature),
            ));
        }
    }
    Ok(())
}

/// A line-preserving view for passes that scan declarations before parsing.
/// Text inside multiline strings must not introduce imports or declarations.
/// A docs block still goes to the parser verbatim, but cannot expand templates.
pub fn code_lines(source: &str) -> impl Iterator<Item = &str> + Clone {
    let mut multiline = false;
    let mut api = false;
    let mut docs_indent = None;
    source.lines().map(move |line| {
        let continuation = multiline;
        if line.contains("\"\"\"") {
            let mut rest = line;
            while !rest.is_empty() {
                if multiline {
                    let Some((_, tail)) = rest.split_once("\"\"\"") else {
                        break;
                    };
                    multiline = false;
                    rest = tail;
                } else if let Some(i) = rest.find(['#', '"']) {
                    rest = &rest[i..];
                    if rest.starts_with('#') {
                        break;
                    }
                    if let Some(tail) = rest.strip_prefix("\"\"\"") {
                        multiline = true;
                        rest = tail;
                        continue;
                    }
                    let mut chars = rest[1..].chars();
                    while let Some(c) = chars.next() {
                        if c == '\\' {
                            chars.next();
                        } else if c == '"' {
                            break;
                        }
                    }
                    rest = chars.as_str();
                } else {
                    break;
                }
            }
        }
        if continuation {
            return "";
        }
        let text = line.trim_start();
        if text.is_empty() || text.starts_with('#') {
            return line;
        }
        let indent = line.len() - text.len();
        if docs_indent.is_some_and(|i| indent > i) {
            return "";
        }
        docs_indent = None;
        if indent == 0 {
            api = text.split_whitespace().next() == Some("api");
        } else if api
            && text
                .split('#')
                .next()
                .unwrap()
                .trim_end()
                .strip_suffix(':')
                .is_some_and(|s| s.trim_end() == "docs")
        {
            docs_indent = Some(indent);
        }
        line
    })
}
