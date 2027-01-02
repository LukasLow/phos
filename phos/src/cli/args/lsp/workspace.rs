//! Bounded logical graph of observed editor buffers. Never use filesystem
//! path resolution, metadata, project manifests or a compiler backend here.
use super::{
    analysis, code_action, completion,
    document::{self, Documents},
};
use phos::{
    ast::{ImportedSymbol, Item, ModulePath, Program},
    json_mini::JsonValue,
    source::{INIT_FILE, ModuleCandidate, choose_module_candidate},
    span::Span,
};
use std::collections::{BTreeMap, BTreeSet};

const MAX_ROOTS: usize = 128;
const MAX_URI: usize = 4096;
const MAX_EDGES: usize = 1024;
const MAX_GRAPH_DIAGNOSTICS: usize = 64;
type LogicalPath = Vec<String>;

#[derive(Default)]
pub(super) struct Roots {
    paths: Vec<LogicalPath>,
}

// A deliberately narrow POSIX file-URI grammar with empty authority. Decode
// once per component; reject separators, control bytes and dot components
// even when percent-encoded. This is identity matching, not confinement.
fn logical_path(uri: &str) -> Option<LogicalPath> {
    if uri.len() > MAX_URI || uri.contains(['?', '#', '\\']) {
        return None;
    }
    let raw = uri.strip_prefix("file:///")?;
    if raw.is_empty() {
        return Some(Vec::new());
    }
    let mut path = Vec::new();
    for component in raw.split('/') {
        if component.is_empty() {
            return None;
        }
        let mut bytes = component.bytes();
        let mut decoded = Vec::with_capacity(component.len());
        while let Some(byte) = bytes.next() {
            if byte == b'%' {
                let a = char::from(bytes.next()?).to_digit(16)?;
                let b = char::from(bytes.next()?).to_digit(16)?;
                decoded.push(((a << 4) | b) as u8);
            } else {
                decoded.push(byte);
            }
        }
        let component = String::from_utf8(decoded).ok()?;
        if matches!(component.as_str(), "." | "..")
            || component.contains(['/', '\\'])
            || component.chars().any(char::is_control)
            || (path.is_empty()
                && component.len() == 2
                && component.as_bytes()[0].is_ascii_alphabetic()
                && component.ends_with(':'))
        {
            return None;
        }
        path.push(component);
    }
    Some(path)
}

// Editors may expose a directory URI with one final separator. Normalize
// only workspace roots; document URI identity and the path grammar stay strict.
fn logical_root(uri: &str) -> Option<LogicalPath> {
    if uri.len() > MAX_URI {
        return None;
    }
    let raw = uri.strip_prefix("file:///")?;
    if !raw.starts_with('/') && !raw.ends_with("//") && raw.ends_with('/') {
        logical_path(uri.strip_suffix('/')?)
    } else {
        logical_path(uri)
    }
}

impl Roots {
    pub(super) fn from_initialize(params: &JsonValue) -> Self {
        let uris: Vec<_> = match params.get("workspaceFolders") {
            Some(JsonValue::Array(folders)) if folders.len() <= MAX_ROOTS => folders
                .iter()
                .filter_map(|folder| folder.get("uri").and_then(JsonValue::as_str))
                .collect(),
            Some(JsonValue::Null) | None => params
                .get("rootUri")
                .and_then(JsonValue::as_str)
                .into_iter()
                .collect(),
            _ => return Self::default(),
        };
        let mut paths: Vec<_> = uris.into_iter().filter_map(logical_root).collect();
        paths.sort();
        paths.dedup();
        Self { paths }
    }

    fn root_for_path(&self, path: &[String]) -> Option<usize> {
        self.paths
            .iter()
            .enumerate()
            .filter(|(_, root)| path.starts_with(root))
            .max_by_key(|(_, root)| root.len())
            .map(|(index, _)| index)
    }

    fn document_path(&self, uri: &str) -> Option<(usize, LogicalPath)> {
        let path = logical_path(uri)?;
        if !path.last()?.ends_with(".phos") {
            return None;
        }
        let root = self.root_for_path(&path)?;
        (path.len() > self.paths[root].len()).then_some((root, path))
    }

    pub(super) fn root_for_uri(&self, uri: &str) -> Option<usize> {
        self.document_path(uri).map(|(root, _)| root)
    }

    pub(super) fn has_roots(&self) -> bool {
        !self.paths.is_empty()
    }

    /// Only one observed buffer may represent this decoded logical file.
    /// Even an unavailable alias occupies its identity.
    pub(super) fn unique_document(&self, docs: &Documents, uri: &str) -> bool {
        let Some(identity) = self.document_path(uri) else {
            return false;
        };
        docs.view(uri).is_some()
            && docs
                .iter()
                .filter(|(candidate, _, _)| {
                    self.document_path(candidate).as_ref() == Some(&identity)
                })
                .take(2)
                .count()
                == 1
    }
}

struct Node<'a> {
    // Only observed live editor buffers have a publication identity/version.
    editor: Option<(&'a str, i32)>,
    text: Option<&'a str>,
    path: LogicalPath,
    analysis: Option<analysis::Snapshot>,
    // The compiler's static module export reader uses this same text signal.
    // Do not guess its route from an incomplete or unavailable observation.
    may_route_exports: bool,
}

#[derive(Clone, Copy)]
enum Destination {
    Open(usize),
    Unopened,
    Ambiguous,
    EscapesRoot,
    Unsupported,
}

struct Edge {
    span: Span,
    destination: Destination,
}

fn destination(
    roots: &Roots,
    root: usize,
    source: &[String],
    import: &ModulePath,
    open: &BTreeMap<LogicalPath, Vec<usize>>,
    nodes: &[Node<'_>],
) -> Destination {
    if import.root.is_some() || import.relative_dots == 0 {
        // No guessed package, standard library or manifest resolution.
        return Destination::Unsupported;
    }
    // Native resolution uses current_file.ancestors().nth(relative_dots):
    // one dot removes the filename; subsequent dots remove parent components.
    let Some(base_len) = source.len().checked_sub(import.relative_dots) else {
        return Destination::EscapesRoot;
    };
    if base_len < roots.paths[root].len() || roots.root_for_path(&source[..base_len]) != Some(root)
    {
        return Destination::EscapesRoot;
    }
    if import.segments.is_empty() {
        return Destination::Unsupported;
    }
    // module_file now consults __init__.phos at the base and each
    // intermediate module for include aliases. Do not claim a direct
    // lexical path when an observed entry may redirect or invalidate it.
    // Unknown/unopened files remain outside this provisional buffer view.
    let uncertain_entry = |stem: &[String]| {
        let mut entry = stem.to_vec();
        entry.push(INIT_FILE.into());
        match open.get(&entry).map(Vec::as_slice) {
            None => false,
            Some([index]) => nodes[*index].may_route_exports,
            Some(_) => true,
        }
    };
    let mut stem = source[..base_len].to_vec();
    if uncertain_entry(&stem) {
        return Destination::Unsupported;
    }
    for (index, segment) in import.segments.iter().enumerate() {
        stem.push(segment.clone());
        if index + 1 == import.segments.len() {
            break;
        }
        let mut flat = stem.clone();
        flat.last_mut().expect("nonempty import").push_str(".phos");
        // A flat intermediate module cannot be traversed as a folder.
        // With an include it could redirect elsewhere; neither case is a
        // positive proof of the lexical child path in the observed graph.
        if open.contains_key(&flat) || uncertain_entry(&stem) {
            return Destination::Unsupported;
        }
    }
    let mut file = stem.clone();
    file.last_mut().expect("nonempty import").push_str(".phos");
    let mut package = stem;
    package.push(INIT_FILE.into());
    let file_in_scope = roots.root_for_path(&file) == Some(root);
    let package_in_scope = roots.root_for_path(&package) == Some(root);
    if !file_in_scope && !package_in_scope {
        return Destination::EscapesRoot;
    }
    let file = if file_in_scope { open.get(&file) } else { None };
    let package = if package_in_scope {
        open.get(&package)
    } else {
        None
    };
    // An observed but unavailable buffer still occupies a candidate name.
    // Aliases with the same decoded identity cannot supply a unique target.
    let chosen = match choose_module_candidate(file.is_some(), package.is_some()) {
        ModuleCandidate::File => file,
        ModuleCandidate::Package => package,
        ModuleCandidate::Missing => return Destination::Unopened,
        ModuleCandidate::Ambiguous => return Destination::Ambiguous,
    };
    match chosen.map(Vec::as_slice) {
        Some([index]) => Destination::Open(*index),
        _ => Destination::Ambiguous,
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum DependencyStatus {
    Parsed,
    Pending,
    Error,
}

fn local_status(node: &Node<'_>) -> DependencyStatus {
    match node.analysis.as_ref().map(|analysis| analysis.status) {
        Some(analysis::Status::Parsed) => DependencyStatus::Parsed,
        Some(analysis::Status::Invalid) => DependencyStatus::Error,
        Some(analysis::Status::Limited) | None => DependencyStatus::Pending,
    }
}

// Number of documents is bounded by the document store (128). A transitive
// closure costs at most 128 cubed boolean operations and also identifies
// cycle edges, independent of graph shape or number of repeated imports.
fn reachability(edges: &[Vec<Edge>]) -> Vec<Vec<bool>> {
    let count = edges.len();
    let mut reachable = vec![vec![false; count]; count];
    for (from, list) in edges.iter().enumerate() {
        for edge in list {
            if let Destination::Open(to) = edge.destination {
                reachable[from][to] = true;
            }
        }
    }
    for middle in 0..count {
        let via = reachable[middle].clone();
        for row in &mut reachable {
            if row[middle] {
                for (value, follows) in row.iter_mut().zip(&via) {
                    *value |= follows;
                }
            }
        }
    }
    reachable
}

fn statuses(
    nodes: &[Node<'_>],
    edges: &[Vec<Edge>],
    reachable: &[Vec<bool>],
) -> Vec<DependencyStatus> {
    use DependencyStatus::{Error, Parsed, Pending};
    let direct: Vec<_> = nodes
        .iter()
        .zip(edges)
        .enumerate()
        .map(|(from, (node, list))| {
            let mut status = local_status(node);
            for edge in list {
                status = status.max(match edge.destination {
                    Destination::Open(to) if reachable[to][from] => Error,
                    Destination::Open(_) => Parsed,
                    Destination::Ambiguous | Destination::EscapesRoot => Error,
                    Destination::Unsupported | Destination::Unopened => Pending,
                });
            }
            status
        })
        .collect();
    direct
        .iter()
        .enumerate()
        .map(|(from, status)| {
            reachable[from]
                .iter()
                .zip(&direct)
                .filter_map(|(reaches, status)| reaches.then_some(*status))
                .fold(*status, DependencyStatus::max)
        })
        .collect()
}

fn import_message(
    from: usize,
    destination: Destination,
    reachable: &[Vec<bool>],
    statuses: &[DependencyStatus],
    from_corpus: &[bool],
    supplied: bool,
) -> Option<(usize, &'static str)> {
    match destination {
        Destination::Unsupported => None,
        Destination::Unopened => Some((
            3,
            if supplied {
                "Abhängigkeit nicht in beobachteten Quellen vorhanden (vorläufig)"
            } else {
                "Abhängigkeit noch nicht als Textpuffer geöffnet (vorläufig)"
            },
        )),
        Destination::Ambiguous => Some((
            1,
            if supplied {
                "Mehrdeutige beobachtete Abhängigkeit (Datei, Ordnermodul oder URI-Alias)"
            } else {
                "Mehrdeutige geöffnete Abhängigkeit (Datei, Ordnermodul oder URI-Alias)"
            },
        )),
        Destination::EscapesRoot => Some((
            1,
            "Relativer Import verlässt die gewählte logische Projektwurzel",
        )),
        Destination::Open(to) if reachable[to][from] => Some((
            1,
            if supplied {
                "Zyklischer Import zwischen beobachteten Quellen"
            } else {
                "Zyklischer Import zwischen geöffneten Textpuffern"
            },
        )),
        Destination::Open(to) => match statuses[to] {
            DependencyStatus::Parsed => None,
            DependencyStatus::Pending => Some((
                3,
                if from_corpus[to] {
                    "Bereitgestellte Abhängigkeit noch nicht vollständig analysierbar (vorläufig)"
                } else {
                    "Geöffnete Abhängigkeit noch nicht vollständig analysierbar (vorläufig)"
                },
            )),
            DependencyStatus::Error => Some((
                1,
                if from_corpus[to] {
                    "Bereitgestellte Abhängigkeit enthält vorläufig erkannte Fehler"
                } else {
                    "Geöffnete Abhängigkeit enthält vorläufig erkannte Fehler"
                },
            )),
        },
    }
}

pub(super) struct Publication<'a> {
    pub uri: &'a str,
    pub version: i32,
    pub diagnostics: Vec<String>,
}

/// Already supplied snapshots for a pure diagnostic graph. This is not a
/// source acquisition capability; a caller must establish authority before
/// providing any actual project source. No editor version is attributed.
struct CorpusSource<'a> {
    uri: &'a str,
    text: &'a str,
}

fn symbol_navigation_allowed(program: &Program) -> bool {
    program.comptime_ifs.is_empty()
        && program.contracts.is_empty()
        && program.apis.is_empty()
        && !program
            .from_imports
            .iter()
            .flat_map(|import| &import.symbols)
            .any(|symbol| symbol.name == "main" || symbol.local_name() == "main")
}

fn binding_count(program: &Program, name: &str) -> usize {
    let imports = program
        .imports
        .iter()
        .filter(|import| import.local_name() == name)
        .count();
    let symbols = program
        .from_imports
        .iter()
        .flat_map(|import| &import.symbols)
        .filter(|symbol| symbol.local_name() == name)
        .count();
    imports
        + symbols
        + program
            .items
            .iter()
            .filter(|item| {
                let candidate = match item {
                    Item::Const(c) => c.name.as_str(),
                    Item::Alias(name, _) => name,
                    Item::Unit(unit) => &unit.name,
                    Item::TypeAll(t) => &t.name,
                    Item::TypeOne(t) => &t.name,
                    Item::TypeAny(t) => &t.name,
                    Item::TypeNewtype(t) => &t.name,
                    Item::Fn(f) if f.receiver.is_none() => &f.name,
                    Item::Fn(_) => return false,
                };
                candidate == name
            })
            .count()
}

fn ordinary_function_name(name: &str) -> bool {
    name != "main" && !name.starts_with('_') && phos::checker::is_lower_name(name)
}

fn ordinary_constant_name(name: &str) -> bool {
    !name.starts_with('_') && phos::checker::is_const_name(name)
}

fn ordinary_type_name(name: &str) -> bool {
    !name.starts_with('_') && phos::checker::is_type_name(name)
}

fn supported_imported_symbol(symbol: &ImportedSymbol) -> bool {
    ordinary_function_name(&symbol.name)
        || (ordinary_constant_name(&symbol.name) && ordinary_constant_name(symbol.local_name()))
        || (ordinary_type_name(&symbol.name) && ordinary_type_name(symbol.local_name()))
}

fn imported_symbol_request(
    text: &str,
    position: (usize, usize),
) -> Option<(usize, ModulePath, String)> {
    let program = analysis::bounded_syntax(text).ok()?;
    if !symbol_navigation_allowed(&program) {
        return None;
    }
    // This is the ordinary pure binding check, not imported type checking.
    phos::checker::check_program(&program, "buffer.phos").ok()?;
    let mut selected = None;
    for (index, import) in program.from_imports.iter().enumerate() {
        if import.path.root.is_some() || import.path.relative_dots == 0 {
            continue;
        }
        for symbol in &import.symbols {
            if !supported_imported_symbol(symbol)
                || binding_count(&program, symbol.local_name()) != 1
            {
                continue;
            }
            // Parser span begins at the original symbol token and may
            // extend through its alias. Only the exact original name counts.
            let end = symbol.span.col_start.checked_add(symbol.name.len())?;
            if end > symbol.span.col_end {
                continue;
            }
            let name_span = Span::new(symbol.span.line, symbol.span.col_start, end);
            let Some((row, start, end)) = super::outline::name_range(text, &symbol.name, name_span)
            else {
                continue;
            };
            if row == position.0
                && (start..end).contains(&position.1)
                && selected
                    .replace((
                        program.imports.len() + index,
                        import.path.clone(),
                        symbol.name.clone(),
                    ))
                    .is_some()
            {
                return None;
            }
        }
    }
    selected
}

// Exact callee use sites from the same pure checker scopes, not text
// scanning or a generalized reference/type index. The graph still decides
// which observed module provides the imported declaration.
struct ImportedCallRequest {
    index: usize,
    path: ModulePath,
    name: String,
    arity: usize,
    range: (usize, usize, usize),
    qualified: bool,
    active_argument: Option<usize>,
}

// The call fact has actual parser-produced argument and closing spans.
// Half-open selection requires one same-line argument and exact delimiter
// gaps. No scanning forward for a plausible comma or guessed position.
fn active_positional_argument(
    text: &str,
    position: (usize, usize),
    fact: &phos::checker::ImportedCallSite,
) -> Option<usize> {
    fact.module.as_ref()?;
    active_argument_spans(
        text,
        position,
        fact.span,
        fact.call_span,
        fact.arity,
        &fact.argument_spans,
    )
}

fn active_argument_spans(
    text: &str,
    position: (usize, usize),
    callee: Span,
    call: Span,
    arity: usize,
    arguments: &[Span],
) -> Option<usize> {
    if arity == 0
        || arity > 128
        || arguments.len() != arity
        || call.line != callee.line
        || call.col_start != callee.col_start
    {
        return None;
    }
    let row = callee.line.checked_sub(1)?;
    if position.0 != row {
        return None;
    }
    let line = text.split('\n').nth(row)?;
    let line = line.strip_suffix('\r').unwrap_or(line);
    let offset = document::text_offset(text, position)?
        .checked_sub(document::text_offset(text, (row, 0))?)?;
    let mut cursor = callee.col_end.checked_sub(1)?;
    let call_end = call.col_end.checked_sub(1)?;
    let mut selected = None;
    for (index, span) in arguments.iter().enumerate() {
        if span.line != callee.line {
            return None;
        }
        let start = span.col_start.checked_sub(1)?;
        let end = span.col_end.checked_sub(1)?;
        if start >= end || end >= call_end || line.get(start..end)?.is_empty() {
            return None;
        }
        let gap = line.get(cursor..start)?.trim_matches([' ', '\t']);
        if gap != if index == 0 { "(" } else { "," } {
            return None;
        }
        if (start..end).contains(&offset) && selected.replace(index).is_some() {
            return None;
        }
        cursor = end;
    }
    if line.get(cursor..call_end)?.trim_matches([' ', '\t']) != ")" {
        return None;
    }
    selected
}

fn imported_call_request(text: &str, position: (usize, usize)) -> Option<ImportedCallRequest> {
    imported_call_request_at(text, position, ImportedCallSelection::Definition)
}

#[derive(Clone, Copy)]
enum ImportedCallSelection {
    Definition,
    Argument,
    Completion,
}

fn imported_call_request_at(
    text: &str,
    position: (usize, usize),
    selection: ImportedCallSelection,
) -> Option<ImportedCallRequest> {
    let program = analysis::bounded_syntax(text).ok()?;
    if !symbol_navigation_allowed(&program) {
        return None;
    }
    let facts = phos::checker::imported_call_sites(&program, "buffer.phos")?;
    let mut selected = None;
    for fact in facts {
        let spelling = fact.module.as_ref().map_or_else(
            || fact.name.clone(),
            |module| format!("{module}:{}", fact.name),
        );
        super::outline::name_range(text, &spelling, fact.span)?;
        let name_span = Span::new(
            fact.span.line,
            fact.span.col_end.checked_sub(fact.name.len())?,
            fact.span.col_end,
        );
        let (row, start, end) = super::outline::name_range(text, &fact.name, name_span)?;
        let active_argument = match selection {
            ImportedCallSelection::Argument => {
                let Some(active) = active_positional_argument(text, position, &fact) else {
                    continue;
                };
                Some(active)
            }
            ImportedCallSelection::Definition => {
                if row != position.0 || !(start..end).contains(&position.1) {
                    continue;
                }
                None
            }
            ImportedCallSelection::Completion => {
                if fact.module.is_none() || position != (row, end) {
                    continue;
                }
                None
            }
        };
        let (index, path, original) = if let Some(module) = &fact.module {
            if binding_count(&program, module) != 1 {
                return None;
            }
            let mut candidates = program
                .imports
                .iter()
                .enumerate()
                .filter(|(_, import)| import.local_name() == module);
            let (index, import) = candidates.next()?;
            if candidates.next().is_some() {
                return None;
            }
            (index, import.path.clone(), fact.name.clone())
        } else {
            if binding_count(&program, &fact.name) != 1 {
                return None;
            }
            let mut candidates = program
                .from_imports
                .iter()
                .enumerate()
                .flat_map(|(index, import)| {
                    import
                        .symbols
                        .iter()
                        .map(move |symbol| (index, import, symbol))
                })
                .filter(|(_, _, symbol)| symbol.local_name() == fact.name);
            let (index, import, symbol) = candidates.next()?;
            if candidates.next().is_some() {
                return None;
            }
            (
                program.imports.len() + index,
                import.path.clone(),
                symbol.name.clone(),
            )
        };
        if selected
            .replace(ImportedCallRequest {
                index,
                path,
                name: original,
                arity: fact.arity,
                range: (row, start, end),
                qualified: fact.module.is_some(),
                active_argument,
            })
            .is_some()
        {
            return None;
        }
    }
    selected
}

fn checked_symbol_program(text: &str, name: &str, arity: Option<usize>) -> Option<Program> {
    let program = analysis::bounded_syntax(text).ok()?;
    if !symbol_navigation_allowed(&program)
        || binding_count(&program, name) != 1
        || (arity.is_some() && !program.tests.is_empty())
    {
        return None;
    }
    phos::checker::check_program(&program, "buffer.phos").ok()?;
    Some(program)
}

// Only actual direct ordinary target declarations with a unique binding,
// exact name span, longer prefix, and the same positional arity.
fn qualified_completion_names(text: &str, prefix: &str, arity: usize) -> Option<BTreeSet<String>> {
    let program = analysis::bounded_syntax(text).ok()?;
    if !symbol_navigation_allowed(&program) || !program.tests.is_empty() {
        return None;
    }
    phos::checker::check_program(&program, "buffer.phos").ok()?;
    let mut names = BTreeSet::new();
    for item in &program.items {
        let Item::Fn(f) = item else {
            continue;
        };
        if f.name != prefix
            && f.name.starts_with(prefix)
            && phos::checker::ordinary_imported_call_target(f, arity)
            && binding_count(&program, &f.name) == 1
        {
            super::outline::name_range(text, &f.name, f.name_span)?;
            if !names.insert(f.name.clone()) {
                return None;
            }
        }
    }
    Some(names)
}

fn bare_call_completion(text: &str, position: (usize, usize)) -> Option<String> {
    let program = analysis::bounded_syntax(text).ok()?;
    let facts = phos::checker::bare_call_completions(&program, "buffer.phos")?;
    let mut selected = None;
    for fact in &facts {
        let range = super::outline::name_range(text, &fact.name, fact.span)?;
        if position == (range.0, range.2) && selected.replace((fact, range)).is_some() {
            return None;
        }
    }
    let (fact, range) = selected?;
    let mut names = BTreeSet::new();
    for item in &program.items {
        let Item::Fn(f) = item else {
            return None;
        };
        if f.name != fact.name
            && f.name.starts_with(&fact.name)
            && !fact.shadows.contains(&f.name)
            && phos::checker::ordinary_imported_call_target(f, fact.arity)
            && binding_count(&program, &f.name) == 1
        {
            super::outline::name_range(text, &f.name, f.name_span)?;
            if !names.insert(f.name.clone()) {
                return None;
            }
        }
    }
    completion::items(&names, range, 3)
}

fn local_value_completion(text: &str, position: (usize, usize)) -> Option<String> {
    let program = analysis::bounded_syntax(text).ok()?;
    let facts = phos::checker::local_value_prefixes(&program, "buffer.phos")?;
    let mut selected = None;
    for fact in &facts {
        let range = super::outline::name_range(text, &fact.name, fact.span)?;
        if position == (range.0, range.2) && selected.replace((fact, range)).is_some() {
            return None;
        }
    }
    let (fact, range) = selected?;
    if binding_count(&program, &fact.name) != 0 {
        return None;
    }
    let mut names = BTreeSet::new();
    let mut declarations = BTreeSet::new();
    for (name, span) in &fact.candidates {
        let declaration = super::outline::name_range(text, name, *span)?;
        if name == &fact.name
            || !name.starts_with(&fact.name)
            || binding_count(&program, name) != 0
            || (declaration.0, declaration.2) > (range.0, range.1)
            || !names.insert(name.clone())
            || !declarations.insert(declaration)
        {
            return None;
        }
    }
    completion::items(&names, range, 6)
}

fn direct_symbol_range(
    text: &str,
    name: &str,
    arity: Option<usize>,
) -> Option<(usize, usize, usize)> {
    let program = checked_symbol_program(text, name, arity)?;
    let mut declarations = program.items.iter().filter_map(|item| {
        let (candidate, span) = match item {
            Item::Fn(f)
                if f.receiver.is_none()
                    && f.foreign.is_none()
                    && ordinary_function_name(&f.name)
                    && arity.is_none_or(|arity| {
                        phos::checker::ordinary_imported_call_target(f, arity)
                    }) =>
            {
                (&f.name, f.name_span)
            }
            Item::Const(c)
                if arity.is_none() && c.ty.is_some() && ordinary_constant_name(&c.name) =>
            {
                (&c.name, c.name_span)
            }
            Item::TypeAll(t)
                if arity.is_none()
                    && ordinary_type_name(&t.name)
                    && t.generics.is_empty()
                    && t.where_clauses.is_empty() =>
            {
                (&t.name, t.name_span)
            }
            Item::TypeOne(t)
                if arity.is_none()
                    && ordinary_type_name(&t.name)
                    && t.generics.is_empty()
                    && t.from_errors.is_empty() =>
            {
                (&t.name, t.name_span)
            }
            _ => return None,
        };
        (candidate == name).then_some(span)
    });
    let span = declarations.next()?;
    if declarations.next().is_some() {
        return None;
    }
    super::outline::name_range(text, name, span)
}

// Only explicit same-line scalar return signatures are shown in this
// narrow hover slice. Every parameter/type token and delimiter must be
// present in the exact observed declaration, not reconstructed from a guess.
struct ObservedSignature {
    label: String,
    parameters: Vec<String>,
}

fn observed_call_signature(text: &str, name: &str, arity: usize) -> Option<String> {
    Some(observed_signature(text, name, arity)?.label)
}

fn observed_signature(text: &str, name: &str, arity: usize) -> Option<ObservedSignature> {
    let program = checked_symbol_program(text, name, Some(arity))?;
    let mut functions = program.items.iter().filter_map(|item| match item {
        Item::Fn(f) if f.name == name && phos::checker::ordinary_imported_call_target(f, arity) => {
            Some(f)
        }
        _ => None,
    });
    let f = functions.next()?;
    if functions.next().is_some() || f.params.len() > 128 {
        return None;
    }
    let ret = f.ret.as_ref()?;
    let phos::ast::TypeExpr::Named { path, args, span } = &ret.ty else {
        return None;
    };
    let [ret_name] = path.as_slice() else {
        return None;
    };
    if !args.is_empty() || *span != ret.span {
        return None;
    }
    let (_, (row, _, _)) =
        super::hover::exact_header(text, name, f.name_span, f.span, ret.span, ":")?;
    super::outline::name_range(text, ret_name, *span)?;
    let line = text.split('\n').nth(row)?;
    let line = line.strip_suffix('\r').unwrap_or(line);
    let mut cursor = f.name_span.col_end.checked_sub(1)?;
    let mut parameters = Vec::new();
    for (index, p) in f.params.iter().enumerate() {
        let span_name = p.name_span?;
        let phos::ast::TypeExpr::Named { path, args, span } = p.ty.as_ref()? else {
            return None;
        };
        let [ty] = path.as_slice() else { return None };
        if !args.is_empty()
            || !ordinary_function_name(&p.name)
            || span_name.line != f.name_span.line
            || span.line != f.name_span.line
            || p.span.line != f.name_span.line
            || p.span.col_start != span_name.col_start
            || p.span.col_end != span.col_end
        {
            return None;
        }
        super::outline::name_range(text, &p.name, span_name)?;
        super::outline::name_range(text, ty, *span)?;
        let start = span_name.col_start.checked_sub(1)?;
        let gap = line.get(cursor..start)?.trim_matches([' ', '\t']);
        if gap != if index == 0 { "(" } else { "," } {
            return None;
        }
        let between =
            line.get(span_name.col_end.checked_sub(1)?..span.col_start.checked_sub(1)?)?;
        if between.is_empty() || !between.bytes().all(|b| matches!(b, b' ' | b'\t')) {
            return None;
        }
        cursor = span.col_end.checked_sub(1)?;
        parameters.push(format!("{} {ty}", p.name));
    }
    let before_return = line.get(cursor..ret.span.col_start.checked_sub(1)?)?;
    let compact: String = before_return
        .chars()
        .filter(|c| !matches!(c, ' ' | '\t'))
        .collect();
    if compact != if parameters.is_empty() { "()->" } else { ")->" } {
        return None;
    }
    let signature = format!("def {name}({}) -> {ret_name}", parameters.join(", "));
    (signature.len() <= 4096).then_some(ObservedSignature {
        label: signature,
        parameters,
    })
}

// The import-free mode already proves exact ordinary local free-call
// occurrences and arity; independently tie the declaration token to the
// actual observed signature, without reconstructing a definition response.
struct LocalCallRequest {
    signature: ObservedSignature,
    range: (usize, usize, usize),
    active: Option<usize>,
}

fn local_call_signature(
    text: &str,
    position: (usize, usize),
) -> Option<(String, (usize, usize, usize))> {
    let request = local_call_request(text, position, false)?;
    Some((request.signature.label, request.range))
}

fn local_call_request(
    text: &str,
    position: (usize, usize),
    argument: bool,
) -> Option<LocalCallRequest> {
    let program = analysis::bounded_syntax(text).ok()?;
    let facts = phos::checker::local_definitions(&program, "buffer.phos")?;
    let mut selected = None;
    for fact in facts {
        if fact.kind != phos::checker::DefinitionKind::Function {
            continue;
        }
        let range = super::outline::name_range(text, &fact.name, fact.occurrence_span)?;
        super::outline::name_range(text, &fact.name, fact.declaration_span)?;
        if !argument && (range.0 != position.0 || !(range.1..range.2).contains(&position.1)) {
            continue;
        }
        let mut functions = program.items.iter().filter_map(|item| match item {
            Item::Fn(f) if f.name == fact.name && f.name_span == fact.declaration_span => Some(f),
            _ => None,
        });
        let f = functions.next()?;
        if functions.next().is_some() {
            return None;
        }
        let active = if argument {
            let call = fact.call.as_ref()?;
            let Some(active) = active_argument_spans(
                text,
                position,
                fact.occurrence_span,
                call.call_span,
                f.params.len(),
                &call.argument_spans,
            ) else {
                continue;
            };
            Some(active)
        } else {
            None
        };
        let signature = observed_signature(text, &fact.name, f.params.len())?;
        if selected
            .replace(LocalCallRequest {
                signature,
                range,
                active,
            })
            .is_some()
        {
            return None;
        }
    }
    selected
}

fn call_hover_response(signature: &str, (row, start, end): (usize, usize, usize)) -> String {
    format!(
        r#"{{"contents":{{"kind":"plaintext","value":{}}},"range":{{"start":{{"line":{row},"character":{start}}},"end":{{"line":{row},"character":{end}}}}}}}"#,
        super::quote(&format!(
            "Deklaration (beobachtet, nicht typgeprüft):\n{signature}"
        ))
    )
}

fn signature_help_response(signature: &ObservedSignature, active: usize) -> Option<String> {
    if active >= signature.parameters.len()
        || signature
            .parameters
            .iter()
            .any(|label| signature.label.match_indices(label).count() != 1)
    {
        return None;
    }
    let parameters = signature
        .parameters
        .iter()
        .map(|label| format!(r#"{{"label":{}}}"#, super::quote(label)))
        .collect::<Vec<_>>()
        .join(",");
    let response = format!(
        r#"{{"signatures":[{{"label":{},"parameters":[{parameters}]}}],"activeSignature":0,"activeParameter":{active}}}"#,
        super::quote(&signature.label)
    );
    (response.len() <= 64 * 1024).then_some(response)
}

struct DotSourceProof {
    index: usize,
    name: String,
    arity: usize,
    full: (usize, usize, usize),
    edit: (usize, usize, usize),
    diagnostic: String,
}

fn dot_source_proof(text: &str, observed: &[ModulePath]) -> Option<DotSourceProof> {
    let program = analysis::bounded_syntax(text).ok()?;
    if !symbol_navigation_allowed(&program)
        || !program.tests.is_empty()
        || program.imports.is_empty()
    {
        return None;
    }
    let original = program
        .imports
        .iter()
        .map(|i| &i.path)
        .chain(program.from_imports.iter().map(|i| &i.path))
        .collect::<Vec<_>>();
    if original.len() != observed.len()
        || !original
            .iter()
            .zip(observed)
            .all(|(a, b)| same_import_path(a, b))
    {
        return None;
    }
    let dot = phos::checker::check_program_for_editor_module_dot(&program, "buffer.phos")?;
    let spelling = format!("{}.{}", dot.module, dot.member);
    let full = super::outline::name_range(text, &spelling, dot.span)?;
    let colon = dot.span.col_start.checked_add(dot.module.len())?;
    let edit = super::outline::name_range(
        text,
        ".",
        Span::new(dot.span.line, colon, colon.checked_add(1)?),
    )?;
    let start = document::text_offset(text, (edit.0, edit.1))?;
    let end = document::text_offset(text, (edit.0, edit.2))?;
    if text.get(start..end)? != "." {
        return None;
    }
    let mut corrected = text.to_owned();
    corrected.replace_range(start..end, ":");
    let program = analysis::bounded_syntax(&corrected).ok()?;
    if !symbol_navigation_allowed(&program)
        || !program.tests.is_empty()
        || binding_count(&program, &dot.module) != 1
    {
        return None;
    }
    let paths = program
        .imports
        .iter()
        .map(|i| &i.path)
        .chain(program.from_imports.iter().map(|i| &i.path))
        .collect::<Vec<_>>();
    if paths.len() != observed.len()
        || !paths
            .iter()
            .zip(observed)
            .all(|(a, b)| same_import_path(a, b))
    {
        return None;
    }
    let facts = phos::checker::imported_call_sites(&program, "buffer.phos")?;
    let mut matching = facts.iter().filter(|fact| {
        fact.module.as_deref() == Some(dot.module.as_str())
            && fact.name == dot.member
            && fact.span == dot.span
    });
    let fact = matching.next()?;
    if matching.next().is_some() {
        return None;
    }
    super::outline::name_range(
        &corrected,
        &format!("{}:{}", dot.module, dot.member),
        fact.span,
    )?;
    let mut imports = program.imports.iter().enumerate().filter(|(_, i)| {
        i.local_name() == dot.module
            && i.path.relative_dots == 1
            && i.path.root.is_none()
            && i.path.segments.len() == 1
    });
    let (index, _) = imports.next()?;
    if imports.next().is_some() {
        return None;
    }
    let diagnostic = analysis::diagnostic(text, dot.span, 1, &dot.error.message);
    Some(DotSourceProof {
        index,
        name: dot.member,
        arity: fact.arity,
        full,
        edit,
        diagnostic,
    })
}

fn same_import_path(observed: &ModulePath, path: &ModulePath) -> bool {
    observed.span == path.span
        && observed.root == path.root
        && observed.relative_dots == path.relative_dots
        && observed.segments == path.segments
}

impl Roots {
    fn observed_nodes<'a>(&self, root: usize, docs: &'a Documents) -> Vec<Node<'a>> {
        docs.iter()
            .filter_map(|(uri, version, text)| {
                let (selected, path) = self.document_path(uri)?;
                (selected == root).then(|| Node {
                    editor: Some((uri, version)),
                    text,
                    path,
                    analysis: text.map(analysis::snapshot),
                    may_route_exports: text.is_none_or(|text| text.contains("include")),
                })
            })
            .collect()
    }

    fn graph_edges(&self, root: usize, nodes: &[Node<'_>]) -> Option<Vec<Vec<Edge>>> {
        let edge_count: usize = nodes
            .iter()
            .map(|node| node.analysis.as_ref().map_or(0, |a| a.imports.len()))
            .sum();
        if edge_count > MAX_EDGES {
            return None;
        }
        let mut open: BTreeMap<LogicalPath, Vec<usize>> = BTreeMap::new();
        for (index, node) in nodes.iter().enumerate() {
            open.entry(node.path.clone()).or_default().push(index);
        }
        Some(
            nodes
                .iter()
                .map(|node| {
                    node.analysis
                        .iter()
                        .flat_map(|analysis| &analysis.imports)
                        .map(|import| Edge {
                            span: import.span,
                            destination: destination(self, root, &node.path, import, &open, nodes),
                        })
                        .collect()
                })
                .collect(),
        )
    }

    fn ready_target(
        &self,
        root: usize,
        nodes: &[Node<'_>],
        source: usize,
        index: usize,
        require_source: bool,
    ) -> Option<usize> {
        let edges = self.graph_edges(root, nodes)?;
        let Destination::Open(target) = edges[source].get(index)?.destination else {
            return None;
        };
        if target == source {
            return None;
        }
        let reachable = reachability(&edges);
        let statuses = statuses(nodes, &edges, &reachable);
        if reachable[target][source]
            || statuses[target] != DependencyStatus::Parsed
            || (require_source && statuses[source] != DependencyStatus::Parsed)
        {
            return None;
        }
        Some(target)
    }

    /// Manual observed signature help only at an exact positional argument
    /// in an ordinary import-free or qualified call. No trigger or context guess.
    pub(super) fn signature_help(
        &self,
        docs: &Documents,
        uri: &str,
        position: (usize, usize),
    ) -> Option<String> {
        if !self.unique_document(docs, uri) {
            return None;
        }
        let root = self.root_for_uri(uri)?;
        let text = docs.view(uri)?.2?;
        document::text_offset(text, position)?;
        let nodes = self.observed_nodes(root, docs);
        let source = nodes
            .iter()
            .position(|node| node.editor.is_some_and(|(name, _)| name == uri))?;
        let source_analysis = nodes[source].analysis.as_ref()?;
        if source_analysis.status != analysis::Status::Parsed {
            return None;
        }
        if source_analysis.imports.is_empty() {
            let edges = self.graph_edges(root, &nodes)?;
            let reachable = reachability(&edges);
            if statuses(&nodes, &edges, &reachable)[source] != DependencyStatus::Parsed {
                return None;
            }
            let request = std::thread::scope(|scope| {
                std::thread::Builder::new()
                    .stack_size(32 * 1024 * 1024)
                    .spawn_scoped(scope, || local_call_request(text, position, true))
                    .ok()
                    .and_then(|thread| thread.join().ok())
                    .flatten()
            })?;
            return signature_help_response(&request.signature, request.active?);
        }
        let request = std::thread::scope(|scope| {
            std::thread::Builder::new()
                .stack_size(32 * 1024 * 1024)
                .spawn_scoped(scope, || {
                    imported_call_request_at(text, position, ImportedCallSelection::Argument)
                })
                .ok()
                .and_then(|thread| thread.join().ok())
                .flatten()
        })?;
        let active = request.active_argument?;
        if !request.qualified
            || !same_import_path(source_analysis.imports.get(request.index)?, &request.path)
        {
            return None;
        }
        let target = self.ready_target(root, &nodes, source, request.index, true)?;
        nodes[target].editor?;
        let target_text = nodes[target].text?;
        let signature = std::thread::scope(|scope| {
            std::thread::Builder::new()
                .stack_size(32 * 1024 * 1024)
                .spawn_scoped(scope, || {
                    observed_signature(target_text, &request.name, request.arity)
                })
                .ok()
                .and_then(|thread| thread.join().ok())
                .flatten()
        })?;
        signature_help_response(&signature, active)
    }

    pub(super) fn call_hover(
        &self,
        docs: &Documents,
        uri: &str,
        position: (usize, usize),
    ) -> Option<String> {
        if !self.unique_document(docs, uri) {
            return None;
        }
        let root = self.root_for_uri(uri)?;
        let text = docs.view(uri)?.2?;
        document::text_offset(text, position)?;
        let nodes = self.observed_nodes(root, docs);
        let source = nodes
            .iter()
            .position(|node| node.editor.is_some_and(|(name, _)| name == uri))?;
        let source_analysis = nodes[source].analysis.as_ref()?;
        if source_analysis.status != analysis::Status::Parsed {
            return None;
        }
        if source_analysis.imports.is_empty() {
            let edges = self.graph_edges(root, &nodes)?;
            let reachable = reachability(&edges);
            if statuses(&nodes, &edges, &reachable)[source] != DependencyStatus::Parsed {
                return None;
            }
            let (signature, range) = std::thread::scope(|scope| {
                std::thread::Builder::new()
                    .stack_size(32 * 1024 * 1024)
                    .spawn_scoped(scope, || local_call_signature(text, position))
                    .ok()
                    .and_then(|thread| thread.join().ok())
                    .flatten()
            })?;
            return Some(call_hover_response(&signature, range));
        }
        let request = std::thread::scope(|scope| {
            std::thread::Builder::new()
                .stack_size(32 * 1024 * 1024)
                .spawn_scoped(scope, || imported_call_request(text, position))
                .ok()
                .and_then(|thread| thread.join().ok())
                .flatten()
        })?;
        // Bare FROM-alias use-site hover is intentionally not claimed.
        if !request.qualified
            || !same_import_path(source_analysis.imports.get(request.index)?, &request.path)
        {
            return None;
        }
        let target = self.ready_target(root, &nodes, source, request.index, true)?;
        nodes[target].editor?;
        let target_text = nodes[target].text?;
        let signature = std::thread::scope(|scope| {
            std::thread::Builder::new()
                .stack_size(32 * 1024 * 1024)
                .spawn_scoped(scope, || {
                    observed_call_signature(target_text, &request.name, request.arity)
                })
                .ok()
                .and_then(|thread| thread.join().ok())
                .flatten()
        })?;
        Some(call_hover_response(&signature, request.range))
    }

    /// Complete only the exact existing final relative module-path token
    /// from coherent observed siblings or immediate package initializers.
    pub(super) fn module_completion(
        &self,
        docs: &Documents,
        uri: &str,
        position: (usize, usize),
    ) -> Option<String> {
        if !self.unique_document(docs, uri) {
            return None;
        }
        let root = self.root_for_uri(uri)?;
        let text = docs.view(uri)?.2?;
        document::text_offset(text, position)?;
        let nodes = self.observed_nodes(root, docs);
        let source = nodes
            .iter()
            .position(|node| node.editor.is_some_and(|(name, _)| name == uri))?;
        let source_analysis = nodes[source].analysis.as_ref()?;
        if source_analysis.status != analysis::Status::Parsed {
            return None;
        }
        let mut matched = source_analysis.imports.iter().filter_map(|path| {
            completion::module_range(text, path, position).map(|range| (path, range))
        });
        let (import, range) = matched.next()?;
        if matched.next().is_some() || !completion::binding_ready(text, Some(import)) {
            return None;
        }
        let (prefix, segments) = import.segments.split_last()?;
        let base_len = nodes[source].path.len().checked_sub(import.relative_dots)?;
        if base_len < self.paths[root].len()
            || self.root_for_path(&nodes[source].path[..base_len]) != Some(root)
        {
            return None;
        }
        let mut parent = nodes[source].path[..base_len].to_vec();
        parent.extend(segments.iter().cloned());
        if self.root_for_path(&parent) != Some(root) {
            return None;
        }
        let leaves: BTreeSet<_> = nodes
            .iter()
            .filter_map(|node| completion::module_leaf(&node.path, &parent))
            .filter(|leaf| {
                leaf != prefix && leaf.starts_with(prefix) && completion::valid_leaf(leaf)
            })
            .collect();
        let edges = self.graph_edges(root, &nodes)?;
        let reachable = reachability(&edges);
        let statuses = statuses(&nodes, &edges, &reachable);
        let mut open = BTreeMap::<LogicalPath, Vec<usize>>::new();
        for (index, node) in nodes.iter().enumerate() {
            open.entry(node.path.clone()).or_default().push(index);
        }
        // The unresolved source prefix itself is not a dependency failure
        // for completion. Each proposed replacement must lead to a ready
        // graph that cannot reach the source, preserving the cycle rule.
        let mut local_ready = vec![None; nodes.len()];
        let mut names = BTreeSet::new();
        for leaf in leaves {
            let mut candidate = import.clone();
            *candidate.segments.last_mut()? = leaf.clone();
            let Destination::Open(target) =
                destination(self, root, &nodes[source].path, &candidate, &open, &nodes)
            else {
                continue;
            };
            if target == source
                || reachable[target][source]
                || statuses[target] != DependencyStatus::Parsed
            {
                continue;
            }
            let ready = (0..nodes.len())
                .filter(|&i| i == target || reachable[target][i])
                .all(|i| {
                    *local_ready[i].get_or_insert_with(|| {
                        nodes[i]
                            .text
                            .is_some_and(|text| completion::binding_ready(text, None))
                    })
                });
            if ready {
                names.insert(leaf);
            }
        }
        completion::items(&names, range, 9)
    }

    /// Complete only the member at the exact end of a parsed ordinary
    /// qualified call, using its current checker fact and observed provider.
    pub(super) fn qualified_call_completion(
        &self,
        docs: &Documents,
        uri: &str,
        position: (usize, usize),
    ) -> Option<String> {
        if !self.unique_document(docs, uri) {
            return None;
        }
        let root = self.root_for_uri(uri)?;
        let text = docs.view(uri)?.2?;
        document::text_offset(text, position)?;
        let nodes = self.observed_nodes(root, docs);
        let source = nodes
            .iter()
            .position(|node| node.editor.is_some_and(|(name, _)| name == uri))?;
        let request = std::thread::scope(|scope| {
            std::thread::Builder::new()
                .stack_size(32 * 1024 * 1024)
                .spawn_scoped(scope, || {
                    imported_call_request_at(text, position, ImportedCallSelection::Completion)
                })
                .ok()
                .and_then(|thread| thread.join().ok())
                .flatten()
        })?;
        let source_analysis = nodes[source].analysis.as_ref()?;
        if !request.qualified
            || source_analysis.status != analysis::Status::Parsed
            || !same_import_path(source_analysis.imports.get(request.index)?, &request.path)
        {
            return None;
        }
        let target = self.ready_target(root, &nodes, source, request.index, true)?;
        let edges = self.graph_edges(root, &nodes)?;
        let reachable = reachability(&edges);
        // Unlike the diagnostic graph's syntax-only imported snapshots,
        // verify known local binding errors throughout the observed source
        // dependency graph before returning suggestions.
        if !(0..nodes.len())
            .filter(|&i| i == source || reachable[source][i])
            .all(|i| {
                nodes[i]
                    .text
                    .is_some_and(|text| completion::binding_ready(text, None))
            })
        {
            return None;
        }
        let target_text = nodes[target].text?;
        let names = std::thread::scope(|scope| {
            std::thread::Builder::new()
                .stack_size(32 * 1024 * 1024)
                .spawn_scoped(scope, || {
                    qualified_completion_names(target_text, &request.name, request.arity)
                })
                .ok()
                .and_then(|thread| thread.join().ok())
                .flatten()
        })?;
        completion::items(&names, request.range, 3)
    }

    /// A separate opt-in checker pass proves ordinary whole bare call
    /// prefixes and their active lexical shadows, only in this buffer.
    pub(super) fn bare_call_completion(
        &self,
        docs: &Documents,
        uri: &str,
        position: (usize, usize),
    ) -> Option<String> {
        if !self.unique_document(docs, uri) {
            return None;
        }
        let text = docs.view(uri)?.2?;
        document::text_offset(text, position)?;
        std::thread::scope(|scope| {
            std::thread::Builder::new()
                .stack_size(32 * 1024 * 1024)
                .spawn_scoped(scope, || bare_call_completion(text, position))
                .ok()
                .and_then(|thread| thread.join().ok())
                .flatten()
        })
    }

    /// Complete whole ordinary values only from exact current local
    /// declaration facts; the normal compiler and other editor collectors
    /// never enable this completion-specific pass.
    pub(super) fn local_value_completion(
        &self,
        docs: &Documents,
        uri: &str,
        position: (usize, usize),
    ) -> Option<String> {
        if !self.unique_document(docs, uri) {
            return None;
        }
        let text = docs.view(uri)?.2?;
        document::text_offset(text, position)?;
        std::thread::scope(|scope| {
            std::thread::Builder::new()
                .stack_size(32 * 1024 * 1024)
                .spawn_scoped(scope, || local_value_completion(text, position))
                .ok()
                .and_then(|thread| thread.join().ok())
                .flatten()
        })
    }

    /// Relative import token navigation is intentionally independent of the
    /// supplied diagnostic corpus. Only an exact coherent observed target
    /// with a ready observed dependency graph can be returned.
    pub(super) fn module_definition(
        &self,
        docs: &Documents,
        uri: &str,
        position: (usize, usize),
    ) -> Option<String> {
        if !self.unique_document(docs, uri) {
            return None;
        }
        let root = self.root_for_uri(uri)?;
        let text = docs.view(uri)?.2?;
        document::text_offset(text, position)?;
        let nodes = self.observed_nodes(root, docs);
        let source = nodes
            .iter()
            .position(|node| node.editor.is_some_and(|(name, _)| name == uri))?;
        let source_analysis = nodes[source].analysis.as_ref()?;
        if source_analysis.status != analysis::Status::Parsed {
            return None;
        }
        let mut selected = None;
        for (index, import) in source_analysis.imports.iter().enumerate() {
            if import.root.is_some() || import.relative_dots == 0 {
                continue;
            }
            let spelling = import.display_str();
            let Some((row, start, end)) = super::outline::name_range(text, &spelling, import.span)
            else {
                continue;
            };
            if row == position.0
                && (start..end).contains(&position.1)
                && selected.replace(index).is_some()
            {
                return None;
            }
        }
        // Imported member names are selected only after exact parsing of
        // the original source token. Reprove the AST's path/index identity
        // against the same snapshot used for graph construction.
        let (index, member) = if let Some(index) = selected {
            (index, None)
        } else {
            let (index, path, name, arity) = std::thread::scope(|scope| {
                std::thread::Builder::new()
                    .stack_size(32 * 1024 * 1024)
                    .spawn_scoped(scope, || {
                        imported_symbol_request(text, position)
                            .map(|(index, path, name)| (index, path, name, None))
                            .or_else(|| {
                                imported_call_request(text, position).map(|request| {
                                    (
                                        request.index,
                                        request.path,
                                        request.name,
                                        Some(request.arity),
                                    )
                                })
                            })
                    })
                    .ok()
                    .and_then(|thread| thread.join().ok())
                    .flatten()
            })?;
            let observed = source_analysis.imports.get(index)?;
            if !same_import_path(observed, &path) {
                return None;
            }
            (index, Some((name, arity)))
        };
        // Path definitions retain the exception for unrelated pending
        // source dependencies; symbol/call use requires the full source graph.
        let target = self.ready_target(root, &nodes, source, index, member.is_some())?;
        let (target_uri, _) = nodes[target].editor?;
        if let Some((name, arity)) = member {
            let target_text = nodes[target].text?;
            let (row, start, end) = std::thread::scope(|scope| {
                std::thread::Builder::new()
                    .stack_size(32 * 1024 * 1024)
                    .spawn_scoped(scope, || direct_symbol_range(target_text, &name, arity))
                    .ok()
                    .and_then(|thread| thread.join().ok())
                    .flatten()
            })?;
            return Some(format!(
                r#"{{"uri":{},"range":{{"start":{{"line":{row},"character":{start}}},"end":{{"line":{row},"character":{end}}}}}}}"#,
                super::quote(target_uri)
            ));
        }
        Some(format!(
            r#"{{"uri":{},"range":{{"start":{{"line":0,"character":0}},"end":{{"line":0,"character":0}}}}}}"#,
            super::quote(target_uri)
        ))
    }

    fn proved_module_dot(
        &self,
        nodes: &[Node<'_>],
        edges: &[Vec<Edge>],
        reachable: &[Vec<bool>],
        statuses: &[DependencyStatus],
        source: usize,
        local_ready: &mut [Option<bool>],
    ) -> Option<DotSourceProof> {
        let node = nodes.get(source)?;
        node.editor?;
        let text = node.text?;
        let analysis = node.analysis.as_ref()?;
        if statuses[source] != DependencyStatus::Parsed
            || analysis.imports.is_empty()
            || nodes.iter().filter(|other| other.path == node.path).count() != 1
        {
            return None;
        }
        let proof = std::thread::scope(|scope| {
            std::thread::Builder::new()
                .stack_size(32 * 1024 * 1024)
                .spawn_scoped(scope, || dot_source_proof(text, &analysis.imports))
                .ok()
                .and_then(|thread| thread.join().ok())
                .flatten()
        })?;
        let Destination::Open(target) = edges[source].get(proof.index)?.destination else {
            return None;
        };
        if target == source
            || reachable[target][source]
            || statuses[target] != DependencyStatus::Parsed
        {
            return None;
        }
        let target_node = nodes.get(target)?;
        target_node.editor?;
        let target_text = target_node.text?;
        if !(0..nodes.len())
            .filter(|&i| i != source && reachable[source][i])
            .all(|i| {
                *local_ready[i].get_or_insert_with(|| {
                    nodes[i].editor.is_some()
                        && nodes[i]
                            .text
                            .is_some_and(|text| completion::binding_ready(text, None))
                })
            })
        {
            return None;
        }
        std::thread::scope(|scope| {
            std::thread::Builder::new()
                .stack_size(32 * 1024 * 1024)
                .spawn_scoped(scope, || {
                    direct_symbol_range(target_text, &proof.name, Some(proof.arity))
                })
                .ok()
                .and_then(|thread| thread.join().ok())
                .flatten()
        })?;
        Some(proof)
    }

    pub(super) fn module_dot_action(
        &self,
        docs: &Documents,
        request: &code_action::Request<'_>,
    ) -> Option<String> {
        if !self.unique_document(docs, request.uri) {
            return None;
        }
        let root = self.root_for_uri(request.uri)?;
        let (_, version, text) = docs.view(request.uri)?;
        let text = text?;
        let nodes = self.observed_nodes(root, docs);
        let source = nodes
            .iter()
            .position(|node| node.editor.is_some_and(|(uri, _)| uri == request.uri))?;
        let edges = self.graph_edges(root, &nodes)?;
        let reachable = reachability(&edges);
        let statuses = statuses(&nodes, &edges, &reachable);
        let proof = self.proved_module_dot(
            &nodes,
            &edges,
            &reachable,
            &statuses,
            source,
            &mut vec![None; nodes.len()],
        )?;
        code_action::action(
            request,
            text,
            version,
            proof.full,
            proof.edit,
            &proof.diagnostic,
        )
    }

    pub(super) fn analyze_root<'a>(
        &self,
        root: usize,
        docs: &'a Documents,
    ) -> Vec<Publication<'a>> {
        // The live server intentionally acquires no unopened source.
        self.analyze_root_with_corpus(root, docs, &[])
    }

    fn analyze_root_with_corpus<'a>(
        &self,
        root: usize,
        docs: &'a Documents,
        corpus: &[CorpusSource<'a>],
    ) -> Vec<Publication<'a>> {
        let mut nodes = self.observed_nodes(root, docs);
        // Keep all-or-none admission, even if some offered paths would
        // later be filtered. Every observed editor identity (including
        // unavailable aliases) wins over supplied snapshots. Distinct
        // supplied aliases remain distinct candidates, never coalesced.
        let observed = nodes.len();
        if corpus.len() <= document::MAX_DOCS.saturating_sub(observed) {
            for source in corpus {
                let Some((selected, path)) = self.document_path(source.uri) else {
                    continue;
                };
                if selected != root || nodes[..observed].iter().any(|node| node.path == path) {
                    continue;
                }
                let text = document::valid(source.text).then_some(source.text);
                nodes.push(Node {
                    editor: None,
                    text,
                    path,
                    analysis: text.map(analysis::snapshot),
                    may_route_exports: text.is_none_or(|text| text.contains("include")),
                });
            }
        }
        let supplied = nodes.len() != observed;
        let Some(edges) = self.graph_edges(root, &nodes) else {
            return nodes
                .into_iter()
                .filter_map(|node| {
                    let (uri, version) = node.editor?;
                    let mut diagnostics = node.analysis.map_or_else(Vec::new, |a| a.diagnostics);
                    if let Some(text) = node.text {
                        diagnostics.push(analysis::diagnostic(
                            text,
                            Span::point(1, 1),
                            3,
                            "Vorläufige Abhängigkeitsanalyse wegen Graphumfang begrenzt",
                        ));
                    }
                    Some(Publication {
                        uri,
                        version,
                        diagnostics,
                    })
                })
                .collect();
        };
        let reachable = reachability(&edges);
        let statuses = statuses(&nodes, &edges, &reachable);
        let from_corpus: Vec<_> = nodes.iter().map(|node| node.editor.is_none()).collect();
        let mut local_ready = vec![None; nodes.len()];
        let mut dot_diagnostics: Vec<_> = (0..nodes.len())
            .map(|source| {
                if supplied || !corpus.is_empty() {
                    return None;
                }
                self.proved_module_dot(
                    &nodes,
                    &edges,
                    &reachable,
                    &statuses,
                    source,
                    &mut local_ready,
                )
                .map(|proof| proof.diagnostic)
            })
            .collect();
        nodes
            .into_iter()
            .zip(edges)
            .enumerate()
            .filter_map(|(from, (node, list))| {
                let (uri, version) = node.editor?;
                let mut diagnostics = node.analysis.map_or_else(Vec::new, |a| a.diagnostics);
                if let Some(diagnostic) = dot_diagnostics[from].take() {
                    diagnostics.push(diagnostic);
                }
                if let Some(text) = node.text {
                    let mut emitted = 0;
                    for edge in list {
                        if let Some((severity, message)) = import_message(
                            from,
                            edge.destination,
                            &reachable,
                            &statuses,
                            &from_corpus,
                            supplied,
                        ) {
                            if emitted == MAX_GRAPH_DIAGNOSTICS {
                                diagnostics.push(analysis::diagnostic(
                                    text,
                                    Span::point(1, 1),
                                    3,
                                    "Weitere vorläufige Abhängigkeitsdiagnosen begrenzt",
                                ));
                                break;
                            }
                            diagnostics
                                .push(analysis::diagnostic(text, edge.span, severity, message));
                            emitted += 1;
                        }
                    }
                }
                Some(Publication {
                    uri,
                    version,
                    diagnostics,
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use phos::json_mini::parse_json_strict;

    #[test]
    fn module_dot_source_proof_requires_actual_first_strict_error_and_corrected_call() {
        let text = "import .leaf as local\r\ndef use_it(item Int) -> Int:\r\n    return local.helper(item)\r\n";
        let program = analysis::bounded_syntax(text).ok().unwrap();
        let error = phos::checker::check_program(&program, "buffer.phos").unwrap_err();
        let dot =
            phos::checker::check_program_for_editor_module_dot(&program, "buffer.phos").unwrap();
        assert_eq!(error.span, dot.error.span);
        assert_eq!(error.message, dot.error.message);
        assert_eq!(error.hint, dot.error.hint);
        let imports = analysis::snapshot(text).imports;
        let proof = dot_source_proof(text, &imports).unwrap();
        assert_eq!(proof.full, (2, 11, 23));
        assert_eq!(proof.edit, (2, 16, 17));
        let statement =
            "import .leaf as local\r\ndef use_it(item Int):\r\n    local.helper(item)\r\n";
        let proof = dot_source_proof(statement, &analysis::snapshot(statement).imports).unwrap();
        assert_eq!(proof.full, (2, 4, 16));
        assert_eq!(proof.edit, (2, 9, 10));
        let fixed = text.replace("local.helper", "local:helper");
        let program = analysis::bounded_syntax(&fixed).ok().unwrap();
        assert!(phos::checker::check_program(&program, "buffer.phos").is_ok());
        assert!(
            phos::checker::check_program_for_editor_module_dot(&program, "buffer.phos").is_none()
        );
        for bad in [
            "import .leaf as local\ndef use_it(item Int) -> Int:\n    value := 1\n    value := 2\n    return local.helper(item)\n",
            "import .leaf as local\ndef use_it(item Int) -> Int:\n    return local.helper\n",
            "import .leaf as local\ndef use_it(local Int) -> Int:\n    return local.helper(local)\n",
        ] {
            assert!(
                dot_source_proof(bad, &analysis::snapshot(bad).imports).is_none(),
                "{bad}"
            );
        }
    }

    #[test]
    fn exact_active_argument_uses_parser_spans_and_utf16() {
        let text = "import .leaf as local\r\ndef use_it(item Int) -> Int:\r\n    return local:helper(\"😀\", item)\r\n";
        let program = analysis::bounded_syntax(text).ok().unwrap();
        let facts = phos::checker::imported_call_sites(&program, "buffer.phos").unwrap();
        assert_eq!(facts.len(), 1);
        let fact = &facts[0];
        for (column, expected) in [
            (23, None),
            (24, Some(0)),
            (25, Some(0)),
            (26, None),
            (27, Some(0)),
            (28, None),
            (29, None),
            (30, Some(1)),
            (33, Some(1)),
            (34, None),
            (35, None),
        ] {
            assert_eq!(
                active_positional_argument(text, (2, column), fact),
                expected,
                "{column}"
            );
        }
        let mut bad = fact.clone();
        bad.argument_spans[0].col_start = 0;
        assert!(active_positional_argument(text, (2, 24), &bad).is_none());
        let mut bad = fact.clone();
        bad.call_span.col_end = fact.span.col_end;
        assert!(active_positional_argument(text, (2, 24), &bad).is_none());
        assert!(active_positional_argument(text, (1, 24), fact).is_none());
    }

    #[test]
    fn observed_signature_requires_complete_exact_scalar_header() {
        for (text, arity, expected) in [
            (
                "def helper(item Int, flag Bool) -> Int:\n    return item\n",
                2,
                "def helper(item Int, flag Bool) -> Int",
            ),
            (
                "def helper( item Int ) -> Int: # note\n    return item\n",
                1,
                "def helper(item Int) -> Int",
            ),
            (
                "def helper() -> Int:\n    return 1\n",
                0,
                "def helper() -> Int",
            ),
        ] {
            assert_eq!(
                observed_call_signature(text, "helper", arity).as_deref(),
                Some(expected)
            );
        }
        for text in [
            "def helper(\n    item Int\n) -> Int:\n    return item\n",
            "def helper(item Int!read) -> Int:\n    return item\n",
            "def helper(item Int):\n    print(item)\n",
            "def helper(item List[Int]) -> Int:\n    return len(item)\n",
        ] {
            assert!(observed_call_signature(text, "helper", 1).is_none());
        }
    }

    #[test]
    fn explicit_root_uri_fallback_and_folder_limit() {
        let base = parse_json_strict(r#"{"rootUri":"file:///work"}"#).unwrap();
        assert_eq!(
            Roots::from_initialize(&base).root_for_uri("file:///work/a.phos"),
            Some(0)
        );
        let empty =
            parse_json_strict(r#"{"rootUri":"file:///work","workspaceFolders":[]}"#).unwrap();
        assert_eq!(
            Roots::from_initialize(&empty).root_for_uri("file:///work/a.phos"),
            None
        );
        let too_many = JsonValue::Array((0..129).map(|_| JsonValue::Null).collect());
        let params = JsonValue::Object(std::collections::HashMap::from([
            ("rootUri".into(), JsonValue::Str("file:///work".into())),
            ("workspaceFolders".into(), too_many),
        ]));
        assert_eq!(
            Roots::from_initialize(&params).root_for_uri("file:///work/a.phos"),
            None
        );
    }

    #[test]
    fn workspace_root_uri_accepts_one_trailing_separator() {
        for params in [
            r#"{"rootUri":"file:///work/"}"#,
            r#"{"workspaceFolders":[{"uri":"file:///work/"}]}"#,
            r#"{"workspaceFolders":[{"uri":"file:///work"},{"uri":"file:///work/"}]}"#,
        ] {
            let roots = Roots::from_initialize(&parse_json_strict(params).unwrap());
            assert_eq!(roots.paths.len(), 1, "{params}");
            assert_eq!(roots.root_for_uri("file:///work/a.phos"), Some(0));
            assert_eq!(roots.root_for_uri("file:///work/a.phos/"), None);
            assert_eq!(roots.root_for_uri("file:///work2/a.phos"), None);
        }
        for root in [
            "file:////",
            "file:///work//",
            "file:///work//nested/",
            "file:///work/%2f/",
            "file:///work/../",
        ] {
            let params = parse_json_strict(&format!(r#"{{"rootUri":"{root}"}}"#)).unwrap();
            assert!(!Roots::from_initialize(&params).has_roots(), "{root}");
        }
        let fs_root =
            Roots::from_initialize(&parse_json_strict(r#"{"rootUri":"file:///"}"#).unwrap());
        assert_eq!(fs_root.root_for_uri("file:///work/a.phos"), Some(0));
    }

    #[test]
    fn bounded_uri_identity_and_component_roots() {
        let params = parse_json_strict(r#"{"workspaceFolders":[{"uri":"file:///work"},{"uri":"file:///work/nested"},{"uri":"file:///work/%6eested"},{"uri":"file:///work2"}]}"#).unwrap();
        let roots = Roots::from_initialize(&params);
        assert_eq!(roots.paths.len(), 3);
        assert_eq!(
            roots.root_for_uri("file:///work/a.phos"),
            roots.root_for_uri("file:///work/%61.phos")
        );
        assert_ne!(
            roots.root_for_uri("file:///work/a.phos"),
            roots.root_for_uri("file:///work/nested/a.phos")
        );
        assert_ne!(
            roots.root_for_uri("file:///work/a.phos"),
            roots.root_for_uri("file:///work2/a.phos")
        );
        for uri in [
            "file:///workable/a.phos",
            "file://host/work/a.phos",
            "file:///work//a.phos",
            "file:///work/%2f.phos",
            "file:///work/%5c.phos",
            "file:///work/%00.phos",
            "file:///work/%2e%2e/a.phos",
            "file:///work/a.phos?x",
            "file:///work/a.phos#x",
            "file:///work/%ff.phos",
            "file:///C:/work/a.phos",
        ] {
            assert_eq!(roots.root_for_uri(uri), None, "{uri}");
        }
    }
}

#[cfg(test)]
mod corpus_tests {
    use super::super::quote;
    use super::*;
    use phos::json_mini::parse_json_strict;

    const A: &str = "file:///project/a.phos";
    const B: &str = "file:///project/b.phos";
    const C: &str = "file:///project/c.phos";
    const VALID_B: &str = "import .c\ndef helper() -> Int:\n    return 17\n";
    const VALID_C: &str = "def leaf() -> Int:\n    return 42\n";
    const INVALID: &str = "def editing(\n";

    fn roots() -> Roots {
        Roots::from_initialize(&parse_json_strict(r#"{"workspaceFolders":[{"uri":"file:///project"},{"uri":"file:///project/nested"},{"uri":"file:///other"}]}"#).unwrap())
    }

    fn opened(docs: &mut Documents, uri: &str, version: u32, text: &str) {
        let params = parse_json_strict(&format!(
            r#"{{"textDocument":{{"uri":{},"version":{version},"text":{}}}}}"#,
            quote(uri),
            quote(text)
        ))
        .unwrap();
        assert!(docs.open(&params).is_some());
    }

    fn changed(docs: &mut Documents, uri: &str, version: u32, edits: &str) {
        let params = parse_json_strict(&format!(
            r#"{{"textDocument":{{"uri":{},"version":{version}}},"contentChanges":{edits}}}"#,
            quote(uri)
        ))
        .unwrap();
        assert!(docs.change(&params).is_some());
    }

    fn closed(docs: &mut Documents, uri: &str) {
        let params =
            parse_json_strict(&format!(r#"{{"textDocument":{{"uri":{}}}}}"#, quote(uri))).unwrap();
        assert!(docs.close(&params).is_some());
    }

    fn diagnostic_for<'a>(
        publications: &'a [Publication<'a>],
        uri: &str,
        version: i32,
    ) -> Vec<i32> {
        let found: Vec<_> = publications
            .iter()
            .filter(|publication| publication.uri == uri)
            .collect();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].version, version);
        found[0]
            .diagnostics
            .iter()
            .map(|entry| {
                let item = parse_json_strict(entry).unwrap();
                document::integer(item.get("severity").unwrap()).unwrap()
            })
            .filter(|severity| *severity != 2)
            .collect()
    }

    #[test]
    fn supplied_transitive_sources_are_never_published_or_preferred_to_editor_versions() {
        let roots = roots();
        let root = roots.root_for_uri(A).unwrap();
        let mut docs = Documents::default();
        opened(&mut docs, A, 11, "import .b\ndef main():\n    print(0)\n");
        let valid = [
            CorpusSource {
                uri: B,
                text: VALID_B,
            },
            CorpusSource {
                uri: C,
                text: VALID_C,
            },
        ];
        let invalid = [
            CorpusSource {
                uri: B,
                text: VALID_B,
            },
            CorpusSource {
                uri: C,
                text: INVALID,
            },
        ];
        let original = roots.analyze_root(root, &docs);
        assert_eq!(diagnostic_for(&original, A, 11), vec![3]);
        assert!(original[0].diagnostics[0].contains("Textpuffer geöffnet"));
        let checked = roots.analyze_root_with_corpus(root, &docs, &valid);
        assert_eq!(checked.len(), 1);
        assert!(diagnostic_for(&checked, A, 11).is_empty());
        let checked = roots.analyze_root_with_corpus(root, &docs, &invalid);
        assert_eq!(checked.len(), 1);
        assert_eq!(diagnostic_for(&checked, A, 11), vec![1]);
        // Alternate spelling is still an observed decoded identity. Its
        // current coherent/unavailable editor version must always win.
        let alias = "file:///project/%63.phos";
        opened(&mut docs, alias, 23, VALID_C);
        let checked = roots.analyze_root_with_corpus(root, &docs, &invalid);
        assert_eq!(checked.len(), 2);
        assert!(diagnostic_for(&checked, A, 11).is_empty());
        assert!(diagnostic_for(&checked, alias, 23).is_empty());
        changed(
            &mut docs,
            alias,
            24,
            &format!(r#"[{{"text":{}}}]"#, quote(INVALID)),
        );
        let checked = roots.analyze_root_with_corpus(root, &docs, &valid);
        assert_eq!(diagnostic_for(&checked, A, 11), vec![1]);
        assert_eq!(diagnostic_for(&checked, alias, 24), vec![1]);
        changed(&mut docs, alias, 25, "[]");
        let checked = roots.analyze_root_with_corpus(root, &docs, &valid);
        assert_eq!(diagnostic_for(&checked, A, 11), vec![3]);
        assert!(diagnostic_for(&checked, alias, 25).is_empty());
        closed(&mut docs, alias);
        let checked = roots.analyze_root_with_corpus(root, &docs, &valid);
        assert_eq!(checked.len(), 1);
        assert!(diagnostic_for(&checked, A, 11).is_empty());
        assert_eq!(docs.iter().count(), 1);
        assert_eq!(
            diagnostic_for(&roots.analyze_root(root, &docs), A, 11),
            vec![3]
        );
    }

    #[test]
    fn supplied_cycle_and_graph_limit_publish_only_observed_editor() {
        let roots = roots();
        let root = roots.root_for_uri(A).unwrap();
        let mut docs = Documents::default();
        opened(&mut docs, A, 11, "import .b\ndef main():\n    print(0)\n");
        let cycle = [CorpusSource {
            uri: B,
            text: "import .a\ndef helper():\n    print(1)\n",
        }];
        let checked = roots.analyze_root_with_corpus(root, &docs, &cycle);
        assert_eq!(checked.len(), 1);
        assert_eq!(diagnostic_for(&checked, A, 11), vec![1]);
        assert!(checked[0].diagnostics[0].contains("Zyklischer Import"));

        let paths: Vec<_> = (0..document::MAX_DOCS - 1)
            .map(|n| format!("file:///project/note{n}.phos"))
            .collect();
        let text = (0..9)
            .map(|n| format!("import .leaf{n}\n"))
            .collect::<String>();
        let corpus: Vec<_> = paths
            .iter()
            .map(|uri| CorpusSource { uri, text: &text })
            .collect();
        let checked = roots.analyze_root_with_corpus(root, &docs, &corpus);
        assert_eq!(checked.len(), 1);
        assert_eq!(diagnostic_for(&checked, A, 11), vec![3]);
        assert!(checked[0].diagnostics[0].contains("Graphumfang"));
        assert_eq!(docs.iter().count(), 1);
    }

    #[test]
    fn supplied_sources_count_identity_root_and_text_limits_are_conservative() {
        let roots = roots();
        let root = roots.root_for_uri(A).unwrap();
        let mut docs = Documents::default();
        opened(&mut docs, A, 11, "import .b\ndef main():\n    print(0)\n");
        for alternatives in [
            [B, B],
            [B, "file:///project/%62.phos"],
            [B, "file:///project/b/__init__.phos"],
        ] {
            let corpus = alternatives.map(|uri| CorpusSource { uri, text: VALID_C });
            let checked = roots.analyze_root_with_corpus(root, &docs, &corpus);
            assert_eq!(checked.len(), 1);
            assert_eq!(diagnostic_for(&checked, A, 11), vec![1]);
            assert!(checked[0].diagnostics[0].contains("beobachtete Abhängigkeit"));
        }
        let large = "# note\n".repeat(document::MAX_TEXT);
        for text in [large.as_str(), "def bad():\r    print(0)"] {
            let checked =
                roots.analyze_root_with_corpus(root, &docs, &[CorpusSource { uri: B, text }]);
            assert_eq!(diagnostic_for(&checked, A, 11), vec![3]);
        }
        for uri in [
            "file:///project/nested/b.phos",
            "file:///other/b.phos",
            "file:///project/%2e%2e/b.phos",
            "file:///project/b.txt",
        ] {
            let checked =
                roots.analyze_root_with_corpus(root, &docs, &[CorpusSource { uri, text: VALID_C }]);
            assert_eq!(diagnostic_for(&checked, A, 11), vec![3]);
        }
        let paths: Vec<_> = (0..document::MAX_DOCS - 1)
            .map(|n| format!("file:///project/note{n}.phos"))
            .collect();
        let mut corpus = vec![CorpusSource {
            uri: B,
            text: VALID_C,
        }];
        for uri in &paths[..paths.len() - 1] {
            corpus.push(CorpusSource { uri, text: VALID_C });
        }
        assert_eq!(corpus.len() + docs.iter().count(), document::MAX_DOCS);
        let checked = roots.analyze_root_with_corpus(root, &docs, &corpus);
        assert_eq!(checked.len(), 1);
        assert!(diagnostic_for(&checked, A, 11).is_empty());
        corpus.push(CorpusSource {
            uri: paths.last().unwrap(),
            text: VALID_C,
        });
        let checked = roots.analyze_root_with_corpus(root, &docs, &corpus);
        assert_eq!(diagnostic_for(&checked, A, 11), vec![3]);
        assert!(checked[0].diagnostics[0].contains("Textpuffer geöffnet"));
        // Over-budget even if excess entries are invalid/outside: no admission.
        let too_many = (0..document::MAX_DOCS)
            .map(|_| CorpusSource {
                uri: "file:///other/no.phos",
                text: VALID_C,
            })
            .collect::<Vec<_>>();
        let checked = roots.analyze_root_with_corpus(root, &docs, &too_many);
        assert_eq!(diagnostic_for(&checked, A, 11), vec![3]);
    }
}
