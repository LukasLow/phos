use crate::packages::{self, Graph, Package};
use crate::runtime::{BuiltRuntime, runtime_for_context};
use crate::timings::fs;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use crate::ast::{Item, ModulePath, Program};
use crate::c_bridge::{
    CompiledCLib, apply_clib_rustc_flags, check_c_unit_with_cache, compile_c_unit,
    compile_c_unit_for_package,
};
use crate::cache::{ensure_package_layout, hash_hex, resolve_cache_dir};
use crate::cache_gc::{Artifact, Session};
use crate::codegen::{
    CUnit, EmitKind, ModuleApi, ResolvedFromImport, ResolvedImports, ResolvedModuleImport,
    ResolvedTarget, generate_with_context,
};
use crate::comptime::{BuildContext, NativeLto, evaluate_program};
use crate::diagnostics::{MappedDiagnostic, map_rustc_stderr};
use crate::errors_opt::validate_program;
use crate::fingerprint::{ModuleFingerprint, compute_module_fingerprint, sync_markers};
use crate::manifest::{PackageManifest, discover_manifest};
use crate::ownership::check_program;

use crate::span::{SourceMap, Span};
use crate::stdlib_loader::{BuiltStdPackage, available_std_packages, build_packages};
use crate::types_check::{ModuleTypeInfo, check_module};

#[path = "artifact_output.rs"]
mod artifact_output;
#[path = "../module/graph/_rust.rs"]
pub mod graph;
#[path = "04-imports/target.rs"]
mod module_target;
#[path = "production.rs"]
mod production;
#[path = "../testing/runner.rs"]
mod test_runner;
pub use test_runner::{PreparedTests, TestDiscovery};

#[derive(Debug, Clone)]
pub struct BuildStats {
    pub timings: Option<crate::timings::TimingReport>,
    pub package_name: String,
    pub mode: String,
    pub cache_dir: PathBuf,
    pub std_cached: bool,
    pub std_build_ms: u128,
    pub transpile_ms: u128,
    pub rustc_ms: u128,
    pub modules_total: usize,
    pub modules_compiled: usize,
    pub modules_cached: usize,
    pub bin_cached: bool,
    pub cache_bytes: u64,
    pub warnings: Vec<String>,
}

#[derive(Debug)]
pub enum CompileError {
    Io(String),
    Frontend(String),
    Backend {
        diagnostics: Vec<MappedDiagnostic>,
        raw_stderr: String,
    },
}

impl CompileError {
    pub fn render(&self) -> String {
        match self {
            CompileError::Io(e) => format!("I/O-Fehler: {e}\n"),
            CompileError::Frontend(s) => s.clone(),
            CompileError::Backend {
                diagnostics,
                raw_stderr,
            } => {
                if diagnostics.is_empty() {
                    return format!("Unbekannter Compiler-Fehler:\n{raw_stderr}");
                }
                let mut out = String::new();
                for d in diagnostics {
                    out.push_str(&d.render());
                }
                out
            }
        }
    }
}

#[derive(Clone)]
struct ParsedModule {
    name: String,
    is_entry: bool,
    hl_display: String,
    hl_source: String,
    program: Program,
    fingerprint: ModuleFingerprint,
    resolved_imports: ResolvedImports,
    local_deps: Vec<String>,
    std_deps: Vec<String>,
    warnings: Vec<String>,
}

// Timing captures are thread-local. Keep small graphs and instrumented
// invocations on the caller, including all nested phase counters.
fn parallel_module_work(modules: &[ParsedModule]) -> bool {
    modules.len() > 1
        && !crate::timings::enabled()
        && modules.iter().map(|m| m.hl_source.len()).sum::<usize>() >= 64 * 1024
}

struct LoadedStd {
    runtime: BuiltRuntime,
    packages: HashMap<String, BuiltStdPackage>,
    all_cached: bool,
    total_build_ms: u128,
    combined_hash: String,
    apis: HashMap<String, ModuleApi>,
    type_infos: HashMap<String, ModuleTypeInfo>,
}

enum ResolvedPathResult {
    Core,
    Std(String),
    Local { mod_id: String, file_path: PathBuf },
}

pub struct Driver {
    pub cache_dir: PathBuf,
    rustc_version: String,
    stdlib_dir: PathBuf,
    _stdlib_lease: Option<fs::File>,
    external: Option<Graph>,
    default_prod_lto: Option<NativeLto>,
    file_target: bool,
}

impl Driver {
    pub fn new() -> Result<Self, CompileError> {
        Self::with_cache_dir(resolve_cache_dir().map_err(|e| CompileError::Io(e.to_string()))?)
    }

    pub fn with_cache_dir(cache_dir: PathBuf) -> Result<Self, CompileError> {
        fs::create_dir_all(cache_dir.join("std")).map_err(|e| CompileError::Io(e.to_string()))?;
        let out = crate::timings::measure("toolchain-detection", || {
            crate::timings::rustc_version_output(Command::new("rustc").arg("--version"))
        })
        .map_err(|e| CompileError::Io(format!("`rustc` nicht gefunden: {e}")))?;
        let rustc_version = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let (stdlib_dir, lease) = Session::start(&cache_dir, false)?
            .resolve_stdlib()
            .map_err(|e| CompileError::Io(e.to_string()))?;
        Ok(Self {
            _stdlib_lease: lease,
            stdlib_dir,
            cache_dir,
            rustc_version,
            external: None,
            default_prod_lto: None,
            file_target: false,
        })
    }

    /// Treat the entry as an explicit local file. Imports keep normal module lookup.
    pub fn with_file_target(mut self, enabled: bool) -> Self {
        self.file_target = enabled;
        self
    }

    /// Select a default for local native Prod programs only. Explicit modes win.
    pub fn with_default_prod_lto(mut self, mode: NativeLto) -> Self {
        self.default_prod_lto = Some(mode);
        self
    }

    pub fn build(
        &self,
        target: &Path,
        prod: bool,
        out_path: Option<&Path>,
    ) -> Result<(PathBuf, BuildStats), CompileError> {
        self.build_with_context(
            target,
            out_path,
            &BuildContext::for_host(if prod { "prod" } else { "dev" }),
        )
    }

    pub fn build_with_context(
        &self,
        target: &Path,
        out_path: Option<&Path>,
        ctx: &BuildContext,
    ) -> Result<(PathBuf, BuildStats), CompileError> {
        if self.file_target
            && let Some(dest) = out_path
            && let Ok(dest) = dest.canonicalize()
            && target.canonicalize().as_ref().ok() == Some(&dest)
        {
            return Err(CompileError::Frontend(
                "Die Ausgabe darf die Eingabedatei nicht überschreiben.\n".into(),
            ));
        }
        let (artifact, stats) = self.compile_target(target, ctx, false)?;
        if let Some(custom) = out_path {
            artifact_output::publish(artifact.path(), custom)?;
            return Ok((custom.to_path_buf(), stats));
        }
        Ok((artifact.path, stats))
    }

    /// Resolve the same local application target used by run before compilation.
    pub fn application_source(target: &Path) -> Result<PathBuf, CompileError> {
        let entry = module_target::resolve(target, "run")?;
        resolve_entry_path(&entry)
    }

    /// Rust compiler identity already obtained when constructing this driver.
    pub fn rustc_version(&self) -> &str {
        &self.rustc_version
    }

    pub fn executable(
        self,
        target: &Path,
        graph: Option<Graph>,
        ctx: &BuildContext,
        output: Option<&Path>,
    ) -> Result<PathBuf, CompileError> {
        Ok(self.leased_executable(target, graph, ctx, output)?.path)
    }

    pub fn leased_executable(
        mut self,
        target: &Path,
        graph: Option<Graph>,
        ctx: &BuildContext,
        output: Option<&Path>,
    ) -> Result<Artifact, CompileError> {
        self.external = graph;
        let (artifact, _) = self.compile_target(target, ctx, true)?;
        if let Some(dest) = output {
            artifact_output::publish(artifact.path(), dest)?;
        }
        Ok(artifact)
    }

    pub fn run(
        &self,
        target: &Path,
        prod: bool,
    ) -> Result<(std::process::Output, BuildStats), CompileError> {
        self.run_with_context(
            target,
            &BuildContext::for_host(if prod { "prod" } else { "dev" }),
        )
    }

    pub fn run_with_context(
        &self,
        target: &Path,
        ctx: &BuildContext,
    ) -> Result<(std::process::Output, BuildStats), CompileError> {
        let (bin_path, stats) = self.compile_target(target, ctx, true)?;
        let output = Command::new(bin_path.path())
            .output()
            .map_err(|e| CompileError::Io(format!("Konnte Binary nicht ausführen: {e}")))?;
        Ok((output, stats))
    }

    fn compile_target(
        &self,
        target: &Path,
        ctx: &BuildContext,
        require_main: bool,
    ) -> Result<(Artifact, BuildStats), CompileError> {
        let local_native_prod = ctx.profile == "prod"
            && self.external.is_none()
            && ctx.os == BuildContext::host_os()
            && ctx.arch == BuildContext::host_arch();
        if ctx.lto.is_some() && !local_native_prod {
            return Err(CompileError::Frontend(
                "--lto unterstützt nur lokale native Prod-Programmziele.\n".into(),
            ));
        }
        let t0 = Instant::now();
        let path = if self.file_target {
            target.to_owned()
        } else {
            module_target::resolve(target, if require_main { "run" } else { "build" })?
        };
        let (manifest, modules) = self.load_module_graph(
            &path,
            ctx,
            false,
            self.file_target || (crate::source::is_source(target) && target.is_file()),
        )?;
        self.compile_loaded(manifest, modules, ctx, require_main, t0, None)
    }

    fn compile_loaded(
        &self,
        manifest: PackageManifest,
        modules: Vec<ParsedModule>,
        ctx: &BuildContext,
        require_main: bool,
        t0: Instant,
        assembly: Option<&AssemblyEmission>,
    ) -> Result<(Artifact, BuildStats), CompileError> {
        let local_native_prod = ctx.profile == "prod"
            && self.external.is_none()
            && ctx.os == BuildContext::host_os()
            && ctx.arch == BuildContext::host_arch();
        let entry = modules.last().expect("entry follows its dependencies");
        let executable = entry.program.items.iter().any(|item| {
            matches!(item, Item::Fn(f) if f.name == "main" && f.receiver.is_none()
                && f.foreign.is_none() && f.params.is_empty() && f.generics.is_empty())
        });
        if require_main && !executable {
            return Err(CompileError::Frontend(format!(
                "Fehler [{}]: Das Ziel benötigt ein eigenes `def main()`.\n",
                entry.hl_display
            )));
        }
        if ctx.lto.is_some() && !executable {
            return Err(CompileError::Frontend(
                "--lto benötigt ein ausführbares Ziel mit eigenem def main(), keine rlib.\n".into(),
            ));
        }
        if ctx.profile == "prod" {
            // Resolve once before loading libraries or computing any backend keys.
            let mut prod = ctx.clone();
            if local_native_prod && executable {
                prod.lto = ctx.lto.or(self.default_prod_lto);
            }
            self.build_prod_with_assembly(manifest, modules, executable, t0, &prod, assembly)
        } else {
            self.build_dev_with_assembly(manifest, modules, executable, t0, ctx, assembly)
        }
    }
}

#[path = "06-types/analysis.rs"]
mod module_analysis;
use module_analysis::build_all_apis;

fn compute_effective_head_hash(
    m: &ParsedModule,
    dep_head_hash: &HashMap<String, String>,
) -> String {
    if m.is_entry || m.resolved_imports.from_imports.is_empty() {
        return m.fingerprint.module_head_hash.clone();
    }
    let mut parts: Vec<String> = vec![m.fingerprint.module_head_hash.clone()];
    for fimp in &m.resolved_imports.from_imports {
        if let ResolvedTarget::Local(dep_id) = &fimp.target
            && let Some(dhh) = dep_head_hash.get(dep_id)
        {
            parts.push(format!("re:{dep_id}:{dhh}"));
        }
    }
    if parts.len() == 1 {
        return m.fingerprint.module_head_hash.clone();
    }
    let refs: Vec<&[u8]> = parts.iter().map(|s| s.as_bytes()).collect();
    hash_hex(&refs)
}

fn collect_warnings(modules: &[ParsedModule]) -> Vec<String> {
    modules
        .iter()
        .flat_map(|m| m.warnings.iter().cloned())
        .collect()
}

#[path = "../stdlib/libraries.rs"]
mod libraries;

#[path = "../backend/rust/assembly_view.rs"]
mod assembly_view;
use assembly_view::AssemblyEmission;

#[path = "../backend/rust/emit.rs"]
mod emit;

#[path = "check.rs"]
mod check;

#[path = "../backend/rust/dev.rs"]
mod dev;

#[path = "../backend/rust/prod.rs"]
mod prod;

#[path = "04-imports/load.rs"]
mod imports;

#[path = "04-imports/resolve.rs"]
mod resolution;
pub(crate) use resolution::local_import_suggestion;
use resolution::{
    canonical_module_id, local_module_file, resolve_entry_path, resolve_module_path,
    resolve_package_import, sanitize_ident,
};

#[path = "../backend/rust/link.rs"]
mod link;
use link::{add_std_extern_flags, build_prod_bundle};
use resolution::{ambiguous_root, rooted_module_file, unknown_root};
