use super::*;

impl Driver {
    pub(super) fn build_dev(
        &self,
        manifest: PackageManifest,
        modules: Vec<ParsedModule>,
        executable: bool,
        t0: Instant,
        ctx: &BuildContext,
    ) -> Result<(Artifact, BuildStats), CompileError> {
        self.build_dev_with_assembly(manifest, modules, executable, t0, ctx, None)
    }

    pub(super) fn build_dev_with_assembly(
        &self,
        manifest: PackageManifest,
        mut modules: Vec<ParsedModule>,
        executable: bool,
        t0: Instant,
        ctx: &BuildContext,
        assembly: Option<&AssemblyEmission>,
    ) -> Result<(Artifact, BuildStats), CompileError> {
        let mut cache = Session::start(&self.cache_dir, true)?;
        let std = self.load_required_std(&modules, ctx, &mut cache)?;
        let pkg_root = ensure_package_layout(&self.cache_dir, &manifest.name)
            .map_err(|e| CompileError::Io(e.to_string()))?;
        let all_apis = build_all_apis(&mut modules, &std)?;
        let transpile_ms = t0.elapsed().as_millis();

        let mut rustc_ms: u128 = 0;
        let mut modules_compiled = 0;
        let mut modules_cached = 0;
        let mut dep_rlibs: HashMap<String, PathBuf> = HashMap::new();
        let mut dep_keys: HashMap<String, String> = HashMap::new();
        let mut collected_clibs: Vec<CompiledCLib> = Vec::new();
        for pkg in std.packages.values() {
            if let Some(cl) = &pkg.c_lib {
                collected_clibs.push(cl.clone());
            }
        }

        fs::create_dir_all(pkg_root.join(ctx.cache_dir_name()).join("bin"))
            .map_err(|e| CompileError::Io(e.to_string()))?;
        let mut final_artifact = PathBuf::new();
        let mut bin_cached = false;

        for m in &modules {
            let mod_dir = pkg_root.join(ctx.cache_dir_name()).join(&m.name);
            fs::create_dir_all(&mod_dir).map_err(|e| CompileError::Io(e.to_string()))?;
            sync_markers(&mod_dir.join("fns"), &m.fingerprint, Some(&mut cache))
                .map_err(|e| CompileError::Io(e.to_string()))?;

            let mut key_parts: Vec<String> = vec![
                self.rustc_version.clone(),
                std.combined_hash.clone(),
                ctx.cache_key(),
                // Different package names can share a sanitized cache directory.
                manifest.name.clone(),
                m.fingerprint.module_head_hash.clone(),
                m.fingerprint.module_body_hash.clone(),
            ];
            for dep in &m.local_deps {
                if let Some(dk) = dep_keys.get(dep) {
                    key_parts.push(format!("{dep}:{dk}"));
                }
            }
            let key_bytes: Vec<&[u8]> = key_parts.iter().map(|s| s.as_bytes()).collect();
            let build_key = hash_hex(&key_bytes);
            dep_keys.insert(m.name.clone(), build_key.clone());

            let is_lib = !m.is_entry || !executable;
            let artifact_path = if !is_lib {
                pkg_root
                    .join(ctx.cache_dir_name())
                    .join("bin")
                    .join(format!("{}-{build_key}", m.name))
            } else {
                mod_dir.join(format!("lib{}-{build_key}.rlib", m.name))
            };

            let rs_path = mod_dir.join(format!("{}-{build_key}.rs", m.name));
            let rs_display = rs_path.display().to_string();
            let cg = generate_with_context(
                &m.name,
                &m.program,
                (&m.hl_display, &m.hl_source),
                &rs_display,
                &m.resolved_imports,
                &all_apis,
                EmitKind::Crate { is_lib },
            )
            .map_err(CompileError::Frontend)?;

            let mod_clib = if !cg.c_unit.is_empty() {
                let c_base = Path::new(&m.hl_display)
                    .parent()
                    .unwrap_or(&manifest.root_dir);
                compile_c_unit_for_package(
                    &cg.c_unit,
                    &mod_dir.join("c"),
                    &m.name,
                    Some(c_base),
                    &manifest.name,
                )
                .map_err(CompileError::Frontend)?
            } else {
                None
            };
            if let Some(cl) = &mod_clib {
                cache.archive(cl)?;
                collected_clibs.push(cl.clone());
            }

            if crate::timings::measure("cache-validation", || artifact_path.exists()) {
                crate::timings::cache_event(
                    "build-dev-module",
                    &m.name,
                    "hit",
                    "matching-key-artifact",
                );
                cache.hit(&[&artifact_path, &rs_path])?;
                modules_cached += 1;
                if m.is_entry {
                    final_artifact = artifact_path;
                    bin_cached = true;
                } else {
                    dep_rlibs.insert(m.name.clone(), artifact_path);
                }
                continue;
            }

            if crate::timings::enabled() {
                let prefix = if is_lib {
                    format!("lib{}-", m.name)
                } else {
                    format!("{}-", m.name)
                };
                crate::timings::miss(
                    "build-dev-module",
                    &m.name,
                    &artifact_path,
                    &prefix,
                    if is_lib { ".rlib" } else { "" },
                    "matching-key-artifact-missing",
                );
            }
            fs::write(&rs_path, &cg.rust_source).map_err(|e| CompileError::Io(e.to_string()))?;

            let t1 = Instant::now();
            let mut cmd = Command::new("rustc");
            cmd.arg("-Coverflow-checks=yes");
            cmd.arg("--edition=2024")
                .arg("--error-format=json")
                .arg("--crate-name")
                .arg(&m.name)
                .arg("-C")
                .arg("debuginfo=0");
            add_std_extern_flags(&mut cmd, &std, &m.std_deps);

            if is_lib {
                cmd.arg("--crate-type=rlib");
                if let Some(cl) = &mod_clib {
                    apply_clib_rustc_flags(&mut cmd, cl);
                }
            } else {
                for cl in &collected_clibs {
                    apply_clib_rustc_flags(&mut cmd, cl);
                }
            }

            let mut search_dirs: HashSet<PathBuf> = HashSet::new();
            for (dname, dpath) in &dep_rlibs {
                if let Some(parent) = dpath.parent() {
                    search_dirs.insert(parent.to_path_buf());
                }
                if m.local_deps.contains(dname) {
                    cmd.arg("--extern")
                        .arg(format!("{dname}={}", dpath.display()));
                }
            }
            for dir in search_dirs {
                cmd.arg("-L").arg(format!("dependency={}", dir.display()));
            }
            cmd.arg("-o").arg(&artifact_path).arg(&rs_path);
            let emission = assembly.filter(|request| request.module == m.name);
            if let Some(request) = emission {
                request.configure(&mut cmd, &artifact_path)?;
            }

            let output = crate::timings::rustc_output(&mut cmd, !is_lib)
                .map_err(|e| CompileError::Io(format!("`rustc` Aufruf fehlgeschlagen: {e}")))?;
            rustc_ms += t1.elapsed().as_millis();
            modules_compiled += 1;

            if !output.status.success() {
                let raw_stderr = String::from_utf8_lossy(&output.stderr).to_string();
                let diagnostics = map_rustc_stderr(&raw_stderr, &cg.source_map);
                return Err(CompileError::Backend {
                    diagnostics,
                    raw_stderr,
                });
            }

            if let Some(request) = emission {
                request.capture(&artifact_path)?;
            }
            cache.publish(&[&artifact_path, &rs_path])?;
            if m.is_entry {
                final_artifact = artifact_path;
            } else {
                dep_rlibs.insert(m.name.clone(), artifact_path);
            }
        }

        Ok((
            cache.artifact(final_artifact)?,
            BuildStats {
                timings: crate::timings::snapshot(),
                package_name: manifest.name,
                mode: ctx.profile.clone(),
                cache_dir: self.cache_dir.clone(),
                std_cached: std.all_cached,
                std_build_ms: std.total_build_ms,
                transpile_ms,
                rustc_ms,
                modules_total: modules.len(),
                modules_compiled,
                modules_cached,
                bin_cached,
                cache_bytes: cache.bytes,
                warnings: collect_warnings(&modules),
            },
        ))
    }
}
