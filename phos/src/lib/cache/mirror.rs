//! Map resolved package sources to cache directories. Never join unchecked
//! source or test names to a writable path.
use super::*;
use std::io;

fn component(raw: &std::ffi::OsStr) -> String {
    let name = raw.to_string_lossy();
    let upper = name.to_ascii_uppercase();
    let reserved = matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || matches!(
            upper.as_bytes(),
            [b'C', b'O', b'M', b'1'..=b'9'] | [b'L', b'P', b'T', b'1'..=b'9']
        );
    if !reserved
        && !name.is_empty()
        && name.len() <= 80
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
    {
        return name.into_owned();
    }
    let label: String = crate::cache::sanitize_namespace(&name)
        .chars()
        .take(40)
        .collect();
    format!("{label}~{}", hash_hex(&[raw.as_encoded_bytes()]))
}

#[derive(Clone)]
pub(super) struct Project {
    package: String,
    root: PathBuf,
    entry: PathBuf,
    tree: String,
}

impl Project {
    pub(super) fn new(manifest: &PackageManifest, path: &Path) -> Self {
        let identity = hash_hex(&[
            manifest.root_dir.as_os_str().as_encoded_bytes(),
            manifest.name.as_bytes(),
        ]);
        Self {
            package: crate::cache::sanitize_namespace(&manifest.name),
            root: manifest.root_dir.clone(),
            entry: path.to_owned(),
            tree: format!("tree-{identity}"),
        }
    }
    fn source(&self, tree: &Path, path: &Path) -> io::Result<PathBuf> {
        let mut dir = tree.to_owned();
        if let Ok(local) = path.strip_prefix(&self.root) {
            for part in local.parent().into_iter().flat_map(Path::iter) {
                dir = child(&dir, &component(part))?;
            }
        } else {
            dir = child(
                &dir,
                &format!(
                    "outside-{}",
                    hash_hex(&[path.as_os_str().as_encoded_bytes()])
                ),
            )?;
        }
        let stem = if crate::source::is_source(path) {
            path.file_stem()
        } else {
            None
        };
        let file = match stem {
            Some(s) => format!("{}.phos", component(s)),
            None => format!(
                "file~{}.phos",
                hash_hex(&[path.as_os_str().as_encoded_bytes()])
            ),
        };
        child(&dir, &file)
    }
}

pub(super) fn test_case(id: &crate::test_id::TestId) -> String {
    // Distinguish case-only names even on case-insensitive filesystems.
    let mut name = component(id.name.as_ref());
    if id.name.bytes().any(|b| b.is_ascii_uppercase()) && !name.contains('~') {
        name.push('~');
        name.push_str(&hash_hex(&[id.name.as_bytes()]));
    }
    format!("{name}-{}", id.occurrence)
}

fn child(root: &Path, name: &str) -> io::Result<PathBuf> {
    if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\\', ':']) {
        return Err(io::Error::other("Ungültiger Pfad im Cache"));
    }
    let path = root.join(name);
    match fs::symlink_metadata(&path) {
        Ok(meta) if meta.is_dir() => (),
        Ok(_) => {
            return Err(io::Error::other(format!(
                "Kein Cache-Ordner: {}",
                path.display()
            )));
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => fs::create_dir(&path)?,
        Err(e) => return Err(e),
    }
    Ok(path)
}

pub(super) fn folder(root: &Path, name: &str) -> Result<PathBuf, CompileError> {
    child(root, name).map_err(|e| CompileError::Io(e.to_string()))
}

impl ParsedModule {
    pub(super) fn cache_folder(
        &self,
        cache_root: &Path,
        ctx: &BuildContext,
        cache: &mut Session<'_>,
    ) -> Result<PathBuf, CompileError> {
        self.mirror(cache_root, ctx, cache)
            .map_err(|e| CompileError::Io(e.to_string()))
    }

    fn mirror(
        &self,
        root: &Path,
        ctx: &BuildContext,
        cache: &mut Session<'_>,
    ) -> io::Result<PathBuf> {
        let caches = child(root, "caches")?;
        let project = &self.cache_project;
        let package = child(&caches, &project.package)?;
        let tree = child(&child(&package, &ctx.cache_dir_name())?, &project.tree)?;
        let file = project.source(&tree, &project.entry)?;
        let case = self
            .test_case
            .as_ref()
            .map(|name| child(&child(&file, "tests")?, name))
            .transpose()?;
        for (item, fingerprint) in self.program.items.iter().zip(&self.fingerprint.items) {
            if let (Some(dir), Item::Fn(f)) = (&case, item)
                && f.receiver.is_none()
                && f.name == "main"
            {
                crate::fingerprint::sync_content(dir, &fingerprint.body_hash, cache)?;
                continue;
            }
            let category = match item {
                Item::Fn(_) => "functions",
                Item::Const(_) => "constants",
                Item::Unit(_) => "units",
                _ => "types",
            };
            let name = component(fingerprint.name.as_ref());
            let dir = child(&child(&file, category)?, &name)?;
            crate::fingerprint::sync_item(&dir, fingerprint, Some(cache), &self.name)?;
        }
        if !self.program.apis.is_empty() || self.program.module_docs.is_some() {
            let lines: Vec<_> = self.hl_source.lines().collect();
            let api_dir = child(&file, "api")?;
            let mut record = |name: &str, first: usize, last: usize| -> io::Result<()> {
                let folder = child(&api_dir, &component(name.as_ref()))?;
                let source = lines
                    .get(first.saturating_sub(1)..last)
                    .unwrap_or_default()
                    .join("\n");
                crate::fingerprint::sync_content(&folder, &hash_hex(&[source.as_bytes()]), cache)
            };
            for api in &self.program.apis {
                record(&api.name, api.span.line, api.last_line)?;
            }
            if let Some(docs) = &self.program.module_docs {
                record("@module", docs.span.line, docs.last_line)?;
            }
        }
        for source in &self.templates {
            let path = project.source(&tree, &source.file)?;
            let templates = child(&path, "templates")?;
            for (name, hash) in &source.fingerprints {
                let dir = child(&templates, &component(name.as_ref()))?;
                crate::fingerprint::sync_content(&dir, hash, cache)?;
            }
        }
        Ok(case.unwrap_or(file))
    }
}
