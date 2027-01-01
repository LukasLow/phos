use super::{Request, Result, git};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Write,
    path::Path,
};

#[derive(Default)]
pub(super) struct Lock {
    pub pins: BTreeMap<String, (String, String)>,
    pub current: BTreeMap<String, BTreeSet<String>>,
    pub latest: BTreeMap<String, String>,
    pub text: String,
}
impl Lock {
    // Keep pins for other compatibility groups and never refresh a moved tag.
    pub fn unlock_for_update(&mut self, req: &Request) {
        let key = req.key();
        if let Some((version, _)) = self.pins.get(&key)
            && version != &req.version
        {
            let prefix = format!("\"{}@{}\"", req.id, version);
            self.text = self
                .text
                .split_inclusive('\n')
                .filter(|line| !line.trim_start().starts_with(&prefix))
                .collect();
            self.pins.remove(&key);
        }
    }

    // A refreshed CLI @current becomes a new exact key. Keep the old
    // commit only if another alias or transitive dependency still selects it.
    pub fn prune_unused_commits(&mut self, selected: &BTreeMap<String, String>) {
        self.pins
            .retain(|key, (version, _)| !git::valid_sha(version) || selected.contains_key(key));
        self.text = self
            .text
            .split_inclusive('\n')
            .filter(|line| {
                let Some((key, _)) = line
                    .trim_start()
                    .strip_prefix('"')
                    .and_then(|s| s.split_once('"'))
                else {
                    return true;
                };
                !key.rsplit_once('@').is_some_and(|(_, v)| git::valid_sha(v))
                    || selected.contains_key(key)
            })
            .collect();
    }

    pub fn read(root: &Path) -> Result<Self> {
        let mut lock = Self::default();
        let path = root.join("phos.lock");
        if !path.try_exists()? {
            return Ok(lock);
        }
        lock.text = fs::read_to_string(path)?;
        for line in lock
            .text
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.starts_with('#'))
        {
            let (spec, raw) = line
                .strip_prefix('"')
                .and_then(|s| s.split_once('"'))
                .ok_or("Ungültige phos.lock")?;
            if let Some(id) = spec.strip_suffix("@current") {
                if !Request::parse(id)?.version.is_empty() {
                    return Err("Ungültiger current-Pin".into());
                }
                let raw = raw
                    .trim()
                    .strip_prefix('=')
                    .map(str::trim)
                    .ok_or("Ungültiger current-Pin")?;
                let mut commits = BTreeSet::new();
                for item in raw
                    .strip_prefix('[')
                    .and_then(|s| s.strip_suffix(']'))
                    .unwrap_or(raw)
                    .split(',')
                {
                    let sha = crate::manifest::string_value(item.trim())
                        .filter(|s| git::valid_sha(s))
                        .ok_or("Ungültiger current-Pin")?;
                    if !commits.insert(sha.to_owned()) {
                        return Err("Doppelter current-Pin".into());
                    }
                }
                if lock.current.insert(id.into(), commits).is_some() {
                    return Err("Doppelter current-Pin".into());
                }
                continue;
            }
            let val = raw
                .trim()
                .strip_prefix('=')
                .and_then(crate::manifest::string_value)
                .ok_or("Ungültiger Pin")?;
            let r = Request::parse(spec)?;
            if r.version.is_empty() {
                if !super::version::stable(val) || lock.latest.insert(r.id, val.into()).is_some() {
                    return Err("Ungültige Versionsauswahl".into());
                }
            } else if !git::valid_sha(val)
                || (git::valid_sha(&r.version) && r.version != val)
                || lock.pins.insert(r.key(), (r.version, val.into())).is_some()
            {
                return Err("Ungültiger oder doppelter Pin".into());
            }
        }
        Ok(lock)
    }
    pub fn replace_current(&mut self, current: BTreeMap<String, BTreeSet<String>>) {
        if current == self.current {
            return;
        }
        self.text = self
            .text
            .split_inclusive('\n')
            .filter(|line| {
                !line.trim_start().starts_with('"')
                    || !line
                        .split_once('"')
                        .and_then(|(_, s)| s.split_once('"'))
                        .is_some_and(|(key, _)| key.ends_with("@current"))
            })
            .collect();
        for (id, commits) in &current {
            let values = commits
                .iter()
                .map(|sha| format!("\"{sha}\""))
                .collect::<Vec<_>>()
                .join(", ");
            if !self.text.is_empty() && !self.text.ends_with('\n') {
                self.text.push('\n');
            }
            let value = if commits.len() == 1 {
                values
            } else {
                format!("[{values}]")
            };
            self.text.push_str(&format!("\"{id}@current\" = {value}\n"));
        }
        self.current = current;
    }
    pub fn append(&mut self, key: &str, val: &str) {
        if !self.text.is_empty() && !self.text.ends_with('\n') {
            self.text.push('\n')
        }
        self.text.push_str(&format!("\"{key}\" = \"{val}\"\n"));
    }
}

// Stage both files before publishing either. Keep a rollback copy of the first.
pub(super) fn publish(
    root: &Path,
    original: &str,
    previous: &str,
    manifest: &str,
    lock: &str,
) -> Result<()> {
    let a = root.join("phos.toml");
    let b = root.join("phos.lock");
    for path in [&a, &b] {
        if let Ok(meta) = fs::symlink_metadata(path)
            && !meta.is_file()
        {
            return Err(format!("Keine reguläre Datei: {}", path.display()).into());
        }
    }
    let dir = root.join(".phos-get-tmp");
    fs::create_dir(&dir)?;
    let result = (|| {
        let first = dir.join("manifest");
        let second = dir.join("lock");
        let old = dir.join("original");
        for (src, tmp, data) in [(&a, &first, manifest), (&b, &second, lock)] {
            let mut f = fs::File::create_new(tmp)?;
            f.write_all(data.as_bytes())?;
            if let Ok(meta) = src.metadata() {
                f.set_permissions(meta.permissions())?
            }
            f.sync_all()?;
        }
        let current = match fs::read_to_string(&b) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(e.into()),
        };
        if fs::read_to_string(&a)? != original || current != previous {
            return Err("phos.toml oder phos.lock wurde während get geändert".into());
        }
        // A path-only change must not create or rewrite phos.lock.
        if lock == previous {
            fs::rename(first, &a)?;
            return Ok(());
        }
        fs::hard_link(&a, &old)?;
        fs::rename(first, &a)?;
        if let Err(e) = fs::rename(second, &b) {
            fs::rename(old, a)?;
            return Err(e.into());
        }
        Ok(())
    })();
    let _ = fs::remove_dir_all(dir);
    result
}
