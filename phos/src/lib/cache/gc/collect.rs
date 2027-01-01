//! One advisory lock covers artifact publication, warm hits and collection.
//! Function markers and C syntax probes share the artifact index.
use crate::timings::fs;
use std::fs::File;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::cache::hash_hex;
use crate::driver::CompileError;

mod auxiliary;
pub(crate) use auxiliary::marker_key;
mod entry;
mod stdlib;
#[cfg(test)]
mod tests;
use entry::Entry;

const DAY: u64 = 86_400;
const INDEX: &str = ".phos-gc-v1";
const USAGE: &str = "phos cache clean [DAUER | --all] – PHOS_CACHE_TTL oder DAUER muss 0 oder eine positive Tageszahl wie 7d sein";

fn parse(value: &str) -> io::Result<u64> {
    if value == "0" {
        return Ok(0);
    }
    value
        .strip_suffix('d')
        .filter(|s| s.bytes().all(|c| c.is_ascii_digit()))
        .and_then(|s| s.parse::<u64>().ok())
        .filter(|days| *days > 0)
        .and_then(|days| days.checked_mul(DAY))
        .ok_or_else(|| io::Error::other(format!("{USAGE} (erhalten: {value:?})")))
}

fn ttl(arg: Option<&str>) -> io::Result<u64> {
    if let Some(value) = arg {
        return parse(value);
    }
    match std::env::var("PHOS_CACHE_TTL") {
        Ok(value) => parse(&value),
        Err(std::env::VarError::NotPresent) => parse("30d"),
        Err(_) => Err(io::Error::other(USAGE)),
    }
}

fn now() -> io::Result<u64> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_secs())
}

pub fn command(args: &[String]) -> io::Result<usize> {
    if args.len() > 1 {
        return Err(io::Error::other(USAGE));
    }
    if args == ["--all"] {
        let root = crate::cache::resolve_cache_dir()?;
        return Session::lock(&root, true)?.sweep(Collection::All, now()?);
    }
    let duration = ttl(args.first().map(String::as_str))?;
    if duration == 0 {
        return Ok(0);
    }
    let root = crate::cache::resolve_cache_dir()?;
    let session = Session::lock(&root, true)?;
    session.collect(duration, now()?, true)
}

#[derive(Clone, Copy)]
enum Collection {
    All,
    Manual(u64),
    Automatic(u64),
}

impl Collection {
    fn due(self, age: u64, obsolete: bool) -> bool {
        match self {
            Self::All => true,
            Self::Manual(ttl) => age >= ttl,
            Self::Automatic(ttl) => obsolete || age >= ttl,
        }
    }
}

/// Keep build results alive through publication, execution and benchmark samples.
/// Acquire the lease under the cache lock, then let other projects build.
pub struct Artifact {
    pub(crate) path: PathBuf,
    _lease: File,
}

impl Artifact {
    pub fn path(&self) -> &Path {
        &self.path
    }
}

pub(crate) struct Session<'a> {
    _lock: File,
    root: &'a Path,
    index: PathBuf,
    pub bytes: u64,
}

fn io_error(e: io::Error) -> CompileError {
    CompileError::Io(format!("Phos-Cache: {e}"))
}

impl<'a> Session<'a> {
    pub fn start(root: &'a Path, automatic: bool) -> Result<Self, CompileError> {
        let _timing = crate::timings::span("session-start");
        let duration = if automatic {
            ttl(None).map_err(io_error)?
        } else {
            0
        };
        let session = Self::lock(root, false).map_err(io_error)?;
        if duration != 0 {
            session
                .collect(duration, now().map_err(io_error)?, false)
                .map_err(io_error)?;
        }
        Ok(session)
    }

    fn lock(root: &'a Path, manual: bool) -> io::Result<Self> {
        fs::create_dir_all(root)?;
        if !fs::symlink_metadata(root)?.is_dir()
            || root
                .canonicalize()?
                .components()
                .any(|c| c.as_os_str() == ".bin")
        {
            return Err(io::Error::other("Unsicheres PHOS_HOME-Verzeichnis"));
        }
        let index = root.join(INDEX);
        match fs::create_dir(&index) {
            Err(e)
                if e.kind() == io::ErrorKind::AlreadyExists
                    && fs::symlink_metadata(&index)?.is_dir() => {}
            result => result?,
        }
        let path = index.join("lock");
        regular_or_missing(&path)?;
        let file = File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(path)?;
        if manual {
            file.try_lock()
                .map_err(|e| io::Error::other(format!("Cache-Sperre nicht verfügbar: {e}")))?;
        } else {
            file.lock()?;
        }
        Ok(Self {
            _lock: file,
            root,
            index,
            bytes: 0,
        })
    }

    pub fn library(&mut self, rlib: &Path, cached: bool) -> Result<(), CompileError> {
        self.used(rlib, cached)?;
        if let Some(name) = rlib
            .file_stem()
            .and_then(|s| s.to_str())
            .and_then(|s| s.strip_prefix("lib"))
        {
            self.used(&rlib.with_file_name(format!("{name}.rs")), cached)?;
        }
        Ok(())
    }

    pub fn archive(&mut self, cl: &crate::c_bridge::CompiledCLib) -> Result<(), CompileError> {
        let name = &cl.lib_name;
        self.used(&cl.dir.join(format!("lib{name}.a")), cl.cached)?;
        for ext in ["c", "o"] {
            self.used(&cl.dir.join(format!("{name}.{ext}")), cl.cached)?;
        }
        for i in 0..cl.extra_objects {
            self.used(&cl.dir.join(format!("{name}_ext{i}.o")), cl.cached)?;
        }
        Ok(())
    }

    pub fn hit(&mut self, paths: &[&Path]) -> Result<(), CompileError> {
        for path in paths {
            self.used(path, true)?;
        }
        Ok(())
    }

    pub fn artifact(&self, path: PathBuf) -> Result<Artifact, CompileError> {
        let file = File::open(&path).map_err(io_error)?;
        file.lock_shared().map_err(io_error)?;
        Ok(Artifact { path, _lease: file })
    }

    pub fn publish(&mut self, paths: &[&Path]) -> Result<(), CompileError> {
        for path in paths {
            self.used(path, false)?;
        }
        Ok(())
    }

    fn used(&mut self, path: &Path, cached: bool) -> Result<(), CompileError> {
        self.record(path, cached, now().map_err(io_error)?)
            .map_err(io_error)
    }

    fn record(&mut self, path: &Path, cached: bool, time: u64) -> io::Result<()> {
        let _timing = crate::timings::span("cache-validation");
        let Some(mut item) = Entry::capture(self.root, path, time)? else {
            return Ok(());
        };
        self.bytes += item.size;
        let slot = self.index.join(item.key());
        if regular_or_missing(&slot)? {
            let Some(old) = Entry::read(&slot)? else {
                return Ok(());
            };
            if old.path != item.path {
                return Ok(());
            }
            if old.same_file(&item) {
                if time.saturating_sub(old.used) < DAY {
                    return Ok(());
                }
                item.created = old.created;
            } else if cached {
                return Ok(());
            }
        } else if cached {
            return Ok(());
        }
        write_atomic(&slot, &item.encode())
    }

    fn collect(&self, duration: u64, time: u64, manual: bool) -> io::Result<usize> {
        if duration == 0 {
            return Ok(0);
        }
        let mode = if manual {
            Collection::Manual(duration)
        } else {
            Collection::Automatic(duration)
        };
        self.sweep(mode, time)
    }

    fn sweep(&self, mode: Collection, time: u64) -> io::Result<usize> {
        let stamp = self.index.join("last-success");
        let build = self.index.join("last-build");
        let same_build =
            regular_or_missing(&build)? && fs::read_to_string(&build)? == crate::version::CACHE_ID;
        if regular_or_missing(&stamp)? && !matches!(mode, Collection::All) {
            let s = fs::read_to_string(&stamp)?;
            let previous = s
                .strip_prefix("phos-gc-v1 ")
                .and_then(|n| n.parse::<u64>().ok())
                .ok_or_else(|| io::Error::other("Ungültiger Phos-GC-Zeitstempel"))?;
            if matches!(mode, Collection::Automatic(_))
                && same_build
                && time.saturating_sub(previous) < DAY
            {
                return Ok(0);
            }
        }
        if matches!(mode, Collection::Automatic(_)) {
            crate::packages::store::collect(self.root, time);
        }
        let mut removed = self.collect_stdlib(mode, time)?;
        for slot in fs::read_dir(&self.index)? {
            let slot = slot?;
            if !slot.file_type()?.is_file() || slot.path().extension().is_none_or(|e| e != "entry")
            {
                continue;
            }
            let Some(item) = Entry::read(&slot.path())? else {
                continue;
            };
            let obsolete = item
                .build
                .as_deref()
                .is_some_and(|id| id != crate::version::CACHE_ID);
            if !mode.due(time.saturating_sub(item.used), obsolete) {
                continue;
            }
            let path = self.root.join(&item.path);
            if let Some(current) = Entry::capture(self.root, &path, time)? {
                if !current.same_file(&item) || !auxiliary::valid_contents(&path, current.size)? {
                    continue;
                }
                // Both binaries and libraries may still be in use after the
                // build. No new leases can start under the Session lock.
                if path.extension().is_none_or(|ext| ext == "rlib") {
                    let artifact = File::open(&path)?;
                    match artifact.try_lock() {
                        Ok(()) => {}
                        Err(std::fs::TryLockError::WouldBlock) => continue,
                        Err(std::fs::TryLockError::Error(e)) => return Err(e),
                    }
                }
                fs::remove_file(path)?;
                removed += 1;
            }
            fs::remove_file(slot.path())?;
        }
        // Keep the old stamp readable for CLIs sharing this cache.
        if !matches!(mode, Collection::Manual(_)) && !same_build {
            write_atomic(&build, crate::version::CACHE_ID)?;
        }
        write_atomic(&stamp, &format!("phos-gc-v1 {time}"))?;
        Ok(removed)
    }
}

fn regular_or_missing(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => Ok(true),
        Ok(_) => Err(io::Error::other(format!(
            "Keine reguläre Cache-Datei: {}",
            path.display()
        ))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

fn write_atomic(path: &Path, data: &str) -> io::Result<()> {
    let tmp = path.with_extension(format!("tmp-{}", std::process::id()));
    let mut file = File::create_new(&tmp)?;
    let result = file
        .write_all(data.as_bytes())
        .and_then(|()| fs::rename(&tmp, path));
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}
