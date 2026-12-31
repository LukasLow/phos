//! The index is not a deletion list. Revalidate layout and file identity on GC.
use super::{Path, UNIX_EPOCH, auxiliary, fs, hash_hex, io};

pub(super) struct Entry {
    pub path: String,
    pub created: u64,
    pub used: u64,
    pub size: u64,
    identity: String,
    pub build: Option<String>,
}

fn module_profile(name: &str) -> bool {
    matches!(name, "dev" | "prod") || name.strip_prefix("profile-").is_some_and(auxiliary::key)
}

fn cache_component(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
}

// driver::canonical_module_id replaces hyphens, unlike package namespaces.
// A filename such as 123-start.phos still produces a leading digit.
fn module_component(name: &str) -> bool {
    !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn mirror_component(s: &str) -> bool {
    cache_component(s)
        || s.split_once('~').is_some_and(|(label, key)| {
            (label.is_empty() || cache_component(label)) && auxiliary::key(key)
        })
}

// Keep the old artifact grammar for legacy caches and reuse it only after
// validating the *entire* mirror prefix. The index still tracks the real path.
fn mirrored(profile: &str, parts: &[&str], file: &str) -> bool {
    let Some(index) = parts.iter().position(|part| part.ends_with(".phos")) else {
        return false;
    };
    if !parts[..index].iter().all(|p| mirror_component(p))
        || !mirror_component(parts[index].strip_suffix(".phos").unwrap())
    {
        return false;
    }
    let tail = match &parts[index + 1..] {
        ["tests", case, tail @ ..]
            if case.rsplit_once('-').is_some_and(|(s, n)| {
                mirror_component(s) && n.parse::<usize>().is_ok_and(|v| v > 0)
            }) =>
        {
            if tail.is_empty() {
                return auxiliary::marker_key(file).is_some();
            }
            tail
        }
        tail => tail,
    };
    match tail {
        [
            "functions" | "types" | "units" | "constants" | "api" | "templates",
            name,
        ] => mirror_component(name) && auxiliary::marker_key(file).is_some(),
        ["module", id] if module_component(id) => legacy(&["caches", "pkg", profile, id], file),
        ["module", id, "c"] if module_component(id) => {
            legacy(&["caches", "pkg", profile, id, "c"], file)
        }
        ["bin"] => legacy(&["caches", "pkg", profile, "bin"], file),
        ["bundle"] if profile == "prod" => legacy(&["caches", "pkg", "prod"], file),
        ["bundle", "c"] if profile == "prod" => legacy(&["caches", "pkg", "prod", "c"], file),
        _ => false,
    }
}

fn known(path: &str) -> bool {
    let parts: Vec<_> = path.split('/').collect();
    let Some((file, dirs)) = parts.split_last() else {
        return false;
    };
    if let ["caches", pkg, profile, tree, rest @ ..] = dirs
        && cache_component(pkg)
        && module_profile(profile)
        && tree.strip_prefix("tree-").is_some_and(auxiliary::key)
    {
        return mirrored(profile, rest, file);
    }
    legacy(dirs, file)
}

fn legacy(dirs: &[&str], file: &str) -> bool {
    if dirs.iter().any(|d| !cache_component(d)) {
        return false;
    }
    if let ["caches", _, profile, module, kind] = dirs
        && module_profile(profile)
        && module_component(module)
    {
        match *kind {
            "fns" => return auxiliary::marker_key(file).is_some(),
            "c" if auxiliary::is_probe(file, module) => return true,
            _ => {}
        }
    }
    let (base, ext) = file.rsplit_once('.').unwrap_or((file, ""));
    let c = matches!(ext, "a" | "o" | "c");
    let base = match base.rsplit_once("_ext") {
        Some((base, index)) if ext == "o" && index.parse::<usize>().is_ok() => base,
        _ => base,
    };
    let Some((stem, key)) = base.rsplit_once(if c { "_c_" } else { "-" }) else {
        return false;
    };
    if key.len() != 16
        || !key.bytes().all(|b| b.is_ascii_hexdigit())
        || !(cache_component(stem) || crate::manifest::valid_name(stem))
    {
        return false;
    }
    match dirs {
        ["std", "runtime"] => matches!(
            (stem, ext),
            ("libphos_runtime", "rlib") | ("phos_runtime", "rs")
        ),
        ["std", "pkgs", pkg] => {
            (ext == "rlib" && stem == format!("libphos_std_{pkg}"))
                || (ext == "rs" && stem == format!("phos_std_{pkg}"))
        }
        // prod/c holds both the C archive and check output for a module named c.
        ["caches", _, "prod", "c"] if c => ext != "a" || stem.starts_with("lib"),
        ["caches", _, profile, module] if module_profile(profile) && module_component(module) => {
            match ext {
                "rlib" | "rmeta" => stem == format!("lib{module}"),
                "ok" => stem == "check",
                "rs" => stem == *module,
                "" => *module == "bin",
                _ => false,
            }
        }
        ["caches", _, "prod"] => {
            ext.is_empty()
                || (ext == "rs" && (stem == "bundle" || stem.starts_with("bundle-")))
                || (ext == "rlib" && stem.starts_with("lib"))
        }
        ["caches", _, profile, module, "c"]
            if module_profile(profile) && module_component(module) =>
        {
            c && (ext != "a" || stem.starts_with("lib"))
        }
        ["std", "pkgs", _, "c"] => c && (ext != "a" || stem.starts_with("lib")),
        _ => false,
    }
}

impl Entry {
    pub fn capture(root: &Path, path: &Path, time: u64) -> io::Result<Option<Self>> {
        let Some(rel) = path.strip_prefix(root).ok().and_then(Path::to_str) else {
            return Ok(None);
        };
        let rel = rel.replace(std::path::MAIN_SEPARATOR, "/");
        if !known(&rel) {
            return Ok(None);
        }
        let mut current = root.to_owned();
        for part in rel.split('/') {
            current.push(part);
            let meta = match fs::symlink_metadata(&current) {
                Ok(m) => m,
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
                Err(e) => return Err(e),
            };
            if current != path {
                if !meta.is_dir() {
                    return Ok(None);
                }
                continue;
            }
            if !meta.is_file() {
                return Ok(None);
            }
            let modified = meta
                .modified()?
                .duration_since(UNIX_EPOCH)
                .map_err(io::Error::other)?
                .as_nanos();
            #[cfg(unix)]
            let identity = {
                use std::os::unix::fs::MetadataExt;
                format!("{}-{}-{modified}", meta.dev(), meta.ino())
            };
            #[cfg(not(unix))]
            let identity = modified.to_string();
            return Ok(Some(Self {
                path: rel,
                created: time,
                used: time,
                size: meta.len(),
                identity,
                build: Some(crate::version::CACHE_ID.to_owned()),
            }));
        }
        Ok(None)
    }

    pub fn same_file(&self, other: &Self) -> bool {
        self.identity == other.identity && self.size == other.size
    }

    pub fn key(&self) -> String {
        format!("{}.entry", hash_hex(&[self.path.as_bytes()]))
    }

    pub fn encode(&self) -> String {
        let fields = format!(
            "{} {} {} {} {}",
            self.created, self.used, self.size, self.identity, self.path
        );
        let data = match &self.build {
            Some(build) => format!("phos-v2 {fields} {build}"),
            None => format!("phos-v1 {fields}"),
        };
        format!("{data} {}", hash_hex(&[data.as_bytes()]))
    }

    pub fn read(slot: &Path) -> io::Result<Option<Self>> {
        if fs::metadata(slot)?.len() > 4096 {
            return Ok(None);
        }
        let bytes = fs::read(slot)?;
        let Ok(data) = std::str::from_utf8(&bytes) else {
            return Ok(None);
        };
        let fields: Vec<_> = data.split(' ').collect();
        let [format, created, used, size, identity, path, tail @ ..] = fields.as_slice() else {
            return Ok(None);
        };
        let build = match (*format, tail) {
            ("phos-v1", [_]) => None,
            ("phos-v2", [id, _]) if !id.is_empty() => Some((*id).to_owned()),
            _ => return Ok(None),
        };
        let (Ok(created), Ok(used), Ok(size)) = (created.parse(), used.parse(), size.parse())
        else {
            return Ok(None);
        };
        let item = Self {
            created,
            used,
            size,
            identity: identity.to_string(),
            build,
            path: path.to_string(),
        };
        Ok((created <= used
            && known(path)
            && slot.file_name().and_then(|n| n.to_str()) == Some(&item.key())
            && item.encode() == data)
            .then_some(item))
    }
}
