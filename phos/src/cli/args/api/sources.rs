use phos::{ast::Program, lexer, parser, source};
use std::{
    fs,
    path::{Path, PathBuf},
};

pub fn files(root: &Path) -> Result<Vec<PathBuf>, String> {
    discover(root, false)
}

pub(crate) fn test_files(root: &Path) -> Result<Vec<PathBuf>, String> {
    discover(root, true)
}

fn discover(root: &Path, include_tests: bool) -> Result<Vec<PathBuf>, String> {
    fn walk(
        dir: &Path,
        out: &mut Vec<PathBuf>,
        cache: Option<&Path>,
        include_tests: bool,
    ) -> std::io::Result<()> {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let ty = entry.file_type()?;
            let path = entry.path();
            if ty.is_file() && source::is_source(&path) {
                out.push(path);
            } else if ty.is_dir() {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if (!name.starts_with('.') || (include_tests && name == ".tests"))
                    && !matches!(&*name, "target" | "vendor" | "node_modules")
                    && !cache.is_some_and(|c| path.canonicalize().as_deref().ok() == Some(c))
                {
                    walk(&path, out, cache, include_tests)?;
                }
            }
        }
        Ok(())
    }
    if root.is_file() && source::is_source(root) {
        return Ok(vec![root.to_owned()]);
    }
    let mut paths = Vec::new();
    let cache = phos::cache::resolve_cache_dir()
        .and_then(fs::canonicalize)
        .ok();
    walk(root, &mut paths, cache.as_deref(), include_tests)
        .map_err(|e| format!("{}: {e}", root.display()))?;
    paths.sort();
    if paths.is_empty() {
        return Err(format!("Keine Phos-Quellen in {}", root.display()));
    }
    Ok(paths)
}

/// Keep source lines intact, including spans. Never expand imports or templates.
pub fn read(path: &Path) -> Result<(String, Program), String> {
    let file = path.display().to_string();
    let source = fs::read_to_string(path).map_err(|e| format!("{file}: {e}"))?;
    let program = declarations(&source, &file)?;
    Ok((source, program))
}

pub(super) fn declarations(source: &str, file: &str) -> Result<Program, String> {
    let mut declarations = String::new();
    let mut inside = false;
    let mut test_indent = None;
    let mut contract = false;
    let mut ends = Vec::new();
    for (index, (line, code)) in source
        .lines()
        .zip(phos::api::code_lines(source))
        .enumerate()
    {
        let text = code.trim_start();
        if !text.is_empty() && !text.starts_with('#') {
            let indent = code.len() - text.len();
            if test_indent.is_some_and(|i| indent <= i) {
                test_indent = None;
            }
            if indent == 0 {
                let mut words = text.split('#').next().unwrap().split_whitespace();
                let api = words.next() == Some("api");
                let kind = words.next();
                contract = api && matches!(kind, Some("def" | "fn" | "templ"));
                inside = contract || (api && matches!(kind, Some("module:" | "module")));
                if contract {
                    ends.push(index + 1);
                }
            }
            // Test examples may contain @calls. Only compile these in the runner.
            if contract
                && test_indent.is_none()
                && text
                    .strip_prefix("test ")
                    .is_some_and(|s| s.trim_start().starts_with('"'))
            {
                test_indent = Some(indent);
            }
        }
        if inside {
            if contract && !line.trim().is_empty() && !line.trim_start().starts_with('#') {
                *ends.last_mut().unwrap() = index + 1;
            }
            if test_indent.is_none() {
                declarations.push_str(line);
            }
        }
        declarations.push('\n');
    }
    let mut program = lexer::lex(&declarations, file)
        .and_then(|tokens| parser::parse(tokens, file))
        .map_err(|e| e.render(source))?;
    // Only contracts can contain tests omitted by the offline parser.
    for (api, end) in program.apis.iter_mut().zip(ends) {
        api.last_line = end;
    }
    Ok(program)
}

pub fn module(root: &Path, path: &Path) -> String {
    let relative = path.strip_prefix(root).unwrap_or(path);
    let id = if source::is_init(path) {
        relative.parent().unwrap_or(Path::new("")).to_owned()
    } else {
        relative.with_extension("")
    };
    id.to_string_lossy().replace(['/', '\\'], ":")
}

/// Keep complete relative paths and every alias of a symbol. Parse imports only, never
/// evaluate templates or compile the files while inspecting an API.
pub fn exports(index: &str) -> std::collections::BTreeMap<Vec<String>, Vec<(String, String)>> {
    let mut names = std::collections::BTreeMap::new();
    for line in phos::api::code_lines(index).filter(|line| line.starts_with("from ")) {
        let file = "__init__.phos";
        let Ok(program) = lexer::lex(line, file).and_then(|tokens| parser::parse(tokens, file))
        else {
            continue;
        };
        for import in program.from_imports {
            if !import.exported || import.path.relative_dots != 1 {
                continue;
            }
            let module = names.entry(import.path.segments).or_insert_with(Vec::new);
            for symbol in import.symbols {
                module.push((symbol.name.clone(), symbol.local_name().to_owned()));
            }
        }
    }
    names
}
