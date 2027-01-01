//! Dedicated trusted-local source export resolver. No cache, Git or vendoring.
use super::{Dependency, Graph, Package, PackageManifest, Result, manifest};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Component, Path, PathBuf};

const MAX_PACKAGES: usize = 32;
const MAX_ALIASES: usize = 16;
const MAX_EDGES: usize = 128;
const MAX_DEPTH: usize = 16;

type Edges = BTreeMap<(PathBuf, String), PathBuf>;

/// Check the declared spelling before reading a dependency's manifest.
/// Parent components support normal sibling package paths; the selected
/// library root bounds their final identity. Stable trusted trees only.
fn package_path(owner: &Path, path: &str, allowed: &Path, root: &Path) -> Result<PathBuf> {
    if path.len() > 4096 || path.contains(['\\', ':']) || path.chars().any(char::is_control) {
        return Err("Ungültiger lokaler Export-Paketpfad.".into());
    }
    let path = Path::new(path);
    let mut normalized = owner.to_path_buf();
    for component in path.components() {
        match component {
            Component::CurDir => (),
            Component::ParentDir if normalized.pop() => (),
            Component::Normal(part)
                if part
                    .to_str()
                    .is_some_and(|s| !s.eq_ignore_ascii_case(".git")) =>
            {
                normalized.push(part)
            }
            _ => return Err("Absoluter oder ungültiger Export-Paketpfad.".into()),
        }
    }
    // The explicitly selected library root may itself be a package.
    // It must still be disjoint from the export project.
    if !normalized.starts_with(allowed)
        || normalized.starts_with(root)
        || root.starts_with(&normalized)
    {
        return Err(
            "Export-Abhängigkeit liegt nicht in einem getrennten lokalen Bibliothekspaket.".into(),
        );
    }
    // Do not admit intermediate symlink aliases as distinct package
    // identities, even if they happen to resolve inside the selected root.
    let mut current = owner.to_path_buf();
    for component in path.components() {
        match component {
            Component::CurDir => (),
            Component::ParentDir => {
                current.pop();
            }
            Component::Normal(part) => {
                current.push(part);
                let metadata = fs::symlink_metadata(&current)?;
                if metadata.is_symlink() || !metadata.is_dir() {
                    return Err(
                        "Export-Paketpfad muss aus regulären Verzeichnissen ohne Symlink bestehen."
                            .into(),
                    );
                }
            }
            _ => unreachable!("checked components"),
        }
    }
    let canonical = owner.join(path).canonicalize()?;
    if canonical != normalized {
        return Err("Mehrdeutige Export-Paketidentität.".into());
    }
    // Use only canonical portable paths relative to the selected library
    // root for ordinal ordering, never absolute host paths in output.
    let relative = canonical.strip_prefix(allowed)?;
    if relative.as_os_str().len() > 4096
        || relative.components().any(|c| match c {
            Component::Normal(part) => part
                .to_str()
                .is_none_or(|s| s.contains(['\\', ':']) || s.chars().any(char::is_control)),
            _ => true,
        })
    {
        return Err("Nicht portabler Export-Paketpfad.".into());
    }
    Ok(canonical)
}

fn load_package(path: &Path) -> Result<(Package, BTreeMap<String, Dependency>)> {
    let manifest_path = path.join("phos.toml");
    let source = crate::templ::read_export_text(&manifest_path, path)?;
    let manifest = crate::manifest::parse_manifest_text(&manifest_path, &source)?;
    if manifest.root_dir != path
        || !crate::manifest::valid_name(&manifest.name)
        || manifest.name.len() > 128
    {
        return Err("Ungültiger lokaler Export-Paketname oder Wurzel.".into());
    }
    let entry = path.join(crate::source::INIT_FILE);
    crate::templ::require_export_source(&entry, path)?;
    let deps = manifest::dependencies(&source)?;
    // A trusted local export has no repository origin or snapshot lease.
    // Reuse the local constructor instead of the general package resolver.
    let mut package = Package::local(manifest);
    package.boundary = Some(path.to_path_buf());
    Ok((package, deps))
}

// Bounded graph first, then longest depth/cycle proof over all declared
// edges, even if no import ultimately uses a particular alias.
fn depth(
    owner: &Path,
    edges: &Edges,
    active: &mut BTreeSet<PathBuf>,
    done: &mut BTreeMap<PathBuf, usize>,
) -> Result<usize> {
    if let Some(depth) = done.get(owner) {
        return Ok(*depth);
    }
    if !active.insert(owner.to_path_buf()) {
        return Err("Zyklische Export-Paketabhängigkeit.".into());
    }
    if active.len() > MAX_DEPTH + 1 {
        return Err("Export-Paketgraph ist zu tief.".into());
    }
    let mut longest = 0;
    for ((from, _), target) in edges {
        if from == owner {
            longest = longest.max(1 + depth(target, edges, active, done)?);
        }
    }
    if longest > MAX_DEPTH {
        return Err("Export-Paketgraph ist zu tief.".into());
    }
    active.remove(owner);
    done.insert(owner.to_path_buf(), longest);
    Ok(longest)
}

/// Build a bounded graph without ever entering the general package resolver.
/// Ordinals are assigned only after discovery, sorted by distinct canonical
/// package path under the same approved local root. Same package via many
/// aliases has one identity; distinct roots with the same name never merge.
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
    let root_path = &root.manifest.root_dir;
    if allowed.starts_with(root_path) || root_path.starts_with(allowed) {
        return Err("Bibliothekswurzel und Exportprojekt müssen getrennt sein.".into());
    }
    let mut edges = Edges::new();
    let mut instances = BTreeMap::<PathBuf, Package>::new();
    let mut pending = vec![(root_path.clone(), root.manifest.name.clone(), deps)];
    while let Some((owner, name, deps)) = pending.pop() {
        if deps.len() > MAX_ALIASES {
            return Err("Zu viele Aliasnamen pro Export-Paket.".into());
        }
        for (alias, dep) in deps {
            let Dependency::Path(path) = dep else {
                return Err("Nur lokale path-Abhängigkeiten beim Export unterstützt.".into());
            };
            if alias == name || alias.len() > 128 || edges.len() >= MAX_EDGES {
                return Err("Mehrdeutige oder zu viele Export-Abhängigkeiten.".into());
            }
            let target = package_path(&owner, &path, allowed, root_path)?;
            if instances.keys().any(|other| {
                other != &target && (other.starts_with(&target) || target.starts_with(other))
            }) {
                return Err("Überlappende Export-Paketwurzeln.".into());
            }
            if !instances.contains_key(&target) {
                if instances.len() >= MAX_PACKAGES {
                    return Err("Zu viele lokale Export-Pakete.".into());
                }
                let (package, deps) = load_package(&target)?;
                pending.push((target.clone(), package.manifest.name.clone(), deps));
                instances.insert(target.clone(), package);
            }
            if edges.insert((owner.clone(), alias), target).is_some() {
                return Err("Mehrdeutige Export-Paketkante.".into());
            }
        }
    }
    depth(
        root_path,
        &edges,
        &mut BTreeSet::new(),
        &mut BTreeMap::new(),
    )?;
    for (index, package) in instances.values_mut().enumerate() {
        package.prefix = format!("export_dep_{index:02}_");
    }
    let mut resolved = BTreeMap::new();
    for ((owner, alias), target) in edges {
        let prefix = if owner == *root_path {
            String::new()
        } else {
            instances
                .get(&owner)
                .ok_or("Export-Paketbesitzer fehlt.")?
                .prefix
                .clone()
        };
        let package = instances
            .get(&target)
            .ok_or("Export-Abhängigkeit fehlt.")?
            .clone();
        if resolved.insert((prefix, alias), package).is_some() {
            return Err("Mehrdeutige Export-Paketkante.".into());
        }
    }
    Ok(Graph {
        root,
        edges: resolved,
    })
}
