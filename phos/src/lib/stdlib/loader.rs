use crate::timings::fs;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use crate::c_bridge::{CompiledCLib, apply_clib_rustc_flags, compile_c_unit};
use crate::cache::hash_hex;
use crate::codegen::{
    CUnit, EmitKind, ModuleApi, ResolvedFromImport, ResolvedImports, ResolvedModuleImport,
    ResolvedTarget, generate_with_context,
};
use crate::driver::CompileError;
use crate::errors_opt::validate_program;

use crate::ownership::check_program;

use crate::types_check::{ModuleTypeInfo, check_module};

use crate::runtime::{BuiltRuntime, library_flags};
#[derive(Debug, Clone)]
pub struct BuiltStdPackage {
    pub name: String,
    pub rlib_path: PathBuf,
    pub c_lib: Option<CompiledCLib>,
    pub hash: String,
    pub cached: bool,
    pub build_ms: u128,
    pub api: ModuleApi,
    pub type_info: ModuleTypeInfo,
}

/// Discovery is identical for a filesystem override and the embedded lint catalogue.
pub(crate) fn package_ids<'a>(paths: impl Iterator<Item = &'a Path>) -> HashSet<String> {
    let paths = paths.collect::<Vec<_>>();
    let folders = paths
        .iter()
        .filter(|p| crate::source::is_init(p))
        .filter_map(|p| p.parent())
        .filter(|p| !p.as_os_str().is_empty())
        .collect::<HashSet<_>>();
    let mut packages = paths
        .into_iter()
        .filter(|path| {
            crate::source::is_init(path)
                || !path.parent().is_some_and(|parent| folders.contains(parent))
        })
        .filter_map(crate::source::stdlib_file_id)
        .collect::<HashSet<_>>();
    // Both names already identify built-ins, even with a custom PHOS_STDLIB.
    packages.remove("core");
    packages.remove("build");
    packages
}

pub fn available_std_packages(dir: &Path) -> HashSet<String> {
    let _timing = crate::timings::span("filesystem-discovery");
    let mut files = Vec::new();
    let mut pending = vec![dir.to_owned()];
    while let Some(folder) = pending.pop() {
        let Ok(entries) = fs::read_dir(folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if kind.is_file() && crate::source::is_source(&path) {
                files.push(path);
            } else if kind.is_dir()
                && entry
                    .file_name()
                    .to_str()
                    .is_some_and(|name| crate::manifest::valid_name(name) && !name.contains("__"))
            {
                pending.push(path);
            }
        }
    }
    package_ids(files.iter().filter_map(|path| path.strip_prefix(dir).ok()))
}

pub fn package_source(root: &Path, id: &str) -> Result<PathBuf, String> {
    let stem = root.join(id.replace("__", "/"));
    crate::source::select(&stem, true, || {
        format!("Mehrdeutiges Stdlib-Modul {}", id.replace("__", ":"))
    })?
    .ok_or_else(|| format!("Stdlib-Modul {} fehlt", id.replace("__", ":")))
}

fn is_builtin_core(path: &crate::ast::ModulePath, std_names: &HashSet<String>) -> bool {
    path.is_bare() && path.segments == ["core"] && !std_names.contains("core")
}

fn dependency(path: &crate::ast::ModulePath, std_names: &HashSet<String>) -> Option<String> {
    if !path.is_bare() || is_builtin_core(path, std_names) {
        return None;
    }
    Some(path.segments.join("__"))
}

fn import_target(path: &crate::ast::ModulePath, std_names: &HashSet<String>) -> ResolvedTarget {
    if is_builtin_core(path, std_names) {
        ResolvedTarget::Core
    } else if let Some(dep) = dependency(path, std_names) {
        ResolvedTarget::Std(dep)
    } else {
        ResolvedTarget::Local(path.last_segment().to_owned())
    }
}

fn resolve_symbols(
    prog: &crate::ast::Program,
    std_names: &HashSet<String>,
) -> Vec<ResolvedFromImport> {
    prog.from_imports
        .iter()
        .map(|fimp| ResolvedFromImport {
            target: import_target(&fimp.path, std_names),
            exported: fimp.exported,
            symbols: fimp.symbols.clone(),
            span: fimp.span,
        })
        .collect()
}

#[derive(Default)]
struct Graph {
    active: Vec<String>,
    packages: BTreeMap<String, BuiltStdPackage>,
}

pub(crate) fn build_packages(
    needed: BTreeSet<String>,
    stdlib_dir: &Path,
    cache_dir: &Path,
    rustc_version: &str,
    runtime: &BuiltRuntime,
    ctx: &crate::comptime::BuildContext,
) -> Result<BTreeMap<String, BuiltStdPackage>, CompileError> {
    let mut graph = Graph::default();
    for name in needed {
        if !graph.packages.contains_key(&name) {
            let built = build(
                &name,
                stdlib_dir,
                cache_dir,
                rustc_version,
                runtime,
                ctx,
                &mut graph,
            )?;
            graph.packages.insert(name, built);
        }
    }
    Ok(graph.packages)
}

/// Lower a path relative to the declaring file to the crate's internal module ID.
fn qualify_local(path: &mut crate::ast::ModulePath, parent: &[String]) -> Result<(), CompileError> {
    if path.relative_dots == 0 {
        return Ok(());
    }
    let Some(depth) = parent.len().checked_sub(path.relative_dots - 1) else {
        return Err(CompileError::Frontend(format!(
            "Import verlässt das Stdlib-Modul: {}",
            path.display_str()
        )));
    };
    let id = parent[..depth]
        .iter()
        .chain(&path.segments)
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join("__");
    path.segments = vec![id];
    Ok(())
}

/// Builds one namespaced package, e.g. `web:http`,
/// on demand into `<cache_dir>/std/pkgs/<pkg>/`. Unimported packages are never compiled!
pub fn ensure_std_package_built(
    pkg_name: &str,
    stdlib_dir: &Path,
    cache_dir: &Path,
    rustc_version: &str,
    runtime: &BuiltRuntime,
    ctx: &crate::comptime::BuildContext,
) -> Result<BuiltStdPackage, CompileError> {
    build(
        pkg_name,
        stdlib_dir,
        cache_dir,
        rustc_version,
        runtime,
        ctx,
        &mut Graph::default(),
    )
}

fn build(
    pkg_name: &str,
    stdlib_dir: &Path,
    cache_dir: &Path,
    rustc_version: &str,
    runtime: &BuiltRuntime,
    ctx: &crate::comptime::BuildContext,
    graph: &mut Graph,
) -> Result<BuiltStdPackage, CompileError> {
    if !pkg_name.split("__").all(crate::manifest::valid_name) {
        return Err(CompileError::Frontend(format!(
            "Ungültiger Stdlib-Modulname: {pkg_name}"
        )));
    }
    graph.active.push(pkg_name.to_owned());
    let init_path = package_source(stdlib_dir, pkg_name).map_err(CompileError::Frontend)?;
    let pkg_dir = init_path.parent().unwrap().to_path_buf();
    let init_src = fs::read_to_string(&init_path).map_err(|e| {
        CompileError::Io(format!(
            "Konnte Stdlib-Paket `{pkg_name}` ({}) nicht lesen: {e}",
            init_path.display()
        ))
    })?;

    let flags = library_flags(ctx);
    let mut hash_buf: Vec<Vec<u8>> = vec![
        b"explicit-exports-v2".to_vec(),
        flags.join(" ").into_bytes(),
        rustc_version.as_bytes().to_vec(),
        runtime.hash.as_bytes().to_vec(),
        ctx.cache_key().into_bytes(),
        pkg_name.as_bytes().to_vec(),
        init_src.as_bytes().to_vec(),
    ];

    // Also include any sibling `.rs` / `.c` / `.h` files inside `pkg_dir` in the cache hash!
    if let Ok(entries) = fs::read_dir(&pkg_dir) {
        let mut extras: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.extension()
                    .and_then(|s| s.to_str())
                    .is_some_and(|e| matches!(e, "rs" | "c" | "h"))
            })
            .collect();
        extras.sort();
        for p in extras {
            if let Ok(bytes) = fs::read(&p) {
                hash_buf.push(p.file_name().unwrap().to_string_lossy().as_bytes().to_vec());
                hash_buf.push(bytes);
            }
        }
    }

    let init_display = init_path.display().to_string();
    let mut init_prog =
        crate::templ::compile(&init_path, &init_src).map_err(CompileError::Frontend)?;
    crate::comptime::evaluate_program(&mut init_prog, ctx, &init_display)
        .map_err(|e| CompileError::Frontend(e.render(&init_src)))?;
    // A package compiles its implementation modules into a single Rust crate.
    // Keep the full source path so identically named leaves stay distinct.
    let mut sub_order = Vec::new();
    for fimp in &mut init_prog.from_imports {
        if fimp.path.is_bare() {
            continue;
        }
        if fimp.path.relative_dots != 1 || fimp.path.segments.is_empty() {
            return Err(CompileError::Frontend(format!(
                "Stdlib-Reexport muss relativ zum Moduleinstieg sein: {}",
                fimp.path.display_str()
            )));
        }
        crate::source::check_internal(&fimp.path.segments, &pkg_dir, Some(&pkg_dir))
            .map_err(CompileError::Frontend)?;
        let segments = fimp.path.segments.clone();
        qualify_local(&mut fimp.path, &[])?;
        let id = fimp.path.last_segment();
        if let Some((_, existing)) = sub_order.iter().find(|(name, _)| name == id) {
            if *existing != segments {
                return Err(CompileError::Frontend(format!(
                    "Mehrdeutiges Stdlib-Modul {id}"
                )));
            }
        } else {
            sub_order.push((id.to_owned(), segments));
        }
    }

    let std_names = available_std_packages(stdlib_dir);
    let mut dependencies = BTreeSet::new();
    let mut sub_progs: Vec<(String, String, String, crate::ast::Program)> = Vec::new();
    let mut sibling_apis = HashMap::new();
    let mut sibling_types = HashMap::new();
    let mut all_apis: HashMap<ResolvedTarget, ModuleApi> = HashMap::new();
    // Entry and submodules share the dependency graph, cycle check and cache key.
    let mut load_imports = |prog: &crate::ast::Program,
                            display: &str,
                            source: &str,
                            hash_buf: &mut Vec<Vec<u8>>,
                            all_apis: &mut HashMap<ResolvedTarget, ModuleApi>|
     -> Result<(), CompileError> {
        for path in prog
            .imports
            .iter()
            .map(|i| &i.path)
            .chain(prog.from_imports.iter().map(|i| &i.path))
        {
            if path.root.is_some() {
                return Err(CompileError::Frontend(format!(
                    "Kein Projektimport in der Standardbibliothek: {}",
                    path.display_str()
                )));
            }
            let Some(dep) = dependency(path, &std_names) else {
                continue;
            };
            if !std_names.contains(&dep) {
                return Err(CompileError::Frontend(format!(
                    "Unbekanntes Stdlib-Paket {}",
                    path.display_str()
                )));
            }
            if !dependencies.insert(dep.clone()) {
                continue;
            }
            if graph.active.contains(&dep) {
                return Err(CompileError::Frontend(format!(
                    "Stdlib-Importzyklus: {} -> {dep}",
                    graph.active.join(" -> ")
                )));
            }
            if !graph.packages.contains_key(&dep) {
                let built = build(
                    &dep,
                    stdlib_dir,
                    cache_dir,
                    rustc_version,
                    runtime,
                    ctx,
                    graph,
                )?;
                graph.packages.insert(dep.clone(), built);
            }
            let built = &graph.packages[&dep];
            hash_buf.push(built.hash.as_bytes().to_vec());
            all_apis.insert(ResolvedTarget::Std(dep.clone()), built.api.clone());
        }
        let modules = prog
            .imports
            .iter()
            .map(|imp| all_apis.get(&import_target(&imp.path, &std_names)));
        let from_apis = prog
            .from_imports
            .iter()
            .map(|imp| all_apis.get(&import_target(&imp.path, &std_names)));
        crate::checker::check_with_imports(prog, display, modules, from_apis)
            .map_err(|e| CompileError::Frontend(e.render(source)))?;
        Ok(())
    };
    for (sub_name, segments) in &sub_order {
        let sub_path = crate::source::module_file(&pkg_dir, segments, || {
            format!("Mehrdeutiges Stdlib-Modul .{}", segments.join(":"))
        })
        .map_err(CompileError::Frontend)?
        .ok_or_else(|| {
            CompileError::Frontend(format!("Stdlib-Modul .{} fehlt", segments.join(":")))
        })?;
        let sub_src = fs::read_to_string(&sub_path).map_err(|e| {
            CompileError::Io(format!("Konnte `{}` nicht lesen: {e}", sub_path.display()))
        })?;
        hash_buf.push(sub_name.as_bytes().to_vec());
        hash_buf.push(sub_src.as_bytes().to_vec());

        let sub_display = sub_path.display().to_string();
        let mut prog =
            crate::templ::compile(&sub_path, &sub_src).map_err(CompileError::Frontend)?;
        crate::comptime::evaluate_program(&mut prog, ctx, &sub_display)
            .map_err(|e| CompileError::Frontend(e.render(&sub_src)))?;
        let error = |e: crate::span::PhosError| CompileError::Frontend(e.render(&sub_src));
        let parent = if crate::source::is_init(&sub_path) {
            segments.as_slice()
        } else {
            &segments[..segments.len() - 1]
        };
        for imp in &mut prog.from_imports {
            qualify_local(&mut imp.path, parent)?;
        }
        for imp in &mut prog.imports {
            if imp.path.relative_dots > 0 {
                imp.alias = Some(imp.local_name().to_owned());
                qualify_local(&mut imp.path, parent)?;
            }
        }
        load_imports(&prog, &sub_display, &sub_src, &mut hash_buf, &mut all_apis)?;
        crate::concurrency_check::check(&prog, &sub_display).map_err(error)?;
        let checked = check_module(sub_name, &prog, &sub_display, &sibling_types, &std_names)
            .map_err(error)?;
        prog = checked.program;
        crate::data_types_check::check(
            &mut prog,
            &sub_display,
            sub_progs
                .iter()
                .map(|(name, _, _, program)| (name.as_str(), program)),
        )
        .map_err(error)?;
        validate_program(&prog, &sub_display, &sibling_apis).map_err(error)?;
        crate::requirements::analyze(&mut prog, &sibling_apis, &sub_display).map_err(error)?;
        check_program(&prog, &sub_display, &sibling_apis).map_err(error)?;
        let mut api =
            ModuleApi::exported_with_deps(&prog, &sibling_apis, &checked.type_info, &sibling_types);
        api.units = crate::units::lower(&mut prog, &sibling_apis, &sub_display)
            .map_err(error)?
            .units;
        sibling_apis.insert(sub_name.clone(), api.clone());
        sibling_types.insert(sub_name.clone(), api.type_info.clone());
        all_apis.insert(ResolvedTarget::Local(sub_name.clone()), api);
        sub_progs.push((sub_name.clone(), sub_display, sub_src, prog));
    }

    load_imports(
        &init_prog,
        &init_display,
        &init_src,
        &mut hash_buf,
        &mut all_apis,
    )?;
    let mut entry_imports = ResolvedImports {
        from_imports: resolve_symbols(&init_prog, &std_names),
        ..Default::default()
    };
    for imp in &init_prog.imports {
        let target = import_target(&imp.path, &std_names);
        if let ResolvedTarget::Std(dep) = &target {
            let built = &graph.packages[dep];
            let alias = imp.local_name().to_owned();
            sibling_apis.insert(alias.clone(), built.api.clone());
            sibling_types.insert(alias, built.type_info.clone());
        }
        if !matches!(target, ResolvedTarget::Local(_)) {
            entry_imports.modules.push(ResolvedModuleImport {
                local_name: imp.local_name().to_owned(),
                target,
                span: imp.span,
            });
        }
    }
    let error = |e: crate::span::PhosError| CompileError::Frontend(e.render(&init_src));
    let checked = check_module(
        pkg_name,
        &init_prog,
        &init_display,
        &sibling_types,
        &std_names,
    )
    .map_err(error)?;
    let mut init_prog = checked.program;
    crate::data_types_check::check(
        &mut init_prog,
        &init_display,
        sub_progs
            .iter()
            .map(|(name, _, _, program)| (name.as_str(), program)),
    )
    .map_err(error)?;
    crate::requirements::analyze(&mut init_prog, &sibling_apis, &init_display).map_err(error)?;
    let mut pkg_api = ModuleApi::exported_with_deps(
        &init_prog,
        &sibling_apis,
        &checked.type_info,
        &sibling_types,
    );
    let mut pkg_type_info = pkg_api.type_info.clone();
    pkg_api.units = crate::units::lower(&mut init_prog, &sibling_apis, &init_display)
        .map_err(error)?
        .units;
    for fimp in init_prog.from_imports.iter().filter(|i| i.exported) {
        let sub_name = fimp.path.last_segment();
        if let Some(sub_api) = all_apis.get(&ResolvedTarget::Local(sub_name.to_string())) {
            for sym in &fimp.symbols {
                let exposed = sym.local_name().to_string();
                if let Some(info) = sibling_types.get(sub_name) {
                    if let Some(kind) = info.defined_types.get(&sym.name) {
                        pkg_type_info
                            .defined_types
                            .insert(exposed.clone(), kind.clone());
                    }
                    if let Some(methods) = info.inherent_methods.get(&sym.name) {
                        pkg_type_info
                            .inherent_methods
                            .insert(exposed.clone(), methods.clone());
                    }
                    if let Some(sig) = info.fn_sigs.get(&sym.name) {
                        pkg_type_info.fn_sigs.insert(exposed.clone(), sig.clone());
                    }
                    if info.copy_types.contains(&sym.name) {
                        pkg_type_info.copy_types.insert(exposed.clone());
                    }
                }
                if sub_api.structs.contains(&sym.name) {
                    pkg_api.structs.insert(exposed.clone());
                }
                if sub_api.enums.contains(&sym.name) {
                    pkg_api.enums.insert(exposed.clone());
                }
                if sub_api.readonly_newtypes.contains(&sym.name) {
                    pkg_api.newtypes.insert(exposed.clone());
                    pkg_api.readonly_newtypes.insert(exposed.clone());
                    if let Some(fields) = sub_api.struct_fields.get(&sym.name) {
                        pkg_api
                            .struct_fields
                            .insert(exposed.clone(), fields.clone());
                    }
                }
                if let Some(ps) = sub_api.fn_params.get(&sym.name) {
                    pkg_api.fn_params.insert(exposed, ps.clone());
                }
            }
            for (k, v) in &sub_api.method_params {
                pkg_api
                    .method_params
                    .entry(k.clone())
                    .or_insert_with(|| v.clone());
            }
        }
    }

    graph.active.pop();
    let refs: Vec<&[u8]> = hash_buf.iter().map(|v| v.as_slice()).collect();
    let pkg_hash = hash_hex(&refs);
    let out_dir = cache_dir.join("std").join("pkgs").join(pkg_name);
    fs::create_dir_all(&out_dir).map_err(|e| CompileError::Io(e.to_string()))?;

    let mut crate_rs = String::new();
    crate_rs.push_str(
        "#![allow(dead_code, unused_imports, unused_variables, unused_mut, unused_parens)]\n",
    );
    crate_rs.push_str("extern crate phos_runtime;\n\n");

    let mut combined_c = CUnit::default();
    if !init_prog.items.is_empty() || !entry_imports.from_imports.is_empty() {
        let cg = generate_with_context(
            pkg_name,
            &init_prog,
            (&init_display, &init_src),
            "<std_pkg>",
            &entry_imports,
            &all_apis,
            EmitKind::StdRoot,
        )
        .map_err(CompileError::Frontend)?;
        combined_c.merge(cg.c_unit);
        crate_rs.push_str(&cg.rust_source);
    }
    for (sub_name, sub_display, sub_src, prog) in &sub_progs {
        let mut resolved = ResolvedImports {
            from_imports: resolve_symbols(prog, &std_names),
            ..Default::default()
        };
        for imp in &prog.imports {
            let target = import_target(&imp.path, &std_names);
            resolved.modules.push(ResolvedModuleImport {
                local_name: imp.local_name().to_string(),
                target,
                span: imp.span,
            });
        }

        let prefix = format!("std_{pkg_name}_{sub_name}");
        let cg = generate_with_context(
            &prefix,
            prog,
            (sub_display, sub_src),
            "<std_pkg>",
            &resolved,
            &all_apis,
            EmitKind::StdSubmodule,
        )
        .map_err(CompileError::Frontend)?;
        combined_c.merge(cg.c_unit);
        crate_rs.push_str(&format!("mod {sub_name} {{\n"));
        for line in cg.rust_source.lines() {
            crate_rs.push_str("    ");
            crate_rs.push_str(line);
            crate_rs.push('\n');
        }
        crate_rs.push_str("}\n");
    }
    let c_lib = if !combined_c.is_empty() {
        compile_c_unit(
            &combined_c,
            &out_dir.join("c"),
            &format!("std_{pkg_name}"),
            Some(&pkg_dir),
        )
        .map_err(CompileError::Frontend)?
    } else {
        None
    };

    let crate_name = format!("phos_std_{pkg_name}");
    let rlib_path = out_dir.join(format!("lib{crate_name}-{pkg_hash}.rlib"));
    if crate::timings::measure("cache-validation", || rlib_path.exists()) {
        crate::timings::cache_event("stdlib-package", pkg_name, "hit", "matching-key-rlib");
        return Ok(BuiltStdPackage {
            name: pkg_name.to_string(),
            rlib_path,
            c_lib,
            hash: pkg_hash,
            cached: true,
            build_ms: 0,
            api: pkg_api,
            type_info: pkg_type_info,
        });
    }

    if crate::timings::enabled() {
        crate::timings::miss(
            "stdlib-package",
            pkg_name,
            &rlib_path,
            &format!("lib{crate_name}-"),
            ".rlib",
            "matching-key-rlib-missing",
        );
    }
    let start = Instant::now();
    let src_path = out_dir.join(format!("{crate_name}-{pkg_hash}.rs"));
    fs::write(&src_path, &crate_rs).map_err(|e| CompileError::Io(e.to_string()))?;

    let mut cmd = Command::new("rustc");
    cmd.arg("--edition=2024")
        .arg("--crate-type=rlib")
        .arg("--crate-name")
        .arg(&crate_name)
        .args(flags)
        .arg("--extern")
        .arg(format!("phos_runtime={}", runtime.rlib_path.display()))
        .arg("-L")
        .arg(format!(
            "dependency={}",
            runtime.rlib_path.parent().unwrap().display()
        ))
        .arg("-C")
        .arg("debuginfo=0");
    for dep in &dependencies {
        cmd.arg("--extern").arg(format!(
            "phos_std_{dep}={}",
            graph.packages[dep].rlib_path.display()
        ));
    }
    for pkg in graph.packages.values() {
        if let Some(dir) = pkg.rlib_path.parent() {
            cmd.arg("-L").arg(format!("dependency={}", dir.display()));
        }
    }
    if let Some(cl) = &c_lib {
        apply_clib_rustc_flags(&mut cmd, cl);
    }
    cmd.arg("-o").arg(&rlib_path).arg(&src_path);

    let output = crate::timings::rustc_output(&mut cmd, false)
        .map_err(|e| CompileError::Io(format!("Konnte `rustc` nicht starten: {e}")))?;

    if !output.status.success() {
        return Err(CompileError::Io(format!(
            "Interner Fehler beim Bauen von Stdlib-Paket `{pkg_name}`:\n{}",
            String::from_utf8_lossy(&output.stderr)
        )));
    }

    Ok(BuiltStdPackage {
        name: pkg_name.to_string(),
        rlib_path,
        c_lib,
        hash: pkg_hash,
        cached: false,
        build_ms: start.elapsed().as_millis(),
        api: pkg_api,
        type_info: pkg_type_info,
    })
}

#[test]
fn namespace_without_entry_is_not_an_importable_std_package() {
    let root = std::env::temp_dir().join(format!("phos-namespace-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    fs::create_dir_all(root.join("web/http")).unwrap();
    fs::write(root.join("web/http/__init__.phos"), "").unwrap();
    let names = available_std_packages(&root);
    fs::remove_dir_all(&root).unwrap();
    assert_eq!(names, HashSet::from(["web__http".to_owned()]));
}
