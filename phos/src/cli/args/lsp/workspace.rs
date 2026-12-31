//! Bounded logical graph of observed editor buffers. Never use filesystem
//! path resolution, metadata, project manifests or a compiler backend here.
use super::{analysis, document::Documents};
use phos::{
    ast::ModulePath,
    json_mini::JsonValue,
    source::{INIT_FILE, ModuleCandidate, choose_module_candidate},
    span::Span,
};
use std::collections::BTreeMap;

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
        let mut paths: Vec<_> = uris.into_iter().filter_map(logical_path).collect();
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
    uri: &'a str,
    version: i32,
    text: Option<&'a str>,
    path: LogicalPath,
    analysis: Option<analysis::Snapshot>,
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
    let mut stem = source[..base_len].to_vec();
    stem.extend(import.segments.iter().cloned());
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
) -> Option<(usize, &'static str)> {
    match destination {
        Destination::Unsupported => None,
        Destination::Unopened => Some((
            3,
            "Abhängigkeit noch nicht als Textpuffer geöffnet (vorläufig)",
        )),
        Destination::Ambiguous => Some((
            1,
            "Mehrdeutige geöffnete Abhängigkeit (Datei, Ordnermodul oder URI-Alias)",
        )),
        Destination::EscapesRoot => Some((
            1,
            "Relativer Import verlässt die gewählte logische Projektwurzel",
        )),
        Destination::Open(to) if reachable[to][from] => {
            Some((1, "Zyklischer Import zwischen geöffneten Textpuffern"))
        }
        Destination::Open(to) => match statuses[to] {
            DependencyStatus::Parsed => None,
            DependencyStatus::Pending => Some((
                3,
                "Geöffnete Abhängigkeit noch nicht vollständig analysierbar (vorläufig)",
            )),
            DependencyStatus::Error => Some((
                1,
                "Geöffnete Abhängigkeit enthält vorläufig erkannte Fehler",
            )),
        },
    }
}

pub(super) struct Publication<'a> {
    pub uri: &'a str,
    pub version: i32,
    pub diagnostics: Vec<String>,
}

impl Roots {
    pub(super) fn analyze_root<'a>(
        &self,
        root: usize,
        docs: &'a Documents,
    ) -> Vec<Publication<'a>> {
        let nodes: Vec<_> = docs
            .iter()
            .filter_map(|(uri, version, text)| {
                let (selected, path) = self.document_path(uri)?;
                (selected == root).then(|| Node {
                    uri,
                    version,
                    text,
                    path,
                    analysis: text.map(analysis::snapshot),
                })
            })
            .collect();
        let edge_count: usize = nodes
            .iter()
            .map(|node| node.analysis.as_ref().map_or(0, |a| a.imports.len()))
            .sum();
        if edge_count > MAX_EDGES {
            return nodes
                .into_iter()
                .map(|node| {
                    let mut diagnostics = node.analysis.map_or_else(Vec::new, |a| a.diagnostics);
                    if let Some(text) = node.text {
                        diagnostics.push(analysis::diagnostic(
                            text,
                            Span::point(1, 1),
                            3,
                            "Vorläufige Abhängigkeitsanalyse wegen Graphumfang begrenzt",
                        ));
                    }
                    Publication {
                        uri: node.uri,
                        version: node.version,
                        diagnostics,
                    }
                })
                .collect();
        }
        let mut open: BTreeMap<LogicalPath, Vec<usize>> = BTreeMap::new();
        for (index, node) in nodes.iter().enumerate() {
            open.entry(node.path.clone()).or_default().push(index);
        }
        let edges: Vec<Vec<Edge>> = nodes
            .iter()
            .map(|node| {
                node.analysis
                    .iter()
                    .flat_map(|analysis| &analysis.imports)
                    .map(|import| Edge {
                        span: import.span,
                        destination: destination(self, root, &node.path, import, &open),
                    })
                    .collect()
            })
            .collect();
        let reachable = reachability(&edges);
        let statuses = statuses(&nodes, &edges, &reachable);
        nodes
            .into_iter()
            .zip(edges)
            .enumerate()
            .map(|(from, (node, list))| {
                let mut diagnostics = node.analysis.map_or_else(Vec::new, |a| a.diagnostics);
                if let Some(text) = node.text {
                    let mut emitted = 0;
                    for edge in list {
                        if let Some((severity, message)) =
                            import_message(from, edge.destination, &reachable, &statuses)
                        {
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
                Publication {
                    uri: node.uri,
                    version: node.version,
                    diagnostics,
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use phos::json_mini::parse_json_strict;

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
