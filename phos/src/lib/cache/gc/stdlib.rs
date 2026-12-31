//! Versioned embedded source trees use one lease for the lifetime of a Driver.
//! The parent Session lock serializes extraction, lease acquisition and GC.
use super::{
    Collection, DAY, File, Path, PathBuf, Session, UNIX_EPOCH, fs, hash_hex, io, now,
    regular_or_missing,
};
use std::time::Duration;

fn digest(id: &str) -> Option<&str> {
    let (version, hash) = id.rsplit_once('-')?;
    let version = match version.split_once('-') {
        Some((version, tag))
            if matches!(tag.len(), 12 | 16) && tag.bytes().all(|b| b.is_ascii_hexdigit()) =>
        {
            version
        }
        Some(_) => return None,
        None => version,
    };
    let parts: Vec<_> = version.split('.').collect();
    (parts.len() == 3
        && parts
            .iter()
            .all(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
        && hash.len() == 16
        && hash.bytes().all(|b| b.is_ascii_hexdigit()))
    .then_some(hash)
}

fn age(file: &File, time: u64) -> io::Result<u64> {
    let modified = file
        .metadata()?
        .modified()?
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    Ok(time.saturating_sub(modified.as_secs()))
}

impl Session<'_> {
    pub(crate) fn resolve_stdlib(&self) -> io::Result<(PathBuf, Option<File>)> {
        let _timing = crate::timings::span("resolve-stdlib");
        let root = crate::embedded_stdlib::resolve(self.root)?;
        let parent = self.root.join("stdlib");
        if root.parent() != Some(parent.as_path())
            && !parent
                .canonicalize()
                .is_ok_and(|p| root.parent() == Some(p.as_path()))
        {
            return Ok((root, None));
        }
        let Some(id) = root
            .file_name()
            .and_then(|v| v.to_str())
            .filter(|id| digest(id).is_some())
        else {
            return Ok((root, None));
        };
        let lease = self.pin(id, now()?)?;
        Ok((root, Some(lease)))
    }

    fn marker(&self, id: &str) -> PathBuf {
        self.index.join(format!("stdlib-{id}.lease"))
    }

    fn pin(&self, id: &str, time: u64) -> io::Result<File> {
        let path = self.marker(id);
        let exists = regular_or_missing(&path)?;
        let file = File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(path)?;
        file.lock_shared()?;
        if !exists || age(&file, time)? >= DAY {
            file.set_modified(UNIX_EPOCH + Duration::from_secs(time))?;
        }
        Ok(file)
    }

    pub(super) fn collect_stdlib(&self, mode: Collection, time: u64) -> io::Result<usize> {
        let parent = self.root.join("stdlib");
        match parent.symlink_metadata() {
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => return Ok(0),
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(0),
            Err(err) => return Err(err),
        }
        let current = crate::embedded_stdlib::bundle_id();
        let override_dir = std::env::var_os("PHOS_STDLIB").and_then(|p| fs::canonicalize(p).ok());
        let mut count = 0;
        for entry in fs::read_dir(parent)? {
            let entry = entry?;
            let Ok(id) = entry.file_name().into_string() else {
                continue;
            };
            let Some(expected) = digest(&id) else {
                continue;
            };
            if (id == current && !matches!(mode, Collection::All)) || !entry.file_type()?.is_dir() {
                continue;
            }
            let path = entry.path();
            if let Some(dir) = &override_dir
                && dir.starts_with(path.canonicalize()?)
            {
                continue;
            }
            let marker = self.marker(&id);
            if !regular_or_missing(&marker)? {
                if verified(&path, expected).is_none() {
                    continue;
                }
                drop(self.pin(&id, time)?);
                if !matches!(mode, Collection::All) {
                    // Start tracking now. On the next sweep, only legacy IDs rely solely on age.
                    continue;
                }
            }
            let lease = File::options().read(true).write(true).open(&marker)?;
            let obsolete = id.matches('-').count() == 2 && id != current;
            if !mode.due(age(&lease, time)?, obsolete) || lease.try_lock().is_err() {
                continue;
            }
            let Some(files) = verified(&path, expected) else {
                continue;
            };
            fs::remove_dir_all(&path)?;
            drop(lease);
            fs::remove_file(marker)?;
            count += files;
        }
        Ok(count)
    }
}

fn verified(root: &Path, expected: &str) -> Option<usize> {
    let files = crate::stdlib_files::snapshot(root, false).ok()?;
    if !files.is_empty()
        && !files.iter().any(|(path, _)| {
            path.ends_with("/__init__.phos")
                || crate::source::stdlib_file_id(Path::new(path)).is_some()
        })
    {
        return None;
    }
    let parts: Vec<_> = files
        .iter()
        .flat_map(|(p, s)| [p.as_bytes(), s.as_bytes()])
        .collect();
    (hash_hex(&parts) == expected).then_some(files.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cache_gc::tests::Cache;

    fn old_tree(cache: &Cache) -> (String, PathBuf) {
        let hash = hash_hex(&[
            b"math/__init__.phos",
            b"math",
            b"math/fixture.phos",
            b"fixture",
        ]);
        let id = format!("0.0.1-{hash}");
        let dir = cache.0.join("stdlib").join(&id);
        fs::create_dir_all(dir.join("math")).unwrap();
        fs::write(dir.join("math/fixture.phos"), "fixture").unwrap();
        fs::write(dir.join("math/__init__.phos"), "math").unwrap();
        (id, dir)
    }
    #[test]
    fn wipe_requires_verified_content_and_a_free_lease() {
        let c = Cache::new("wipe-leases");
        let s = c.lock();
        let (id, dir) = old_tree(&c);
        let tag = id.replacen('-', "-0123456789ab-", 1);
        let target = dir.with_file_name(&tag);
        fs::rename(&dir, &target).unwrap();
        let lease = s.pin(&tag, DAY).unwrap();
        assert_eq!(s.sweep(Collection::All, DAY).unwrap(), 0);
        assert!(target.is_dir());
        drop(lease);
        assert_eq!(
            s.sweep(Collection::Automatic(30 * DAY), 2 * DAY).unwrap(),
            2
        );
        assert!(!target.exists());
        let (_, legacy) = old_tree(&c);
        assert_eq!(s.sweep(Collection::All, 2 * DAY + 1).unwrap(), 2);
        assert!(!legacy.exists());
    }

    #[test]
    fn only_legacy_snapshots_without_a_marker_get_the_full_grace_period() {
        let c = Cache::new("revision-grace");
        let s = c.lock();
        let (id, dir) = old_tree(&c);
        let tag = id.replacen('-', "-0123456789ab-", 1);
        let tagged = dir.with_file_name(&tag);
        fs::rename(&dir, &tagged).unwrap();
        let (_, legacy) = old_tree(&c);
        let mode = Collection::Automatic(30 * DAY);
        assert_eq!(s.sweep(mode, DAY).unwrap(), 0);
        assert!(s.marker(&id).exists() && s.marker(&tag).exists());
        assert_eq!(s.sweep(mode, 2 * DAY).unwrap(), 2);
        assert!(!tagged.exists() && legacy.exists());
        assert_eq!(s.sweep(mode, 31 * DAY).unwrap(), 2);
        assert!(!legacy.exists());
    }

    #[test]
    fn legacy_snapshot_expires_only_after_grace_and_release() {
        let cache = Cache::new("source-lease");
        let (id, dir) = old_tree(&cache);
        let session = cache.lock();
        assert_eq!(session.collect(DAY, DAY, true).unwrap(), 0);
        let lease = session.pin(&id, 2 * DAY).unwrap();
        assert_eq!(session.collect(DAY, 3 * DAY - 1, true).unwrap(), 0);
        assert_eq!(session.collect(DAY, 3 * DAY, true).unwrap(), 0);
        assert!(dir.is_dir());
        drop(lease);
        assert_eq!(session.collect(0, 4 * DAY, true).unwrap(), 0);
        assert_eq!(session.collect(DAY, 4 * DAY, false).unwrap(), 2);
        assert!(!dir.exists() && !session.marker(&id).exists());
    }
    #[test]
    fn changed_and_unknown_snapshots_are_preserved() {
        let cache = Cache::new("source-changed");
        let (id, dir) = old_tree(&cache);
        let session = cache.lock();
        drop(session.pin(&id, DAY).unwrap());
        let note = dir.join("TODO.md");
        fs::write(&note, "user data").unwrap();
        assert_eq!(session.collect(DAY, 3 * DAY, true).unwrap(), 0);
        assert_eq!(session.sweep(Collection::All, 3 * DAY).unwrap(), 0);
        assert!(note.exists());
        fs::remove_file(note).unwrap();
        fs::write(dir.join("math/fixture.phos"), "changed").unwrap();
        assert_eq!(session.collect(DAY, 4 * DAY, true).unwrap(), 0);
        assert!(dir.exists());
        assert_eq!(digest("other-0000000000000000"), None);
        #[cfg(unix)]
        {
            let target = cache.0.join("external");
            fs::write(&target, "fixture").unwrap();
            fs::remove_file(dir.join("math/fixture.phos")).unwrap();
            std::os::unix::fs::symlink(&target, dir.join("math/fixture.phos")).unwrap();
            assert_eq!(session.collect(DAY, 5 * DAY, true).unwrap(), 0);
            assert!(target.exists() && dir.exists());
        }
    }
}
