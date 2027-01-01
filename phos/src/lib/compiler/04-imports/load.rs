use super::*;

impl Driver {
    pub(super) fn load_module_graph(
        &self,
        target: &Path,
        ctx: &BuildContext,
        include_tests: bool,
        allow_standalone_file: bool,
    ) -> Result<(PackageManifest, Vec<ParsedModule>), CompileError> {
        self.load_module_graph_with_policy(target, ctx, include_tests, false, allow_standalone_file)
    }

    pub(super) fn load_module_graph_with_policy(
        &self,
        target: &Path,
        ctx: &BuildContext,
        include_tests: bool,
        offline: bool,
        allow_standalone_file: bool,
    ) -> Result<(PackageManifest, Vec<ParsedModule>), CompileError> {
        self.load_module_graph_with_source_policy(
            target,
            ctx,
            include_tests,
            offline,
            allow_standalone_file,
            None,
        )
    }

    pub(super) fn load_module_graph_with_source_policy(
        &self,
        target: &Path,
        ctx: &BuildContext,
        include_tests: bool,
        offline: bool,
        allow_standalone_file: bool,
        export_root: Option<&Path>,
    ) -> Result<(PackageManifest, Vec<ParsedModule>), CompileError> {
        let _timing = crate::timings::span("module-graph");
        let entry_path = resolve_entry_path(target)?;
        let local;
        let graph = if let Some(g) = &self.external {
            g
        } else if include_tests
            && (entry_path.starts_with(&self.stdlib_dir)
                || !entry_path
                    .ancestors()
                    .skip(1)
                    .any(|p| p.join("phos.toml").exists()))
        {
            local = Graph::standalone(entry_path.parent().unwrap());
            &local
        } else if allow_standalone_file {
            local = match crate::manifest::discover_file_manifest(&entry_path)
                .map_err(CompileError::Frontend)?
            {
                Some(manifest) => packages::local(manifest, &self.cache_dir, offline)
                    .map_err(|e| CompileError::Frontend(format!("Fehler: {e}\n")))?,
                None => Graph::standalone_file(&entry_path),
            };
            &local
        } else {
            let manifest = discover_manifest(&entry_path).map_err(CompileError::Frontend)?;
            local = packages::local(manifest, &self.cache_dir, offline)
                .map_err(|e| CompileError::Frontend(format!("Fehler: {e}\n")))?;
            &local
        };
        let mut manifest = graph.root.manifest.clone();
        let entry_id = format!(
            "{}{}",
            graph.root.prefix,
            canonical_module_id(&entry_path, &manifest.root_dir, &manifest.name, true)
        );
        if self.external.is_some() {
            manifest.name = graph.root.prefix.clone();
        }
        let std_names = available_std_packages(&self.stdlib_dir);

        let mut visited: HashSet<String> = HashSet::new();
        let mut visiting: HashSet<String> = HashSet::new();
        let mut ordered: Vec<ParsedModule> = Vec::new();

        let mut registry = crate::registry::Registry::default();
        let mut readers = HashSet::new();
        self.visit_module(
            ctx,
            &entry_id,
            &entry_path,
            true,
            include_tests,
            graph,
            &graph.root,
            &std_names,
            &mut visited,
            &mut visiting,
            &mut ordered,
            &registry,
            &mut readers,
            export_root,
        )?;

        registry.freeze();
        for module in &mut ordered {
            if readers.contains(&module.name) {
                let mut program = crate::templ::expand_module_with_policy(
                    Path::new(&module.hl_display),
                    &module.hl_source,
                    &registry,
                    include_tests && module.is_entry,
                    if export_root.is_some() {
                        Some(
                            &graph
                                .export_owner(Path::new(&module.hl_display))
                                .ok_or_else(|| {
                                    CompileError::Frontend("Export-Paket fehlt.".into())
                                })?
                                .manifest
                                .root_dir,
                        )
                    } else {
                        None
                    },
                    export_root.is_some()
                        && graph
                            .export_owner(Path::new(&module.hl_display))
                            .is_some_and(|p| !p.prefix.is_empty()),
                )
                .map_err(CompileError::Frontend)?;
                evaluate_program(&mut program, ctx, &module.hl_display)
                    .map_err(|e| CompileError::Frontend(e.render(&module.hl_source)))?;
                if export_root.is_some() {
                    let file = Path::new(&module.hl_display);
                    let owner = graph
                        .export_owner(file)
                        .ok_or_else(|| CompileError::Frontend("Export-Paket fehlt.".into()))?;
                    crate::source::expand_reexports_with_policy(
                        &mut program,
                        file,
                        &owner.manifest.root_dir,
                        &owner.manifest.name,
                        |name| {
                            let package = if name == owner.manifest.name {
                                owner
                            } else {
                                graph.dependency(owner, name)?
                            };
                            Some(package.manifest.root_dir.clone())
                        },
                        true,
                    )
                    .map_err(CompileError::Frontend)?;
                    if !same_export_bindings(&module.program, &program) {
                        return Err(CompileError::Frontend(
                            "Importbindungen nach Registry-Expansion beim Export geändert.".into(),
                        ));
                    }
                }
                module.program = program;
            }
        }
        // Only the final expansion may enter the cache. Work across modules
        // or inside one large module, never both at the same time.
        // A module is one job regardless of the number of declarations.
        if parallel_module_work(&ordered) {
            let hashes = crate::greenthreads::map(ordered.len(), |index| {
                crate::fingerprint::with_workers(&ordered[index].program, 1)
            });
            for (module, hash) in ordered.iter_mut().zip(hashes) {
                module.fingerprint = hash;
            }
        } else {
            for module in &mut ordered {
                module.fingerprint = compute_module_fingerprint(&module.program);
            }
        }
        Ok((manifest, ordered))
    }

    #[allow(clippy::too_many_arguments)]
    fn visit_module(
        &self,
        ctx: &BuildContext,
        mod_id: &str,
        hl_path: &Path,
        is_entry: bool,
        include_tests: bool,
        graph: &Graph,
        owner: &Package,
        std_names: &HashSet<String>,
        visited: &mut HashSet<String>,
        visiting: &mut HashSet<String>,
        ordered: &mut Vec<ParsedModule>,
        registry: &crate::registry::Registry,
        readers: &mut HashSet<String>,
        export_root: Option<&Path>,
    ) -> Result<(), CompileError> {
        // A direct local export dependency owns its own disjoint source root.
        let export_root = export_root.map(|_| owner.manifest.root_dir.as_path());
        let canonical;
        let hl_path = if let Some(root) = export_root {
            canonical = crate::templ::require_export_source(hl_path, root)
                .map_err(CompileError::Frontend)?;
            canonical.as_path()
        } else {
            hl_path
        };
        if visited.contains(mod_id) {
            if export_root.is_some()
                && !ordered
                    .iter()
                    .any(|m| m.name == mod_id && Path::new(&m.hl_display) == hl_path)
            {
                return Err(CompileError::Frontend(
                    "Mehrdeutige Export-Modul-ID.".into(),
                ));
            }
            return Ok(());
        }
        if export_root.is_some() && ordered.iter().any(|m| Path::new(&m.hl_display) == hl_path) {
            return Err(CompileError::Frontend(
                "Mehrere IDs für dieselbe Exportquelle.".into(),
            ));
        }
        if export_root.is_some() && visited.len() + visiting.len() >= 256 {
            return Err(CompileError::Frontend("Zu viele Exportmodule.".into()));
        }
        if !visiting.insert(mod_id.to_string()) {
            return Err(CompileError::Frontend(format!(
                "Fehler: Zyklischer Modul-Import bei `{mod_id}`.\n"
            )));
        }

        let hl_display = hl_path.display().to_string();
        let hl_source = if let Some(root) = export_root {
            crate::templ::read_export_text(hl_path, root).map_err(CompileError::Frontend)?
        } else {
            fs::read_to_string(hl_path)
                .map_err(|e| CompileError::Io(format!("Konnte `{hl_display}` nicht lesen: {e}")))?
        };
        let mut program = crate::templ::expand_module_with_policy(
            hl_path,
            &hl_source,
            registry,
            include_tests,
            export_root,
            export_root.is_some() && !owner.prefix.is_empty(),
        )
        .map_err(CompileError::Frontend)?;
        if registry.take_query() {
            readers.insert(mod_id.to_owned());
        }
        evaluate_program(&mut program, ctx, &hl_display)
            .map_err(|e| CompileError::Frontend(e.render(&hl_source)))?;
        crate::source::expand_reexports_with_policy(
            &mut program,
            hl_path,
            &owner.manifest.root_dir,
            &owner.manifest.name,
            |name| {
                let package = if name == owner.manifest.name {
                    owner
                } else {
                    graph.dependency(owner, name)?
                };
                Some(package.manifest.root_dir.clone())
            },
            export_root.is_some(),
        )
        .map_err(CompileError::Frontend)?;
        let mut local_deps = Vec::new();
        let mut std_deps = Vec::new();
        let mut resolved_imports = ResolvedImports::default();

        // Collect dependencies from both `import ...` and `from ... import ...`

        for imp in &program.imports {
            let (child, resolved) = resolve_package_import(
                graph,
                owner,
                &imp.path,
                hl_path,
                &hl_display,
                imp.span,
                std_names,
                export_root.is_some(),
            )?;
            let target = match resolved {
                ResolvedPathResult::Core => ResolvedTarget::Core,
                ResolvedPathResult::Std(pkg) => {
                    if !std_deps.contains(&pkg) {
                        std_deps.push(pkg.clone());
                    }
                    ResolvedTarget::Std(pkg)
                }
                ResolvedPathResult::Local {
                    mod_id: dep_id,
                    file_path,
                } => {
                    if !local_deps.contains(&dep_id) {
                        local_deps.push(dep_id.clone());
                    }
                    self.visit_module(
                        ctx,
                        &dep_id,
                        &file_path,
                        false,
                        false,
                        graph,
                        child,
                        std_names,
                        visited,
                        visiting,
                        ordered,
                        registry,
                        readers,
                        export_root,
                    )?;
                    ResolvedTarget::Local(dep_id)
                }
            };
            resolved_imports.modules.push(ResolvedModuleImport {
                local_name: imp.local_name().to_string(),
                target,
                span: imp.span,
            });
        }

        for fimp in &program.from_imports {
            for sym in &fimp.symbols {
                if sym.name == "main" || sym.local_name() == "main" {
                    return Err(CompileError::Frontend(format!(
                        "Fehler [{hl_display}:{}]: `main` darf weder importiert noch als Importalias weitergereicht werden.\n",
                        fimp.span.line
                    )));
                }
            }
            let (child, resolved) = resolve_package_import(
                graph,
                owner,
                &fimp.path,
                hl_path,
                &hl_display,
                fimp.span,
                std_names,
                export_root.is_some(),
            )?;
            let target = match resolved {
                ResolvedPathResult::Core => ResolvedTarget::Core,
                ResolvedPathResult::Std(pkg) => {
                    if !std_deps.contains(&pkg) {
                        std_deps.push(pkg.clone());
                    }
                    ResolvedTarget::Std(pkg)
                }
                ResolvedPathResult::Local {
                    mod_id: dep_id,
                    file_path,
                } => {
                    if !local_deps.contains(&dep_id) {
                        local_deps.push(dep_id.clone());
                    }
                    self.visit_module(
                        ctx,
                        &dep_id,
                        &file_path,
                        false,
                        false,
                        graph,
                        child,
                        std_names,
                        visited,
                        visiting,
                        ordered,
                        registry,
                        readers,
                        export_root,
                    )?;
                    ResolvedTarget::Local(dep_id)
                }
            };
            resolved_imports.from_imports.push(ResolvedFromImport {
                exported: fimp.exported,
                target,
                symbols: fimp.symbols.clone(),
                span: fimp.span,
            });
        }

        visiting.remove(mod_id);
        visited.insert(mod_id.to_string());
        ordered.push(ParsedModule {
            name: mod_id.to_string(),
            is_entry,
            hl_display,
            hl_source,
            program,
            // Filled after registry readers have been expanded again.
            fingerprint: ModuleFingerprint::default(),
            resolved_imports,
            local_deps,
            std_deps,
            warnings: Vec::new(),
        });
        Ok(())
    }
}

// The first discovery pass resolved a fixed graph. An export must not
// silently keep stale links if the final registry pass changes bindings.
fn same_export_bindings(old: &Program, new: &Program) -> bool {
    old.imports.len() == new.imports.len()
        && old
            .imports
            .iter()
            .zip(&new.imports)
            .all(|(a, b)| a.path == b.path && a.alias == b.alias && a.exported == b.exported)
        && old.from_imports.len() == new.from_imports.len()
        && old
            .from_imports
            .iter()
            .zip(&new.from_imports)
            .all(|(a, b)| {
                a.path == b.path
                    && a.exported == b.exported
                    && a.symbols.len() == b.symbols.len()
                    && a.symbols
                        .iter()
                        .zip(&b.symbols)
                        .all(|(a, b)| a.name == b.name && a.alias == b.alias)
            })
}
