//! Conservative selection for small, regular local Git-backed projects.
//! Any uncertainty returns the original requested test scope.
use super::{has_tests, test_files};
use phos::{
    comptime::BuildContext,
    driver::{PreparedTests, TestDiscovery},
    json_mini::parse_json_strict,
    lexer::{TokenKind, lex},
    test_id::{TestId, TestNameFilter},
};
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    fs,
    io::Read,
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
};

const LIMIT: usize = 512;
const BYTES: u64 = 32 * 1024 * 1024;
const OUTPUT: u64 = 256 * 1024;
#[cfg(unix)]
const EVENT_BYTES: u64 = 1024 * 1024;
const FALLBACK: &str = "Änderungsumfang nicht eindeutig lokal bestimmbar";
type Result<T> = std::result::Result<T, &'static str>;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    mode: String,
    oid: String,
}
type Tree = BTreeMap<PathBuf, Entry>;

#[derive(Debug, PartialEq, Eq)]
struct EventStamp {
    device: u64,
    inode: u64,
    bytes: u64,
    modified: (i64, i64),
    changed: (i64, i64),
}

#[derive(Debug, PartialEq, Eq)]
enum Basis {
    Explicit,
    LocalOrigin,
    GithubPullRequest { stamp: EventStamp, pr_head: String },
}

impl Basis {
    fn label(&self) -> &'static str {
        match self {
            Self::Explicit => "",
            Self::LocalOrigin => "(lokaler origin/HEAD) ",
            Self::GithubPullRequest { .. } => "(GitHub-PR-Ereignis) ",
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Snapshot {
    root: PathBuf,
    base: String,
    head: String,
    requested: String,
    basis: Basis,
    index: Tree,
    worktree: Vec<String>,
    changed: BTreeSet<PathBuf>,
    added: Option<PathBuf>,
    deleted: Option<(PathBuf, Entry)>,
    dependency_change: bool,
    dependent_rename: bool,
    simple_predecessor_topology: bool,
}

pub(super) struct Selection {
    pub graphs: Vec<(PathBuf, PreparedTests)>,
    pub decisions: Vec<(PathBuf, bool)>,
    pub filter_matched: bool,
    pub requested: String,
    pub base: String,
    pub basis_label: &'static str,
    pub changed_paths: usize,
    pub scoped_tests: usize,
    pub selected_tests: usize,
}

fn git(dir: &Path, args: &[&str], paths: &[PathBuf]) -> Result<Vec<u8>> {
    let mut child = Command::new("git")
        .current_dir(dir)
        .args([
            "--no-replace-objects",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.untrackedCache=false",
        ])
        .args(args)
        .args(paths)
        .env_remove("GIT_PAGER")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_ALLOW_PROTOCOL", "")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| FALLBACK)?;
    let mut bytes = Vec::new();
    let result = child
        .stdout
        .take()
        .ok_or(FALLBACK)?
        .take(OUTPUT + 1)
        .read_to_end(&mut bytes);
    if result.is_err() || bytes.len() as u64 > OUTPUT {
        let _ = child.kill();
        let _ = child.wait();
        return Err(FALLBACK);
    }
    if !child.wait().map_err(|_| FALLBACK)?.success() {
        return Err(FALLBACK);
    }
    Ok(bytes)
}

fn text(bytes: &[u8]) -> Result<&str> {
    std::str::from_utf8(bytes).map_err(|_| FALLBACK)
}

fn one_line(bytes: &[u8]) -> Result<String> {
    let line = text(bytes)?.strip_suffix('\n').ok_or(FALLBACK)?;
    if line.is_empty() || line.contains(['\n', '\r']) {
        return Err(FALLBACK);
    }
    Ok(line.to_owned())
}

fn oid(value: &str) -> Result<&str> {
    if matches!(value.len(), 40 | 64) && value.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(value)
    } else {
        Err(FALLBACK)
    }
}

fn revision(dir: &Path, rev: &str) -> Result<String> {
    let value = one_line(&git(
        dir,
        &[
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("{rev}^{{commit}}"),
        ],
        &[],
    )?)?;
    oid(&value)?;
    Ok(value)
}

// A CI checkout may have a different actual PR base; never guess its integration branch.
fn ci_indicator(key: &str) -> bool {
    matches!(
        key,
        "CI" | "CONTINUOUS_INTEGRATION"
            | "TF_BUILD"
            | "JENKINS_URL"
            | "TEAMCITY_VERSION"
            | "BUILDKITE"
            | "TRAVIS"
            | "CIRCLECI"
            | "DRONE"
            | "APPVEYOR"
            | "GITLAB_CI"
            | "CODEBUILD_BUILD_ID"
    ) || key.starts_with("GITHUB_")
        || key.starts_with("BITBUCKET_")
}

#[cfg(unix)]
fn event_stamp(meta: &fs::Metadata) -> Result<EventStamp> {
    use std::os::unix::fs::MetadataExt;
    if !meta.is_file() || meta.nlink() != 1 || meta.len() > EVENT_BYTES {
        return Err(FALLBACK);
    }
    Ok(EventStamp {
        device: meta.dev(),
        inode: meta.ino(),
        bytes: meta.len(),
        modified: (meta.mtime(), meta.mtime_nsec()),
        changed: (meta.ctime(), meta.ctime_nsec()),
    })
}

#[cfg(unix)]
fn read_event(root: &Path, path: &Path) -> Result<(String, EventStamp)> {
    // The launcher provides a stable external file, never a project path.
    // Check ordinary path/identity before opening and after the capped read;
    // this is not a sandbox for hostile concurrent filesystem changes.
    if !path.is_absolute()
        || path.as_os_str().len() > 4096
        || path.starts_with(root)
        || path.canonicalize().map_err(|_| FALLBACK)? != path
    {
        return Err(FALLBACK);
    }
    let before = event_stamp(&fs::symlink_metadata(path).map_err(|_| FALLBACK)?)?;
    let mut file = fs::File::open(path).map_err(|_| FALLBACK)?;
    if event_stamp(&file.metadata().map_err(|_| FALLBACK)?)? != before {
        return Err(FALLBACK);
    }
    let mut bytes = Vec::new();
    (&mut file)
        .take(EVENT_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| FALLBACK)?;
    if bytes.len() as u64 != before.bytes
        || event_stamp(&file.metadata().map_err(|_| FALLBACK)?)? != before
        || event_stamp(&fs::symlink_metadata(path).map_err(|_| FALLBACK)?)? != before
        || path.canonicalize().map_err(|_| FALLBACK)? != path
    {
        return Err(FALLBACK);
    }
    Ok((String::from_utf8(bytes).map_err(|_| FALLBACK)?, before))
}

#[cfg(not(unix))]
fn read_event(_: &Path, _: &Path) -> Result<(String, EventStamp)> {
    Err(FALLBACK)
}

fn event_commit(root: &Path, value: &str) -> Result<String> {
    // GitHub event SHAs are full object identities, not arbitrary revision
    // strings or abbreviated/tree/tag references.
    oid(value)?;
    if revision(root, value)? != value {
        return Err(FALLBACK);
    }
    Ok(value.to_owned())
}

fn github_revision(root: &Path, head: &str) -> Result<(String, String, EventStamp)> {
    if !std::env::var("GITHUB_ACTIONS").is_ok_and(|value| value == "true")
        || !std::env::var("GITHUB_EVENT_NAME")
            .is_ok_and(|name| matches!(name.as_str(), "pull_request" | "pull_request_target"))
        || std::env::vars_os().any(|(key, _)| {
            let key = key.to_string_lossy();
            ci_indicator(&key)
                && !key.starts_with("GITHUB_")
                && !matches!(key.as_ref(), "CI" | "CONTINUOUS_INTEGRATION")
        })
    {
        return Err(FALLBACK);
    }
    let path = PathBuf::from(std::env::var_os("GITHUB_EVENT_PATH").ok_or(FALLBACK)?);
    let (source, stamp) = read_event(root, &path)?;
    let event = parse_json_strict(&source).map_err(|_| FALLBACK)?;
    let pr = event.get("pull_request").ok_or(FALLBACK)?;
    let sha = |side: &str| {
        pr.get(side)
            .and_then(|side| side.get("sha"))
            .and_then(|sha| sha.as_str())
            .ok_or(FALLBACK)
    };
    let base = event_commit(root, sha("base")?)?;
    let pr_head = event_commit(root, sha("head")?)?;
    if base == pr_head || head == base {
        // In particular pull_request_target's default base-only checkout
        // has no confirmed PR changes to select against.
        return Err(FALLBACK);
    }
    if head != pr_head {
        // Only accept the actual PR checkout or an exact two-parent GitHub
        // merge checkout. Inspect the immutable commit header, not a local
        // ref name or rewritten ancestry presentation.
        let raw = git(root, &["cat-file", "commit", head], &[])?;
        let header = text(&raw)?.split_once("\n\n").ok_or(FALLBACK)?.0;
        let mut lines = header.lines();
        oid(lines
            .next()
            .and_then(|line| line.strip_prefix("tree "))
            .ok_or(FALLBACK)?)?;
        if lines.next().and_then(|line| line.strip_prefix("parent ")) != Some(base.as_str())
            || lines.next().and_then(|line| line.strip_prefix("parent ")) != Some(pr_head.as_str())
            || lines.any(|line| line.starts_with("parent "))
        {
            return Err(FALLBACK);
        }
    }
    Ok((base, pr_head, stamp))
}

fn automatic_revision(root: &Path, head: &str) -> Result<(String, Basis)> {
    if std::env::vars_os().any(|(key, _)| ci_indicator(&key.to_string_lossy())) {
        let (requested, pr_head, stamp) = github_revision(root, head)?;
        return Ok((requested, Basis::GithubPullRequest { stamp, pr_head }));
    }
    let target = one_line(&git(
        root,
        &["symbolic-ref", "--quiet", "refs/remotes/origin/HEAD"],
        &[],
    )?)?;
    // Resolve only the terminal symbolic target in the local remote-tracking
    // namespace. Reject a direct object, dangling/non-origin target, or unusual
    // ref spelling; never consult a server or infer a default branch name.
    let branch = target
        .strip_prefix("refs/remotes/origin/")
        .ok_or(FALLBACK)?;
    if branch == "HEAD" || path_key(branch).is_err() {
        return Err(FALLBACK);
    }
    git(root, &["check-ref-format", &target], &[])?;
    let exact = one_line(&git(
        root,
        &["show-ref", "--verify", "--hash", &target],
        &[],
    )?)?;
    oid(&exact)?;
    // Remote-tracking references must directly identify a commit; no tag
    // peeling or DWIM resolution via an identically spelled local ref.
    let commit = revision(root, &exact)?;
    if commit != exact {
        return Err(FALLBACK);
    }
    Ok((commit, Basis::LocalOrigin))
}

fn path_key(value: &str) -> Result<PathBuf> {
    let path = PathBuf::from(value);
    if value.is_empty()
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b'/'))
        || !path
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
    {
        return Err(FALLBACK);
    }
    Ok(path)
}

fn records(bytes: &[u8]) -> Result<Vec<&str>> {
    if bytes.is_empty() {
        return Ok(Vec::new());
    }
    let body = text(bytes)?.strip_suffix('\0').ok_or(FALLBACK)?;
    let items = body.split('\0').collect::<Vec<_>>();
    if items.len() > LIMIT {
        return Err(FALLBACK);
    }
    Ok(items)
}

fn tree(bytes: &[u8], index: bool) -> Result<Tree> {
    let mut out = Tree::new();
    for record in records(bytes)? {
        let (fields, name) = record.split_once('\t').ok_or(FALLBACK)?;
        let fields = fields.split(' ').collect::<Vec<_>>();
        let [mode, middle, last] = fields.as_slice() else {
            return Err(FALLBACK);
        };
        let hash = if index && *last == "0" {
            *middle
        } else if !index && *middle == "blob" {
            *last
        } else {
            return Err(FALLBACK);
        };
        if !matches!(*mode, "100644" | "100755")
            || out
                .insert(
                    path_key(name)?,
                    Entry {
                        mode: (*mode).to_owned(),
                        oid: oid(hash)?.to_owned(),
                    },
                )
                .is_some()
        {
            return Err(FALLBACK);
        }
    }
    Ok(out)
}

fn plain_manifest(content: &str) -> bool {
    let mut names = 0;
    let mut profiles = 0;
    let mut package_section = false;
    for line in content
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
    {
        // Accept the modern single [package] section as well as legacy
        // flat manifests. Other sections/fields keep the conservative fallback.
        if line == "[package]" && !package_section && names == 0 && profiles == 0 {
            package_section = true;
            continue;
        }
        let Some((key, raw)) = line.split_once('=') else {
            return false;
        };
        let raw = raw.trim();
        let Some(value) = raw.strip_prefix('"').and_then(|v| v.strip_suffix('"')) else {
            return false;
        };
        if !phos::manifest::valid_name(value) {
            return false;
        }
        match key.trim() {
            "name" => names += 1,
            "default_profile" => profiles += 1,
            _ => return false,
        }
    }
    names == 1 && profiles <= 1
}

fn ordinary_source(source: &str, path: &Path, isolated: bool) -> bool {
    !source.contains('@')
        && lex(source, &path.to_string_lossy()).is_ok_and(|tokens| {
            tokens.iter().all(|token| {
                !matches!(
                    &token.kind,
                    TokenKind::RawForeignBlock { .. }
                        | TokenKind::Embed(_)
                        | TokenKind::Comptime
                        | TokenKind::Extern
                        | TokenKind::As
                        | TokenKind::Bang
                        | TokenKind::Format(..)
                        | TokenKind::Include
                ) && !matches!(&token.kind, TokenKind::Ident(name) if name == "templ")
                    && (!isolated || !matches!(&token.kind, TokenKind::Import | TokenKind::From))
            })
        })
}

// The existing parser, without a provider or execution, proves the small
// relative-only grammar used for a changed historical dependency. Bound raw
// source and tokens before parsing an old blob. Other shapes fall back.
fn relative_source(source: &str, path: &Path) -> bool {
    if !ordinary_source(source, path, false) {
        return false;
    }
    let file = path.to_string_lossy();
    let Ok(tokens) = lex(source, &file) else {
        return false;
    };
    if tokens.len() > 512 {
        return false;
    }
    let Ok(program) = phos::parser::parse(tokens, &file) else {
        return false;
    };
    let allowed = |path: &phos::ast::ModulePath| {
        path.root.is_none()
            && path.relative_dots == 1
            && matches!(path.segments.as_slice(), [name] if isolated_root(Path::new(&format!("{name}.phos"))))
    };
    program.comptime_ifs.is_empty()
        && program.imports.iter().all(|i| allowed(&i.path))
        && program.from_imports.iter().all(|i| allowed(&i.path))
}

// The stronger unchanged-closure proof only admits simple direct
// top-level file names with no case-fold aliases or nested candidates.
fn simple_dependency_topology(tree: &Tree) -> bool {
    let mut folded = HashSet::new();
    tree.keys().all(|path| {
        path.components().count() == 1
            && path
                .to_str()
                .is_some_and(|name| name.is_ascii() && folded.insert(name.to_ascii_lowercase()))
            && path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_none_or(|ext| !ext.eq_ignore_ascii_case("phos") || isolated_root(path))
    })
}

// Prove that the actual parser and the template loader's simple relative
// import-line grammar see exactly the same edges, without loading either
// historical or current sources through a provider. Strictly narrower than
// the ordinary selection branch; any mismatch only prevents skipping.
fn unchanged_relative_edges(source: &str, path: &Path) -> Option<BTreeSet<PathBuf>> {
    if source.contains("\"\"\"") || source.contains("'''") || !ordinary_source(source, path, false)
    {
        return None;
    }
    let file = path.to_string_lossy();
    let tokens = lex(source, &file).ok()?;
    if tokens.len() > 512 {
        return None;
    }
    let program = phos::parser::parse(tokens, &file).ok()?;
    if !program.comptime_ifs.is_empty()
        || !program.apis.is_empty()
        || program.module_docs.is_some()
        || !program.contracts.is_empty()
    {
        return None;
    }
    let module_file = |path: &phos::ast::ModulePath| {
        if path.root.is_none()
            && path.relative_dots == 1
            && let [name] = path.segments.as_slice()
        {
            let path = PathBuf::from(format!("{name}.phos"));
            isolated_root(&path).then_some(path)
        } else {
            None
        }
    };
    let mut names = HashSet::new();
    let mut edges = BTreeSet::new();
    for import in &program.imports {
        if import.alias.is_some()
            || !names.insert(import.local_name().to_owned())
            || !edges.insert(module_file(&import.path)?)
        {
            return None;
        }
    }
    for import in &program.from_imports {
        let [symbol] = import.symbols.as_slice() else {
            return None;
        };
        if symbol.alias.is_some()
            || symbol.name == "main"
            || !names.insert(symbol.local_name().to_owned())
            || !edges.insert(module_file(&import.path)?)
        {
            return None;
        }
    }
    // Match the loader's actual code_lines, comment stripping and simple
    // top-level token shape. We intentionally decline aliases and grouped
    // or multiline imports rather than trying to emulate the loader.
    let mut loader_edges = BTreeSet::new();
    for line in phos::api::code_lines(source) {
        let line = line.split('#').next()?.trim_end();
        if line.starts_with(' ') {
            continue;
        }
        let words: Vec<_> = line.split_whitespace().collect();
        let module = match words.as_slice() {
            ["import", path] => *path,
            ["from", path, "import", _symbol] => *path,
            ["import" | "from", ..] => return None,
            _ => continue,
        };
        let candidate = PathBuf::from(format!("{}.phos", module.strip_prefix('.')?));
        if !isolated_root(&candidate) || !loader_edges.insert(candidate) {
            return None;
        }
    }
    (edges == loader_edges).then_some(edges)
}

// The exact current prepared graph is the witness: every reachable vertex
// is byte-identical across base/head/index/raw and every simple static edge
// resolves to the same unchanged vertex. Induction over the acyclic closure
// proves the predecessor closure unchanged without executing history.
fn unchanged_dependency_closure(root: &Path, graph: &BTreeMap<PathBuf, BTreeSet<PathBuf>>) -> bool {
    let mut visiting = BTreeSet::new();
    let mut done = BTreeSet::new();
    let mut stack = vec![(root, false)];
    while let Some((path, leaving)) = stack.pop() {
        if leaving {
            if !visiting.remove(path) {
                return false;
            }
            done.insert(path);
            continue;
        }
        if done.contains(path) {
            continue;
        }
        let Some(edges) = graph.get(path) else {
            return false;
        };
        if !visiting.insert(path) || visiting.len() > 128 {
            return false;
        }
        stack.push((path, true));
        stack.extend(edges.iter().rev().map(|edge| (edge.as_path(), false)));
    }
    done.len() == graph.len()
}

// A single independent top-level test addition cannot change an old
// import-free root's resolution. Do not infer this from today's graph alone.
fn isolated_root(path: &Path) -> bool {
    if path.components().count() != 1
        || path.extension().and_then(|ext| ext.to_str()) != Some("phos")
    {
        return false;
    }
    let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
        return false;
    };
    stem != "main"
        && stem.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        && stem
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

fn single_addition(base: &Tree, head: &Tree, index: &Tree) -> Result<PathBuf> {
    if base.len().checked_add(1) != Some(index.len())
        || !(head.keys().eq(base.keys()) || head.keys().eq(index.keys()))
        || base
            .iter()
            .any(|(path, old)| head.get(path) != Some(old) || index.get(path) != Some(old))
    {
        return Err(FALLBACK);
    }
    let (path, entry) = index
        .iter()
        .find(|(path, _)| !base.contains_key(*path))
        .ok_or(FALLBACK)?;
    if entry.mode != "100644"
        || !isolated_root(path)
        || head.get(path).is_some_and(|committed| committed != entry)
    {
        return Err(FALLBACK);
    }
    Ok(path.clone())
}

// Only one removed isolated ordinary root, with every surviving entry
// identical across historical and current tracked trees. Rename is not a
// deletion, even when the renamed blob is byte-identical.
fn single_deletion(base: &Tree, head: &Tree, index: &Tree) -> Result<(PathBuf, Entry)> {
    if index.len().checked_add(1) != Some(base.len())
        || !(head.keys().eq(base.keys()) || head.keys().eq(index.keys()))
        || index
            .iter()
            .any(|(path, entry)| base.get(path) != Some(entry) || head.get(path) != Some(entry))
    {
        return Err(FALLBACK);
    }
    let (path, entry) = base
        .iter()
        .find(|(path, _)| !index.contains_key(*path))
        .ok_or(FALLBACK)?;
    if entry.mode != "100644"
        || !isolated_root(path)
        || head.get(path).is_some_and(|committed| committed != entry)
    {
        return Err(FALLBACK);
    }
    Ok((path.clone(), entry.clone()))
}

// A single removed top-level source plus precisely one changed surviving
// source. All other tracked entries must be identical. No rename, addition,
// non-source or mode change, or second tracked edit is admitted.
fn single_dependency_deletion(
    base: &Tree,
    head: &Tree,
    index: &Tree,
) -> Result<((PathBuf, Entry), PathBuf)> {
    if index.len().checked_add(1) != Some(base.len())
        || !(head.keys().eq(base.keys()) || head.keys().eq(index.keys()))
        || !index.keys().all(|path| base.contains_key(path))
    {
        return Err(FALLBACK);
    }
    let (removed, entry) = base
        .iter()
        .find(|(path, _)| !index.contains_key(*path))
        .ok_or(FALLBACK)?;
    if entry.mode != "100644"
        || !isolated_root(removed)
        || head.get(removed).is_some_and(|old| old != entry)
    {
        return Err(FALLBACK);
    }
    let mut survivor = None;
    for (path, current) in index {
        let old = base.get(path).ok_or(FALLBACK)?;
        let committed = head.get(path).ok_or(FALLBACK)?;
        if current.mode != old.mode || current.mode != committed.mode {
            return Err(FALLBACK);
        }
        if (old != committed || committed != current)
            && (current.mode != "100644"
                || !isolated_root(path)
                || survivor.replace(path.clone()).is_some())
        {
            return Err(FALLBACK);
        }
    }
    Ok(((removed.clone(), entry.clone()), survivor.ok_or(FALLBACK)?))
}

// A single identical-blob rename is an old removal plus a new test
// identity, never an old test ID carried over by a similarity heuristic.
type RenameWitness = (PathBuf, (PathBuf, Entry));

fn identical_rename_entries(base: &Tree, head: &Tree, index: &Tree) -> Result<RenameWitness> {
    if base.len() != index.len() || !(head.keys().eq(base.keys()) || head.keys().eq(index.keys())) {
        return Err(FALLBACK);
    }
    let mut removed = base.iter().filter(|(path, _)| !index.contains_key(*path));
    let mut added = index.iter().filter(|(path, _)| !base.contains_key(*path));
    let (old_path, old_entry) = removed.next().ok_or(FALLBACK)?;
    let (new_path, new_entry) = added.next().ok_or(FALLBACK)?;
    if removed.next().is_some()
        || added.next().is_some()
        || !isolated_root(old_path)
        || !isolated_root(new_path)
        || old_entry.mode != "100644"
        || old_entry != new_entry
        || head.get(old_path).is_some_and(|entry| entry != old_entry)
        || head.get(new_path).is_some_and(|entry| entry != new_entry)
    {
        return Err(FALLBACK);
    }
    Ok((new_path.clone(), (old_path.clone(), old_entry.clone())))
}

fn single_rename(base: &Tree, head: &Tree, index: &Tree) -> Result<RenameWitness> {
    let witness = identical_rename_entries(base, head, index)?;
    if index
        .iter()
        .filter(|(path, _)| *path != &witness.0)
        .any(|(path, entry)| base.get(path) != Some(entry) || head.get(path) != Some(entry))
    {
        return Err(FALLBACK);
    }
    Ok(witness)
}

fn single_dependency_rename(
    base: &Tree,
    head: &Tree,
    index: &Tree,
) -> Result<(RenameWitness, PathBuf)> {
    let witness = identical_rename_entries(base, head, index)?;
    let mut survivor = None;
    for (path, current) in index.iter().filter(|(path, _)| *path != &witness.0) {
        let old = base.get(path).ok_or(FALLBACK)?;
        let committed = head.get(path).ok_or(FALLBACK)?;
        if current.mode != old.mode || current.mode != committed.mode {
            return Err(FALLBACK);
        }
        if (old != committed || committed != current)
            && (current.mode != "100644"
                || !isolated_root(path)
                || survivor.replace(path.clone()).is_some())
        {
            return Err(FALLBACK);
        }
    }
    Ok((witness, survivor.ok_or(FALLBACK)?))
}

// Inspect only the immutable removed blob by its validated object ID.
// No checkout, filters, historical execution or source materialization.
fn deleted_source(root: &Path, path: &Path, entry: &Entry) -> Result<u64> {
    if !matches!(fs::symlink_metadata(root.join(path)), Err(error) if error.kind() == std::io::ErrorKind::NotFound)
    {
        return Err(FALLBACK);
    }
    historical_source(root, path, entry, true)
}

fn historical_blob(root: &Path, entry: &Entry) -> Result<Vec<u8>> {
    let object = oid(&entry.oid)?;
    if one_line(&git(root, &["cat-file", "-t", object], &[])?)? != "blob" {
        return Err(FALLBACK);
    }
    let raw_size = one_line(&git(root, &["cat-file", "-s", object], &[])?)?;
    let size = raw_size.parse::<u64>().map_err(|_| FALLBACK)?;
    if size > OUTPUT || size.to_string() != raw_size {
        return Err(FALLBACK);
    }
    let content = git(root, &["cat-file", "blob", object], &[])?;
    if content.len() as u64 != size {
        return Err(FALLBACK);
    }
    Ok(content)
}

// A removed public include can change which physical module a path selects
// without the former entry appearing in the current resolved graph. The
// bounded proof only understands ordinary private imports, so reject any
// historical include for a changed source in the verified base/HEAD/index.
fn reject_historical_includes(
    root: &Path,
    changed: &BTreeSet<PathBuf>,
    trees: [&Tree; 3],
    bytes: &mut u64,
) -> Result<()> {
    let mut seen = BTreeSet::new();
    for path in changed {
        if !phos::source::is_source(path) {
            return Err(FALLBACK);
        }
        for tree in trees {
            let Some(entry) = tree.get(path) else {
                continue;
            };
            if !seen.insert(entry.oid.clone()) {
                continue;
            }
            let content = historical_blob(root, entry)?;
            *bytes = bytes.checked_add(content.len() as u64).ok_or(FALLBACK)?;
            if *bytes > BYTES {
                return Err(FALLBACK);
            }
            let tokens = lex(text(&content)?, &path.to_string_lossy()).map_err(|_| FALLBACK)?;
            if tokens.iter().any(|token| token.kind == TokenKind::Include) {
                return Err(FALLBACK);
            }
        }
    }
    Ok(())
}

fn historical_source(root: &Path, path: &Path, entry: &Entry, isolated: bool) -> Result<u64> {
    let content = historical_blob(root, entry)?;
    if if isolated {
        !ordinary_source(text(&content)?, path, true)
    } else {
        !relative_source(text(&content)?, path)
    } {
        return Err(FALLBACK);
    }
    Ok(content.len() as u64)
}

// A dependent rename must substitute exactly the old direct relative edge
// for the new one. Check bounded immutable source bytes with both actual
// parser and loader grammar; no checkout, provider, or historical execution.
fn verify_rename_edge(
    root: &Path,
    edited: &Path,
    old: &Path,
    new: &Path,
    base: &Tree,
    head: &Tree,
    index: &Tree,
) -> Result<u64> {
    let mut bytes = 0u64;
    let mut parsed = BTreeMap::<String, BTreeSet<PathBuf>>::new();
    let mut graph_for = |tree: &Tree| -> Result<BTreeSet<PathBuf>> {
        let entry = tree.get(edited).ok_or(FALLBACK)?;
        if !parsed.contains_key(&entry.oid) {
            let content = historical_blob(root, entry)?;
            bytes = bytes.checked_add(content.len() as u64).ok_or(FALLBACK)?;
            let edges = unchanged_relative_edges(text(&content)?, edited).ok_or(FALLBACK)?;
            parsed.insert(entry.oid.clone(), edges);
        }
        let edges = parsed.get(&entry.oid).ok_or(FALLBACK)?;
        if !edges
            .iter()
            .all(|path| tree.get(path).is_some_and(|entry| entry.mode == "100644"))
        {
            return Err(FALLBACK);
        }
        Ok(edges.clone())
    };
    let old_edges = graph_for(base)?;
    let head_edges = graph_for(head)?;
    let new_edges = graph_for(index)?;
    let mut expected = old_edges.clone();
    if !expected.remove(old)
        || !expected.insert(new.to_path_buf())
        || expected != new_edges
        || (head.contains_key(old) && head_edges != old_edges)
        || (head.contains_key(new) && head_edges != new_edges)
    {
        return Err(FALLBACK);
    }
    Ok(bytes)
}

#[cfg(unix)]
fn regular_file(path: &Path, entry: &Entry) -> Result<u64> {
    use std::os::unix::fs::MetadataExt;
    let meta = fs::symlink_metadata(path).map_err(|_| FALLBACK)?;
    if !meta.is_file()
        || meta.nlink() != 1
        || path.canonicalize().map_err(|_| FALLBACK)? != path
        || (meta.mode() & 0o100 != 0) != (entry.mode == "100755")
    {
        return Err(FALLBACK);
    }
    Ok(meta.len())
}

#[cfg(not(unix))]
fn regular_file(_: &Path, _: &Entry) -> Result<u64> {
    Err(FALLBACK)
}

// Legacy grafts can rewrite ancestry even with --no-replace-objects.
// A missing ordinary info directory or missing graft is acceptable; any
// present graft, uncertain access, or redirected info directory is not.
fn ungrafted(root: &Path) -> bool {
    let info = root.join(".git/info");
    match fs::symlink_metadata(&info) {
        Ok(meta) if meta.is_dir() => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return true,
        _ => return false,
    }
    matches!(fs::symlink_metadata(info.join("grafts")), Err(error) if error.kind() == std::io::ErrorKind::NotFound)
}

impl Snapshot {
    fn observe(target: &Path, rev: &str) -> Result<Self> {
        if !cfg!(unix)
            || std::env::vars_os()
                .any(|(key, _)| key != "GIT_PAGER" && key.to_string_lossy().starts_with("GIT_"))
        {
            return Err(FALLBACK);
        }
        let dir = if target.is_dir() {
            target
        } else {
            target
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."))
        };
        let root = PathBuf::from(one_line(&git(
            dir,
            &["rev-parse", "--show-toplevel"],
            &[],
        )?)?);
        if root.canonicalize().map_err(|_| FALLBACK)? != root
            || !fs::symlink_metadata(root.join(".git")).is_ok_and(|m| m.is_dir())
            || Path::new(&one_line(&git(
                &root,
                &["rev-parse", "--absolute-git-dir"],
                &[],
            )?)?)
                != root.join(".git")
            || one_line(&git(&root, &["rev-parse", "--is-shallow-repository"], &[])?)? != "false"
            || !ungrafted(&root)
        {
            return Err(FALLBACK);
        }
        let head = revision(&root, "HEAD")?;
        let (requested, basis) = if rev == "auto" {
            automatic_revision(&root, &head)?
        } else {
            (revision(&root, rev)?, Basis::Explicit)
        };
        let base = one_line(&git(
            &root,
            &["merge-base", "--all", &requested, &head],
            &[],
        )?)?;
        oid(&base)?;
        if !ungrafted(&root)
            || matches!(&basis, Basis::GithubPullRequest { pr_head, .. } if head != *pr_head && base != requested)
        {
            return Err(FALLBACK);
        }
        let base_tree = tree(&git(&root, &["ls-tree", "-r", "-z", &base], &[])?, false)?;
        let head_tree = tree(&git(&root, &["ls-tree", "-r", "-z", &head], &[])?, false)?;
        let index = tree(&git(&root, &["ls-files", "--stage", "-z"], &[])?, true)?;
        if index.is_empty() {
            return Err(FALLBACK);
        }
        let (added, deleted, edited_dependency) =
            if base_tree.keys().eq(index.keys()) && head_tree.keys().eq(index.keys()) {
                (None, None, None)
            } else if index.len().checked_add(1) == Some(base_tree.len()) {
                // Precise deletion is currently supported only for the full
                // project scope, not an explicit narrower file or subdirectory.
                if !target.is_dir() || target.canonicalize().map_err(|_| FALLBACK)? != root {
                    return Err(FALLBACK);
                }
                if let Ok(removed) = single_deletion(&base_tree, &head_tree, &index) {
                    (None, Some(removed), None)
                } else {
                    let (removed, changed) =
                        single_dependency_deletion(&base_tree, &head_tree, &index)?;
                    (None, Some(removed), Some(changed))
                }
            } else if index.len() == base_tree.len() {
                if !target.is_dir() || target.canonicalize().map_err(|_| FALLBACK)? != root {
                    return Err(FALLBACK);
                }
                if let Ok((new, old)) = single_rename(&base_tree, &head_tree, &index) {
                    (Some(new), Some(old), None)
                } else {
                    let ((new, old), edited) =
                        single_dependency_rename(&base_tree, &head_tree, &index)?;
                    (Some(new), Some(old), Some(edited))
                }
            } else {
                (
                    Some(single_addition(&base_tree, &head_tree, &index)?),
                    None,
                    None,
                )
            };
        let dependency_change = edited_dependency.is_some();
        let dependent_rename = dependency_change && added.is_some();
        let simple_predecessor_topology = dependency_change
            && [&base_tree, &head_tree, &index]
                .into_iter()
                .all(simple_dependency_topology);
        if dependent_rename && !simple_predecessor_topology {
            return Err(FALLBACK);
        }
        let isolated = (added.is_some() || deleted.is_some()) && !dependency_change;
        let flags = git(&root, &["ls-files", "-v", "-z"], &[])?;
        if records(&flags)?.len() != index.len()
            || !records(&flags)?.iter().all(|line| line.starts_with("H "))
        {
            return Err(FALLBACK);
        }
        if !git(
            &root,
            &["ls-files", "--others", "--exclude-standard", "-z"],
            &[],
        )?
        .is_empty()
            || !git(
                &root,
                &[
                    "ls-files",
                    "--others",
                    "--ignored",
                    "--exclude-standard",
                    "-z",
                ],
                &[],
            )?
            .is_empty()
        {
            return Err(FALLBACK);
        }
        let (mut bytes, mut path_bytes) = if let Some((path, entry)) = &deleted {
            (deleted_source(&root, path, entry)?, path.as_os_str().len())
        } else {
            (0_u64, 0_usize)
        };
        if let Some(edited) = &edited_dependency {
            if let (Some(new), Some((old, _))) = (&added, &deleted) {
                bytes = bytes
                    .checked_add(verify_rename_edge(
                        &root, edited, old, new, &base_tree, &head_tree, &index,
                    )?)
                    .ok_or(FALLBACK)?;
            } else {
                let mut historical_objects = BTreeSet::new();
                for entry in [&base_tree[edited], &head_tree[edited], &index[edited]] {
                    if historical_objects.insert(&entry.oid) {
                        bytes = bytes
                            .checked_add(historical_source(&root, edited, entry, false)?)
                            .ok_or(FALLBACK)?;
                    }
                }
            }
        }
        for (path, entry) in &index {
            if !isolated
                && added.as_ref() != Some(path)
                && (base_tree[path].mode != entry.mode || head_tree[path].mode != entry.mode)
            {
                return Err(FALLBACK);
            }
            path_bytes = path_bytes
                .checked_add(path.as_os_str().len())
                .ok_or(FALLBACK)?;
            bytes = bytes
                .checked_add(regular_file(&root.join(path), entry)?)
                .ok_or(FALLBACK)?;
            if bytes > BYTES || path_bytes > 64 * 1024 {
                return Err(FALLBACK);
            }
            if phos::source::is_source(path) {
                let content = fs::read_to_string(root.join(path)).map_err(|_| FALLBACK)?;
                if ((isolated || dependency_change)
                    && (!isolated_root(path) || entry.mode != "100644"))
                    || !ordinary_source(&content, path, isolated)
                    || (dependency_change && !relative_source(&content, path))
                {
                    return Err(FALLBACK);
                }
            } else if (path.file_name().is_some_and(|name| name == "phos.toml")
                && path != Path::new("phos.toml"))
                || path.file_name().is_some_and(|name| name == "phos.lock")
            {
                return Err(FALLBACK);
            }
        }
        if !index.contains_key(Path::new("phos.toml"))
            || !plain_manifest(&fs::read_to_string(root.join("phos.toml")).map_err(|_| FALLBACK)?)
        {
            return Err(FALLBACK);
        }
        let paths = index.keys().cloned().collect::<Vec<_>>();
        let raw = git(&root, &["hash-object", "--no-filters", "--"], &paths)?;
        let worktree = text(&raw)?
            .lines()
            .map(|value| oid(value).map(str::to_owned))
            .collect::<Result<Vec<_>>>()?;
        if worktree.len() != index.len() {
            return Err(FALLBACK);
        }
        let mut changed = BTreeSet::new();
        if let Some((path, _)) = &deleted {
            changed.insert(path.clone());
        }
        for ((path, entry), current) in index.iter().zip(&worktree) {
            if isolated {
                if &entry.oid != current {
                    return Err(FALLBACK);
                }
                if added.as_ref() == Some(path) {
                    changed.insert(path.clone());
                }
                continue;
            }
            if dependent_rename {
                if &entry.oid != current {
                    return Err(FALLBACK);
                }
                if added.as_ref() == Some(path) {
                    changed.insert(path.clone());
                    continue;
                }
            }
            if base_tree[path].oid != head_tree[path].oid
                || head_tree[path].oid != entry.oid
                || &entry.oid != current
            {
                if !phos::source::is_source(path) {
                    return Err(FALLBACK);
                }
                changed.insert(path.clone());
            }
        }
        if let Some(edited) = &edited_dependency
            && (changed.len() != if dependent_rename { 3 } else { 2 } || !changed.contains(edited))
        {
            return Err(FALLBACK);
        }
        reject_historical_includes(
            &root,
            &changed,
            [&base_tree, &head_tree, &index],
            &mut bytes,
        )?;
        if !ungrafted(&root) {
            return Err(FALLBACK);
        }
        Ok(Self {
            root,
            base,
            head,
            requested,
            basis,
            index,
            worktree,
            changed,
            added,
            deleted,
            dependency_change,
            dependent_rename,
            simple_predecessor_topology,
        })
    }
}

pub(super) fn select(
    root: &Path,
    paths: &[PathBuf],
    revision: &str,
    ctx: &BuildContext,
    filter: Option<&TestNameFilter<'_>>,
    list: bool,
) -> Result<Selection> {
    if paths.len() > LIMIT {
        return Err(FALLBACK);
    }
    let snapshot = Snapshot::observe(root, revision)?;
    let discovery = TestDiscovery::open().map_err(|_| FALLBACK)?;
    let mut result = Selection {
        graphs: Vec::new(),
        decisions: Vec::new(),
        filter_matched: false,
        requested: snapshot.requested.clone(),
        base: snapshot.base.clone(),
        basis_label: snapshot.basis.label(),
        changed_paths: snapshot.changed.len(),
        scoped_tests: 0,
        selected_tests: 0,
    };
    let mut seen = HashSet::<TestId>::new();
    let mut retained = 0u64;
    let mut added_verified = false;
    for path in paths {
        let absolute = std::path::absolute(path).map_err(|_| FALLBACK)?;
        if absolute.canonicalize().map_err(|_| FALLBACK)? != absolute {
            return Err(FALLBACK);
        }
        let relative = absolute
            .strip_prefix(&snapshot.root)
            .map_err(|_| FALLBACK)?;
        if !snapshot.index.contains_key(relative) {
            return Err(FALLBACK);
        }
        if !has_tests(root, path).map_err(|_| FALLBACK)? {
            continue;
        }
        let prepared = discovery
            .prepare_file_with_context(path, ctx)
            .map_err(|_| FALLBACK)?;
        let (manifest, inputs) = prepared.local_selection_inputs().ok_or(FALLBACK)?;
        if manifest != snapshot.root.join("phos.toml") {
            return Err(FALLBACK);
        }
        let mut affected = false;
        let mut bytes = 0u64;
        let mut input_count = 0usize;
        let mut independent_source = false;
        let mut graph_proof = snapshot.simple_predecessor_topology;
        let mut unchanged_graph = BTreeMap::new();
        let isolated =
            (snapshot.added.is_some() || snapshot.deleted.is_some()) && !snapshot.dependency_change;
        for (input, content) in inputs {
            input_count += 1;
            if isolated && (input_count != 1 || input != absolute) {
                return Err(FALLBACK);
            }
            if input.canonicalize().map_err(|_| FALLBACK)? != input {
                return Err(FALLBACK);
            }
            let relative = input.strip_prefix(&snapshot.root).map_err(|_| FALLBACK)?;
            if !snapshot.index.contains_key(relative)
                || fs::read_to_string(input).map_err(|_| FALLBACK)? != content
            {
                return Err(FALLBACK);
            }
            if snapshot.dependent_rename && snapshot.added.as_deref() == Some(relative) {
                added_verified = true;
            }
            if snapshot.dependency_change && input == absolute {
                independent_source = ordinary_source(content, relative, true);
            }
            if graph_proof {
                if snapshot.changed.contains(relative) {
                    graph_proof = false;
                } else if let Some(edges) = unchanged_relative_edges(content, relative) {
                    if unchanged_graph
                        .insert(relative.to_path_buf(), edges)
                        .is_some()
                    {
                        graph_proof = false;
                    }
                } else {
                    graph_proof = false;
                }
            }
            affected |= snapshot.changed.contains(relative);
            bytes = bytes.checked_add(content.len() as u64).ok_or(FALLBACK)?;
        }
        if isolated && input_count != 1 {
            return Err(FALLBACK);
        }
        if snapshot.dependency_change {
            // With a removed edge the current graph alone cannot prove
            // predecessor independence. A byte-identical ordinary import-
            // free singleton or a fully proven unchanged acyclic relative
            // closure can be skipped. Other roots remain selected.
            let independent = !snapshot.changed.contains(relative)
                && isolated_root(relative)
                && input_count == 1
                && independent_source;
            let unchanged_closure = graph_proof
                && unchanged_graph.len() == input_count
                && unchanged_dependency_closure(relative, &unchanged_graph);
            affected |= !(independent || unchanged_closure);
        }
        if let Some(added) = &snapshot.added
            && relative == added
            && !prepared.descriptors().is_empty()
        {
            added_verified = true;
        }
        let mut matched = false;
        for test in prepared.descriptors() {
            let included = filter.is_none_or(|filter| filter.matches(test));
            if (list || included) && !seen.insert(test.id.clone()) {
                return Err(FALLBACK);
            }
            matched |= included;
            if included {
                result.scoped_tests = result.scoped_tests.checked_add(1).ok_or(FALLBACK)?;
                if affected {
                    result.selected_tests = result.selected_tests.checked_add(1).ok_or(FALLBACK)?;
                }
            }
        }
        result.filter_matched |= matched;
        result.decisions.push((path.clone(), affected && matched));
        if affected && matched {
            retained = retained.checked_add(bytes).ok_or(FALLBACK)?;
            if result.graphs.len() >= 64 || retained > BYTES {
                return Err(FALLBACK);
            }
            result.graphs.push((path.clone(), prepared));
        }
    }
    if (snapshot.added.is_some() && !added_verified)
        || Snapshot::observe(root, revision)? != snapshot
        || test_files(root).map_err(|_| FALLBACK)? != paths
    {
        return Err(FALLBACK);
    }
    Ok(result)
}

#[cfg(test)]
mod dependency_proof_tests {
    use super::*;

    #[test]
    fn unchanged_closure_requires_exact_acyclic_inputs_and_simple_topology() {
        let path = PathBuf::from("root.phos");
        let dependency = PathBuf::from("leaf.phos");
        let mut graph = BTreeMap::from([
            (path.clone(), BTreeSet::from([dependency.clone()])),
            (dependency.clone(), BTreeSet::new()),
        ]);
        assert!(unchanged_dependency_closure(&path, &graph));
        graph.get_mut(&dependency).unwrap().insert(path.clone());
        assert!(!unchanged_dependency_closure(&path, &graph));
        graph.get_mut(&dependency).unwrap().clear();
        graph.insert(PathBuf::from("extra.phos"), BTreeSet::new());
        assert!(!unchanged_dependency_closure(&path, &graph));
        graph.remove(&PathBuf::from("extra.phos"));
        graph.remove(&dependency);
        assert!(!unchanged_dependency_closure(&path, &graph));

        let entry = Entry {
            mode: "100644".into(),
            oid: "0".repeat(40),
        };
        let mut tree = BTreeMap::from([(path.clone(), entry.clone())]);
        assert!(simple_dependency_topology(&tree));
        for unsafe_path in [
            "ROOT.phos",
            "leaf.PHOS",
            "leaf/__init__.phos",
            "nested/README.md",
        ] {
            tree.insert(PathBuf::from(unsafe_path), entry.clone());
            assert!(!simple_dependency_topology(&tree), "{unsafe_path}");
            tree.remove(Path::new(unsafe_path));
        }
    }

    #[test]
    fn new_package_header_and_reexport_fallback() {
        assert!(plain_manifest("[package]\nname = \"local\"\n"));
        assert!(plain_manifest("name = \"local\"\n"));
        assert!(!plain_manifest("[package]\nname = \"local\"\n[deps]\n"));
        let path = Path::new("root.phos");
        for source in ["include .leaf\n", "from .leaf include NUMBER\n"] {
            assert!(!ordinary_source(source, path, false));
            assert!(!relative_source(source, path));
            assert!(unchanged_relative_edges(source, path).is_none());
        }
    }

    #[test]
    fn unchanged_relative_edges_match_only_simple_loader_forms() {
        let path = Path::new("root.phos");
        assert_eq!(
            unchanged_relative_edges("import .leaf\nfrom .other import NUMBER\n", path),
            Some(BTreeSet::from([
                PathBuf::from("leaf.phos"),
                PathBuf::from("other.phos")
            ]))
        );
        for source in [
            "from .leaf import NUMBER, OTHER\n",
            "import .leaf as local\n",
            "import ..leaf\n",
            "import \"external\"\n",
            "from .leaf import main\n",
            "import .leaf\nfrom .leaf import NUMBER\n",
        ] {
            assert!(unchanged_relative_edges(source, path).is_none(), "{source}");
        }
    }
}
