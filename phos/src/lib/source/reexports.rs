use super::{INIT_FILE, init_file};
use std::path::{Path, PathBuf};

/// Resolve static module bindings without visiting unrelated modules or
/// executing the entry point. Only explicit, package-local imports qualify.
pub fn module_exports(
    root: &Path,
) -> Result<std::collections::BTreeMap<String, Vec<String>>, String> {
    let mut exports = std::collections::BTreeMap::new();
    let Some(entry) = init_file(root) else {
        return Ok(exports);
    };
    if entry.is_symlink() {
        return Ok(exports);
    }
    let display = entry.to_string_lossy();
    let source = std::fs::read_to_string(&entry).map_err(|e| format!("{display}: {e}"))?;
    // Keep source line numbers while ignoring template bodies and API examples.
    // The ordinary parser still handles aliases, blocks and multi-imports.
    let mut imports = String::new();
    let mut block = false;
    for line in crate::api::code_lines(&source) {
        let code = line.split('#').next().unwrap().trim_end();
        if !code.is_empty() && !code.starts_with(char::is_whitespace) {
            block = code
                .strip_prefix("import")
                .is_some_and(|tail| tail.trim() == ":");
        }
        if block
            || code
                .strip_prefix("import")
                .is_some_and(|tail| tail.starts_with(char::is_whitespace))
        {
            imports.push_str(line);
        }
        imports.push('\n');
    }
    let program = crate::lexer::lex(&imports, &display)
        .and_then(|tokens| crate::parser::parse(tokens, &display))
        .map_err(|err| err.render(&source))?;
    for imp in program.imports {
        let name = imp.local_name().to_owned();
        if imp.path.relative_dots != 1 || name.starts_with('_') || name == "main" {
            continue;
        }
        let direct = root.join(&name);
        if imp.path.segments != [name.as_str()]
            && (direct.with_extension("phos").is_file() || direct.join(INIT_FILE).is_file())
        {
            return Err(format!("Mehrdeutiger Modul-Reexport {name} in {display}"));
        }
        if exports.insert(name.clone(), imp.path.segments).is_some() {
            return Err(format!("Doppelter Modul-Reexport {name} in {display}"));
        }
    }
    Ok(exports)
}

/// Lower a module selected by a from-import into the same ordinary import
/// used by a qualified path. Remaining symbols keep their original binding.
pub(crate) fn expand_reexports(
    program: &mut crate::ast::Program,
    lookup: impl Fn(&str) -> Option<PathBuf>,
) -> Result<(), String> {
    for decl in &mut program.from_imports {
        let Some(name) = &decl.path.root else {
            continue;
        };
        if !decl.path.segments.is_empty() {
            continue;
        }
        let Some(root) = lookup(name) else { continue };
        let exports = module_exports(&root)?;
        decl.symbols.retain(|symbol| {
            if !exports.contains_key(&symbol.name) || symbol.local_name() == "main" {
                return true;
            }
            let mut path = decl.path.clone();
            path.segments.push(symbol.name.clone());
            program.imports.push(crate::ast::ImportDecl {
                path,
                alias: symbol.alias.clone(),
                span: symbol.span,
            });
            false
        });
    }
    program.from_imports.retain(|decl| !decl.symbols.is_empty());
    Ok(())
}
