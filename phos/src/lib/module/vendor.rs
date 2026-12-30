//! Immutable source copies for builds without Git or a shared download cache.
use super::{Lock, Package, PackageManifest, Request, Resolver, Result, fs, hash_hex};
use std::path::{Path, PathBuf};

fn directory(path: &Path, create: bool) -> Result<()> {
    if create && !path.try_exists()? {
        fs::create_dir(path)?;
    }
    if !fs::symlink_metadata(path)?.is_dir() {
        return Err(format!("Kein reguläres Verzeichnis: {}", path.display()).into());
    }
    Ok(())
}

pub(super) fn root(project: &Path) -> Result<Option<PathBuf>> {
    let dir = project.join("vendor");
    if !dir.try_exists()? {
        return Ok(None);
    }
    directory(&dir, false)?;
    let dir = dir.join("phos");
    if !dir.try_exists()? {
        return Ok(None);
    }
    directory(&dir, false)?;
    Ok(Some(dir))
}

// Detect accidental edits. The project checkout, including its vendor directory,
// is trusted just like local source. This inventory is not a signature.
fn inventory(dir: &Path, copy: Option<&Path>) -> Result<String> {
    let mut entries = fs::read_dir(dir)?.collect::<std::io::Result<Vec<_>>>()?;
    entries.sort_by_key(|e| e.file_name());
    let mut listing = String::new();
    for entry in entries {
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| "Ungültiger Dateiname")?;
        if !super::safe_path(&name) {
            return Err("Ungültiger Vendor-Pfad".into());
        }
        let target = copy.map(|p| p.join(&name));
        let ty = entry.file_type()?;
        if ty.is_dir() {
            if let Some(path) = &target {
                fs::create_dir(path)?;
            }
            let hash = inventory(&entry.path(), target.as_deref())?;
            listing.push_str(&format!("d {hash} {name}\n"));
        } else if ty.is_file() {
            let bytes = fs::read(entry.path())?;
            if let Some(path) = target {
                use std::io::Write;
                fs::File::create_new(path)?.write_all(&bytes)?;
            }
            listing.push_str(&format!("f {} {name}\n", hash_hex(&[&bytes])));
        } else {
            return Err(
                format!("Symlinks und Sonderdateien in vendor sind nicht erlaubt: {name}").into(),
            );
        }
    }
    Ok(hash_hex(&[listing.as_bytes()]))
}

fn base(root: &Path, r: &Request, create: bool) -> Result<PathBuf> {
    let (source, name) = r.id.split_once('#').unwrap();
    let mut path = root.to_owned();
    let package = format!("{name}@v{}", r.version);
    for segment in source.split('/').chain(std::iter::once(package.as_str())) {
        path.push(segment);
        directory(&path, create)?;
    }
    Ok(path)
}

pub(super) fn snapshot(root: &Path, r: &Request, sha: &str) -> Result<PathBuf> {
    let path = base(root, r, false)?.join(sha);
    directory(&path, false)?;
    let receipt = path.join("inventory");
    if !fs::symlink_metadata(&receipt)?.is_file() {
        return Err("Fehlendes Vendor-Inventar".into());
    }
    let tree = path.join("source");
    directory(&tree, false)?;
    let expected = format!("{r} {sha} {}\n", inventory(&tree, None)?);
    if fs::read_to_string(receipt)? != expected {
        return Err(format!("Veränderte Quellen in vendor für {r}").into());
    }
    Ok(tree.canonicalize()?)
}

pub fn vendor(manifest: PackageManifest, cache: &Path) -> Result<usize> {
    let text = fs::read_to_string(&manifest.manifest_path)?;
    let project = manifest.root_dir.clone();
    let mut resolver = Resolver::new(cache, Lock::read(&project)?);
    resolver.locked = true;
    let graph = resolver.resolve(Package::local(manifest), &text)?;
    let mut count = 0;
    for (spec, (sha, pkg)) in resolver.downloads {
        if !graph.edges.values().any(|e| e.prefix == pkg.prefix) {
            continue;
        }
        let req = Request::parse(&spec)?;
        let dir = project.join("vendor");
        directory(&dir, true)?;
        let root = dir.join("phos");
        directory(&root, true)?;
        let base = base(&root, &req, true)?;
        let dest = base.join(&sha);
        if dest.try_exists()? {
            snapshot(&root, &req, &sha)?;
        } else {
            let tmp = base.join(format!(".stage-{}", std::process::id()));
            fs::create_dir(&tmp)?;
            let result = (|| -> Result<()> {
                let tree = tmp.join("source");
                fs::create_dir(&tree)?;
                let digest = inventory(
                    pkg.boundary.as_ref().ok_or("Repository fehlt")?,
                    Some(&tree),
                )?;
                fs::write(tmp.join("inventory"), format!("{req} {sha} {digest}\n"))?;
                fs::rename(&tmp, &dest)?;
                Ok(())
            })();
            if result.is_err() {
                let _ = fs::remove_dir_all(&tmp);
            }
            result?;
        }
        count += 1;
    }
    Ok(count)
}
