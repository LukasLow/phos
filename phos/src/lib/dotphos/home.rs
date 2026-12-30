//! Central policy for user-specific storage. Resolving a path never creates it.
use std::{env, io, path::PathBuf};

fn override_dir(name: &str) -> Option<PathBuf> {
    env::var_os(name)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
}

pub fn home() -> io::Result<PathBuf> {
    override_dir("PHOS_HOME")
        .or_else(|| {
            env::home_dir()
                .filter(|p| p.is_absolute())
                .map(|p| p.join(".phos"))
        })
        .ok_or_else(|| io::Error::other("Kein Heimatverzeichnis. Bitte PHOS_HOME setzen."))
}

pub fn cache() -> io::Result<PathBuf> {
    Ok(home()?.join("cache"))
}

pub fn bin() -> io::Result<PathBuf> {
    override_dir("PHOS_BIN").map_or_else(|| home().map(|root| root.join("bin")), Ok)
}
