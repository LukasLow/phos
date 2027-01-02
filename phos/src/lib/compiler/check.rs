use super::*;
use std::sync::Mutex;
use std::time::Duration;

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

        let mut modules_cached = 0;
        let mut dep_rmeta: HashMap<String, PathBuf> = HashMap::new();
        let mut dep_head_hash: HashMap<String, String> = HashMap::new();

        // rustc itself has a substantial memory footprint. Start with a
        // conservative two-process budget and keep instrumentation serial.
        let workers = if crate::timings::enabled() {
            1
        } else {
            std::thread::available_parallelism()
                .map_or(1, usize::from)
                .min(2)
        };
        let mut batch = CheckBatch::new(workers);
        for m in &modules {
            // A leaf has no unbuilt local metadata dependencies. Raw native
            // code can name other crates via -L, so it remains a barrier.
            // Names matching runtime/stdlib crate names also stay serial.
            let mut parallel = workers > 1
                && !m.is_entry
                && m.local_deps.is_empty()
                && m.name != "phos_runtime"
                && !m.name.starts_with("phos_std_")
                && !m
                    .program
                    .items
                    .iter()
                    .any(|item| matches!(item, Item::Fn(f) if f.foreign.is_some()));
            if !parallel {
                batch.flush(&mut cache)?;
            }
            let prepared = (|| -> Result<Option<CheckJob>, CompileError> {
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
                let (marker_present, cache_hit) =
                    crate::timings::measure("cache-validation", || {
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
                    return Ok(None);
                }

                if marker_present {
                    // A missing artifact with an existing marker follows the
                    // original serial repair path.
                    batch.flush(&mut cache)?;
                    parallel = false;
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
                    batch.flush(&mut cache)?;
                    parallel = false;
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
                fs::write(&rs_path, &cg.rust_source)
                    .map_err(|e| CompileError::Io(e.to_string()))?;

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
                    // Independent queued leaf jobs do not need each other's
                    // metadata. Never expose a directory containing a pending
                    // output to rustc's transitive crate search.
                    if !batch.pending.iter().any(|job| job.rmeta_path == *dp)
                        && let Some(parent) = dp.parent()
                    {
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

                // Dependent jobs can see this path only after the batch
                // succeeds; their barriers flush pending work before preparation.
                dep_rmeta.insert(m.name.clone(), rmeta_path.clone());
                Ok(Some(CheckJob {
                    command: Mutex::new(cmd),
                    command_setup: t1.elapsed(),
                    source_map: cg.source_map,
                    ok_marker,
                    rmeta_path,
                    rs_path,
                }))
            })();
            let job = match prepared {
                Ok(Some(job)) => job,
                Ok(None) => continue,
                Err(error) => {
                    // An earlier job's failure is still the first diagnostic.
                    batch.flush(&mut cache)?;
                    return Err(error);
                }
            };
            batch.pending.push(job);
            if !parallel || batch.pending.len() >= workers {
                batch.flush(&mut cache)?;
            }
        }
        batch.flush(&mut cache)?;

        Ok(BuildStats {
            timings: crate::timings::snapshot(),
            package_name: manifest.name,
            mode: "check".into(),
            cache_dir: self.cache_dir.clone(),
            std_cached: std.all_cached,
            std_build_ms: std.total_build_ms,
            transpile_ms,
            rustc_ms: batch.rustc_ms,
            modules_total: modules.len(),
            modules_compiled: batch.modules_compiled,
            modules_cached,
            bin_cached: batch.modules_compiled == 0,
            cache_bytes: cache.bytes,
            warnings: collect_warnings(&modules),
        })
    }
}

struct CheckJob {
    command: Mutex<Command>,
    command_setup: Duration,
    source_map: SourceMap,
    ok_marker: PathBuf,
    rmeta_path: PathBuf,
    rs_path: PathBuf,
}

impl CheckJob {
    fn compile(&self) -> Result<u128, CompileError> {
        let start = Instant::now();
        let output = crate::timings::rustc_output(
            &mut self.command.lock().expect("unshared check command"),
            false,
        )
        .map_err(|e| CompileError::Io(format!("`rustc` Aufruf fehlgeschlagen: {e}")))?;
        let elapsed = (self.command_setup + start.elapsed()).as_millis();
        if !output.status.success() {
            let raw_stderr = String::from_utf8_lossy(&output.stderr).to_string();
            let diagnostics = map_rustc_stderr(&raw_stderr, &self.source_map);
            return Err(CompileError::Backend {
                diagnostics,
                raw_stderr,
            });
        }
        Ok(elapsed)
    }

    fn publish(&self, cache: &mut Session<'_>) -> Result<(), CompileError> {
        fs::write(&self.ok_marker, "ok").map_err(|e| CompileError::Io(e.to_string()))?;
        cache.publish(&[&self.ok_marker, &self.rmeta_path, &self.rs_path])
    }
}

struct CheckBatch {
    workers: usize,
    pending: Vec<CheckJob>,
    rustc_ms: u128,
    modules_compiled: usize,
}

impl CheckBatch {
    fn new(workers: usize) -> Self {
        Self {
            workers,
            pending: Vec::new(),
            rustc_ms: 0,
            modules_compiled: 0,
        }
    }

    fn flush(&mut self, cache: &mut Session<'_>) -> Result<(), CompileError> {
        if self.pending.is_empty() {
            return Ok(());
        }
        // The scheduler returns results in index order; only rustc executes
        // off-thread. The caller owns the cache session and every publication.
        let results =
            crate::greenthreads::map_with_limit(self.pending.len(), self.workers, |index| {
                self.pending[index].compile()
            });
        let mut first_error = None;
        for (job, result) in self.pending.drain(..).zip(results) {
            let result = match result {
                Ok(elapsed) => {
                    self.rustc_ms += elapsed;
                    self.modules_compiled += 1;
                    // Publish successful independent siblings even when another
                    // failed; failed cold jobs never receive an OK marker. Report
                    // only the first error in the original module order.
                    job.publish(cache)
                }
                Err(error) => Err(error),
            };
            if let Err(error) = result
                && first_error.is_none()
            {
                first_error = Some(error);
            }
        }
        first_error.map_or(Ok(()), Err)
    }
}
