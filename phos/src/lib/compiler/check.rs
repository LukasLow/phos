use super::*;

impl Driver {
    pub fn check(&self, target: &Path) -> Result<BuildStats, CompileError> {
        self.check_with_context(target, &BuildContext::dev())
    }

    pub fn check_with_context(
        &self,
        target: &Path,
        ctx: &BuildContext,
    ) -> Result<BuildStats, CompileError> {
        if ctx.lto.is_some() {
            return Err(CompileError::Frontend(
                "--lto ist für check nicht verfügbar.\n".into(),
            ));
        }
        let t0 = Instant::now();
        let (manifest, mut modules) = self.load_module_graph(
            target,
            ctx,
            false,
            self.file_target || (crate::source::is_source(target) && target.is_file()),
        )?;
        let mut cache = Session::start(&self.cache_dir, true)?;
        let std = self.load_required_std(&modules, ctx, &mut cache)?;
        let pkg_root = ensure_package_layout(&self.cache_dir, &manifest.name)
            .map_err(|e| CompileError::Io(e.to_string()))?;
        let all_apis = build_all_apis(&mut modules, &std)?;
        let transpile_ms = t0.elapsed().as_millis();

        let mut rustc_ms: u128 = 0;
        let mut modules_compiled = 0;
        let mut modules_cached = 0;
        let mut dep_rmeta: HashMap<String, PathBuf> = HashMap::new();
        let mut dep_head_hash: HashMap<String, String> = HashMap::new();

        for m in &modules {
            let is_lib = !m.is_entry
                || !m.program.items.iter().any(
                    |item| matches!(item, Item::Fn(f) if f.name == "main" && f.receiver.is_none()),
                );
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
                if let Some(hh) = dep_head_hash.get(dep) {
                    key_parts.push(format!("{dep}:{hh}"));
                }
            }
            let key_bytes: Vec<&[u8]> = key_parts.iter().map(|s| s.as_bytes()).collect();
            let check_key = hash_hex(&key_bytes);

            let rmeta_path = mod_dir.join(format!("lib{}-{check_key}.rmeta", m.name));
            let ok_marker = mod_dir.join(format!("check-{check_key}.ok"));

            // Effective head hash propagates head changes of re-exported dependencies
            let eff_head = compute_effective_head_hash(m, &dep_head_hash);
            dep_head_hash.insert(m.name.clone(), eff_head);

            let rs_path = mod_dir.join(format!("{}-{check_key}.rs", m.name));
            let (marker_present, cache_hit) = crate::timings::measure("cache-validation", || {
                let present = ok_marker.exists();
                (present, present && (m.is_entry || rmeta_path.exists()))
            });
            if cache_hit {
                crate::timings::cache_event(
                    "check-module",
                    &m.name,
                    "hit",
                    "matching-key-marker-and-required-artifact",
                );
                modules_cached += 1;
                cache.hit(&[&ok_marker, &rmeta_path, &rs_path])?;
                dep_rmeta.insert(m.name.clone(), rmeta_path);
                continue;
            }

            crate::timings::miss(
                "check-module",
                &m.name,
                &ok_marker,
                "check-",
                ".ok",
                if marker_present {
                    "matching-key-metadata-missing"
                } else {
                    "matching-key-marker-missing"
                },
            );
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
            if !cg.c_unit.is_empty() {
                let c_base = Path::new(&m.hl_display)
                    .parent()
                    .unwrap_or(&manifest.root_dir);
                check_c_unit_with_cache(
                    &cg.c_unit,
                    &mod_dir.join("c"),
                    &m.name,
                    Some(c_base),
                    Some(&mut cache),
                )
                .map_err(CompileError::Frontend)?;
            }
            fs::write(&rs_path, &cg.rust_source).map_err(|e| CompileError::Io(e.to_string()))?;

            let t1 = Instant::now();
            let mut cmd = Command::new("rustc");
            cmd.arg("-Coverflow-checks=yes");
            cmd.arg("--edition=2024")
                .arg("--error-format=json")
                .arg("--crate-name")
                .arg(&m.name)
                .arg("--emit=metadata")
                .arg("-C")
                .arg("debuginfo=0");
            add_std_extern_flags(&mut cmd, &std, &m.std_deps);

            if is_lib {
                cmd.arg("--crate-type=lib");
            }
            let mut search_dirs: HashSet<PathBuf> = HashSet::new();
            for (dname, dp) in &dep_rmeta {
                if let Some(parent) = dp.parent() {
                    search_dirs.insert(parent.to_path_buf());
                }
                if m.local_deps.contains(dname) {
                    cmd.arg("--extern").arg(format!("{dname}={}", dp.display()));
                }
            }
            for dir in search_dirs {
                cmd.arg("-L").arg(format!("dependency={}", dir.display()));
            }
            cmd.arg("-o").arg(&rmeta_path).arg(&rs_path);

            let output = crate::timings::rustc_output(&mut cmd, false)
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

            fs::write(&ok_marker, "ok").map_err(|e| CompileError::Io(e.to_string()))?;
            cache.publish(&[&ok_marker, &rmeta_path, &rs_path])?;
            dep_rmeta.insert(m.name.clone(), rmeta_path);
        }

        Ok(BuildStats {
            timings: crate::timings::snapshot(),
            package_name: manifest.name,
            mode: "check".into(),
            cache_dir: self.cache_dir.clone(),
            std_cached: std.all_cached,
            std_build_ms: std.total_build_ms,
            transpile_ms,
            rustc_ms,
            modules_total: modules.len(),
            modules_compiled,
            modules_cached,
            bin_cached: modules_compiled == 0,
            cache_bytes: cache.bytes,
            warnings: collect_warnings(&modules),
        })
    }
}
