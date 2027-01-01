//! Run analysis in dependency order, preserving the local alias of each import.
use super::*;

pub(super) fn build_all_apis(
    modules: &mut [ParsedModule],
    std: &LoadedStd,
) -> Result<HashMap<ResolvedTarget, ModuleApi>, CompileError> {
    let _timing = crate::timings::span("type-analysis");
    let mut apis: HashMap<_, _> = std
        .apis
        .iter()
        .map(|(name, api)| (ResolvedTarget::Std(name.clone()), api.clone()))
        .collect();
    let mut infos: HashMap<_, _> = std
        .type_infos
        .iter()
        .map(|(name, info)| (ResolvedTarget::Std(name.clone()), info.clone()))
        .collect();
    if modules.iter().any(|m| {
        let imports = &m.resolved_imports;
        imports
            .modules
            .iter()
            .any(|i| i.target == ResolvedTarget::Compute)
            || imports
                .from_imports
                .iter()
                .any(|i| i.target == ResolvedTarget::Compute)
    }) {
        let api = crate::compute::API.clone();
        infos.insert(ResolvedTarget::Compute, api.type_info.clone());
        apis.insert(ResolvedTarget::Compute, api);
    }
    let std_names = std.apis.keys().cloned().collect();
    // A later consumer can encounter these private keys through re-exports.
    // Keep them available to type resolution, outside the visible module set.
    let mut symbol_types = HashMap::new();
    for index in 0..modules.len() {
        let (previous, remaining) = modules.split_at_mut(index);
        let m = &mut remaining[0];
        let error = |e: crate::span::PhosError| CompileError::Frontend(e.render(&m.hl_source));
        let mut visible = HashMap::new();
        let mut types = symbol_types.clone();
        let symbols = m
            .program
            .from_imports
            .iter()
            .zip(&m.resolved_imports.from_imports);
        // Decide who can use each short key before inserting any API. Repeated
        // imports of one target agree. None means distinct symbol origins.
        let mut short_keys: HashMap<&str, Option<&ResolvedTarget>> = HashMap::new();
        for (imp, resolved) in symbols.clone() {
            let target = Some(&resolved.target);
            let key = short_keys.entry(imp.path.last_segment()).or_insert(target);
            if *key != target {
                *key = None;
            }
        }
        // Only a module import binds a visible prefix. Its symbols can share
        // that route, but all other targets need private keys.
        for module in &m.resolved_imports.modules {
            short_keys.insert(&module.local_name, Some(&module.target));
        }
        for (imp, resolved) in symbols {
            if short_keys[imp.path.last_segment()] != Some(&resolved.target) {
                let origin = match &resolved.target {
                    ResolvedTarget::Local(id) => format!(".{id}"),
                    ResolvedTarget::Std(package) => format!("std/{package}"),
                    ResolvedTarget::Core => "std/core".to_owned(),
                    ResolvedTarget::Compute => crate::compute::NAME.to_owned(),
                };
                if let Some(info) = infos.get(&resolved.target) {
                    symbol_types
                        .entry(origin.clone())
                        .or_insert_with(|| info.clone());
                }
                m.program
                    .symbol_origins
                    .insert(imp.path.display_str(), origin);
            }
        }
        let aliases = m
            .resolved_imports
            .modules
            .iter()
            .map(|imp| (imp.local_name.as_str(), &imp.target))
            .chain(
                m.program
                    .from_imports
                    .iter()
                    .zip(&m.resolved_imports.from_imports)
                    .map(|(imp, res)| (m.program.symbol_module(imp), &res.target)),
            );
        for (alias, target) in aliases {
            if let Some(api) = apis.get(target) {
                visible.insert(alias.to_owned(), api.clone());
            }
            if let Some(info) = infos.get(target) {
                types.insert(alias.to_owned(), info.clone());
            }
        }
        // Follow transitive re-exports when determining a receiver’s defining module.
        for (target, info) in &infos {
            if let ResolvedTarget::Local(name) = target {
                types.entry(name.clone()).or_insert_with(|| info.clone());
            }
        }
        let file = &m.hl_display;
        let modules = m
            .resolved_imports
            .modules
            .iter()
            .map(|imp| apis.get(&imp.target));
        let from_apis = m
            .resolved_imports
            .from_imports
            .iter()
            .map(|imp| apis.get(&imp.target));
        let bindings = crate::checker::check_with_imports(&m.program, file, modules, from_apis)
            .map_err(error)?;
        for w in bindings.warnings {
            let warning = w.render(&m.hl_source);
            eprint!("{warning}");
            m.warnings.push(warning);
        }
        crate::concurrency_check::check(&m.program, file).map_err(error)?;
        let checked = check_module(&m.name, &m.program, file, &types, &std_names).map_err(error)?;
        m.program = checked.program;
        crate::data_types_check::check(
            &mut m.program,
            file,
            previous.iter().map(|dep| (dep.name.as_str(), &dep.program)),
        )
        .map_err(error)?;
        validate_program(&m.program, file, &visible).map_err(error)?;
        crate::requirements::analyze(&mut m.program, &visible, file).map_err(error)?;
        let ownership_warnings = check_program(&m.program, file, &visible).map_err(error)?;
        for w in ownership_warnings {
            let warning = w.render(&m.hl_source);
            eprint!("{warning}");
            m.warnings.push(warning);
        }
        let units = crate::units::lower(&mut m.program, &visible, file).map_err(error)?;
        if !m.program.requirements.is_empty() {
            let shape = crate::requirements::signature(&m.program.requirements);
            m.fingerprint.module_head_hash =
                hash_hex(&[m.fingerprint.module_head_hash.as_bytes(), shape.as_bytes()]);
        }
        let mut api =
            ModuleApi::exported_with_deps(&m.program, &visible, &checked.type_info, &types);
        api.units = units.units;
        api.fn_params.remove("main");
        let target = ResolvedTarget::Local(m.name.clone());
        infos.insert(target.clone(), api.type_info.clone());
        apis.insert(target, api);
    }
    Ok(apis)
}
