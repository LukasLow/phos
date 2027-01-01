use super::{Module, Node};
use crate::comptime::BuildContext;
use std::fmt::Write;
use std::path::{Path, PathBuf};

fn relative(path: &Path, root: &Path) -> String {
    let common = path
        .components()
        .zip(root.components())
        .take_while(|(a, b)| a == b)
        .count();
    let mut out = PathBuf::new();
    for _ in root.components().skip(common) {
        out.push("..");
    }
    out.extend(path.components().skip(common));
    if out.as_os_str().is_empty() {
        ".".into()
    } else {
        out.to_string_lossy().replace('\\', "/")
    }
}

fn quote(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => write!(out, "\\u{:04x}", c as u32).unwrap(),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

impl Module {
    fn describe(&self, root: &Path, std_dir: &Path) -> (&'static str, String, String) {
        match self {
            Self::File {
                root: package,
                file,
                ..
            } => (
                if package == root { "local" } else { "external" },
                relative(file, root),
                relative(package, root),
            ),
            Self::Std(file) => {
                let path = relative(file, std_dir);
                (
                    "stdlib",
                    path.strip_suffix("/__init__.phos")
                        .or_else(|| path.strip_suffix(".phos"))
                        .unwrap_or(&path)
                        .replace('/', ":"),
                    "stdlib".into(),
                )
            }
            Self::Core => ("stdlib", "core".into(), "builtin".into()),
            Self::Compute => ("stdlib", crate::compute::NAME.into(), "builtin".into()),
            Self::Remote { repo, version } => (
                "unresolved",
                repo.clone(),
                format!("repo={repo} version={version}"),
            ),
            Self::Unresolved {
                owner, name, dep, ..
            } => {
                let mut origin = relative(owner, root);
                for (key, value) in [
                    ("repo", &dep.repo),
                    ("version", &dep.version),
                    ("path", &dep.path),
                ] {
                    if !value.is_empty() {
                        write!(origin, " {key}={value}").unwrap();
                    }
                }
                ("unresolved", name.clone(), origin)
            }
        }
    }
}

pub(super) fn format_graph(
    nodes: &[Node],
    root: &Path,
    std_dir: &Path,
    ctx: &BuildContext,
    reverse: bool,
    json: bool,
) -> String {
    let mut out = String::new();
    if json {
        write!(
            out,
            r#"{{"root":0,"reverse":{reverse},"profile":{},"nodes":["#,
            quote(&ctx.profile)
        )
        .unwrap();
        for (i, node) in nodes.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            let (kind, path, origin) = node.module.describe(root, std_dir);
            write!(
                out,
                r#"{{"id":{i},"kind":"{kind}","path":{},"origin":{},"depth":{}"#,
                quote(&path),
                quote(&origin),
                node.depth
            )
            .unwrap();
            match &node.module {
                Module::Remote { repo, version } => write!(
                    out,
                    r#","repo":{},"version":{}"#,
                    quote(repo),
                    quote(version)
                )
                .unwrap(),
                Module::Unresolved { dep, .. } => write!(
                    out,
                    r#","repo":{},"version":{},"declared_path":{}"#,
                    quote(&dep.repo),
                    quote(&dep.version),
                    quote(&dep.path)
                )
                .unwrap(),
                _ => (),
            }
            out.push('}');
        }
        out.push_str("],\"edges\":[");
        let mut separator = "";
        for (i, node) in nodes.iter().enumerate() {
            for (to, label) in &node.edges {
                write!(
                    out,
                    r#"{separator}{{"from":{i},"to":{to},"import":{}}}"#,
                    quote(label)
                )
                .unwrap();
                separator = ",";
            }
        }
        out.push_str("]}\n");
        return out;
    }
    let mut seen = vec![false; nodes.len()];
    let mut stack = vec![(0, 0usize, "", true)];
    let mut branches = [false; 32];
    while let Some((id, level, label, last)) = stack.pop() {
        let node = &nodes[id];
        let (kind, path, origin) = node.module.describe(root, std_dir);
        // Bound indentation so a long chain still produces linear output.
        for &continued in branches.iter().take(level.saturating_sub(1)) {
            out.push_str(if continued { "│  " } else { "   " });
        }
        if level > 32 {
            write!(out, "[{level}] ").unwrap();
        }
        if level > 0 {
            if level <= 32 {
                branches[level - 1] = !last;
            }
            let branch = if last { "└─" } else { "├─" };
            let arrow = if reverse { "←" } else { "→" };
            write!(out, "{branch} {label} {arrow} ").unwrap();
        }
        if seen[id] || level > node.depth {
            writeln!(out, "↩ #{id} {path}").unwrap();
            continue;
        }
        seen[id] = true;
        write!(out, "#{id} {path}").unwrap();
        match kind {
            "unresolved" => write!(out, " (nicht lokal aufgelöst, {origin})").unwrap(),
            "external" => write!(out, " (extern, {origin})").unwrap(),
            _ => (),
        }
        out.push('\n');
        for (i, (child, via)) in node.edges.iter().enumerate().rev() {
            stack.push((*child, level + 1, via.as_str(), i + 1 == node.edges.len()));
        }
    }
    out
}
