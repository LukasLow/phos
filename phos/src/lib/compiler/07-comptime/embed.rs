use crate::cache::hash_hex;
use std::{fs, io::Read, path::Path};

const LIMIT: u64 = 16 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq)]
pub struct Asset {
    pub path: String,
    pub hash: String,
    pub len: usize,
}

pub fn load(module: &Path, input: &str, used: &mut u64) -> Result<Asset, String> {
    let relative = input
        .trim()
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .filter(|s| {
            !s.contains(['"', '\\', ':']) && !s.split('/').any(|p| matches!(p, "" | "." | ".."))
        })
        .ok_or(
            "@embed erwartet ein festes relatives Stringliteral ohne Escapezeichen, . oder ..",
        )?;
    let io = |e| format!("@embed({relative:?}): {e}");
    let dir = module.parent().unwrap_or(Path::new("."));
    let dir = if dir.as_os_str().is_empty() {
        Path::new(".")
    } else {
        dir
    };
    let mut path = dir.to_owned();
    for part in std::iter::once("").chain(relative.split('/')) {
        if !part.is_empty() {
            path.push(part);
        }
        if fs::symlink_metadata(&path).map_err(io)?.is_symlink() {
            return Err("@embed erlaubt keine Symlinks".into());
        }
    }
    let path = path.canonicalize().map_err(io)?;
    let meta = path.metadata().map_err(io)?;
    if !path.starts_with(dir.canonicalize().map_err(io)?) || !meta.is_file() {
        return Err("@embed erwartet eine reguläre Datei unterhalb des Modulordners".into());
    }
    let remaining = LIMIT - *used;
    let limit = "@embed überschreitet 16 MiB pro Modul";
    if meta.len() > remaining {
        return Err(limit.into());
    }
    let mut bytes = Vec::new();
    fs::File::open(&path)
        .map_err(io)?
        .take(remaining + 1)
        .read_to_end(&mut bytes)
        .map_err(io)?;
    if bytes.len() as u64 > remaining {
        return Err(limit.into());
    }
    *used += bytes.len() as u64;
    Ok(Asset {
        path: path
            .into_os_string()
            .into_string()
            .map_err(|_| "Ungültiger UTF-8-Pfad")?,
        len: bytes.len(),
        hash: hash_hex(&[&bytes]),
    })
}
