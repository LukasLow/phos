use std::{fs, path::PathBuf, process::Command};

struct Cache(PathBuf);

impl Cache {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("phos-gc-{name}-{}", std::process::id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn cli(&self) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_phos"));
        cmd.env("PHOS_HOME", &self.0).env_remove("PHOS_CACHE_TTL");
        cmd
    }
}

impl Drop for Cache {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn duration_precedence_and_zero() {
    let c = Cache::new("cli");
    for args in [vec!["cache", "clean"], vec!["cache", "clean", "0"]] {
        assert!(
            c.cli()
                .args(args)
                .env("PHOS_CACHE_TTL", "0")
                .output()
                .unwrap()
                .status
                .success()
        );
    }
    assert_eq!(fs::read_dir(&c.0).unwrap().count(), 0);
    for args in [
        vec!["cache", "clean"],
        vec!["cache", "clean", "0d"],
        vec!["cache", "clean", "--prod"],
        vec!["cache", "clean", "7d", "0"],
    ] {
        let out = c
            .cli()
            .args(args)
            .env("PHOS_CACHE_TTL", "bad")
            .output()
            .unwrap();
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains("DAUER"));
    }
    assert!(
        c.cli()
            .args(["cache", "clean", "7d"])
            .env("PHOS_CACHE_TTL", "bad")
            .output()
            .unwrap()
            .status
            .success()
    );
}

#[test]
fn wipe_clears_prod_binaries_and_libraries_with_dotted_package_names() {
    let p = crate::cli_project::Project::new("gc-dotted");
    p.write("phos.toml", "name = \"demo.tools\"\n");
    p.write("main.phos", "def main():\n    print(42)\n");
    p.write("helper.phos", "def answer() -> Int:\n    return 42\n");
    for file in ["main.phos", "helper.phos"] {
        let args = [file, "-p", "prod"];
        for warm in [false, true] {
            let out = p.invoke("build", &args);
            assert!(out.status.success(), "{out:?}");
            assert_eq!(
                String::from_utf8_lossy(&out.stdout).contains("module: 0/"),
                warm,
                "{out:?}"
            );
        }
        let wipe = p.invoke("cache clean", &["--all"]);
        assert!(wipe.status.success(), "{wipe:?}");
        let dir = crate::cache_tree(&p.0.join("cache/caches/demo_tools/prod"))
            .join(file)
            .join("bundle");
        assert!(
            fs::read_dir(dir)
                .unwrap()
                .all(|e| !e.unwrap().path().is_file())
        );
        let cold = p.invoke("build", &args);
        assert!(
            cold.status.success() && String::from_utf8_lossy(&cold.stdout).contains("module: 1/"),
            "{cold:?}"
        );
    }
}

#[test]
fn dev_and_prod_keep_distinct_packages_in_a_shared_cache_directory() {
    let p = crate::cli_project::Project::new("gc-shared-directory");
    p.write(
        "main.phos",
        r#"def!c answer() -> Int:
    extern "./answer.c"
    return c() -> Int { return get_answer(); }

def main():
    print(answer())
"#,
    );
    for (name, value) in [("demo.tools", 11), ("demo_tools", 22), ("demo.tools", 11)] {
        p.write("phos.toml", &format!("name = \"{name}\"\n"));
        p.write(
            "answer.c",
            &format!("int get_answer(void) {{\n    return {value};\n}}\n"),
        );
        for profile in ["dev", "prod"] {
            let out = p.invoke("run", &["main.phos", "-p", profile]);
            assert!(out.status.success(), "{out:?}");
            assert_eq!(
                String::from_utf8_lossy(&out.stdout),
                format!("{value}\n"),
                "{profile} {name}"
            );
        }
    }
}

#[test]
fn dev_c_archives_separate_packages_with_the_same_header_path() {
    let p = crate::cli_project::Project::new("gc-shared-header");
    p.write(
        "main.phos",
        r#"def!c answer() -> Int:
    extern "./answer.h"
    return c() -> Int { return ANSWER; }

def main():
    print(answer())
"#,
    );
    for (name, value) in [("demo.tools", 11), ("demo_tools", 22), ("demo.tools", 11)] {
        p.write("phos.toml", &format!("name = \"{name}\"\n"));
        p.write("answer.h", &format!("#define ANSWER {value}\n"));
        let out = p.invoke("run", &["main.phos", "-p", "dev"]);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(
            String::from_utf8_lossy(&out.stdout),
            format!("{value}\n"),
            "{name}"
        );
    }
}

#[test]
fn prod_c_archives_keep_the_original_package_identity() {
    let p = crate::cli_project::Project::new("gc-c-package");
    // Third case reuses the first source path and the second package name.
    for (name, dir, value) in [
        ("demo.tools", "a", 11),
        ("demo_tools", "b", 22),
        ("demo_tools", "a", 11),
    ] {
        p.write("phos.toml", &format!("name = \"{name}\"\n"));
        p.write(
            &format!("{dir}/answer.h"),
            &format!("#define ANSWER {value}\n"),
        );
        p.write(
            &format!("{dir}/answer.c"),
            "#include \"answer.h\"\nint get_answer(void) {\n    return ANSWER;\n}\n",
        );
        p.write(
            "main.phos",
            &format!(
                r#"def!c answer() -> Int:
    extern "./{dir}/answer.c"
    return c() -> Int {{ return get_answer(); }}

def main():
    print(answer())
"#
            ),
        );
        let out = p.invoke("run", &["main.phos", "-p", "prod"]);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(String::from_utf8_lossy(&out.stdout), format!("{value}\n"));
    }
    let dirs: Vec<_> = fs::read_dir(p.0.join("cache/caches/demo_tools/prod"))
        .unwrap()
        .map(|e| e.unwrap().path().join("main.phos/bundle/c"))
        .collect();
    assert_eq!(dirs.len(), 2);
    assert_eq!(
        dirs.iter()
            .flat_map(|d| fs::read_dir(d).unwrap())
            .filter(|e| e
                .as_ref()
                .unwrap()
                .path()
                .extension()
                .is_some_and(|ext| ext == "a"))
            .count(),
        3
    );
    let wipe = p.invoke("cache clean", &["--all"]);
    assert!(wipe.status.success(), "{wipe:?}");
    for dir in dirs {
        assert!(fs::read_dir(dir).unwrap().next().is_none());
    }
}

#[test]
fn driver_tracks_cold_and_warm_builds() {
    let c = Cache::new("driver");
    let project = crate::fixture_root().join("examples/interop/main.phos");
    let index = c.0.join("cache").join(".phos-gc-v1");
    let stamp = index.join("last-success");
    let invalid = c
        .cli()
        .env("PHOS_CACHE_TTL", "")
        .arg("check")
        .arg(&project)
        .output()
        .unwrap();
    assert!(!invalid.status.success());
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("PHOS_CACHE_TTL"));
    assert!(!stamp.exists());
    for (mode, prod) in [
        ("check", false),
        ("build", false),
        ("run", false),
        ("build", true),
    ] {
        let mut cmd = c.cli();
        cmd.arg(mode).arg(&project);
        if prod {
            cmd.args(["-p", "prod"]);
        }
        for _ in 0..2 {
            let out = cmd.output().unwrap();
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
            assert!(stamp.is_file());
        }
    }
    let entries = fs::read_dir(&index)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|s| s == "entry"))
        .map(|p| fs::read_to_string(p).unwrap())
        .collect::<Vec<_>>()
        .join("\n");
    for name in [
        "std/runtime/",
        "/main.phos/module/main/check-",
        "/main.phos/bin/",
        "/main.phos/bundle/interop-",
        ".a ",
    ] {
        assert!(entries.contains(name), "{name} missing in {entries}");
    }

    // Backdate only the dev binary, preserving its recorded file identity.
    let slot = fs::read_dir(&index)
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|path| {
            fs::read_to_string(path)
                .unwrap()
                .contains("/main.phos/bin/")
        })
        .unwrap();
    let data = fs::read_to_string(&slot).unwrap();
    let fields: Vec<_> = data.split(' ').collect();
    let old = fields[2].parse::<u64>().unwrap() - 8 * 86400;
    let binary = c.0.join("cache").join(fields[5]);
    let record = format!(
        "phos-v1 {old} {old} {} {} {}",
        fields[3], fields[4], fields[5]
    );
    let record = format!("{record} {}", phos::cache::hash_hex(&[record.as_bytes()]));
    fs::write(&slot, &record).unwrap();
    assert!(c.cli().args(["cache", "clean"]).status().unwrap().success());
    assert!(binary.exists(), "default is 30d");
    assert!(
        c.cli()
            .arg("build")
            .arg(&project)
            .output()
            .unwrap()
            .status
            .success()
    );
    let refreshed = fs::read_to_string(&slot).unwrap();
    assert_ne!(refreshed, record);
    assert_eq!(refreshed.split(' ').nth(1).unwrap(), old.to_string());
    fs::write(&slot, &record).unwrap();
    assert!(
        c.cli()
            .args(["cache", "clean", "0"])
            .status()
            .unwrap()
            .success()
    );
    assert!(binary.exists());
    assert!(
        c.cli()
            .args(["cache", "clean"])
            .env("PHOS_CACHE_TTL", "7d")
            .status()
            .unwrap()
            .success()
    );
    assert!(!binary.exists() && !slot.exists());
}

#[test]
fn all_clears_a_warm_cache_even_when_automatic_gc_is_disabled() {
    let c = Cache::new("wipe");
    let project = crate::fixture_root().join("examples/interop/main.phos");
    for args in [
        vec!["check"],
        vec!["check", "-p", "prod"],
        vec!["build"],
        vec!["build", "-p", "prod"],
        vec!["build", "-p", "staging"],
    ] {
        let out = c
            .cli()
            .args(args)
            .arg(&project)
            .env_remove("PHOS_STDLIB")
            .env("PHOS_CACHE_TTL", "0")
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
    }
    let index = c.0.join("cache").join(".phos-gc-v1");
    let count = || {
        fs::read_dir(&index)
            .unwrap()
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|s| s == "entry"))
            .count()
    };
    let before = count();
    assert!(before > 0);
    for args in [
        ["cache", "clean", "--all", "7d"],
        ["cache", "clean", "0", "--all"],
        ["cache", "clean", "--all", "--all"],
    ] {
        assert!(!c.cli().args(args).output().unwrap().status.success());
        assert_eq!(count(), before);
    }
    let original = crate::cache_tree(&c.0.join("cache/caches/interop/dev")).join("main.phos");
    let note = original.join("keep.txt");
    fs::write(&note, "mine").unwrap();
    // A copy may have the exact layout, names and contents of a real module.
    let mut copies = Vec::new();
    for folder in ["functions/main", "module/main/c"] {
        let old_len = copies.len();
        for entry in fs::read_dir(original.join(folder)).unwrap().flatten() {
            let name = entry.file_name();
            if folder.ends_with("/c") && !name.to_string_lossy().starts_with("main-") {
                continue;
            }
            let bytes = fs::read(entry.path()).unwrap();
            for dest in ["backup.phos", "nested/main.phos", "unrelated"] {
                let dir = original.parent().unwrap().join(dest).join(folder);
                fs::create_dir_all(&dir).unwrap();
                let file = dir.join(&name);
                fs::write(&file, &bytes).unwrap();
                copies.push((file, bytes.clone()));
            }
        }
        assert!(copies.len() > old_len, "missing {folder} fixture");
    }
    let wipe = || {
        c.cli()
            .args(["cache", "clean", "--all"])
            .env_remove("PHOS_STDLIB")
            .env("PHOS_CACHE_TTL", "0")
            .output()
            .unwrap()
    };
    let out = wipe();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(count(), 0);
    assert_eq!(fs::read_to_string(&note).unwrap(), "mine");
    fn remaining(dir: &std::path::Path) -> Vec<PathBuf> {
        let mut files = vec![];
        for entry in fs::read_dir(dir).unwrap().flatten() {
            if entry.file_type().unwrap().is_dir() {
                files.extend(remaining(&entry.path()));
            } else {
                files.push(entry.path());
            }
        }
        files
    }
    for (path, contents) in &copies {
        assert_eq!(
            fs::read(path).as_deref().ok(),
            Some(contents.as_slice()),
            "{path:?}"
        );
    }
    for dir in ["std", "stdlib", "caches"] {
        let mut files = remaining(&c.0.join("cache").join(dir));
        files.retain(|p| p != &note && !copies.iter().any(|(copy, _)| p == copy));
        assert!(files.is_empty(), "{files:?}");
    }
    let again = wipe();
    assert!(again.status.success());
    assert_eq!(
        String::from_utf8_lossy(&again.stdout),
        "Phos-GC: 0 Dateien entfernt\n"
    );
    assert!(
        c.cli()
            .arg("check")
            .arg(&project)
            .env_remove("PHOS_STDLIB")
            .output()
            .unwrap()
            .status
            .success()
    );
    assert!(count() > 0);
}
