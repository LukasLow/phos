use super::{INIT_FILE, init_file};
use std::path::{Path, PathBuf};

/// Resolve static module bindings without visiting unrelated modules or
/// executing the entry point. Only explicit, package-local imports qualify.
pub fn module_exports(
    root: &Path,
) -> Result<std::collections::BTreeMap<String, Vec<String>>, String> {
    match init_file(root) {
        Some(entry) => file_exports(&entry),
        None => Ok(Default::default()),
    }
}

pub(super) fn file_exports(
    entry: &Path,
) -> Result<std::collections::BTreeMap<String, Vec<String>>, String> {
    file_exports_with_policy(entry, None)
}

pub(super) fn file_exports_with_policy(
    entry: &Path,
    export_root: Option<&Path>,
) -> Result<std::collections::BTreeMap<String, Vec<String>>, String> {
    let mut exports = std::collections::BTreeMap::new();
    let root = entry.parent().ok_or("Modulpfad fehlt")?;
    let display = entry.to_string_lossy();
    let source = if let Some(root) = export_root {
        super::read_export_text(entry, root)?
    } else {
        if entry.is_symlink() {
            return Ok(exports);
        }
        std::fs::read_to_string(entry).map_err(|e| format!("{display}: {e}"))?
    };
    if !source.contains("include") {
        return Ok(exports);
    }
    // Keep source line numbers while ignoring template bodies and API examples.
    // The ordinary parser still handles aliases, blocks and multi-imports.
    let mut imports = String::new();
    let mut block = false;
    let mut continued = false;
    let mut names = std::collections::HashSet::new();
    for line in crate::api::code_lines(&source) {
        let code = line.split('#').next().unwrap().trim_end();
        if !code.is_empty() && !code.starts_with(char::is_whitespace) {
            let mut words = code.split_whitespace();
            if matches!(
                words.next(),
                Some("def" | "const" | "type" | "unit" | "templ")
            ) && let Some(word) = words.next()
                && !word.contains(':')
            {
                names.insert(word.split(['(', '[', '=']).next().unwrap().to_owned());
            }
            block = code
                .strip_prefix("include")
                .is_some_and(|tail| tail.trim() == ":");
        }
        if block
            || continued
            || code.strip_prefix("from").is_some_and(|tail| {
                tail.starts_with(char::is_whitespace)
                    && tail.split_whitespace().nth(1) == Some("include")
            })
            || code
                .strip_prefix("include")
                .is_some_and(|tail| tail.starts_with(char::is_whitespace))
        {
            continued = (continued || code.contains('(')) && !code.contains(')');
            imports.push_str(line);
        }
        imports.push('\n');
    }
    let program = crate::lexer::lex(&imports, &display)
        .and_then(|tokens| crate::parser::parse(tokens, &display))
        .map_err(|err| err.render(&source))?;
    for decl in &program.from_imports {
        names.extend(
            decl.symbols
                .iter()
                .map(|symbol| symbol.local_name().to_owned()),
        );
    }
    for imp in program.imports {
        let name = imp.local_name().to_owned();
        if imp.path.relative_dots != 1 || name == "main" {
            return Err(format!(
                "Modul-Include in {display} erwartet einen relativen Pfad mit einem Punkt und einen Namen außer main"
            ));
        }
        // A consumer may resolve this route without ever compiling the router.
        super::check_internal(&imp.path.segments, root, Some(root))?;
        if names.contains(&name) {
            return Err(format!("Mehrdeutiger Name {name} in {display}"));
        }
        let direct = root.join(&name);
        if super::is_init(entry)
            && imp.path.segments != [name.as_str()]
            && (direct.with_extension("phos").is_file() || direct.join(INIT_FILE).is_file())
        {
            return Err(format!("Mehrdeutiger Modul-Reexport {name} in {display}"));
        }
        if exports.insert(name.clone(), imp.path.segments).is_some() {
            return Err(format!("Doppelter Modul-Reexport {name} in {display}"));
        }
    }
    // A sibling alias can itself name an included module. Resolve the
    // first segment here, independent of declaration order.
    let routes = exports.clone();
    for (name, path) in &mut exports {
        let mut seen = std::collections::HashSet::new();
        while let Some(next) = routes.get(&path[0]) {
            if next.as_slice() == [path[0].as_str()] {
                break;
            }
            if !seen.insert(path[0].clone()) {
                return Err(format!("Zyklisches include für {name} in {display}"));
            }
            path.splice(..1, next.iter().cloned());
        }
    }
    Ok(exports)
}

/// Lower a module selected by a from-import into the same ordinary import
/// used by a qualified path. Remaining symbols keep their original binding.
pub(crate) fn expand_reexports(
    program: &mut crate::ast::Program,
    file: &Path,
    project: &Path,
    project_name: &str,
    lookup: impl Fn(&str) -> Option<PathBuf>,
) -> Result<(), String> {
    expand_reexports_with_policy(program, file, project, project_name, lookup, false)
}

pub(crate) fn expand_reexports_with_policy(
    program: &mut crate::ast::Program,
    file: &Path,
    project: &Path,
    project_name: &str,
    lookup: impl Fn(&str) -> Option<PathBuf>,
    export: bool,
) -> Result<(), String> {
    // The compiler and mod graph both expand active imports here.
    let check = |path: &crate::ast::ModulePath| -> Result<(), String> {
        if path.is_bare() || !path.segments.iter().any(|part| part == "_internal") {
            return Ok(());
        }
        let base = if path.root.is_some() {
            project
        } else {
            let Some(base) = file.ancestors().nth(path.relative_dots) else {
                return Err(format!(
                    "Import verlässt das Projekt: {}",
                    path.display_str()
                ));
            };
            base
        };
        let caller = if path
            .root
            .as_deref()
            .is_some_and(|name| name != project_name)
        {
            None
        } else {
            file.parent()
        };
        super::check_internal(&path.segments, base, caller)
            .map_err(|error| format!("{}:{}: {error}", file.display(), path.span.line))
    };
    if program.imports.iter().any(|imp| imp.exported) {
        file_exports_with_policy(file, export.then_some(project))?;
    }
    for decl in &mut program.from_imports {
        check(&decl.path)?;
        let base = if let Some(name) = &decl.path.root {
            let Some(root) = lookup(name) else { continue };
            root
        } else if decl.path.relative_dots > 0 {
            let Some(dir) = file
                .ancestors()
                .nth(decl.path.relative_dots)
                .filter(|dir| dir.starts_with(project))
            else {
                continue;
            };
            dir.to_owned()
        } else {
            continue;
        };
        // A quoted import belongs to its admitted target package; a
        // relative import belongs to the current source's package.
        let export_root = export.then_some(if decl.path.root.is_some() {
            base.as_path()
        } else {
            project
        });
        let Some(entry) = super::module_file_with_policy(
            &base,
            &decl.path.segments,
            || format!("Mehrdeutiger Modul-Import {}", decl.path.display_str()),
            export_root,
        )?
        else {
            continue;
        };
        let exports = file_exports_with_policy(&entry, export_root)?;
        if decl.exported
            && let Some(symbol) = decl
                .symbols
                .iter()
                .find(|symbol| exports.contains_key(&symbol.name))
        {
            return Err(format!(
                "Für ein Modul bitte include {}:{} verwenden, from … include bindet einzelne Symbole",
                decl.path.display_str(),
                symbol.name
            ));
        }
        decl.symbols.retain(|symbol| {
            if !exports.contains_key(&symbol.name) || symbol.local_name() == "main" {
                return true;
            }
            let mut path = decl.path.clone();
            path.segments.push(symbol.name.clone());
            program.imports.push(crate::ast::ImportDecl {
                exported: decl.exported,
                path,
                alias: symbol.alias.clone(),
                span: symbol.span,
            });
            false
        });
    }
    program.from_imports.retain(|decl| !decl.symbols.is_empty());
    for imp in &program.imports {
        check(&imp.path)?;
    }
    Ok(())
}
