use super::search::symbols;
use super::sources::{files, module, read};
use phos::{
    ast::ModulePath, embedded_stdlib::Inspection, lexer, manifest, packages, parser, source,
};
use std::path::{Path, PathBuf};

pub(super) const SKILL: &str = r#"phos api docs IMPORTPFAD [--errors]
phos api docs NAME --file DATEI [--errors]

Liest API-Blöcke samt docs, Beispielen und Verweisen direkt aus dem Quelltext.
Beim Modul steht api module vor den Deklarationen und Reexporten. Mit einem
Namen hinter dem Doppelpunkt erhältst du nur die gewählte Definition.
Beispiele werden weder ausgeführt noch als Tests gezählt. --errors zeigt nur
den Fehlertyp. Die Abfrage benötigt weder Kompilierung noch Netzwerkzugriff.
Ein Punkt beginnt im aktuellen Ordner, zwei Punkte im übergeordneten.
Doppelte Anführungszeichen kennzeichnen Projekte oder Abhängigkeiten.
In der Shell erhalten einfache Anführungszeichen diese Zeichen.

phos api docs core:compute:popcount
phos api docs .utils
phos api docs '"data_list"'   (bei eingetragenem Paket)
phos api docs '"myproj":main'
phos api docs '"database":client:connect'
phos api docs double --file main.phos
phos api docs web:http   (mit verfügbarer Stdlib)"#;

// Let the language parser enforce the same syntax as an import. In particular,
// a bare name must never fall back to a project or dependency alias.
fn parse_path(query: &str) -> Result<ModulePath, String> {
    let source = format!("import {query}\n");
    let file = "<phos api docs>";
    let program = lexer::lex(&source, file)
        .and_then(|tokens| parser::parse(tokens, file))
        .map_err(|e| e.render(&source))?;
    if let [import] = program.imports.as_slice()
        && import.path.display_str() == query
    {
        return Ok(import.path.clone());
    }
    Err(format!("Ungültiger Importpfad {query:?}"))
}

fn resolve(
    query: &str,
    cwd: &Path,
    stdlib: &mut Option<Inspection>,
) -> Result<(PathBuf, Option<String>), String> {
    let (path, method) = match query.rsplit_once('.') {
        Some((prefix, method)) if prefix.contains(':') && !method.is_empty() => {
            (prefix, Some(method))
        }
        _ => (query, None),
    };
    let path = parse_path(path)?;
    let mut entry = None;
    let base = if let Some(alias) = &path.root {
        let project = manifest::discover_manifest(cwd)?;
        let deps = packages::offline_entries(&project.manifest_path)?;
        match (project.name == *alias, deps.get(alias)) {
            (true, Some(_)) => return Err(format!("Mehrdeutiger Paketname {alias:?}")),
            (true, None) => project.root_dir,
            (false, Some(file)) => {
                entry = Some(file.clone());
                file.parent().ok_or("Paketpfad fehlt")?.to_owned()
            }
            (false, None) => {
                return Err(format!(
                    "Unbekanntes oder offline nicht verfügbares Paket {alias:?}"
                ));
            }
        }
    } else if path.is_bare() {
        let view = Inspection::open().map_err(|e| e.to_string())?;
        let root = view.root.clone();
        *stdlib = Some(view);
        root
    } else {
        let root = manifest::discover_manifest(cwd)
            .map(|p| p.root_dir)
            .unwrap_or_else(|_| cwd.to_owned());
        cwd.ancestors()
            .nth(path.relative_dots - 1)
            .filter(|dir| dir.starts_with(&root))
            .ok_or("Relativer Import verlässt das Projekt")?
            .to_owned()
    };
    let packages = path
        .is_bare()
        .then(|| phos::stdlib_loader::available_std_packages(&base));
    let locate = |parts: &[String]| {
        if let Some(packages) = &packages {
            // A namespace alone has no API, even when it contains source files.
            let name = parts.join("__");
            if parts.len() < 2
                || parts.iter().any(|s| s.contains("__"))
                || !packages.contains(&name)
            {
                return Ok(None);
            }
            return phos::stdlib_loader::package_source(&base, &name).map(Some);
        }
        if parts.is_empty() && entry.is_some() {
            Ok(entry.clone())
        } else {
            source::module_file(&base, parts, || format!("Mehrdeutiges Modul {query}"))
        }
    };
    if method.is_none()
        && let Some(file) = locate(&path.segments)?
    {
        return Ok((file, None));
    }
    if let Some((name, prefix)) = path.segments.split_last()
        && (!prefix.is_empty() || path.root.is_some())
        && let Some(file) = locate(prefix)?
    {
        let symbol = method.map_or_else(|| name.clone(), |m| format!("{name}.{m}"));
        return Ok((file, Some(symbol)));
    }
    if path.is_bare() {
        return Err(format!(
            "Unbekanntes Stdlib-Modul {query}. Lokale Module mit Punkt und Paketnamen in doppelten Anführungszeichen angeben."
        ));
    }
    Err(format!("Unbekanntes Modul {query}"))
}

fn show(
    output: &mut String,
    path: &Path,
    name: Option<&str>,
    errors: bool,
    declarations: bool,
) -> Result<bool, String> {
    let (source, program) = read(path)?;
    Ok(show_source(
        output,
        &source,
        &program,
        name,
        errors,
        declarations,
    ))
}

fn show_source(
    output: &mut String,
    source: &str,
    program: &phos::ast::Program,
    name: Option<&str>,
    errors: bool,
    declarations: bool,
) -> bool {
    let apis = &program.apis;
    let mut found = false;
    let lines = source.lines().collect::<Vec<_>>();
    if !errors
        && name.is_none()
        && let Some(module) = &program.module_docs
    {
        for line in &lines[module.span.line - 1..module.last_line] {
            output.push_str(line);
            output.push('\n');
        }
        found = true;
    }
    for api in apis.iter().filter(|a| name.is_none_or(|n| n == a.name)) {
        found = true;
        if errors {
            output.push_str(&format!("errors {}\n", api.errors));
        } else {
            for line in &lines[api.span.line - 1..api.last_line] {
                output.push_str(line);
                output.push('\n');
            }
        }
    }
    // A module may contain public definitions without explicit API blocks.
    if declarations && !errors {
        for symbol in symbols::scan(source, apis) {
            if !symbol.name.starts_with('_')
                && name.is_none_or(|n| n == symbol.name)
                && !apis.iter().any(|a| a.name == symbol.name)
            {
                output.push_str(lines[symbol.line - 1].trim());
                output.push('\n');
                found = true;
            }
        }
    }
    found
}

fn show_exports(
    output: &mut String,
    path: &Path,
    name: Option<&str>,
    errors: bool,
    depth: usize,
) -> Result<bool, String> {
    if depth > 128 {
        return Err("Zu tief verschachteltes Symbol-Include".into());
    }
    let base = path.parent().ok_or("Modulpfad fehlt")?;
    let index = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let mut found = false;
    for (module, names) in super::sources::exports(&index) {
        for (original, public) in names {
            let renamed = public != original;
            let target = match name {
                None => original,
                Some(n) if n == public => original,
                Some(n) => match n
                    .strip_prefix(&public)
                    .filter(|suffix| suffix.starts_with('.'))
                {
                    Some(suffix) => format!("{original}{suffix}"),
                    None => continue,
                },
            };
            if !errors && (name.is_none() || renamed) {
                output.push_str(&public);
                output.push('\n');
            }
            let Some(file) = source::module_file(base, &module, || {
                format!("Mehrdeutiges Modul .{}", module.join(":"))
            })?
            else {
                continue;
            };
            found |= show(output, &file, Some(&target), errors, true)?
                || show_exports(output, &file, Some(&target), errors, depth + 1)?;
        }
    }
    Ok(found)
}

pub fn run(args: &[String]) -> Result<(), String> {
    let (query, rest) = args.split_first().ok_or("API-Name fehlt")?;
    let mut errors = false;
    let mut file = None;
    let mut options = rest.iter();
    while let Some(flag) = options.next() {
        match flag.as_str() {
            "--errors" if !errors => errors = true,
            "--file" if file.is_none() => {
                file = Some(Path::new(options.next().ok_or("Datei fehlt")?))
            }
            _ => return Err(format!("Unbekanntes Argument: {flag}")),
        }
    }
    let mut found = false;
    let mut output = String::new();
    if let Some(root) = file {
        let (prefix, name) = query.rsplit_once(':').unwrap_or(("", query));
        for path in files(root)? {
            let id = module(root, &path);
            if prefix.is_empty() || id == prefix || id == *query {
                found |= show(&mut output, &path, Some(name), errors, false)?;
            }
        }
    } else if let Some(rest) = query.strip_prefix(phos::compute::NAME)
        && (rest.is_empty() || rest.starts_with(':'))
    {
        let name = rest.strip_prefix(':');
        found = show_source(
            &mut output,
            phos::compute::SOURCE,
            &phos::compute::DECLARATIONS,
            name,
            errors,
            false,
        );
    } else {
        let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
        let mut stdlib = None;
        let (path, name) = resolve(query, &cwd, &mut stdlib)?;
        found = show(&mut output, &path, name.as_deref(), errors, true)?;
        found |= show_exports(&mut output, &path, name.as_deref(), errors, 0)?;
    }
    if !found {
        return Err(format!("Keine API für {query}"));
    }
    use std::io::{self, Write};
    match io::stdout().lock().write_all(output.as_bytes()) {
        Err(err) if err.kind() != io::ErrorKind::BrokenPipe => Err(err.to_string()),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn path_syntax_is_the_compilers_import_syntax() {
        let quoted = parse_path(r#""myproj":main"#).unwrap();
        assert_eq!(quoted.root.as_deref(), Some("myproj"));
        assert_eq!(quoted.segments, ["main"]);
        assert!(parse_path("myproj:main").unwrap().is_bare());
        assert_eq!(parse_path("..shared").unwrap().relative_dots, 2);
        for bad in ["../main", ".utils as other", "foo bar", "foo\nimport other"] {
            assert!(parse_path(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn docs_resolve_quoted_projects_dependencies_and_local_paths_offline() {
        let root = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("phos-api-docs-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());
        let project = root.join("app");
        let cwd = project.join("src");
        let dep = root.join("db");
        fs::create_dir_all(&cwd).unwrap();
        fs::create_dir(&dep).unwrap();
        fs::write(
            project.join("phos.toml"),
            r#"[package]
name = "myproj"
[deps]
database = { path = "../db" }
"#,
        )
        .unwrap();
        fs::write(dep.join("phos.toml"), "name = \"wire\"\n").unwrap();
        let db_entry = dep.join("__init__.phos");
        let client = dep.join("client.phos");
        let main = project.join("main.phos");
        let utils = cwd.join("utils.phos");
        for file in [&main, &client, &db_entry, &utils] {
            fs::write(file, "def example():\n    print(42)\n").unwrap();
        }
        let mut view = None;
        let mut target = |input| resolve(input, &cwd, &mut view);
        assert_eq!(target(r#""myproj":main"#).unwrap(), (main.clone(), None));
        assert_eq!(target("..main").unwrap(), (main, None));
        assert_eq!(target(".utils").unwrap(), (utils, None));
        assert_eq!(target(r#""database""#).unwrap(), (db_entry, None));
        assert_eq!(
            target(r#""database":client:example"#).unwrap(),
            (client, Some("example".to_owned()))
        );
        assert!(target(r#""missing":main"#).is_err());
        assert!(target("...main").is_err());
        assert!(view.is_none());
        assert!(!project.join("phos.lock").exists());
    }
}
