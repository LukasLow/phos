use crate::timings::fs;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct PackageManifest {
    pub name: String,
    pub default_profile: Option<String>,
    pub prod: BTreeMap<String, ProdTarget>,
    pub root_dir: PathBuf,
    pub lib_dir: PathBuf,
    pub manifest_path: PathBuf,
}

/// Discovers `phos.toml` in `target`'s directory (or parent directories).
/// Every Phos project must provide a `phos.toml` with a `name`.
pub fn discover_manifest(target: &Path) -> Result<PackageManifest, String> {
    discover(target, false).map(|manifest| manifest.expect("strict discovery returns a manifest"))
}

/// For an explicit source file only: absence is distinct from a broken manifest.
pub fn discover_file_manifest(target: &Path) -> Result<Option<PackageManifest>, String> {
    let source = fs::canonicalize(target).map_err(|e| {
        format!(
            "Fehler: Konnte `{}` nicht auflösen: {e}\n",
            target.display()
        )
    })?;
    discover(&source, true)
}

pub(crate) fn standalone_manifest(entry: &Path) -> PackageManifest {
    let root_dir = entry
        .parent()
        .expect("canonical source has a parent")
        .to_owned();
    PackageManifest {
        name: format!(
            "phos_script_{}",
            crate::cache::hash_hex(&[entry.as_os_str().as_encoded_bytes()])
        ),
        default_profile: None,
        prod: BTreeMap::new(),
        lib_dir: root_dir.clone(),
        manifest_path: root_dir.join("phos.toml"),
        root_dir,
    }
}

fn discover(target: &Path, allow_missing: bool) -> Result<Option<PackageManifest>, String> {
    find_manifest_path(target, allow_missing)?
        .map(|path| parse_manifest(&path))
        .transpose()
}

/// Locate the nearest manifest without reading or interpreting its contents.
pub fn discover_manifest_path(target: &Path) -> Result<PathBuf, String> {
    find_manifest_path(target, false).map(|path| path.expect("strict discovery returns a path"))
}

fn find_manifest_path(target: &Path, allow_missing: bool) -> Result<Option<PathBuf>, String> {
    let raw_start_dir = if target.is_dir() {
        target.to_path_buf()
    } else {
        target
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
            .to_path_buf()
    };

    let start_dir = fs::canonicalize(&raw_start_dir).unwrap_or_else(|_| {
        if raw_start_dir.is_absolute() {
            raw_start_dir.clone()
        } else {
            std::env::current_dir()
                .map(|cwd| cwd.join(&raw_start_dir))
                .unwrap_or(raw_start_dir.clone())
        }
    });

    let mut cur = start_dir.as_path();
    loop {
        let candidate = cur.join("phos.toml");
        match fs::symlink_metadata(&candidate) {
            Ok(_) => return Ok(Some(candidate)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => {
                return Err(format!(
                    "Fehler: Konnte `{}` nicht prüfen: {e}\n",
                    candidate.display()
                ));
            }
        }
        match cur.parent() {
            Some(p) => cur = p,
            None => break,
        }
    }

    if allow_missing {
        return Ok(None);
    }
    Err(format!(
        "Fehler: Keine `phos.toml` gefunden (gesucht ab {}).\n  Hinweis: Jedes Phos-Projekt benötigt eine `phos.toml` mit `name = \"...\"` für das Paket- und Cache-System.\n",
        start_dir.display()
    ))
}

pub fn parse_manifest(path: &Path) -> Result<PackageManifest, String> {
    let content = fs::read_to_string(path)
        .map_err(|e| format!("Fehler: Konnte `{}` nicht lesen: {e}\n", path.display()))?;

    let mut name = None;
    let mut namespace = None;

    let mut library = None;
    let mut default_profile = None;
    let mut prod = BTreeMap::new();
    let mut section = "";
    for (index, raw) in content.lines().enumerate() {
        let error = |msg: &str| format!("Fehler [{}:{}]: {msg}\n", path.display(), index + 1);
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') {
            section = line
                .split('#')
                .next()
                .unwrap()
                .trim()
                .strip_prefix('[')
                .and_then(|s| s.strip_suffix(']'))
                .ok_or_else(|| error("Ungültige Tabelle."))?
                .trim();
            if section == "prod" {
                return Err(error("Erwartet [prod.<Zielname>]."));
            }
            if let Some(key) = section.strip_prefix("prod.")
                && (!valid_name(key)
                    || prod.insert(key.to_owned(), ProdTarget::default()).is_some())
            {
                return Err(error(&format!(
                    "Ungültiges oder doppeltes Produktionsziel `{key}`."
                )));
            }
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            if section.starts_with("prod.") {
                return Err(error("Erwartet main oder output."));
            }
            continue;
        };
        let key = key.trim();
        if matches!(section, "" | "package") && matches!(key, "name" | "namespace") {
            let val = value
                .split('#')
                .next()
                .unwrap()
                .trim()
                .trim_matches(['"', '\''])
                .to_owned();
            if key == "name" {
                name = Some(val)
            } else {
                namespace = Some(val)
            }
            continue;
        }
        let slot = if section == "lib" {
            if key != "path" {
                return Err(error("Erwartet [lib] path."));
            }
            &mut library
        } else if let Some(target) = section.strip_prefix("prod.") {
            let entry = prod.get_mut(target).unwrap();
            match key {
                "main" => &mut entry.main,
                "output" => &mut entry.output,
                _ => return Err(error(&format!("Unbekanntes Feld `{key}` in [{section}]."))),
            }
        } else if matches!(section, "" | "package") && key == "default_profile" {
            &mut default_profile
        } else {
            continue;
        };
        let val = string_value(value).ok_or_else(|| {
            error(&format!(
                "Für `{key}` wird eine nichtleere Zeichenkette erwartet."
            ))
        })?;
        if key == "default_profile" && !valid_name(val) {
            return Err(error("Ungültiges default_profile."));
        }
        if slot.replace(val.to_owned()).is_some() {
            return Err(error(&format!("Doppeltes Feld `{key}`.")));
        }
    }

    // `name` is the primary required field; fall back to legacy `namespace` if `name` is omitted.
    let name = name
        .filter(|s| !s.is_empty())
        .or_else(|| {
            namespace
                .filter(|s| !s.is_empty())
                .map(|ns| ns.rsplit('/').next().unwrap_or(&ns).to_string())
        })
        .ok_or_else(|| {
            format!(
                "Fehler [{}]: Pflichtfeld `name` fehlt in `phos.toml`.\n",
                path.display()
            )
        })?;

    let abs_manifest = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let root_dir = abs_manifest
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf();

    let mut lib_dir = root_dir.clone();
    if let Some(path) = library {
        if path.contains(['\\', ':'])
            || path.chars().any(char::is_control)
            || path
                .split('/')
                .any(|p| matches!(p, "" | "." | "..") || p.eq_ignore_ascii_case(".git"))
        {
            return Err("Ungültiger relativer Bibliothekspfad in [lib]".into());
        }
        for part in path.split('/') {
            lib_dir.push(part);
            if lib_dir.is_symlink() {
                return Err("Symlink im Bibliothekspfad".into());
            }
        }
    }
    Ok(PackageManifest {
        lib_dir,
        name,
        default_profile,
        prod,
        root_dir,
        manifest_path: abs_manifest,
    })
}

#[derive(Debug, Clone, Default)]
pub struct ProdTarget {
    pub main: Option<String>,
    pub output: Option<String>,
}

pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('-')
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_'))
}

pub(crate) fn string_value(raw: &str) -> Option<&str> {
    let raw = raw.trim();
    let quote = raw.chars().next().filter(|c| matches!(c, '"' | '\''))?;
    let (value, rest) = raw[1..].split_once(quote)?;
    (!value.trim().is_empty() && (rest.trim().is_empty() || rest.trim_start().starts_with('#')))
        .then_some(value)
}
