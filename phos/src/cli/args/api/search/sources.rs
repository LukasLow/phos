use super::{Hit, Options, Source, manifest, symbols};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, Metadata};
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};

fn project_root(root: Option<&Path>) -> Result<PathBuf, String> {
    let start = root.unwrap_or(Path::new("."));
    let current = start
        .canonicalize()
        .map_err(|e| format!("{}: {e}", start.display()))?;
    if !current.is_dir() {
        return Err(format!("Kein Projektordner: {}", current.display()));
    }
    if root.is_none() {
        for dir in current.ancestors() {
            if ["phos.toml", ".git"]
                .iter()
                .any(|name| dir.join(name).symlink_metadata().is_ok())
            {
                return Ok(dir.to_owned());
            }
        }
    }
    Ok(current)
}

fn same_file(a: &Metadata, b: &Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        a.dev() == b.dev() && a.ino() == b.ino()
    }
    #[cfg(not(unix))]
    {
        a.len() == b.len() && a.modified().ok() == b.modified().ok()
    }
}

fn read(path: &Path, info: &Metadata, max: u64) -> Result<String, String> {
    let too_large = || format!("{}: größer als {max} Byte", path.display());
    if info.len() > max {
        return Err(too_large());
    }
    let error = |e: io::Error| format!("{}: {e}", path.display());
    let file = File::open(path).map_err(error)?;
    let opened = file.metadata().map_err(error)?;
    if !opened.is_file() || !same_file(info, &opened) {
        return Err(format!("Datei beim Öffnen ersetzt: {}", path.display()));
    }
    let mut data = String::new();
    file.take(max + 1)
        .read_to_string(&mut data)
        .map_err(error)?;
    if data.len() as u64 > max {
        return Err(too_large());
    }
    Ok(data)
}

// Check each component before processing '..', even for absolute paths.
fn dependency_dir(root: &Path, base: &Path, path: &Path) -> Result<PathBuf, String> {
    let mut dir = base.to_owned();
    for part in path.components() {
        match part {
            Component::CurDir => continue,
            Component::ParentDir => {
                dir.pop();
                continue;
            }
            Component::Prefix(_) if !path.is_absolute() => {
                return Err("Mehrdeutiger Abhängigkeitspfad".into());
            }
            _ => dir.push(part),
        }
        let info = dir
            .symlink_metadata()
            .map_err(|e| format!("{}: {e}", dir.display()))?;
        if info.is_symlink() {
            return Err(format!(
                "Symbolischer Link im Abhängigkeitspfad: {}",
                dir.display()
            ));
        }
        if !info.is_dir() {
            return Err(format!("Kein Abhängigkeitsordner: {}", dir.display()));
        }
    }
    let dir = dir
        .canonicalize()
        .map_err(|e| format!("{}: {e}", dir.display()))?;
    if root.starts_with(&dir) {
        return Err(format!(
            "Abhängigkeit darf nicht das Projekt enthalten: {}",
            dir.display()
        ));
    }
    Ok(dir)
}

type Libraries = BTreeMap<(PathBuf, Option<String>), String>;

fn dependencies(root: &Path, extra: &[&Path]) -> Result<Libraries, String> {
    let mut libs = Libraries::new();
    let path = root.join("phos.toml");
    match path.symlink_metadata() {
        Ok(info) if info.is_file() => {
            let text = read(&path, &info, 1 << 20)?;
            // Consult the lockfile only when a non-path dependency occurs.
            let mut offline = None;
            manifest::read(&text, |alias, value| {
                let (dir, context) = if let Some(value) = value {
                    (dependency_dir(root, root, Path::new(value))?, None)
                } else {
                    let entries = offline.get_or_insert_with(|| {
                        phos::packages::offline_entries_with_identity(&path).unwrap_or_default()
                    });
                    let entry = entries.get(&alias).ok_or_else(|| {
                        format!("{alias} nicht lokal aufgelöst, ggf. --dep verwenden")
                    })?;
                    let parent = entry.path.parent().ok_or_else(|| {
                        format!("{alias} nicht lokal aufgelöst, ggf. --dep verwenden")
                    })?;
                    (
                        dependency_dir(root, root, parent)?,
                        entry.git_context.clone(),
                    )
                };
                libs.entry((dir, context)).or_insert(alias);
                Ok(())
            })?;
        }
        Err(e) if e.kind() != io::ErrorKind::NotFound => {
            return Err(format!("{}: {e}", path.display()));
        }
        _ => {}
    }
    if !extra.is_empty() {
        let cwd = project_root(Some(Path::new(".")))?;
        for path in extra {
            let dir = dependency_dir(root, &cwd, path)?;
            let name = dir
                .file_name()
                .ok_or("Abhängigkeit ohne Namen")?
                .to_string_lossy()
                .into_owned();
            if !libs.keys().any(|(path, _)| path == &dir) {
                libs.entry((dir, None)).or_insert(name);
            }
        }
    }
    Ok(libs)
}

fn walk(
    root: &Path,
    source: Source,
    alias: &str,
    excluded: &BTreeSet<PathBuf>,
    add: &mut impl FnMut(Hit),
) -> Result<(), String> {
    let packages =
        (source == Source::Stdlib).then(|| phos::stdlib_loader::available_std_packages(root));
    let mut routes = BTreeMap::<PathBuf, PathBuf>::new();
    let mut includes = BTreeMap::<PathBuf, Vec<String>>::new();
    let mut dirs = vec![root.to_owned()];
    while let Some(dir) = dirs.pop() {
        let namespace = packages.as_ref().is_some_and(|packages| {
            let name = dir
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace(std::path::MAIN_SEPARATOR, "__");
            !packages.contains(&name)
        });
        let error = |e: io::Error| format!("{}: {e}", dir.display());
        let mut entries = fs::read_dir(&dir)
            .map_err(error)?
            .collect::<io::Result<Vec<_>>>()
            .map_err(error)?;
        // Routers register aliases before any sibling or descendant is scanned.
        entries.sort_by_key(|e| !phos::source::is_init(&e.path()));
        for item in entries {
            let path = item.path();
            let ty = item.file_type().map_err(error)?;
            if ty.is_dir() {
                let name = item.file_name();
                let name = name.to_string_lossy();
                if !name.starts_with('.')
                    && !matches!(&*name, "target" | "node_modules")
                    && !path.ends_with("vendor/phos")
                    && !excluded.contains(&path)
                {
                    dirs.push(path);
                }
                continue;
            }
            let single = !phos::source::is_init(&path)
                && packages.as_ref().is_some_and(|packages| {
                    phos::source::stdlib_file_id(path.strip_prefix(root).unwrap())
                        .is_some_and(|name| packages.contains(&name))
                });
            if (namespace && !single) || !ty.is_file() || !phos::source::is_source(&path) {
                continue;
            }
            if single
                && path
                    .with_extension("")
                    .join(phos::source::INIT_FILE)
                    .is_file()
            {
                return Err(format!("Mehrdeutiges Stdlib-Modul {}", path.display()));
            }
            let info = path.symlink_metadata().map_err(error)?;
            if !info.is_file() {
                continue;
            }
            let data = read(&path, &info, 4 << 20)?;
            let rel = path.strip_prefix(root).unwrap();
            let mut module = rel.with_extension("");
            if phos::source::is_init(&path) {
                module.pop();
            }
            let physical = module.clone();
            if let Some((base, name)) = module
                .ancestors()
                .find_map(|dir| routes.get(dir).map(|name| (dir, name)))
            {
                module = name.join(module.strip_prefix(base).unwrap());
            }
            let prefix = std::iter::once(alias)
                .filter(|s| !s.is_empty())
                .map(|alias| format!("{alias:?}"))
                .chain(module.iter().map(|s| s.to_string_lossy().into_owned()))
                .map(|s| format!("{s}:"))
                .collect::<String>();
            let relative = rel
                .to_string_lossy()
                .replace(std::path::MAIN_SEPARATOR, "/");
            let file = match source {
                Source::Deps => path.display().to_string(),
                Source::Stdlib => format!("stdlib/{relative}"),
                _ => relative,
            };
            if phos::source::is_init(&path) && data.contains("include") {
                let aliases = if source == Source::Stdlib {
                    BTreeMap::new()
                } else {
                    phos::source::module_exports(&dir)?
                };
                for (name, segments) in &aliases {
                    let target = physical.join(segments.iter().collect::<PathBuf>());
                    routes.insert(target, module.join(name));
                }
                for (segments, symbols) in super::super::sources::exports(&data) {
                    let mut target = physical.clone();
                    if let Some(route) = aliases.get(&segments[0]) {
                        target.extend(route);
                        target.extend(&segments[1..]);
                    } else {
                        target.extend(segments);
                    }
                    for (original, public) in symbols {
                        // Propagate re-exports from ancestors through this router.
                        let mut names = includes
                            .get(&physical.join(&public))
                            .cloned()
                            .unwrap_or_default();
                        names.push(format!("{prefix}{public}"));
                        includes
                            .entry(target.join(original))
                            .or_default()
                            .extend(names);
                    }
                }
            }
            let program = data
                .contains("docs")
                .then(|| super::super::sources::declarations(&data, &file).ok())
                .flatten();
            let internal = source == Source::Stdlib && !single && !phos::source::is_init(&path);
            if !internal && let Some(module) = program.as_ref().and_then(|p| p.module_docs.as_ref())
            {
                add(Hit {
                    source,
                    kind: "module",
                    name: prefix.trim_end_matches(':').to_owned(),
                    description: module
                        .docs
                        .summary
                        .iter()
                        .chain(&module.docs.description)
                        .map(|s| s.trim())
                        .collect::<Vec<_>>()
                        .join("\n"),
                    file: file.clone(),
                    line: module.span.line,
                });
            }
            let apis = program.as_ref().map_or(&[][..], |p| p.apis.as_slice());
            for sym in symbols::scan(&data, apis) {
                let receiver = sym.name.split('.').next().unwrap_or_default();
                if let Some(names) = includes.get(&physical.join(receiver)) {
                    for public in names {
                        add(Hit {
                            source,
                            kind: sym.kind,
                            name: format!("{public}{}", &sym.name[receiver.len()..]),
                            description: sym.description.clone(),
                            file: file.clone(),
                            line: sym.line,
                        });
                    }
                }
                if !internal {
                    add(Hit {
                        source,
                        kind: sym.kind,
                        name: format!("{prefix}{}", sym.name),
                        description: sym.description,
                        file: file.clone(),
                        line: sym.line,
                    });
                }
            }
        }
    }
    Ok(())
}

pub(super) fn search(opts: &Options<'_>, mut add: impl FnMut(Hit)) -> Result<(), String> {
    if opts.wants(Source::Core) {
        super::builtins::collect(&mut add);
    }
    let view = if opts.wants(Source::Stdlib)
        && (!phos::embedded_stdlib::bundled_files().is_empty()
            || std::env::var_os("PHOS_STDLIB").is_some_and(|s| !s.is_empty()))
    {
        let view = phos::embedded_stdlib::Inspection::open().map_err(|e| e.to_string())?;
        walk(&view.root, Source::Stdlib, "", &BTreeSet::new(), &mut add)?;
        Some(view)
    } else {
        None
    };
    if opts.wants(Source::Project) || opts.wants(Source::Deps) {
        let root = project_root(opts.root)?;
        let libs = dependencies(&root, &opts.deps)?;
        let mut excluded = libs
            .keys()
            .map(|(path, _)| path.clone())
            .collect::<BTreeSet<_>>();
        if opts.wants(Source::Deps) {
            for ((dir, context), alias) in &libs {
                // Separate Git origins used to have separate source trees. A
                // shared tree must not hide a module route of another origin.
                let dependency_excluded = libs
                    .keys()
                    .filter(|(_, other)| context.is_none() || other.is_none() || context == other)
                    .map(|(path, _)| path.clone())
                    .collect();
                walk(dir, Source::Deps, alias, &dependency_excluded, &mut add)?;
            }
        }
        if opts.wants(Source::Project) {
            // Avoid listing the compiler's own stdlib a second time in its checkout.
            if let Some(view) = view
                && let Ok(dir) = view.root.canonicalize()
            {
                excluded.insert(dir);
            }
            let manifest = root.join("phos.toml");
            let project = manifest
                .symlink_metadata()
                .ok()
                .filter(|m| m.is_file())
                .and_then(|_| phos::manifest::parse_manifest(&manifest).ok())
                .map(|m| m.name)
                .unwrap_or_default();
            walk(&root, Source::Project, &project, &excluded, &mut add)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn search_uses_manifest_aliases_and_excludes_namespace_files() {
        let root = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("phos-search-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());
        let project = root.join("app");
        let dependency = root.join("lib");
        fs::create_dir(&project).unwrap();
        fs::create_dir(&dependency).unwrap();
        fs::write(
            project.join("phos.toml"),
            r#"name = "myproj"
[deps.wire]
path = "../lib"
"#,
        )
        .unwrap();
        fs::write(
            project.join("main.phos"),
            "def double(value Int) -> Int:\n    return value * 2",
        )
        .unwrap();
        fs::write(dependency.join("__init__.phos"), "def connect():").unwrap();
        let mut names = Vec::new();
        let opts = Options {
            root: Some(&project),
            source: Some(Source::Project),
            ..Default::default()
        };
        search(&opts, |h| names.push(h.name)).unwrap();
        let opts = Options {
            source: Some(Source::Deps),
            ..opts
        };
        search(&opts, |h| names.push(h.name)).unwrap();
        assert_eq!(names, [r#""myproj":main:double"#, r#""wire":connect"#]);

        let stdlib = root.join("std");
        let http = stdlib.join("web/http");
        fs::create_dir_all(&http).unwrap();
        fs::write(stdlib.join("bit.phos"), "def insert():").unwrap();
        fs::write(stdlib.join("web/other.phos"), "def internal():").unwrap();
        fs::write(
            http.join("__init__.phos"),
            "from .requests include send as get\n",
        )
        .unwrap();
        fs::write(
            http.join("requests.phos"),
            "def send():\n    print(42)\ndef private():",
        )
        .unwrap();
        let mut hits = vec![];
        walk(&stdlib, Source::Stdlib, "", &BTreeSet::new(), &mut |h| {
            hits.push(h.name)
        })
        .unwrap();
        hits.sort();
        assert_eq!(hits, ["bit:insert", "web:http:get", "web:other:internal"]);
        fs::create_dir(stdlib.join("bit")).unwrap();
        fs::write(stdlib.join("bit/__init__.phos"), "def insert():").unwrap();
        assert!(
            walk(&stdlib, Source::Stdlib, "", &BTreeSet::new(), &mut |_| {})
                .unwrap_err()
                .contains("Mehrdeutig")
        );
    }
}
