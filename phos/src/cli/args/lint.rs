use phos::lint::Plan;
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};
pub const SKILL: &str = r##"phos lint [--fix [--dry-run]] <datei.phos> [weitere.phos ...]

Prüft die Importpfade und Modulzugriffe explizit angegebener Quelldateien.
Keine implizite Verzeichnissuche; doppelte kanonische Pfade werden abgelehnt.
Bei mehreren Dateien werden Meldungen in Argumentreihenfolge mit Dateipfad
ausgegeben.
Ohne --fix oder mit --fix --dry-run bekommst du eine Vorschau mit Zeile,
Byte-Spalten ab 1 (Ende exklusiv), altem und neuem Text.

    phos lint --fix --dry-run ./main.phos
    phos lint --fix ./main.phos
    phos check ./main.phos

Liegt helper.phos eindeutig neben der Datei, kann Phos etwa import helper
zu import .helper korrigieren. Nach import .gruss ruft gruss:hallo() eine
Modulfunktion auf. Echte Methoden und Felder behalten den Punkt. Ersetze
Punkte nie pauschal.

Phos lässt mehrdeutige Pfade und interpolierte Zeichenketten aus. In Dateien
mit comptime überspringt es Trennerkorrekturen. Lint prüft weder die Existenz
eines Exports noch seine Signatur. Prüfe auch bei leerer Vorschau mit check.

--fix wendet den frisch ermittelten Plan unter Linux und macOS an.
Bei veränderter Quelle, unklaren Metadaten oder nicht unterstützten
Dateiattributen kann das Schreiben abbrechen. Nutze einen vertrauenswürdigen
Arbeitsbaum ohne parallele Schreibzugriffe. Andere Plattformen unterstützen
nur die Vorschau. Bei mehreren Dateien werden alle Pläne vor Beginn der
Korrekturen erstellt. Unter Linux können umfangreiche Stapel parallel
vorbereitet werden; Schreiben und Ausgaben bleiben geordnet. Jede Korrektur
wird separat erneut geprüft und angewendet; ein späterer Schreibfehler macht frühere Änderungen nicht rückgängig."##;

pub fn run(args: &[String]) -> Result<(), String> {
    if args == ["--help"] || args == ["-h"] {
        println!("{SKILL}");
        return Ok(());
    }
    let mut fix = false;
    let mut dry = false;
    let mut files = Vec::new();
    for arg in args {
        match arg.as_str() {
            "--fix" if !fix => fix = true,
            "--dry-run" if !dry => dry = true,
            s if !s.starts_with('-') && !s.is_empty() => files.push(s),
            _ => return Err(SKILL.into()),
        }
    }
    if dry && !fix {
        return Err(SKILL.into());
    }
    match files.as_slice() {
        [] => Err(SKILL.into()),
        [file] => {
            let plan = Plan::create(Path::new(file))?;
            if fix && !dry {
                plan.apply()?;
            }
            print!("{}", plan.render());
            Ok(())
        }
        _ => run_many(&files, fix && !dry),
    }
}

fn create_target(raw_path: &str) -> Result<(PathBuf, Plan), String> {
    let path = Path::new(raw_path);
    // Always use the original path for Plan::create; canonicalizing it
    // first would bypass the existing link and explicit-target rules.
    let plan = Plan::create(path).map_err(|e| format!("`{raw_path}`: {e}"))?;
    let canonical = fs::canonicalize(path).map_err(|e| format!("`{raw_path}`: {e}"))?;
    Ok((canonical, plan))
}

fn run_many(files: &[&str], fix: bool) -> Result<(), String> {
    let plans = create_plans(files, plan_worker_count(files))?;
    for (&raw_path, plan) in files.iter().zip(plans) {
        if fix {
            // Existing Plan::apply revalidates the original source, identity,
            // import candidates and file attributes before replacing anything.
            plan.apply().map_err(|e| format!("`{raw_path}`: {e}"))?;
        }
        for line in plan.render().lines() {
            println!("{raw_path}:{line}");
        }
    }
    Ok(())
}

fn plan_worker_count(files: &[&str]) -> usize {
    // Metadata is only an advisory workload estimate. Plan::create still
    // receives each original path and applies all existing validation.
    if !cfg!(target_os = "linux") || files.len() < 4 {
        return 1;
    }
    let mut total = 0u64;
    let mut large = 0;
    for &file in files {
        let Ok(meta) = fs::symlink_metadata(file) else {
            return 1;
        };
        if !meta.is_file() {
            return 1;
        }
        total = total.saturating_add(meta.len());
        if meta.len() >= 64 * 1024 {
            large += 1;
        }
    }
    if total >= 512 * 1024 && large >= 4 {
        std::thread::available_parallelism()
            .map_or(1, |n| n.get())
            .min(4)
    } else {
        1
    }
}

fn create_plans(files: &[&str], workers: usize) -> Result<Vec<Plan>, String> {
    let targets = collect_targets(files, workers);
    let mut paths = HashSet::with_capacity(targets.len());
    let mut plans = Vec::with_capacity(targets.len());
    for (&raw_path, target) in files.iter().zip(targets) {
        let (canonical, plan) = target?;
        // Plan::create already rejects non-regular files and, on Unix,
        // hardlinks. This set detects repeated canonical paths.
        if !paths.insert(canonical) {
            return Err(format!("Doppelter Dateipfad: `{raw_path}`"));
        }
        plans.push(plan);
    }
    Ok(plans)
}

type Target = Result<(PathBuf, Plan), String>;

fn collect_targets(files: &[&str], workers: usize) -> Vec<Target> {
    fn part(files: &[&str]) -> Vec<Target> {
        files.iter().map(|file| create_target(file)).collect()
    }
    let workers = workers.clamp(1, 4);
    if files.len() < 4 || workers == 1 {
        return part(files);
    }
    // No thread applies corrections or prints diagnostics. Like the CLI
    // main thread on the measured Linux host, allow 8 MiB stacks.
    std::thread::scope(|scope| {
        let mut chunks = files.chunks(files.len().div_ceil(workers));
        let first = chunks.next().expect("nonempty files");
        let mut tasks = Vec::new();
        for chunk in chunks {
            match std::thread::Builder::new()
                .stack_size(8 * 1024 * 1024)
                .spawn_scoped(scope, move || part(chunk))
            {
                Ok(task) => tasks.push(Ok(task)),
                Err(_) => tasks.push(Err(part(chunk))),
            }
        }
        let mut result = part(first);
        for task in tasks {
            let mut plans = match task {
                Ok(task) => task
                    .join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
                Err(plans) => plans,
            };
            result.append(&mut plans);
        }
        result
    })
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn multi_plans_preserve_order_and_recheck_identity() {
        let id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("phos-lint-batch-{}-{id}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        struct Guard(PathBuf);
        impl Drop for Guard {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _guard = Guard(dir.clone());
        fs::write(dir.join("phos.toml"), "name = \"fixture\"\n").unwrap();
        fs::write(dir.join("local.phos"), "def item() -> Int:\n    return 1\n").unwrap();
        let paths: Vec<_> = (0..9)
            .rev()
            .map(|n| dir.join(format!("case{n}.phos")))
            .collect();
        let source = "import local\n\ndef main():\n    print(1)\n";
        for (index, path) in paths.iter().enumerate() {
            if index % 3 == 0 {
                fs::write(path, "def main():\n    print(1)\n").unwrap();
            } else {
                fs::write(path, source).unwrap();
            }
        }
        let files: Vec<_> = paths.iter().map(|path| path.to_str().unwrap()).collect();
        let serial = create_plans(&files, 1).unwrap();
        let parallel = create_plans(&files, 4).unwrap();
        let expected: Vec<_> = serial.iter().map(Plan::render).collect();
        assert!(expected.iter().any(String::is_empty));
        assert!(expected.iter().any(|entry| !entry.is_empty()));
        assert_eq!(
            parallel.iter().map(Plan::render).collect::<Vec<_>>(),
            expected
        );

        // A normal editor may replace a file with byte-identical content.
        // The plan must still reject the old identity before writing.
        let replacement = dir.join("replacement.phos");
        fs::write(&replacement, source).unwrap();
        fs::rename(&replacement, &paths[1]).unwrap();
        assert!(parallel[1].apply().is_err());
        assert_eq!(fs::read_to_string(&paths[1]).unwrap(), source);

        // The other plan must also refuse a modified source.
        let changed = source.replace("print(1)", "print(2)");
        fs::write(&paths[2], &changed).unwrap();
        assert!(parallel[2].apply().is_err());
        assert_eq!(fs::read_to_string(&paths[2]).unwrap(), changed);

        let missing1 = dir.join("missing-first.phos");
        let missing2 = dir.join("missing-last.phos");
        let errors = [
            files[0],
            missing1.to_str().unwrap(),
            files[1],
            missing2.to_str().unwrap(),
        ];
        for workers in [1, 4] {
            let error = create_plans(&errors, workers).err().unwrap();
            assert!(error.contains("missing-first.phos"), "{error}");
        }

        // Bounded ordinary nesting exercises the parser in actual worker stacks.
        let mut nested = "import local\n\ndef main():\n".to_string();
        for depth in 1..=8 {
            nested.push_str(&format!("{}if true:\n", "    ".repeat(depth)));
        }
        nested.push_str(&format!("{}print(1)\n", "    ".repeat(9)));
        for path in &paths[..4] {
            fs::write(path, &nested).unwrap();
        }
        let serial = create_plans(&files[..4], 1).unwrap();
        let parallel = create_plans(&files[..4], 4).unwrap();
        assert!(serial.iter().all(|plan| plan.render().contains(".local")));
        assert_eq!(
            serial.iter().map(Plan::render).collect::<Vec<_>>(),
            parallel.iter().map(Plan::render).collect::<Vec<_>>()
        );
        for path in &paths[..4] {
            assert_eq!(fs::read_to_string(path).unwrap(), nested);
        }

        // The metadata heuristic only estimates work; boundary values are exact.
        for path in &paths[..4] {
            fs::write(path, vec![b' '; 128 * 1024]).unwrap();
        }
        let available = if cfg!(target_os = "linux") {
            std::thread::available_parallelism()
                .map_or(1, |n| n.get())
                .min(4)
        } else {
            1
        };
        assert_eq!(plan_worker_count(&files[..4]), available);
        assert_eq!(plan_worker_count(&files[..3]), 1);
        fs::write(&paths[0], vec![b' '; 128 * 1024 - 1]).unwrap();
        assert_eq!(plan_worker_count(&files[..4]), 1);
        fs::write(&paths[0], vec![b' '; 64 * 1024 - 1]).unwrap();
        fs::write(&paths[1], vec![b' '; 192 * 1024 + 1]).unwrap();
        assert_eq!(plan_worker_count(&files[..4]), 1);
        assert_eq!(plan_worker_count(&errors), 1);
    }
}
