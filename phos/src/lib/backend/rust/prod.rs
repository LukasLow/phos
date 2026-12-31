use super::*;

impl Driver {
    pub(super) fn build_prod(
        &self,
        manifest: PackageManifest,
        modules: Vec<ParsedModule>,
        executable: bool,
        t0: Instant,
        ctx: &BuildContext,
    ) -> Result<(Artifact, BuildStats), CompileError> {
        self.build_prod_with_assembly(manifest, modules, executable, t0, ctx, None)
    }

    pub(super) fn build_prod_with_assembly(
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

        let entry = modules.last().unwrap();
        let mut key_parts: Vec<String> = vec![
            self.rustc_version.clone(),
            std.combined_hash.clone(),
            ctx.cache_key(),
            "prod-o3".to_string(),
            manifest.name.clone(),
            entry.name.clone(),
        ];
        // Hash the effective mode so implicit and explicit ThinLTO share a bundle.
        if let Some(lto) = ctx.lto {
            key_parts.push(lto.rustc_flag().into());
        }
        for m in &modules {
            key_parts.push(format!(
                "{}:{}:{}",
                m.name, m.fingerprint.module_head_hash, m.fingerprint.module_body_hash
            ));
        }
        let key_bytes: Vec<&[u8]> = key_parts.iter().map(|s| s.as_bytes()).collect();
        let prod_key = hash_hex(&key_bytes);

        let prod_dir = pkg_root.join("prod");
        // Manually written manifests may include punctuation, e.g. demo.tools.
        // Keep the original in the hash so demo_tools cannot share this result.
        let cache_name = crate::cache::sanitize_namespace(&manifest.name);
        let prefix = if executable {
            format!("{cache_name}-{}-", entry.name)
        } else {
            format!("lib{cache_name}-{}-", entry.name)
        };
        let suffix = if executable { "" } else { ".rlib" };
        let artifact = prod_dir.join(format!("{prefix}{prod_key}{suffix}"));
        let rs_path = prod_dir.join(format!("bundle-{}-{prod_key}.rs", entry.name));
        let (bundle_rs, smap, c_unit) = build_prod_bundle(
            &modules,
            &all_apis,
            !executable,
            &rs_path.display().to_string(),
        )?;
        let transpile_ms = t0.elapsed().as_millis();

        if crate::timings::measure("cache-validation", || artifact.exists()) {
            crate::timings::cache_event(
                "build-prod-bundle",
                &entry.name,
                "hit",
                "matching-key-bundle-artifact",
            );
            cache.hit(&[&artifact, &rs_path])?;
            return Ok((
                cache.artifact(artifact)?,
                BuildStats {
                    timings: crate::timings::snapshot(),
                    package_name: manifest.name,
                    mode: "prod".into(),
                    cache_dir: self.cache_dir.clone(),
                    std_cached: std.all_cached,
                    std_build_ms: std.total_build_ms,
                    transpile_ms,
                    rustc_ms: 0,
                    modules_total: modules.len(),
                    modules_compiled: 0,
                    modules_cached: modules.len(),
                    bin_cached: true,
                    cache_bytes: cache.bytes,
                    warnings: collect_warnings(&modules),
                },
            ));
        }

        if crate::timings::enabled() {
            crate::timings::miss(
                "build-prod-bundle",
                &entry.name,
                &artifact,
                &prefix,
                suffix,
                "matching-key-bundle-missing",
            );
        }
        let prod_clib = if !c_unit.is_empty() {
            compile_c_unit(
                &c_unit,
                &prod_dir.join("c"),
                &manifest.name,
                Some(&manifest.root_dir),
            )
            .map_err(CompileError::Frontend)?
        } else {
            None
        };

        if let Some(cl) = &prod_clib {
            cache.archive(cl)?;
        }
        fs::write(&rs_path, &bundle_rs).map_err(|e| CompileError::Io(e.to_string()))?;

        let t1 = Instant::now();
        let mut cmd = Command::new("rustc");
        cmd.arg("-Coverflow-checks=yes");
        cmd.arg("--edition=2024")
            .arg("--error-format=json")
            .arg("--crate-name")
            .arg(sanitize_ident(&manifest.name))
            .arg("-C")
            .arg("opt-level=3")
            .arg("-C")
            .arg("debuginfo=0");

        if let Some(lto) = ctx.lto {
            cmd.arg(lto.rustc_flag());
            if lto == NativeLto::Thin {
                cmd.arg("-Cembed-bitcode=yes");
            }
        }
        if !executable {
            cmd.arg("--crate-type=rlib");
        }
        let all_std_deps: Vec<String> = std.packages.keys().cloned().collect();
        add_std_extern_flags(&mut cmd, &std, &all_std_deps);
        for pkg in std.packages.values() {
            if let Some(cl) = &pkg.c_lib {
                apply_clib_rustc_flags(&mut cmd, cl);
            }
        }
        if let Some(cl) = &prod_clib {
            apply_clib_rustc_flags(&mut cmd, cl);
        }

        cmd.arg("-o").arg(&artifact).arg(&rs_path);
        if let Some(request) = assembly {
            request.configure(&mut cmd, &artifact)?;
        }

        let output = crate::timings::rustc_output(&mut cmd, executable)
            .map_err(|e| CompileError::Io(format!("`rustc` Aufruf fehlgeschlagen: {e}")))?;
        let rustc_ms = t1.elapsed().as_millis();

        if !output.status.success() {
            let raw_stderr = String::from_utf8_lossy(&output.stderr).to_string();
            let diagnostics = map_rustc_stderr(&raw_stderr, &smap);
            return Err(CompileError::Backend {
                diagnostics,
                raw_stderr,
            });
        }

        if let Some(request) = assembly {
            request.capture(&artifact)?;
        }
        cache.publish(&[&artifact, &rs_path])?;
        Ok((
            cache.artifact(artifact)?,
            BuildStats {
                timings: crate::timings::snapshot(),
                package_name: manifest.name,
                mode: "prod".into(),
                cache_dir: self.cache_dir.clone(),
                std_cached: std.all_cached,
                std_build_ms: std.total_build_ms,
                transpile_ms,
                rustc_ms,
                modules_total: modules.len(),
                modules_compiled: 1,
                modules_cached: 0,
                bin_cached: false,
                cache_bytes: cache.bytes,
                warnings: collect_warnings(&modules),
            },
        ))
    }
}
