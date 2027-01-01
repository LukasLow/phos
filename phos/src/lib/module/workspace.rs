//! Resolve only explicitly registered members of the nearest local workspace.
use super::{Package, Result, manifest};
use std::{
    fs,
    path::{Path, PathBuf},
};

pub(super) const INDEX: &str = "phos.workspace.toml";

pub(super) const LEGACY_INDEX: &str = "phos.mod.toml";

fn root(dir: &Path) -> Result<&Path> {
    let mut found = None;
    for parent in dir.ancestors() {
        let file = parent.join(INDEX);
        if file.try_exists()? {
            if !file.symlink_metadata()?.is_file() {
                return Err("Ungültige phos.workspace.toml".into());
            }
            found.get_or_insert(parent);
        }
        if parent.join(".git").try_exists()? {
            if found.is_some_and(|base| base != parent) {
                return Err("phos.workspace.toml muss im Git-Repository-Stamm liegen".into());
            }
            break;
        }
    }
    found.ok_or_else(|| "current benötigt eine phos.workspace.toml im selben Repository".into())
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

pub(super) fn local(owner: &Path, name: &str) -> Result<Package> {
    Package::load(lookup(owner, name, true)?, None, "path", None)
}

pub(super) fn selector(spec: &str) -> Option<&str> {
    spec.strip_suffix("@current")
        .filter(|name| crate::manifest::valid_name(name))
}

pub(super) fn program(name: &str) -> Result<Package> {
    let path = lookup(&std::env::current_dir()?, name, false)?;
    let entry = if path.is_dir() && path.join("main.phos").is_file() {
        let main = path.join("main.phos");
        if !main.symlink_metadata()?.is_file() {
            return Err("Ungültiger Programmeinstieg".into());
        }
        main
    } else {
        path
    };
    Package::load(entry, None, "path", None)
}
