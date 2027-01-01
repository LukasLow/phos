//! Project-local, append-only benchmark history. No toolchain required to read.
use super::bench_report;
use phos::cache::{hash_hex, resolve_cache_dir};
use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static SEQUENCE: AtomicU64 = AtomicU64::new(0);
fn next_id() -> Result<String, String> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    Ok(format!(
        "{now:032x}{:08x}{:016x}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ))
}
fn valid_id(id: &str) -> bool {
    id.len() == 56
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn directory(path: &Path, create: bool) -> Result<bool, String> {
    if create {
        match fs::create_dir(path) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.to_string()),
        }
    }
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() => Ok(true),
        Ok(_) => Err("Historienpfad ist kein reguläres Verzeichnis".into()),
        Err(e) if e.kind() == io::ErrorKind::NotFound && !create => Ok(false),
        Err(e) => Err(e.to_string()),
    }
}
fn present(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.to_string()),
    }
}
fn regular(path: &Path) -> Result<File, String> {
    if !fs::symlink_metadata(path)
        .map_err(|e| e.to_string())?
        .is_file()
    {
        return Err("Historieneintrag ist keine reguläre Datei".into());
    }
    let file = File::open(path).map_err(|e| e.to_string())?;
    if !file.metadata().map_err(|e| e.to_string())?.is_file() {
        return Err("Historieneintrag ist keine reguläre Datei".into());
    }
    Ok(file)
}

/// Publish fully synced bytes atomically without replacing a preexisting file.
/// Hard-linking a same-directory staging file makes only complete runs visible.
fn publish(path: &Path, body: &[u8]) -> io::Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let id = next_id().map_err(io::Error::other)?;
    let temp = parent.join(format!(".pending-{id}"));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&temp)?;
    let result = file.write_all(body).and_then(|_| file.sync_all());
    drop(file);
    let result = result.and_then(|_| fs::hard_link(&temp, path));
    let _ = fs::remove_file(&temp);
    result
}

pub(crate) struct History {
    dir: PathBuf,
}
impl History {
    pub(crate) fn open(root: &Path, create: bool) -> Result<Option<Self>, String> {
        let identity = fs::canonicalize(root).map_err(|e| e.to_string())?;
        let bytes = identity.as_os_str().as_encoded_bytes();
        let key = hash_hex(&[bytes]);
        let cache = resolve_cache_dir().map_err(|e| e.to_string())?;
        if create {
            fs::create_dir_all(&cache).map_err(|e| e.to_string())?;
        }
        if !cache.exists() && !create {
            return Ok(None);
        }
        // Explicit cache root may itself be a user's symlink. Resolve it once;
        // all managed descendants reject symlinks/non-directories.
        let cache = fs::canonicalize(cache).map_err(|e| e.to_string())?;
        let mut dir = cache;
        for part in ["runs", "v1", key.as_str()] {
            dir.push(part);
            if !directory(&dir, create)? {
                return Ok(None);
            }
        }
        let marker = dir.join("project-root");
        let bench = dir.join("bench");
        if !present(&marker)? {
            if present(&bench)? {
                // A competing legitimate first writer must publish the marker
                // before creating bench/. Recheck it rather than misclassifying
                // this transition as a damaged restore. A pre-existing bench/
                // without the matching marker must never be silently claimed.
                if !present(&marker)? {
                    return Err("Projekt-Historie ohne project-root: vollständigen ursprünglichen Cache samt project-root wiederherstellen oder einen neuen PHOS_HOME wählen; bestehende Historie bleibt unverändert".into());
                }
            } else if create {
                match publish(&marker, bytes) {
                    Ok(()) => {}
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                    Err(e) => return Err(e.to_string()),
                }
            } else {
                // An absent history, including one not yet initialized by a
                // concurrent writer, is an empty read, not a reason to create.
                return Ok(None);
            }
        }
        // The hash is only a namespace locator, not a proof of identity.
        let mut actual = Vec::new();
        regular(&marker)?
            .take(bytes.len() as u64 + 1)
            .read_to_end(&mut actual)
            .map_err(|e| e.to_string())?;
        if actual != bytes {
            return Err("Projekt-Historienkennung stimmt nicht überein".into());
        }
        if !directory(&bench, create)? {
            return Ok(None);
        }
        Ok(Some(Self { dir: bench }))
    }
    pub(crate) fn store(
        &self,
        meta: &bench_report::Metadata,
        name: &str,
        value: f64,
        measurement: &str,
    ) -> Result<(String, String), String> {
        for _ in 0..16 {
            let id = next_id()?;
            let body = bench_report::render(meta, name, value, measurement, Some(&id))?;
            match publish(&self.dir.join(format!("{id}.json")), body.as_bytes()) {
                Ok(()) => return Ok((id, body)),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e.to_string()),
            }
        }
        Err("Keine freie Run-ID gefunden".into())
    }
    fn snapshot_path(&self, id: &str) -> Result<PathBuf, String> {
        if !valid_id(id) {
            return Err("Ungültige Run-ID".into());
        }
        Ok(self.dir.join(format!("{id}.json")))
    }
    pub(crate) fn list(&self) -> Result<Vec<String>, String> {
        self.list_with_workers(std::thread::available_parallelism().map_or(1, usize::from))
    }
    fn read_entry(&self, name: &OsStr) -> Result<String, String> {
        let name = name.to_str().ok_or("Ungültiger Historieneintrag")?;
        let id = name
            .strip_suffix(".json")
            .ok_or("Ungültiger Historieneintrag")?;
        bench_report::history_line(&self.snapshot_path(id)?, id)
    }
    fn list_with_workers(&self, workers: usize) -> Result<Vec<String>, String> {
        let mut names: Vec<OsString> = Vec::new();
        for entry in fs::read_dir(&self.dir).map_err(|e| e.to_string())? {
            let name = entry.map_err(|e| e.to_string())?.file_name();
            if name.to_str().is_some_and(|s| s.starts_with(".pending-")) {
                continue;
            }
            names.push(name);
        }
        // Directory iteration order is unspecified. Validate and report the
        // first error in name order, not scheduling or creation order.
        names.sort_unstable();
        let workers = workers.clamp(1, 4);
        // Small histories stay serial; the end-to-end benchmark
        // demonstrated clearer benefits on larger archives.
        if workers == 1 || names.len() < 128 {
            return names.iter().map(|name| self.read_entry(name)).collect();
        }
        let mut lines = Vec::with_capacity(names.len());
        // At most four complete reports are read at once. Do not retain
        // intermediate reports or parse arbitrarily far beyond a failure.
        for batch in names.chunks(64) {
            for result in self.read_batch(batch, workers) {
                lines.push(result?);
            }
        }
        Ok(lines)
    }
    fn read_batch(&self, batch: &[OsString], workers: usize) -> Vec<Result<String, String>> {
        let read = |part: &[OsString]| {
            part.iter()
                .map(|name| self.read_entry(name))
                .collect::<Vec<_>>()
        };
        std::thread::scope(|scope| {
            let mut chunks = batch.chunks(batch.len().div_ceil(workers));
            let first = chunks.next().expect("nonempty batch");
            let mut parts = Vec::new();
            for chunk in chunks {
                match std::thread::Builder::new().spawn_scoped(scope, move || read(chunk)) {
                    Ok(handle) => parts.push(Ok(handle)),
                    Err(_) => parts.push(Err(read(chunk))),
                }
            }
            // The caller participates; results are joined in input order.
            let mut result = read(first);
            for part in parts {
                let mut lines = match part {
                    Ok(handle) => handle
                        .join()
                        .unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
                    Err(lines) => lines,
                };
                result.append(&mut lines);
            }
            result
        })
    }
    pub(crate) fn compare(&self, before: &str, after: &str) -> Result<(String, bool), String> {
        bench_report::compare_with_ids(
            &self.snapshot_path(before)?,
            Some(before),
            &self.snapshot_path(after)?,
            Some(after),
        )
    }
}

pub(crate) fn export(path: &Path, body: &str) -> Result<(), String> {
    bench_report::validate_destination(path)?;
    publish(path, body.as_bytes()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture(History);

    impl Fixture {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("phos-history-{}", next_id().unwrap()));
            fs::create_dir(&dir).unwrap();
            Self(History { dir })
        }
        fn write_report(&self, index: usize) {
            let id = format!("{index:056x}");
            fs::write(self.0.dir.join(format!("{id}.json")), report(&id)).unwrap();
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0.dir);
        }
    }

    fn report(id: &str) -> String {
        let meta = bench_report::Metadata {
            phos_version: "test".into(),
            rustc_version: "test".into(),
            os: "test".into(),
            arch: "test".into(),
            profile: "dev".into(),
            metric: "median_wall_time".into(),
            unit: "ns".into(),
            direction: "lower".into(),
        };
        let measurement = r#"{"schema":"phos-bench-v1","verified":true,"profile":"dev","phos_version":"test","samples":1,"samples_ns":[42],"reference_runs":1,"warmup_ms":0,"warmup_runs":0,"warmup_ns":0,"stdout_bytes":0,"stderr_bytes":0,"median_ns":42.0,"min_ns":42,"max_ns":42,"stddev_ns":0.0}"#;
        bench_report::render(&meta, "case", 42.0, measurement, Some(id)).unwrap()
    }

    #[test]
    fn history_list_preserves_rows_with_one_and_four_workers() {
        let fixture = Fixture::new();
        fs::write(fixture.0.dir.join(".pending-ignored"), "not a report").unwrap();
        let mut previous = 0;
        for size in [0, 1, 100, 127, 128, 1000] {
            for index in (previous..size).rev() {
                fixture.write_report(index);
            }
            let expected: Vec<_> = (0..size)
                .map(|index| {
                    let id = format!("{index:056x}");
                    format!("{id}\tFall: \"case\"\tProfil: \"dev\"\tMedian: 42 ns")
                })
                .collect();
            assert_eq!(fixture.0.list().unwrap(), expected);
            assert_eq!(fixture.0.list_with_workers(4).unwrap(), expected);
            previous = size;
        }
    }

    #[test]
    fn history_list_selects_first_error_independent_of_creation_order() {
        let fixture = Fixture::new();
        for index in 1..160 {
            fixture.write_report(index);
        }
        let early = fixture.0.dir.join(format!("{:056x}.json", 0));
        let late = fixture.0.dir.join("z-invalid.txt");
        let body = report(&format!("{:056x}", 1));
        for reverse in [false, true] {
            if reverse {
                fs::write(&early, &body).unwrap();
                fs::write(&late, "not a report").unwrap();
            } else {
                fs::write(&late, "not a report").unwrap();
                fs::write(&early, &body).unwrap();
            }
            for workers in [1, 4] {
                assert_eq!(
                    fixture.0.list_with_workers(workers).unwrap_err(),
                    "Run-ID stimmt nicht mit Historieneintrag überein"
                );
            }
            fs::remove_file(&early).unwrap();
            fs::remove_file(&late).unwrap();
        }
    }
}
