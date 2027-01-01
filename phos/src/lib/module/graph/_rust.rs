//! Offline import graph. The build driver may compile native code and rejects
//! cycles, so share its resolution rules but keep traversal independent.
mod deps;
mod output;

use super::{CompileError, ResolvedPathResult, module_target, resolve_module_path};
use crate::ast::ModulePath;
use crate::comptime::{BuildContext, evaluate_program};
use crate::lexer::lex;
use crate::manifest::{PackageManifest, discover_manifest, parse_manifest};
use crate::parser::parse;
use crate::stdlib_loader::available_std_packages;
use deps::Dependency;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

fn io(e: std::io::Error) -> CompileError {
    CompileError::Io(e.to_string())
}

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
enum Module {
    File {
        root: PathBuf,
        file: PathBuf,
        // The selected entry is part of dependency identity, including when
        // the dependency alias selects a specific file in a shared directory.
        entry: Option<PathBuf>,
        context: Option<String>,
    },
    Std(PathBuf),
    Core,
    Compute,
    Remote {
        repo: String,
        version: String,
    },
    Unresolved {
        owner: PathBuf,
        context: Option<String>,
        name: String,
        dep: Dependency,
    },
}

struct Package {
    manifest: PackageManifest,
    deps: BTreeMap<String, Dependency>,
}

impl Package {
    fn load(manifest: PackageManifest) -> Result<Self, CompileError> {
        let deps = deps::read(&manifest.manifest_path)?;
        Ok(Self { manifest, deps })
    }

    fn external(&self, name: &str, context: Option<&String>) -> Module {
        let root = &self.manifest.root_dir;
        let dep = self.deps.get(name).cloned().unwrap_or_default();
        if !dep.path.is_empty() {
            let target = root.join(&dep.path);
            if let Ok(target) = target.canonicalize()
                && let Ok((root, file)) = crate::packages::package_entry(&target)
                && root.join("phos.toml").is_file()
                && let Ok(file) = file.canonicalize()
            {
                return Module::File {
                    root,
                    entry: Some(file.clone()),
                    file,
                    context: context.cloned(),
                };
            }
        }
        // A declared repo and version identify the same unavailable package
        // across manifests. Bare or missing path mappings stay owner-scoped.
        if dep.path.is_empty() && !dep.repo.is_empty() {
            return Module::Remote {
                repo: dep.repo,
                version: dep.version,
            };
        }
        Module::Unresolved {
            owner: root.clone(),
            context: context.cloned(),
            name: name.into(),
            dep,
        }
    }
}

fn imports(
    file: &Path,
    root: &Path,
    ctx: &BuildContext,
    lookup: impl Fn(&str) -> Option<PathBuf>,
) -> Result<Vec<ModulePath>, CompileError> {
    let display = file.to_string_lossy();
    let source =
        fs::read_to_string(file).map_err(|e| CompileError::Io(format!("{display}: {e}")))?;
    let mut program = lex(&source, &display)
        .and_then(|tokens| parse(tokens, &display))
        .map_err(|e| CompileError::Frontend(e.render(&source)))?;
    evaluate_program(&mut program, ctx, &display)
        .map_err(|e| CompileError::Frontend(e.render(&source)))?;
    crate::source::expand_reexports(&mut program, file, root, lookup)
        .map_err(CompileError::Frontend)?;
    Ok(program
        .imports
        .into_iter()
        .map(|i| i.path)
        .chain(program.from_imports.into_iter().map(|i| i.path))
        .collect())
}

type Links = BTreeSet<(Module, String)>;
// A Git package's logical context is independent of its storage directory.
type PackageKey = (PathBuf, Option<String>);

struct Reader<'a> {
    ctx: &'a BuildContext,
    resolved: BTreeMap<(PackageKey, String), Module>,
    packages: BTreeMap<PackageKey, Package>,
    root_dir: PathBuf,
    std_names: HashSet<String>,
    std_dir: PathBuf,
}

impl Reader<'_> {
    fn links(&mut self, module: &Module, local_only: bool) -> Result<Links, CompileError> {
        let (root, file, entry, context) = match module {
            Module::File {
                root,
                file,
                entry,
                context,
            } => (root, file, entry.as_ref(), context.as_ref()),
            Module::Std(file) => (&self.std_dir, file, None, None),
            _ => return Ok(Links::new()),
        };
        let owner_key = (root.clone(), context.cloned());
        if !self.packages.contains_key(&owner_key) {
            let manifest =
                parse_manifest(&root.join("phos.toml")).map_err(CompileError::Frontend)?;
            self.packages
                .insert(owner_key.clone(), Package::load(manifest)?);
        }
        let pkg = &self.packages[&owner_key];
        let mut links = Links::new();
        for path in imports(file, root, self.ctx, |name| {
            if name == pkg.manifest.name {
                return Some(root.clone());
            }
            let key = (owner_key.clone(), name.to_owned());
            match self
                .resolved
                .get(&key)
                .cloned()
                .unwrap_or_else(|| pkg.external(name, context))
            {
                Module::File { root, .. } => Some(root),
                _ => None,
            }
        })? {
            let label = path.display_str();
            let target = if let Some(name) = &path.root
                && name != &pkg.manifest.name
            {
                let key = (owner_key.clone(), name.clone());
                if !pkg.deps.contains_key(name) && !self.resolved.contains_key(&key) {
                    return Err(super::unknown_root(
                        name,
                        &file.to_string_lossy(),
                        path.span,
                    ));
                }
                if local_only {
                    continue;
                }
                let mut target = self
                    .resolved
                    .get(&key)
                    .cloned()
                    .unwrap_or_else(|| pkg.external(name, context));
                // Keep the entry selected by the dependency alias even when
                // the import itself selects a submodule. Edges returning to
                // the graph's root retain its existing local node identity.
                if let Module::File {
                    root,
                    entry,
                    context,
                    ..
                } = &mut target
                    && root == &self.root_dir
                    && context.is_none()
                {
                    *entry = None;
                }
                if !path.segments.is_empty()
                    && let Module::File {
                        root, file: entry, ..
                    } = &mut target
                {
                    *entry =
                        super::rooted_module_file(root, &path, &file.to_string_lossy(), path.span)?;
                }
                target
            } else {
                if let Some(name) = &path.root
                    && pkg.deps.contains_key(name)
                {
                    return Err(super::ambiguous_root(
                        name,
                        &file.to_string_lossy(),
                        path.span,
                    ));
                }
                // As in the compiler, only dependencies use their selected
                // package entry for a quoted own-root import without suffix.
                // The root project's normal module resolution is unchanged.
                if path.root.is_some()
                    && path.segments.is_empty()
                    && let Some(entry) = entry
                {
                    links.insert((
                        Module::File {
                            root: root.clone(),
                            file: entry.clone(),
                            entry: Some(entry.clone()),
                            context: context.cloned(),
                        },
                        label,
                    ));
                    continue;
                }
                match resolve_module_path(
                    &path,
                    file,
                    &file.to_string_lossy(),
                    path.span,
                    &pkg.manifest,
                    &self.std_names,
                )? {
                    ResolvedPathResult::Core => Module::Core,
                    ResolvedPathResult::Compute => Module::Compute,
                    ResolvedPathResult::Std(name) => Module::Std(
                        crate::stdlib_loader::package_source(&self.std_dir, &name)
                            .map_err(CompileError::Frontend)?,
                    ),
                    ResolvedPathResult::Local { file_path, .. }
                        if matches!(module, Module::Std(_)) =>
                    {
                        Module::Std(file_path)
                    }
                    ResolvedPathResult::Local { file_path, .. } => Module::File {
                        root: root.clone(),
                        file: file_path,
                        entry: entry.cloned(),
                        context: context.cloned(),
                    },
                }
            };
            if !local_only || matches!(target, Module::File { .. }) {
                links.insert((target, label));
            }
        }
        Ok(links)
    }

    fn reverse_index(&mut self, root: &Path) -> Result<BTreeMap<Module, Links>, CompileError> {
        let mut index = BTreeMap::<Module, Links>::new();
        let mut dirs = vec![root.to_owned()];
        while let Some(dir) = dirs.pop() {
            let mut entries = fs::read_dir(dir)
                .map_err(io)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(io)?;
            entries.sort_by_key(|e| e.file_name());
            for entry in entries {
                let path = entry.path();
                let ty = entry.file_type().map_err(io)?;
                if ty.is_dir() {
                    if !entry.file_name().to_string_lossy().starts_with('.')
                        && path != root.join("vendor/phos")
                        && !path.join("phos.toml").is_file()
                    {
                        dirs.push(path);
                    }
                } else if ty.is_file() && crate::source::is_source(&path) {
                    let module = Module::File {
                        root: root.into(),
                        file: path,
                        entry: None,
                        context: None,
                    };
                    for (target, label) in self.links(&module, true)? {
                        index
                            .entry(target)
                            .or_default()
                            .insert((module.clone(), label));
                    }
                }
            }
        }
        Ok(index)
    }
}

struct Node {
    module: Module,
    depth: usize,
    edges: Vec<(usize, String)>,
}

pub fn render(
    target: &Path,
    ctx: &BuildContext,
    reverse: bool,
    depth: Option<usize>,
    json: bool,
) -> Result<String, CompileError> {
    let file = module_target::resolve(target, "graph")?
        .canonicalize()
        .map_err(io)?;
    let manifest = discover_manifest(&file).map_err(CompileError::Frontend)?;
    let root = manifest.root_dir.clone();
    let cache = crate::cache::resolve_cache_dir().map_err(io)?;
    let view = crate::embedded_stdlib::Inspection::open().map_err(io)?;
    let std_dir = view.root.clone();
    let std_dir = std_dir.canonicalize().unwrap_or(std_dir);
    let std_manifest = PackageManifest {
        name: "std".into(),
        root_dir: std_dir.clone(),
        manifest_path: PathBuf::new(),
        default_profile: None,
        prod: BTreeMap::new(),
    };
    let cached = crate::packages::local(manifest.clone(), &cache, true).ok();
    let mut reader = Reader {
        resolved: BTreeMap::new(),
        root_dir: root.clone(),
        ctx,
        std_dir: std_dir.clone(),
        std_names: available_std_packages(&std_dir),
        packages: BTreeMap::from([
            (
                (std_dir, None),
                Package {
                    manifest: std_manifest,
                    deps: BTreeMap::new(),
                },
            ),
            ((root.clone(), None), Package::load(manifest)?),
        ]),
    };
    if let Some(g) = &cached {
        for owner in std::iter::once(&g.root).chain(g.edges.values()) {
            let key = (
                owner.manifest.root_dir.clone(),
                owner.logical_git_context().map(str::to_owned),
            );
            if !reader.packages.contains_key(&key) {
                let pkg = if owner.manifest.manifest_path.exists() {
                    Package::load(owner.manifest.clone())?
                } else {
                    Package {
                        manifest: owner.manifest.clone(),
                        deps: BTreeMap::new(),
                    }
                };
                reader.packages.insert(key.clone(), pkg);
            }
            for ((prefix, alias), dep) in &g.edges {
                if prefix == &owner.prefix {
                    reader.resolved.insert(
                        (key.clone(), alias.clone()),
                        Module::File {
                            root: dep.manifest.root_dir.clone(),
                            file: dep.entry.clone(),
                            entry: Some(dep.entry.clone()),
                            context: dep.logical_git_context().map(str::to_owned),
                        },
                    );
                }
            }
        }
    }
    let mut index = if reverse && depth != Some(0) {
        Some(reader.reverse_index(&root)?)
    } else {
        None
    };
    let start = Module::File {
        root: root.clone(),
        file,
        entry: None,
        context: None,
    };
    let mut ids = BTreeMap::from([(start.clone(), 0)]);
    let mut nodes = vec![Node {
        module: start,
        depth: 0,
        edges: vec![],
    }];
    // The append-only node list doubles as a FIFO. First discovery always
    // gives the shortest distance, even for diamonds near the depth limit.
    let mut i = 0;
    while i < nodes.len() {
        let node = &nodes[i];
        if depth == Some(node.depth) {
            break;
        }
        let next = node.depth + 1;
        let links = if let Some(index) = &mut index {
            index.remove(&node.module).unwrap_or_default()
        } else {
            reader.links(&node.module, false)?
        };
        for (module, label) in links {
            let id = *ids.entry(module.clone()).or_insert_with(|| {
                nodes.push(Node {
                    module,
                    depth: next,
                    edges: vec![],
                });
                nodes.len() - 1
            });
            nodes[i].edges.push((id, label));
        }
        i += 1;
    }
    Ok(output::format_graph(
        &nodes,
        &root,
        &reader.std_dir,
        ctx,
        reverse,
        json,
    ))
}
