//! Package-scoped dependency resolution shared by get, compiler and external tools.
mod git;
mod lock;
mod manifest;
mod request;
pub(crate) mod store;
mod vendor;
mod version;
mod workspace;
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
pub(crate) use workspace::local as local_member;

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

#[derive(Clone, Eq, PartialEq)]
struct GitOrigin {
    spec: String,
    commit: String,
}

#[derive(Clone)]
pub(crate) struct Package {
    pub manifest: PackageManifest,
    pub entry: PathBuf,
    pub prefix: String,
    lease: Option<std::sync::Arc<fs::File>>,
    boundary: Option<PathBuf>,
    git_origin: Option<GitOrigin>,
    pub(crate) manifestless_file: bool,
}
impl Package {
    pub(crate) fn logical_git_context(&self) -> Option<&str> {
        self.git_origin.as_ref().map(|_| self.prefix.as_str())
    }

    fn local(manifest: PackageManifest) -> Self {
        let entry = manifest.root_dir.join(crate::source::INIT_FILE);

        Self {
            manifest,
            entry,
            prefix: String::new(),
            lease: None,
            boundary: None,
            git_origin: None,
            manifestless_file: false,
        }
    }
    fn load(
        target: PathBuf,
        boundary: Option<PathBuf>,
        identity: &str,
        git_origin: Option<GitOrigin>,
    ) -> Result<Self> {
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
        // Logical Git identity is independent of the physical checkout. A
        // relative path child remains scoped to its exact parent package origin.
        let identity_hash = match (identity, &git_origin) {
            ("path", None) => hash_hex(&[b"path", entry.as_os_str().as_encoded_bytes()]),
            ("path", Some(origin)) => {
                let root = boundary.as_ref().ok_or("Repository fehlt")?;
                let relative = entry.strip_prefix(root)?;
                hash_hex(&[
                    b"git-path-v1",
                    origin.spec.as_bytes(),
                    origin.commit.as_bytes(),
                    relative.as_os_str().as_encoded_bytes(),
                ])
            }
            (_, Some(origin)) => hash_hex(&[origin.spec.as_bytes(), origin.commit.as_bytes()]),
            (_, None) => return Err("Commit fehlt".into()),
        };
        let prefix = format!("dep_{identity_hash}_");
        Ok(Self {
            manifest,
            entry,
            prefix,
            lease: None,
            boundary,
            git_origin,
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

type Downloads = BTreeMap<(Request, Option<String>), (String, Package)>;
struct Resolver<'a> {
    cache: &'a Path,
    lock: Lock,
    offline: bool,
    locked: bool,
    vendored: Option<PathBuf>,
    downloads: Downloads,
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
    fn fetch(&mut self, r: &Request, current: Option<&str>) -> Result<Package> {
        let key = (r.clone(), current.map(str::to_owned));
        if let Some((_, pkg)) = self.downloads.get(&key) {
            return Ok(pkg.clone());
        }
        let (sha, pkg) = self.load_snapshot(r, current, false)?;
        self.downloads.insert(key, (sha, pkg.clone()));
        Ok(pkg)
    }

    fn load_snapshot(
        &self,
        r: &Request,
        current: Option<&str>,
        program: bool,
    ) -> Result<(String, Package)> {
        let spec = r.to_string();
        let pin = current.or_else(|| {
            if git::valid_sha(&r.version) {
                Some(r.version.as_str())
            } else {
                self.lock.pins.get(&r.key()).map(|p| p.1.as_str())
            }
        });
        let store::Snapshot {
            sha,
            tree: repo,
            lease,
        } = if let Some(root) = &self.vendored {
            let sha = pin.ok_or("Commit fehlt in phos.lock")?;
            let path = vendor::snapshot(root, r, sha).map_err(|e| {
                format!("vendor für {r}: {e}. Prüfe phos.lock und führe phos mod vendor aus.")
            })?;
            store::Snapshot {
                sha: sha.to_owned(),
                tree: path,
                lease: None,
            }
        } else {
            git::snapshot(self.cache, r, pin, self.offline)?
        };
        let index = workspace::snapshot_index(&repo)?;
        let target = repo.join(manifest::mapping(&fs::read_to_string(index)?, r.name())?);
        let target = if program {
            workspace::program_entry(target)?
        } else {
            target
        };
        let origin = GitOrigin {
            spec: spec.clone(),
            commit: sha.clone(),
        };
        let mut pkg = Package::load(target, Some(repo), &spec, Some(origin))?;
        pkg.lease = lease;
        Ok((sha, pkg))
    }
    // Rebuild edges after promotions so dependencies of superseded versions disappear.
    fn resolve(&mut self, root: Package, source: &str) -> Result<Graph> {
        let mut selected = BTreeMap::<String, String>::new();
        for _ in 0..128 {
            let mut current = BTreeMap::<String, std::collections::BTreeSet<String>>::new();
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
                    let legacy = if let Dependency::Path(path) = &dep {
                        workspace::legacy_sibling(&owner, path)?
                    } else {
                        None
                    };
                    let dep = if legacy.is_some() {
                        Dependency::Current
                    } else {
                        dep
                    };
                    let package = match dep {
                        Dependency::Current => {
                            if let Some(origin) = &owner.git_origin {
                                let (source, _) =
                                    origin.spec.split_once('#').ok_or("Git-Quelle fehlt")?;
                                let member = legacy.as_ref().unwrap_or(&alias);
                                let id = format!("{source}#{member}");
                                let sha = &origin.commit;
                                if self.locked
                                    && legacy.is_none()
                                    && !self
                                        .lock
                                        .current
                                        .get(&id)
                                        .is_some_and(|pins| pins.contains(sha))
                                {
                                    return Err(format!(
                                        "{id}@current für {sha} fehlt in phos.lock"
                                    )
                                    .into());
                                }
                                current.entry(id.clone()).or_default().insert(sha.clone());
                                self.fetch(
                                    &Request {
                                        id,
                                        version: "current".into(),
                                    },
                                    Some(sha),
                                )?
                            } else {
                                let child = workspace::local(&owner.manifest.root_dir, &alias)?;
                                if child.manifest.root_dir == root.manifest.root_dir {
                                    root.clone()
                                } else {
                                    child
                                }
                            }
                        }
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
                            if path == root.manifest.root_dir && owner.git_origin == root.git_origin
                            {
                                root.clone()
                            } else {
                                let mut child = Package::load(
                                    path,
                                    owner.boundary.clone(),
                                    "path",
                                    owner.git_origin.clone(),
                                )?;
                                child.lease = owner.lease.clone();
                                child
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
                            self.fetch(&r, None)?
                        }
                    };
                    queue.push(package.clone());
                    edges.insert((owner.prefix.clone(), alias), package);
                }
            }
            if selected == requested {
                if !self.locked {
                    self.lock.replace_current(current);
                    self.lock.prune_unused_commits(&selected);
                }
                for ((r, parent), (sha, _)) in &self.downloads {
                    if parent.is_some() {
                        continue;
                    }
                    if selected.get(&r.key()) == Some(&r.version)
                        && !self.lock.pins.contains_key(&r.key())
                    {
                        self.lock.append(&r.to_string(), sha)
                    }
                }
                return Ok(Graph { root, edges });
            }
            selected = requested;
        }
        Err("Versionsauswahl konvergiert nicht".into())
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
    if let Some(name) = workspace::selector(spec) {
        let root = manifest.root_dir.clone();
        let package = workspace::local(&root, name)?;
        if name == manifest.name || package.manifest.root_dir == root.canonicalize()? {
            return Err(format!("Paketname {name} kollidiert mit dem eigenen Projekt").into());
        }
        let original = fs::read_to_string(&manifest.manifest_path)?;
        let text = match manifest::dependencies(&original)?.get(name) {
            Some(Dependency::Current) => original.clone(),
            Some(_) => return Err(format!("Alias {name} ist bereits belegt").into()),
            None => manifest::append_dependency(&original, name, "\"current\""),
        };
        publish_selection(manifest, cache, &original, &text, None)?;
        return Ok(format!("{name} = current"));
    }
    let req = Request::from_cli(cache, spec)?;
    let alias = req.name().to_owned();
    select_dependency(manifest, cache, &alias, Some(req))
}

fn add_path(manifest: PackageManifest, cache: &Path, path: &Path) -> Result<String> {
    let package = Package::load(path.to_owned(), None, "path", None)?;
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
    let original = fs::read_to_string(&manifest.manifest_path)?;
    let deps = manifest::dependencies(&original)?;
    let mut r = match requested {
        Some(req) => req,
        None => {
            let Some(Dependency::Git(old)) = deps.get(alias) else {
                return Err(format!("Keine direkte Git-Abhängigkeit mit Alias {alias}").into());
            };
            if git::valid_sha(&old.version) {
                return Err("Commit-Pin mit phos mod get explizit ändern".into());
            }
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
    let unlock = matches!(deps.get(alias), Some(Dependency::Git(old)) if old.id == r.id && old.version != r.version);
    publish_selection(manifest, cache, &original, &text, unlock.then_some(&r))?;
    Ok(r.to_string())
}

fn publish_selection(
    manifest: PackageManifest,
    cache: &Path,
    original: &str,
    text: &str,
    unlock: Option<&Request>,
) -> Result<()> {
    let root = manifest.root_dir.clone();
    let mut resolver = Resolver::new(cache, Lock::read(&root)?);
    let previous = resolver.lock.text.clone();
    if let Some(r) = unlock {
        resolver.lock.unlock_for_update(r);
    }
    resolver.resolve(Package::local(manifest), text)?;
    if original != text || previous != resolver.lock.text {
        lock::publish(&root, original, &previous, text, &resolver.lock.text)?;
    }
    Ok(())
}
pub fn external(cache: &Path, spec: &str) -> Result<(String, Graph)> {
    if let Some(name) = workspace::selector(spec) {
        let root = workspace::program(name)?;
        let dir = &root.manifest.root_dir;
        let mut resolver = Resolver::new(cache, Lock::read(dir)?);
        resolver.vendored = vendor::root(dir)?;
        resolver.locked = true;
        let source = fs::read_to_string(&root.manifest.manifest_path)?;
        return Ok((name.into(), resolver.resolve(root, &source)?));
    }
    let mut resolver = Resolver::new(cache, Lock::default());
    let req = resolver.exact(Request::from_cli(cache, spec)?)?;
    let (_, root) = resolver.load_snapshot(&req, None, true)?;
    resolver.lock = Lock::read(&root.manifest.root_dir)?;
    let source = if root.manifest.manifest_path.exists() {
        fs::read_to_string(&root.manifest.manifest_path)?
    } else {
        String::new()
    };
    Ok((req.name().into(), resolver.resolve(root, &source)?))
}

mod inventory;
pub use inventory::{OfflineEntry, list, offline_entries, offline_entries_with_identity};
