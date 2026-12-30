use super::*;

pub(super) fn add_std_extern_flags(cmd: &mut Command, std: &LoadedStd, std_deps: &[String]) {
    cmd.arg("--extern")
        .arg(format!("phos_runtime={}", std.runtime.rlib_path.display()));
    let mut dirs: HashSet<PathBuf> = HashSet::new();
    if let Some(parent) = std.runtime.rlib_path.parent() {
        dirs.insert(parent.to_path_buf());
    }
    // Always add all loaded std package directories as `-L dependency=` so transitive std deps resolve.
    for pkg in std.packages.values() {
        if let Some(parent) = pkg.rlib_path.parent() {
            dirs.insert(parent.to_path_buf());
        }
    }
    for dep in std_deps {
        if let Some(pkg) = std.packages.get(dep) {
            cmd.arg("--extern")
                .arg(format!("phos_std_{dep}={}", pkg.rlib_path.display()));
        }
    }
    for d in dirs {
        cmd.arg("-L").arg(format!("dependency={}", d.display()));
    }
}

pub(super) fn build_prod_bundle(
    modules: &[ParsedModule],
    all_apis: &HashMap<ResolvedTarget, ModuleApi>,
    is_lib: bool,
    rs_file: &str,
) -> Result<(String, SourceMap, CUnit), CompileError> {
    let mut bundle = String::new();
    let entry = modules.last().unwrap();
    let mut smap = SourceMap::new(&entry.hl_display, &entry.hl_source, rs_file);
    let mut combined_c = CUnit::default();

    bundle.push_str(
        "#![allow(dead_code, unused_imports, unused_variables, unused_mut, unused_parens, non_upper_case_globals)]\n",
    );
    bundle.push_str("extern crate phos_runtime;\n");
    bundle.push_str("use phos_runtime::prelude::PhosShow as _;\n");
    bundle.push_str("use phos_runtime::prelude::PhosOr as _;\n");
    bundle.push_str("use phos_runtime::prelude::PhosContains as _;\n");
    let mut current_line = 6usize;

    // Emit `extern crate phos_std_<pkg> as __hmod_std_<pkg>;` once at bundle root
    let mut all_std: BTreeSet<String> = BTreeSet::new();
    for m in modules {
        for s in &m.std_deps {
            all_std.insert(s.clone());
        }
    }
    for s in &all_std {
        bundle.push_str(&format!("extern crate phos_std_{s} as __hmod_std_{s};\n"));
        current_line += 1;
    }

    for m in modules {
        smap.add_source(&m.hl_display, &m.hl_source);
        smap.add_origins(&m.hl_display, &m.program);
        if !m.is_entry {
            bundle.push_str(&format!("pub mod __hmod_local_{} {{\n", m.name));
            current_line += 1;
            let cg = generate_with_context(
                &m.name,
                &m.program,
                (&m.hl_display, &m.hl_source),
                rs_file,
                &m.resolved_imports,
                all_apis,
                EmitKind::InlineModule,
            )
            .map_err(CompileError::Frontend)?;
            combined_c.merge(cg.c_unit);
            for (rs_l, (f, sp)) in &cg.source_map.line_map {
                smap.record_for_file(current_line + rs_l - 1, f, *sp);
            }
            bundle.push_str(&cg.rust_source);
            current_line += cg.rust_source.lines().count();
            bundle.push_str("}\n\n");
            current_line += 2;
        } else {
            let cg = generate_with_context(
                &m.name,
                &m.program,
                (&m.hl_display, &m.hl_source),
                rs_file,
                &m.resolved_imports,
                all_apis,
                EmitKind::ProdEntry { is_lib },
            )
            .map_err(CompileError::Frontend)?;
            combined_c.merge(cg.c_unit);
            for (idx, line) in cg.rust_source.lines().enumerate() {
                if let Some((f, sp)) = cg.source_map.line_map.get(&(idx + 1)) {
                    smap.record_for_file(current_line, f, *sp);
                }
                bundle.push_str(line);
                bundle.push('\n');
                current_line += 1;
            }
        }
    }

    Ok((bundle, smap, combined_c))
}
