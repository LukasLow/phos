use super::*;

pub(super) fn resolve_entry_path(target: &Path) -> Result<PathBuf, CompileError> {
    if target.is_dir() {
        let Some(main_hl) = crate::source::named(target, "main").map_err(CompileError::Frontend)?
        else {
            return Err(CompileError::Frontend(format!(
                "Fehler: Kein ausführbarer Einstiegspunkt `main.phos` in `{}` gefunden.\n  Hinweis: Lege eine `main.phos` an oder gib eine explizite `.phos`-Datei an (z. B. `phos run datei.phos`).\n",
                target.display()
            )));
        };
        fs::canonicalize(&main_hl).map_err(|e| {
            CompileError::Io(format!(
                "Konnte `{}` nicht auflösen: {e}",
                main_hl.display()
            ))
        })
    } else {
        if !target.exists() {
            return Err(CompileError::Frontend(format!(
                "Fehler: Datei oder Ordner `{}` nicht gefunden.\n",
                target.display()
            )));
        }
        fs::canonicalize(target).map_err(|e| {
            CompileError::Io(format!("Konnte `{}` nicht auflösen: {e}", target.display()))
        })
    }
}

pub(super) fn sanitize_ident(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

pub(super) fn canonical_module_id(
    hl_path: &Path,
    root_dir: &Path,
    pkg_name: &str,
    is_entry: bool,
) -> String {
    let rel = hl_path.strip_prefix(root_dir).unwrap_or(hl_path);
    let is_init = !is_entry && crate::source::is_init(hl_path);

    let mut parts: Vec<String> = Vec::new();
    let target_rel = if is_init {
        rel.parent().unwrap_or_else(|| Path::new(""))
    } else {
        rel
    };

    for comp in target_rel.components() {
        if let Component::Normal(os) = comp {
            let s = os.to_string_lossy();
            let clean = s.strip_suffix(".phos").unwrap_or(&s);
            if !clean.is_empty() {
                parts.push(sanitize_ident(clean));
            }
        }
    }

    if parts.is_empty() {
        if is_init {
            format!("pkg_{}", sanitize_ident(pkg_name))
        } else {
            "main".to_string()
        }
    } else {
        parts.join("__")
    }
}

fn resolve_local_candidate(
    base_dir: &Path,
    segments: &[String],
    hl_display: &str,
    span: Span,
    orig: &ModulePath,
    export_root: Option<&Path>,
) -> Result<Option<PathBuf>, CompileError> {
    local_module_file_with_policy(
        base_dir,
        segments,
        || {
            format!(
                "Fehler [{hl_display}:{}]: Mehrdeutiger Modul-Import `{}`",
                span.line,
                orig.display_str()
            )
        },
        export_root,
    )
}

pub(super) fn local_module_file(
    base_dir: &Path,
    segments: &[String],
    ambiguity: impl Fn() -> String,
) -> Result<Option<PathBuf>, CompileError> {
    local_module_file_with_policy(base_dir, segments, ambiguity, None)
}

pub(super) fn local_module_file_with_policy(
    base_dir: &Path,
    segments: &[String],
    ambiguity: impl Fn() -> String,
    export_root: Option<&Path>,
) -> Result<Option<PathBuf>, CompileError> {
    crate::source::module_file_with_policy(base_dir, segments, ambiguity, export_root)
        .map_err(CompileError::Frontend)?
        .map(|p| {
            fs::canonicalize(p)
                .map_err(|e| CompileError::Io(format!("Konnte Pfad nicht auflösen: {e}")))
        })
        .transpose()
}

#[allow(clippy::too_many_arguments)]
pub(super) fn resolve_package_import<'a>(
    graph: &'a Graph,
    owner: &'a Package,
    path: &ModulePath,
    file: &Path,
    display: &str,
    span: Span,
    std_names: &HashSet<String>,
    export: bool,
) -> Result<(&'a Package, ResolvedPathResult), CompileError> {
    if owner.manifestless_file && path.root.is_some() {
        return Err(CompileError::Frontend(format!(
            "Fehler [{display}:{}]: Projektabsolute Imports und externe Pakete benötigen eine `phos.toml`. Lege darin `name = \"...\"` und bei Bedarf `[deps]` an.\n",
            span.line,
        )));
    }
    let owner = if let Some(root) = &path.root {
        match (root == &owner.manifest.name, graph.dependency(owner, root)) {
            (true, None) => owner,
            (false, Some(dep)) => dep,
            (true, Some(_)) => return Err(ambiguous_root(root, display, span)),
            (false, None) => return Err(unknown_root(root, display, span)),
        }
    } else {
        owner
    };
    if path.root.is_some()
        && path.segments.is_empty()
        && !owner.prefix.is_empty()
        && owner.prefix != graph.root.prefix
    {
        if export {
            crate::source::require_export_source(&owner.entry, &owner.manifest.root_dir)
                .map_err(CompileError::Frontend)?;
        }
        let mod_id = canonical_module_id(
            &owner.entry,
            &owner.manifest.root_dir,
            &owner.manifest.name,
            false,
        );
        return Ok((
            owner,
            ResolvedPathResult::Local {
                mod_id: format!("{}{mod_id}", owner.prefix),
                file_path: owner.entry.clone(),
            },
        ));
    }
    let mut result = resolve_module_path_with_policy(
        path,
        file,
        display,
        span,
        &owner.manifest,
        std_names,
        export,
    )?;
    if let ResolvedPathResult::Local { mod_id, .. } = &mut result {
        mod_id.insert_str(0, &owner.prefix)
    }
    Ok((owner, result))
}

pub(super) fn rooted_module_file(
    base: &Path,
    path: &ModulePath,
    display: &str,
    span: Span,
) -> Result<PathBuf, CompileError> {
    rooted_module_file_with_policy(base, path, display, span, None)
}

fn rooted_module_file_with_policy(
    base: &Path,
    path: &ModulePath,
    display: &str,
    span: Span,
    export_root: Option<&Path>,
) -> Result<PathBuf, CompileError> {
    resolve_local_candidate(base, &path.segments, display, span, path, export_root)?.ok_or_else(|| {
        let expected = base.join(path.segments.iter().collect::<PathBuf>());
        CompileError::Frontend(format!(
            "Fehler [{display}:{}]: Modul `{}` nicht gefunden (erwartet `{}.phos` oder `{}/__init__.phos`).\n",
            span.line, path.display_str(), expected.display(), expected.display()
        ))
    })
}

pub(super) fn resolve_module_path(
    path: &ModulePath,
    current_file: &Path,
    hl_display: &str,
    span: Span,
    manifest: &PackageManifest,
    std_names: &HashSet<String>,
) -> Result<ResolvedPathResult, CompileError> {
    resolve_module_path_with_policy(
        path,
        current_file,
        hl_display,
        span,
        manifest,
        std_names,
        false,
    )
}

fn resolve_module_path_with_policy(
    path: &ModulePath,
    current_file: &Path,
    hl_display: &str,
    span: Span,
    manifest: &PackageManifest,
    std_names: &HashSet<String>,
    export: bool,
) -> Result<ResolvedPathResult, CompileError> {
    if !path.is_bare() {
        let base = if path.root.is_some() {
            &manifest.root_dir
        } else {
            current_file.ancestors().nth(path.relative_dots)
                .filter(|dir| dir.starts_with(&manifest.root_dir))
                .ok_or_else(|| CompileError::Frontend(format!(
                    "Fehler [{hl_display}:{}]: Relativer Import '{}' verlässt das Projektverzeichnis ('{}').\n",
                    span.line, path.display_str(), manifest.root_dir.display()
                )))?
        };
        let file_path = rooted_module_file_with_policy(
            base,
            path,
            hl_display,
            span,
            export.then_some(manifest.root_dir.as_path()),
        )?;
        let mod_id = canonical_module_id(&file_path, &manifest.root_dir, &manifest.name, false);
        return Ok(ResolvedPathResult::Local { mod_id, file_path });
    }

    // Legacy stdlib overrides may only provide the built-in core.
    if path.segments == ["core"] && !std_names.contains("core") {
        return Ok(ResolvedPathResult::Core);
    }

    let name = path.segments.join("__");
    if !path.segments.is_empty()
        && path.segments.iter().all(|s| !s.contains("__"))
        && std_names.contains(&name)
    {
        return Ok(ResolvedPathResult::Std(name));
    }
    // Export diagnostics must not examine additional, unadmitted local inputs.
    let suggestion = if export {
        None
    } else {
        local_import_suggestion(path, current_file, manifest, std_names)
    };
    let hint = suggestion.map(|suggested| format!(
        "Hinweis: Das lokale Modul existiert. Verwende den Modulpfad `{suggested}`, z. B. `import {suggested}`."
    )).unwrap_or_else(|| {
        "Lokale Module mit Punkt, Projekte und Abhängigkeiten mit zitiertem Namen importieren."
            .to_owned()
    });
    Err(CompileError::Frontend(format!(
        "Fehler [{hl_display}:{}]: Unbekanntes Stdlib-Paket `{}`. {hint}\n",
        span.line,
        path.display_str()
    )))
}

// Only suggest paths. Bare names must never silently resolve to a local file.
pub(crate) fn local_import_suggestion(
    path: &ModulePath,
    current: &Path,
    manifest: &PackageManifest,
    std_names: &HashSet<String>,
) -> Option<String> {
    if !path.is_bare() || path.segments == ["core"] || std_names.contains(&path.segments.join("__"))
    {
        return None;
    }
    let dir = current.parent()?;
    let depth = dir
        .strip_prefix(&manifest.root_dir)
        .ok()?
        .components()
        .count();
    let (segments, dots, file) = match path.segments.as_slice() {
        [first, rest @ ..] if first == &manifest.name && !rest.is_empty() => {
            // A bare `project:helper` may mean a project prefix or a real
            // local `project/helper` module. Never choose between different
            // targets, or prefer one interpretation over an ambiguous other.
            let project = local_module_file(&manifest.root_dir, rest, String::new).ok()?;
            let relative = local_module_file(dir, &path.segments, String::new).ok()?;
            let file = project?;
            if relative.is_some_and(|other| other != file) {
                return None;
            }
            (rest, depth + 1, file)
        }
        segments => (
            segments,
            1,
            local_module_file(dir, segments, String::new).ok()??,
        ),
    };
    if file == current || !file.starts_with(&manifest.root_dir) {
        return None;
    }
    Some(format!("{}{}", ".".repeat(dots), segments.join(":")))
}

pub(super) fn ambiguous_root(root: &str, display: &str, span: Span) -> CompileError {
    CompileError::Frontend(format!(
        "Fehler [{display}:{}]: Mehrdeutiger Name '{root}' für Projekt und Abhängigkeit.\n",
        span.line
    ))
}

pub(super) fn unknown_root(root: &str, display: &str, span: Span) -> CompileError {
    CompileError::Frontend(format!(
        "Fehler [{display}:{}]: Unbekannte Abhängigkeit oder unbekannter Projektname `{root}` in phos.toml.\n",
        span.line
    ))
}
