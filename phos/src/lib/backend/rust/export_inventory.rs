//! Inventory the already-resolved local bundle, without opening more sources.
use super::{BuildContext, CompileError, ParsedModule, ResolvedTarget, Span, error, hash_hex};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Component, Path};

const MAX_MODULES: usize = 1024;
const MAX_IMPORTS: usize = 8192;
const MAX_NAME_BYTES: usize = 4096;
const MAX_INVENTORY_BYTES: usize = 1024 * 1024;

fn quoted(text: &str) -> String {
    let mut result = String::new();
    result.push('"');
    for ch in text.chars() {
        match ch {
            '"' => result.push_str("\\\""),
            '\\' => result.push_str("\\\\"),
            '\n' => result.push_str("\\n"),
            '\r' => result.push_str("\\r"),
            '\t' => result.push_str("\\t"),
            c if (c as u32) < 32 => write!(result, "\\u{:04x}", c as u32).unwrap(),
            c => result.push(c),
        }
    }
    result.push('"');
    result
}

pub(super) fn relative_source(path: &Path, root: &Path) -> Result<String, CompileError> {
    let relative = path.strip_prefix(root).map_err(error)?;
    let mut parts = Vec::new();
    for component in relative.components() {
        let Component::Normal(part) = component else {
            return Err(error("Nicht projektinterner Importpfad im Exportinventar."));
        };
        let part = part
            .to_str()
            .filter(|s| !s.contains('\\') && !s.chars().any(char::is_control))
            .ok_or_else(|| error("Nicht portabler Quellpfad im Exportinventar."))?;
        parts.push(part);
    }
    let result = parts.join("/");
    if result.is_empty() || result.len() > MAX_NAME_BYTES {
        return Err(error("Quellpfad im Exportinventar fehlt oder ist zu lang."));
    }
    Ok(result)
}

fn check_size(value: &str) -> Result<(), CompileError> {
    if value.len() > MAX_INVENTORY_BYTES {
        Err(error("Exportinventar überschreitet 1 MiB."))
    } else {
        Ok(())
    }
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Edge<'a> {
    from: &'a str,
    line: usize,
    column_start: usize,
    column_end: usize,
    kind: &'static str,
    target_kind: &'static str,
    target: &'a str,
}

fn edge<'a>(
    from: &'a str,
    kind: &'static str,
    span: Span,
    target: &'a ResolvedTarget,
    known: &BTreeMap<&str, &ParsedModule>,
    locals: &mut BTreeSet<&'a str>,
) -> Result<Edge<'a>, CompileError> {
    let (target_kind, target) = match target {
        ResolvedTarget::Core => ("builtin", "core"),
        ResolvedTarget::Local(id) if known.contains_key(id.as_str()) => {
            locals.insert(id.as_str());
            ("inline_module", id.as_str())
        }
        ResolvedTarget::Local(_) => {
            return Err(error("Unaufgelöster lokaler Import im Exportinventar."));
        }
        ResolvedTarget::Std(_) => {
            return Err(error(
                "Stdlib-Import im lokalen Exportinventar nicht unterstützt.",
            ));
        }
    };
    Ok(Edge {
        from,
        line: span.line,
        column_start: span.col_start,
        column_end: span.col_end,
        kind,
        target_kind,
        target,
    })
}

// The rustc text comes from the existing Driver probe. Record only the
// conventional version token, not arbitrary wrapper output or host paths.
fn rustc_version_token(value: &str) -> Option<&str> {
    let mut parts = value.split_whitespace();
    if parts.next()? != "rustc" {
        return None;
    }
    parts.next().filter(|s| {
        s.len() <= 128
            && s.as_bytes().first().is_some_and(u8::is_ascii_digit)
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'+'))
    })
}

pub(super) fn render(
    name: &str,
    graph: &super::packages::Graph,
    modules: &[ParsedModule],
    ctx: &BuildContext,
    rustc_version: &str,
    generated_source: &str,
    runtime: &str,
) -> Result<String, CompileError> {
    if modules.is_empty() || modules.len() > MAX_MODULES {
        return Err(error("Exportinventar enthält zu viele oder keine Module."));
    }
    let mut known = BTreeMap::new();
    let mut entry = None;
    for module in modules {
        if module.name.is_empty()
            || module.name.len() > MAX_NAME_BYTES
            || !module
                .name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_')
            || known.insert(module.name.as_str(), module).is_some()
        {
            return Err(error(
                "Mehrdeutige oder ungültige Modul-ID im Exportinventar.",
            ));
        }
        if module.is_entry && entry.replace(module.name.as_str()).is_some() {
            return Err(error("Mehrere Einstiegsmodule im Exportinventar."));
        }
        if !module.std_deps.is_empty() {
            return Err(error(
                "Externe Stdlib-Module im Exportinventar nicht unterstützt.",
            ));
        }
    }
    let entry = entry.ok_or_else(|| error("Kein Einstiegsmodul im Exportinventar."))?;
    let mut edges = Vec::new();
    for (id, module) in &known {
        let mut locals = BTreeSet::new();
        for import in &module.resolved_imports.modules {
            if edges.len() >= MAX_IMPORTS {
                return Err(error("Zu viele Importkanten im Exportinventar."));
            }
            edges.push(edge(
                id,
                "import",
                import.span,
                &import.target,
                &known,
                &mut locals,
            )?);
        }
        for import in &module.resolved_imports.from_imports {
            if edges.len() >= MAX_IMPORTS {
                return Err(error("Zu viele Importkanten im Exportinventar."));
            }
            edges.push(edge(
                id,
                "from",
                import.span,
                &import.target,
                &known,
                &mut locals,
            )?);
        }
        // Check the direct resolved edges against the dependency list used
        // to build the actual local graph, not source-text heuristics.
        if locals != module.local_deps.iter().map(String::as_str).collect() {
            return Err(error(
                "Widersprüchliche lokale Importkanten im Exportinventar.",
            ));
        }
    }
    edges.sort();

    let external = !graph.edges.is_empty();
    let transitive = graph.edges.keys().any(|(owner, _)| !owner.is_empty());
    let schema = if transitive {
        3
    } else if external {
        2
    } else {
        1
    };
    let compiler = quoted(&crate::version::display());
    let rustc = rustc_version_token(rustc_version)
        .map(quoted)
        .unwrap_or_else(|| "null".into());
    let name = quoted(name);
    let entry = quoted(entry);
    let profile = quoted(&ctx.profile);
    let os = quoted(&ctx.os);
    let arch = quoted(&ctx.arch);
    let generated_hash = quoted(&hash_hex(&[generated_source.as_bytes()]));
    let runtime_hash = quoted(&hash_hex(&[runtime.as_bytes()]));
    let mut out = format!(
        "{{\n  \"schema\": {schema},\n  \"profile\": {profile},\n  \"host_os\": {os},\n  \"host_arch\": {arch},\n  \"phos_version\": {compiler},\n  \"rustc_version\": {rustc},\n  \"rust_edition\": \"2024\",\n  \"fingerprint_algorithm\": \"phos-fnv1a64\",\n  \"generated_rust_fingerprint\": {generated_hash},\n  \"entry_module\": {entry},\n  \"cargo_packages\": [{{\"name\": {name}, \"path\": \".\", \"dependencies\": [\"phos_runtime\"]}}, {{\"name\": \"phos_runtime\", \"path\": \"deps/phos_runtime\", \"dependencies\": [], \"source_fingerprint\": {runtime_hash}}}],\n  \"inline_modules\": ["
    );
    for (index, (id, module)) in known.iter().enumerate() {
        if index != 0 {
            out.push(',');
        }
        let owner = graph
            .export_owner(Path::new(&module.hl_display))
            .ok_or_else(|| error("Export-Paket fehlt."))?;
        let path = quoted(&relative_source(
            Path::new(&module.hl_display),
            &owner.manifest.root_dir,
        )?);
        let package = if owner.prefix.is_empty() {
            "root"
        } else {
            &owner.prefix
        };
        let id = quoted(id);
        let fingerprint = quoted(&hash_hex(&[module.hl_source.as_bytes()]));
        if external {
            write!(out, "\n    {{\"id\": {id}, \"package\": {}, \"source\": {path}, \"source_fingerprint\": {fingerprint}}}", quoted(package)).unwrap();
        } else {
            write!(
                out,
                "\n    {{\"id\": {id}, \"source\": {path}, \"source_fingerprint\": {fingerprint}}}"
            )
            .unwrap();
        }
        check_size(&out)?;
    }
    out.push_str("\n  ],\n  \"imports\": [");
    for (index, edge) in edges.iter().enumerate() {
        if index != 0 {
            out.push(',');
        }
        write!(out, "\n    {{\"from\": {}, \"kind\": {}, \"target_kind\": {}, \"target\": {}, \"span\": {{\"line\": {}, \"column_start\": {}, \"column_end\": {}}}}}",
            quoted(edge.from), quoted(edge.kind), quoted(edge.target_kind), quoted(edge.target), edge.line, edge.column_start, edge.column_end).unwrap();
        check_size(&out)?;
    }
    if external {
        out.push_str("\n  ],\n  \"source_packages\": [");
        write!(
            out,
            "{{\"id\":\"root\",\"name\":{}}}",
            quoted(&graph.root.manifest.name)
        )
        .unwrap();
        let mut packages = BTreeMap::new();
        for ((from, alias), owner) in &graph.edges {
            let (_, root_aliases) = packages
                .entry(owner.prefix.as_str())
                .or_insert_with(|| (owner, Vec::new()));
            if from.is_empty() {
                root_aliases.push(alias);
            }
        }
        for (id, (owner, aliases)) in packages {
            let compiled = modules.iter().any(|m| {
                graph
                    .export_owner(Path::new(&m.hl_display))
                    .is_some_and(|p| p.prefix == id)
            });
            let license = if compiled {
                quoted(&format!("source-packages/{id}/LICENSE"))
            } else {
                "null".into()
            };
            let aliases = aliases
                .iter()
                .map(|name| quoted(name))
                .collect::<Vec<_>>()
                .join(",");
            write!(out, ",\n    {{\"id\":{},\"name\":{},\"entry\":\"__init__.phos\",\"aliases\":[{aliases}],\"compiled\":{compiled},\"license\":{license}}}", quoted(id), quoted(&owner.manifest.name)).unwrap();
            check_size(&out)?;
        }
    }
    if transitive {
        out.push_str("\n  ],\n  \"declared_package_edges\": [");
        for (index, ((from, alias), target)) in graph.edges.iter().enumerate() {
            if index != 0 {
                out.push(',');
            }
            let from = if from.is_empty() { "root" } else { from };
            write!(
                out,
                "\n    {{\"from\":{},\"alias\":{},\"target\":{}}}",
                quoted(from),
                quoted(alias),
                quoted(&target.prefix)
            )
            .unwrap();
            check_size(&out)?;
        }
    }
    out.push_str("\n  ]\n}\n");
    check_size(&out)?;
    Ok(out)
}
