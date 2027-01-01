//! Resolve only explicitly registered members of the nearest local workspace.
use super::{Package, Result, manifest};
use std::{
    fs,
    path::{Path, PathBuf},
};

pub(super) const INDEX: &str = "phos.repo.toml";

// Accepted only when reading a previously published snapshot.
pub(super) const LEGACY: &str = "phos.mod.toml";
pub(super) const SNAPSHOT_INDICES: [&str; 3] = [INDEX, "phos.workspace.toml", LEGACY];

pub(super) fn snapshot_index(repo: &Path) -> Result<PathBuf> {
    for name in SNAPSHOT_INDICES {
        let path = repo.join(name);
        if path.try_exists()? {
            return Ok(path);
        }
    }
    Err(format!("{INDEX} fehlt im Paket").into())
}

fn root(dir: &Path) -> Result<&Path> {
    let mut found = None;
    for parent in dir.ancestors() {
        let file = parent.join(INDEX);
        if file.try_exists()? {
            if !file.symlink_metadata()?.is_file() {
                return Err("Ungültige phos.repo.toml".into());
            }
            found.get_or_insert(parent);
        }
        if parent.join(".git").try_exists()? {
            if found.is_some_and(|base| base != parent) {
                return Err("phos.repo.toml muss im Git-Repository-Stamm liegen".into());
            }
            break;
        }
    }
    found.ok_or_else(|| "current benötigt eine phos.repo.toml im selben Repository".into())
}

fn lookup(owner: &Path, name: &str, require_member: bool) -> Result<PathBuf> {
    let owner = owner.canonicalize()?;
    let base = root(&owner)?;
    let index = fs::read_to_string(base.join(INDEX))?;
    let members = manifest::members(&index)?;
    let member = |path: &str| -> Result<PathBuf> {
        let target = base.join(path).canonicalize()?;
        let dir = if target.is_dir() {
            target.as_path()
        } else {
            target.parent().ok_or("Paketpfad fehlt")?
        };
        if !dir.starts_with(base) || root(dir)? != base {
            return Err("current verlässt den Workspace".into());
        }
        Ok(target)
    };
    if require_member
        && !members.values().any(|path| {
            member(path).is_ok_and(|p| p == owner || p.is_file() && p.parent() == Some(&owner))
        })
    {
        return Err("current ist nur für Workspace-Mitglieder erlaubt".into());
    }
    let path = members
        .get(name)
        .ok_or_else(|| format!("{name} fehlt in {INDEX}"))?;
    member(path)
}

pub(crate) fn local(owner: &Path, name: &str) -> Result<Package> {
    Package::load(lookup(owner, name, true)?, None, "path", None)
}

pub(super) fn selector(spec: &str) -> Option<&str> {
    spec.strip_suffix("@current")
        .filter(|name| crate::manifest::valid_name(name))
}

pub(super) fn program(name: &str) -> Result<Package> {
    let path = lookup(&std::env::current_dir()?, name, false)?;
    Package::load(program_entry(path)?, None, "path", None)
}

pub(super) fn program_entry(path: PathBuf) -> Result<PathBuf> {
    if path.is_dir() && path.join("main.phos").is_file() {
        let main = path.join("main.phos");
        if !main.symlink_metadata()?.is_file() {
            return Err("Ungültiger Programmeinstieg".into());
        }
        Ok(main)
    } else {
        Ok(path)
    }
}

// Older lockfiles pin the parent repository but have no separate current
// entries. Resolve a missing sibling only if that exact path was published.
pub(super) fn legacy_sibling(owner: &Package, path: &str) -> Result<Option<String>> {
    let Some(repo) = &owner.boundary else {
        return Ok(None);
    };
    if !path.starts_with("../")
        || !repo.join(LEGACY).is_file()
        || snapshot_index(repo)? != repo.join(LEGACY)
    {
        return Ok(None);
    }
    let mut relative = owner.manifest.root_dir.strip_prefix(repo)?.to_owned();
    for component in Path::new(path).components() {
        use std::path::Component::*;
        match component {
            Normal(part) => relative.push(part),
            CurDir => (),
            ParentDir if relative.pop() => (),
            _ => return Err("path-Abhängigkeit verlässt das Repository".into()),
        }
    }
    if repo.join(&relative).try_exists()? {
        return Ok(None);
    }
    let text = fs::read_to_string(repo.join(LEGACY))?;
    let name = manifest::members(&text)?
        .into_iter()
        .find(|(_, p)| Path::new(p).strip_prefix(".").unwrap_or(Path::new(p)) == relative)
        .map(|(key, _)| key.to_owned());
    Ok(name)
}
