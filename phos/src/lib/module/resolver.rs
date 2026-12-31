//! Package-scoped dependency resolution shared by get, compiler and external tools.
mod git;
mod lock;
mod manifest;
mod request;
mod vendor;
mod version;
use crate::{
    cache::hash_hex,
    manifest::{PackageManifest, parse_manifest},
};
use lock::Lock;
use manifest::Dependency;
use request::Request;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};
pub use vendor::vendor;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
fn safe_path(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('/')
        && !s.contains(['\\', ':'])
        && !s.chars().any(char::is_control)
        && s.split('/')
            .all(|p| p != ".." && !p.eq_ignore_ascii_case(".git"))
}

pub(crate) fn package_entry(target: &Path) -> Result<(PathBuf, PathBuf)> {
    let (root, entry) = if target.is_dir() {
        let entry = crate::source::init_file(target).ok_or_else(|| {
            format!(
                "Kein Phos-Modul: {} benötigt __init__.phos",
                target.display()
            )
        })?;
        (target.to_owned(), entry)
    } else {
        (
            target.parent().ok_or("Paketpfad fehlt")?.to_owned(),
            target.to_owned(),
        )
    };
    if !entry.is_file() || !crate::source::is_source(&entry) {
        return Err(format!("Kein Phos-Modul: {}", entry.display()).into());
    }
    Ok((root, entry))
}

#[derive(Clone)]
pub(crate) struct Package {
    pub manifest: PackageManifest,
    pub entry: PathBuf,
    pub prefix: String,
    boundary: Option<PathBuf>,
    pub(crate) manifestless_file: bool,
}
impl Package {
    fn local(manifest: PackageManifest) -> Self {
        let entry = manifest.root_dir.join(crate::source::INIT_FILE);

        Self {
            manifest,
            entry,
            prefix: String::new(),
            boundary: None,
            manifestless_file: false,
        }
    }
    fn load(target: PathBuf, boundary: Option<PathBuf>, identity: &str) -> Result<Self> {
        let target = target.canonicalize()?;
        if boundary.as_ref().is_some_and(|b| !target.starts_with(b)) {
            return Err("Paketpfad verlässt das Repository".into());
        }
        let (root, entry) = package_entry(&target)?;
        // Single-file tools may share the repository manifest with sibling tools.
        // Never discover a manifest above the checkout.
        let path = root
            .ancestors()
            .take_while(|dir| match &boundary {
                Some(repo) => dir.starts_with(repo),
                None => *dir == root,
            })
            .map(|dir| dir.join("phos.toml"))
            .find(|path| path.is_file())
            .unwrap_or_else(|| root.join("phos.toml"));
        let manifest = if path.exists() {
            parse_manifest(&path)?
        } else if boundary.is_some() {
            PackageManifest {
                name: identity
                    .split_once('#')
                    .map(|x| x.1.split('@').next().unwrap())
                    .unwrap_or("package")
                    .to_owned(),
                root_dir: root,
                manifest_path: path,
                default_profile: None,
                prod: BTreeMap::new(),
            }
        } else {
            return Err("Lokale path-Abhängigkeit ohne phos.toml".into());
        };
        // The requested source survives HTTPS redirects. Neither the physical
        // mirror nor identical source text can merge separate package IDs.
        let location = if identity == "path" {
            entry.as_os_str()
        } else {
            boundary
                .as_ref()
                .and_then(|b| {
                    if b.ends_with("source") {
                        b.parent()?.file_name()
                    } else {
                        b.file_name()
                    }
                })
                .ok_or("Commit fehlt")?
        };
        let prefix = format!(
            "dep_{}_",
            hash_hex(&[identity.as_bytes(), location.as_encoded_bytes()])
        );
        Ok(Self {
            manifest,
            entry,
            prefix,
            boundary,
            manifestless_file: false,
        })
    }
}

pub struct Graph {
    pub(crate) root: Package,
    pub(crate) edges: BTreeMap<(String, String), Package>,
}
impl Graph {
    /// Standalone test files and embedded stdlib modules have no package manifest.
    pub(crate) fn standalone(root: &Path) -> Self {
        let manifest = PackageManifest {
            name: "phos_tests".into(),
            default_profile: None,
            prod: Default::default(),
            root_dir: root.into(),
            manifest_path: root.join("phos.toml"),
        };
        Self {
            root: Package::local(manifest),
            edges: BTreeMap::new(),
        }
    }

    /// Explicit non-project source files use a separate canonical path identity.
    pub(crate) fn standalone_file(entry: &Path) -> Self {
        let mut graph = Self::standalone(entry.parent().expect("canonical source parent"));
        graph.root.manifest = crate::manifest::standalone_manifest(entry);
        graph.root.entry = entry.to_owned();
        graph.root.manifestless_file = true;
        graph
    }

    pub fn entry(&self) -> &Path {
        &self.root.entry
    }
    pub fn profile(&self) -> Option<&str> {
        self.root.manifest.default_profile.as_deref()
    }
    pub(crate) fn dependency(&self, p: &Package, name: &str) -> Option<&Package> {
        self.edges.get(&(p.prefix.clone(), name.into()))
    }
}

struct Resolver<'a> {
    cache: &'a Path,
    lock: Lock,
    offline: bool,
    locked: bool,
    vendored: Option<PathBuf>,
    downloads: BTreeMap<String, (String, Package)>,
}
impl<'a> Resolver<'a> {
    fn new(cache: &'a Path, lock: Lock) -> Self {
        Self {
            cache,
            lock,
            offline: false,
            locked: false,
            vendored: None,
            downloads: BTreeMap::new(),
        }
    }
    fn exact(&mut self, mut req: Request) -> Result<Request> {
        if req.version.is_empty() {
            req.version = if let Some(v) = self.lock.latest.get(&req.id) {
                v.clone()
            } else {
                if self.locked {
                    return Err("Version fehlt in phos.lock".into());
                }
                let v = git::latest(self.cache, &req.id)?;
                self.lock.latest.insert(req.id.clone(), v.clone());
                self.lock.append(&req.id, &v);
                v
            }
        }
        Ok(req)
    }
    fn fetch(&mut self, r: &Request) -> Result<Package> {
        let spec = r.to_string();
        if let Some((_, pkg)) = self.downloads.get(&spec) {
            return Ok(pkg.clone());
        }
        let pin = self.lock.pins.get(&r.key()).map(|p| p.1.as_str());
        let (sha, repo) = if let Some(root) = &self.vendored {
            let sha = pin.ok_or("Commit fehlt in phos.lock")?;
            let path = vendor::snapshot(root, r, sha).map_err(|e| {
                format!("vendor für {r}: {e}. Prüfe phos.lock und führe phos mod vendor aus.")
            })?;
            (sha.to_owned(), path)
        } else {
            git::snapshot(self.cache, &r.id, &r.version, pin, self.offline)?
        };
        let path = manifest::mapping(
            &fs::read_to_string(repo.join("phos.mod.toml"))
                .map_err(|e| format!("{spec}: phos.mod.toml: {e}"))?,
            r.name(),
        )?;
        let pkg = Package::load(repo.join(path), Some(repo), &spec)?;
        self.downloads.insert(spec, (sha, pkg.clone()));
        Ok(pkg)
    }
    // Rebuild edges after promotions so dependencies of superseded versions disappear.
    fn resolve(&mut self, root: Package, source: &str) -> Result<Graph> {
        let mut selected = BTreeMap::<String, String>::new();
        for _ in 0..128 {
            let mut requested = BTreeMap::<String, String>::new();
            let mut edges = BTreeMap::new();
            let mut queue = vec![root.clone()];
            let mut seen = std::collections::BTreeSet::new();
            while let Some(owner) = queue.pop() {
                if !seen.insert(owner.prefix.clone()) {
                    continue;
                }
                let text = if owner.prefix == root.prefix {
                    source.into()
                } else if owner.manifest.manifest_path.exists() {
                    fs::read_to_string(&owner.manifest.manifest_path)?
                } else {
                    String::new()
                };
                for (alias, dep) in manifest::dependencies(&text)? {
                    let package = match dep {
                        Dependency::Path(path) => {
                            if owner.boundary.is_some() && Path::new(&path).is_absolute() {
                                return Err("Absolute path-Abhängigkeit im Git-Paket".into());
                            }
                            let path = owner.manifest.root_dir.join(path).canonicalize()?;
                            if owner
                                .boundary
                                .as_ref()
                                .is_some_and(|b| !path.starts_with(b))
                            {
                                return Err("path-Abhängigkeit verlässt das Repository".into());
                            }
                            if path == root.manifest.root_dir {
                                root.clone()
                            } else {
                                Package::load(path, owner.boundary.clone(), "path")?
                            }
                        }
                        Dependency::Git(req) => {
                            let mut r = self.exact(req)?;
                            let key = r.key();
                            if let Some((v, _)) = self.lock.pins.get(&key) {
                                if version::compare(v, &r.version).is_lt() {
                                    return Err(
                                        format!("{r} widerspricht Pin {v} in phos.lock").into()
                                    );
                                }
                                r.version = v.clone()
                            } else if self.locked {
                                return Err(format!(
                                    "{r} fehlt in phos.lock. Bitte phos mod get ausführen."
                                )
                                .into());
                            }
                            let max = requested
                                .entry(key.clone())
                                .or_insert_with(|| r.version.clone());
                            if version::compare(max, &r.version).is_lt() {
                                *max = r.version.clone()
                            }
                            if let Some(v) = selected.get(&key) {
                                r.version = v.clone()
                            } else {
                                continue;
                            }
                            self.fetch(&r)?
                        }
                    };
                    queue.push(package.clone());
                    edges.insert((owner.prefix.clone(), alias), package);
                }
            }
            if selected == requested {
                for (spec, (sha, _)) in &self.downloads {
                    let r = Request::parse(spec)?;
                    if selected.get(&r.key()) == Some(&r.version)
                        && !self.lock.pins.contains_key(&r.key())
                    {
                        self.lock.append(spec, sha)
                    }
                }
                return Ok(Graph { root, edges });
            }
            selected = requested;
        }
        Err("Versionsauswahl konvergiert nicht".into())
    }
}
/// Trusted stable local export inputs only. No package cache or Git resolver.
pub(crate) fn local_export_graph(
    manifest: PackageManifest,
    allowed: Option<&Path>,
) -> Result<Graph> {
    let text = crate::templ::read_export_text(&manifest.manifest_path, &manifest.root_dir)?;
    let deps = manifest::dependencies(&text)?;
    let root = Package::local(manifest);
    if deps.is_empty() {
        return Ok(Graph {
            root,
            edges: BTreeMap::new(),
        });
    }
    let allowed =
        allowed.ok_or("Paket-Abhängigkeiten benötigen --local-library-root beim Export.")?;
    if allowed.starts_with(&root.manifest.root_dir) || root.manifest.root_dir.starts_with(allowed) {
        return Err("Bibliothekswurzel und Exportprojekt müssen getrennt sein.".into());
    }
    if deps.len() > 16 {
        return Err("Zu viele direkte Paket-Abhängigkeiten beim Export.".into());
    }
    let mut edges = BTreeMap::new();
    let mut instances = BTreeMap::<PathBuf, Package>::new();
    for (alias, dep) in deps {
        let Dependency::Path(path) = dep else {
            return Err("Nur lokale path-Abhängigkeiten beim Export unterstützt.".into());
        };
        let path = Path::new(&path);
        if path.as_os_str().len() > 4096 || path.is_absolute() || alias == root.manifest.name {
            return Err("Absolute oder mehrdeutige Export-Abhängigkeit.".into());
        }
        let target = root.manifest.root_dir.join(path);
        let canonical = target.canonicalize()?;
        if !canonical.starts_with(allowed)
            || canonical == allowed
            || canonical.starts_with(&root.manifest.root_dir)
            || root.manifest.root_dir.starts_with(&canonical)
            || fs::symlink_metadata(&target)?.is_symlink()
            || !canonical.is_dir()
        {
            return Err(
                "Export-Abhängigkeit liegt nicht in einem getrennten lokalen Bibliothekspaket."
                    .into(),
            );
        }
        if instances.keys().any(|other| {
            other != &canonical && (other.starts_with(&canonical) || canonical.starts_with(other))
        }) {
            return Err("Überlappende Export-Paketwurzeln.".into());
        }
        let package = if let Some(package) = instances.get(&canonical) {
            package.clone()
        } else {
            let manifest_path = canonical.join("phos.toml");
            let source = crate::templ::read_export_text(&manifest_path, &canonical)?;
            if !manifest::dependencies(&source)?.is_empty() {
                return Err(
                    "Transitive Paket-Abhängigkeiten werden beim Export noch nicht unterstützt."
                        .into(),
                );
            }
            let manifest = crate::manifest::parse_manifest_text(&manifest_path, &source)?;
            if !crate::manifest::valid_name(&manifest.name) || manifest.name.len() > 128 {
                return Err("Ungültiger lokaler Export-Paketname.".into());
            }
            let entry = canonical.join(crate::source::INIT_FILE);
            crate::templ::require_export_source(&entry, &canonical)?;
            let package = Package {
                manifest,
                entry,
                prefix: format!("export_dep_{:02}_", instances.len()),
                boundary: Some(canonical.clone()),
                manifestless_file: false,
            };
            instances.insert(canonical, package.clone());
            package
        };
        edges.insert((String::new(), alias), package);
    }
    Ok(Graph { root, edges })
}

impl Graph {
    /// Resolve an already admitted, disjoint export owner from the source path.
    pub(crate) fn export_owner(&self, path: &Path) -> Option<&Package> {
        if path.starts_with(&self.root.manifest.root_dir) {
            Some(&self.root)
        } else {
            self.edges
                .values()
                .find(|p| path.starts_with(&p.manifest.root_dir))
        }
    }
}

pub(crate) fn local(manifest: PackageManifest, cache: &Path, offline: bool) -> Result<Graph> {
    let text = fs::read_to_string(&manifest.manifest_path)?;
    let mut resolver = Resolver::new(cache, Lock::read(&manifest.root_dir)?);
    resolver.vendored = vendor::root(&manifest.root_dir)?;
    resolver.offline = offline;
    resolver.locked = true;
    resolver.resolve(Package::local(manifest), &text)
}
pub fn get(manifest: PackageManifest, cache: &Path, spec: &str) -> Result<String> {
    let path = Path::new(spec);
    if path.is_absolute()
        || path.starts_with(".")
        || path.starts_with("..")
        || (!spec.contains('#') && path.is_dir())
    {
        return add_path(manifest, cache, path);
    }
    let req = Request::from_cli(spec)?;
    let alias = req.name().to_owned();
    select_dependency(manifest, cache, &alias, Some(req))
}

fn add_path(manifest: PackageManifest, cache: &Path, path: &Path) -> Result<String> {
    let package = Package::load(path.to_owned(), None, "path")?;
    let alias = &package.manifest.name;
    let root = manifest.root_dir.canonicalize()?;
    if alias == &manifest.name || package.manifest.root_dir == root {
        return Err(format!("Paketname {alias} kollidiert mit dem eigenen Projekt").into());
    }
    let original = fs::read_to_string(&manifest.manifest_path)?;
    let target = path.canonicalize()?;
    if let Some(dep) = manifest::dependencies(&original)?.get(alias) {
        if let Dependency::Path(old) = dep
            && root.join(old).canonicalize()? == target
        {
            return Ok(format!("{alias} = {old}"));
        }
        return Err(format!("Alias {alias} ist bereits belegt").into());
    }
    // Keep relative paths portable even when called from a project subdirectory.
    let relative = root
        .ancestors()
        .enumerate()
        .find_map(|(levels, base)| {
            let suffix = target.strip_prefix(base).ok()?;
            Some(PathBuf::from("../".repeat(levels)).join(suffix))
        })
        .unwrap_or(target);
    let location = relative
        .to_str()
        .ok_or("Ungültiger Paketpfad")?
        .replace(std::path::MAIN_SEPARATOR, "/");
    if location.contains(['"', '}', '\\']) || location.chars().any(char::is_control) {
        return Err("Paketpfad kann nicht im Manifest dargestellt werden".into());
    }
    let text =
        manifest::append_dependency(&original, alias, &format!("{{ path = \"{location}\" }}"));
    let mut resolver = Resolver::new(cache, Lock::read(&root)?);
    resolver.vendored = vendor::root(&root)?;
    resolver.locked = true;
    resolver.offline = true;
    resolver.resolve(Package::local(manifest), &text)?;
    let previous = &resolver.lock.text;
    lock::publish(&root, &original, previous, &text, previous)?;
    Ok(format!("{alias} = {location}"))
}

pub fn update(manifest: PackageManifest, cache: &Path, alias: &str) -> Result<String> {
    select_dependency(manifest, cache, alias, None)
}

fn select_dependency(
    manifest: PackageManifest,
    cache: &Path,
    alias: &str,
    requested: Option<Request>,
) -> Result<String> {
    let root = manifest.root_dir.clone();
    let mut resolver = Resolver::new(cache, Lock::read(&root)?);
    let original = fs::read_to_string(&manifest.manifest_path)?;
    let previous = resolver.lock.text.clone();
    let deps = manifest::dependencies(&original)?;
    let mut r = match requested {
        Some(req) => req,
        None => {
            let Some(Dependency::Git(old)) = deps.get(alias) else {
                return Err(format!("Keine direkte Git-Abhängigkeit mit Alias {alias}").into());
            };
            let latest = git::latest(cache, &old.id)?;
            if !old.version.is_empty() && version::compare(&latest, &old.version).is_lt() {
                return Err(format!("Kein neuerer stabiler Tag für {alias}").into());
            }
            Request {
                id: old.id.clone(),
                version: latest,
            }
        }
    };
    if r.version.is_empty() {
        r.version = git::latest(cache, &r.id)?
    }
    let text = manifest::insert(&original, alias, &r.to_string())?;
    if let Some(Dependency::Git(old)) = deps.get(alias)
        && old.id == r.id
        && old.version != r.version
    {
        resolver.lock.unlock_for_update(&r);
    }
    resolver.resolve(Package::local(manifest), &text)?;
    if original != text || previous != resolver.lock.text {
        lock::publish(&root, &original, &previous, &text, &resolver.lock.text)?;
    }
    Ok(r.to_string())
}
pub fn external(cache: &Path, spec: &str) -> Result<(String, Graph)> {
    let mut resolver = Resolver::new(cache, Lock::default());
    let req = resolver.exact(Request::from_cli(spec)?)?;
    let root = resolver.fetch(&req)?;
    resolver.lock = Lock::read(&root.manifest.root_dir)?;
    let source = if root.manifest.manifest_path.exists() {
        fs::read_to_string(&root.manifest.manifest_path)?
    } else {
        String::new()
    };
    Ok((req.name().into(), resolver.resolve(root, &source)?))
}

mod inventory;
pub use inventory::{list, offline_entries};
