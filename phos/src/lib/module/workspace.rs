//! Resolve only explicitly registered members of the nearest local workspace.
use super::{Package, Result, manifest};
use std::{
    fs,
    path::{Path, PathBuf},
};

pub(super) const INDEX: &str = "phos.workspace.toml";

fn root(dir: &Path) -> Result<&Path> {
    for parent in dir.ancestors() {
        let file = parent.join(INDEX);
        if file.try_exists()? {
            if !file.symlink_metadata()?.is_file() {
                return Err("Ungültige phos.workspace.toml".into());
            }
            return Ok(parent);
        }
        if parent.join(".git").try_exists()? {
            break;
        }
    }
    Err("current benötigt eine phos.workspace.toml im selben Repository".into())
}

pub(super) fn local(owner: &Path, name: &str) -> Result<Package> {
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
    if !members.values().any(|path| {
        member(path).is_ok_and(|p| p == owner || p.is_file() && p.parent() == Some(&owner))
    }) {
        return Err("current ist nur für Workspace-Mitglieder erlaubt".into());
    }
    let path = members
        .get(name)
        .ok_or_else(|| format!("{name} fehlt in {INDEX}"))?;
    Package::load(member(path)?, None, "path", None)
}
