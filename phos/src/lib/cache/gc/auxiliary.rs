//! A byte-for-byte copy in a valid cache directory is still not our file.
//! Index only files we created, and check identity before retiring a marker.
use super::{Entry, File, Path, Session, Write, fs, hash_hex, io, now, regular_or_missing};

pub(super) fn key(s: &str) -> bool {
    s.len() == 16 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub(crate) fn marker_key(name: &str) -> Option<&str> {
    let (item, rest) = name.split_once('.')?;
    let (kind, hash) = rest.strip_suffix(".pfand")?.split_once('.')?;
    (crate::templ::ident(item) && matches!(kind, "head" | "body") && key(hash)).then_some(hash)
}

pub(super) fn is_probe(name: &str, module: &str) -> bool {
    name.strip_suffix(".c")
        .and_then(|s| s.rsplit_once('-'))
        .is_some_and(|(stem, hash)| module == stem && key(hash))
}

// Called only after checking all directory components and the file type.
pub(super) fn valid_contents(path: &Path, size: u64) -> io::Result<bool> {
    let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
        return Ok(false);
    };
    if let Some(hash) = marker_key(name) {
        return Ok(size == 16 && fs::read(path)? == hash.as_bytes());
    }
    if let Some((_, hash)) = name.strip_suffix(".c").and_then(|s| s.rsplit_once('-'))
        && key(hash)
    {
        return Ok(hash_hex(&[&fs::read(path)?]) == hash);
    }
    Ok(true)
}

impl Session<'_> {
    pub(crate) fn touch_marker(&mut self, path: &Path) -> io::Result<()> {
        self.record(path, true, now()?)
    }

    pub(crate) fn write_auxiliary(&mut self, path: &Path, data: &[u8]) -> io::Result<()> {
        if regular_or_missing(path)? {
            // An identical pre-existing probe can be reused, but ownership
            // cannot be inferred from its content or filename.
            if fs::read(path)? != data {
                return Err(io::Error::other(format!(
                    "Veränderte Cache-Datei: {}",
                    path.display()
                )));
            }
            return self.record(path, true, now()?);
        }
        let mut file = File::create_new(path)?;
        file.write_all(data)?;
        drop(file);
        self.record(path, false, now()?)
    }

    pub(crate) fn retire_marker(&self, path: &Path) -> io::Result<bool> {
        let Some(current) = Entry::capture(self.root, path, now()?)? else {
            return Ok(false);
        };
        let slot = self.index.join(current.key());
        if !regular_or_missing(&slot)?
            || !Entry::read(&slot)?
                .is_some_and(|old| old.path == current.path && old.same_file(&current))
            || !valid_contents(path, current.size)?
        {
            return Ok(false);
        }
        fs::remove_file(path)?;
        fs::remove_file(slot)?;
        Ok(true)
    }
}
