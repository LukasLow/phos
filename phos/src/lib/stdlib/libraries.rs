use super::*;

impl Driver {
    /// Lazily builds ONLY `phos_runtime` + the stdlib packages actually imported by `modules`!
    pub(super) fn load_required_std(
        &self,
        modules: &[ParsedModule],
        ctx: &BuildContext,
        cache: &mut Session<'_>,
    ) -> Result<LoadedStd, CompileError> {
        let _timing = crate::timings::span("stdlib-work");
        let runtime = runtime_for_context(&self.cache_dir, &self.rustc_version, ctx)?;
        cache.library(&runtime.rlib_path, runtime.cached)?;
        let mut all_cached = runtime.cached;
        let mut total_build_ms = runtime.build_ms;

        let mut needed: BTreeSet<String> = BTreeSet::new();
        for m in modules.iter() {
            for s in &m.std_deps {
                needed.insert(s.clone());
            }
        }

        let mut packages = HashMap::new();
        let mut apis = HashMap::new();
        let mut type_infos = HashMap::new();
        let mut hash_parts = vec![runtime.hash.clone()];

        for (pkg_name, built) in build_packages(
            needed,
            &self.stdlib_dir,
            &self.cache_dir,
            &self.rustc_version,
            &runtime,
            ctx,
        )? {
            cache.library(&built.rlib_path, built.cached)?;
            if let Some(cl) = &built.c_lib {
                cache.archive(cl)?;
            }
            if !built.cached {
                all_cached = false;
            }
            total_build_ms += built.build_ms;
            hash_parts.push(format!("{pkg_name}:{}", built.hash));
            apis.insert(pkg_name.clone(), built.api.clone());
            type_infos.insert(pkg_name.clone(), built.type_info.clone());
            packages.insert(pkg_name, built);
        }

        let refs: Vec<&[u8]> = hash_parts.iter().map(|s| s.as_bytes()).collect();
        let combined_hash = hash_hex(&refs);

        Ok(LoadedStd {
            runtime,
            packages,
            all_cached,
            total_build_ms,
            combined_hash,
            apis,
            type_infos,
        })
    }
}
