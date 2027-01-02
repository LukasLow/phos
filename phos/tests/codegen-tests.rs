use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use phos::driver::Driver;

use crate::fixture_root;

pub(super) fn unique_cache(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    fixture_root()
        .join("phos/target/test-work")
        .join(format!("test-{tag}-{nanos}"))
}

fn copy_dir_files(src: &Path, dst: &Path) {
    std::fs::create_dir_all(dst).unwrap();
    for entry in std::fs::read_dir(src).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        if path.is_file() {
            std::fs::copy(&path, dst.join(entry.file_name())).unwrap();
        }
    }
}

#[test]
fn hello_example_builds_and_runs_cleanly() {
    let cache = unique_cache("hello");
    let driver = Driver::with_cache_dir(cache.clone()).expect("driver");
    let path = fixture_root().join("examples/hello/main.phos");

    let (out, stats) = driver
        .run(&path, false)
        .expect("hello example must compile and run");
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("User: Lukas 70"), "stdout: {stdout}");
    assert!(stdout.contains("User: Lukas 110"), "stdout: {stdout}");
    assert!(
        stdout.contains("Gespeichert: Lukas Pro: true"),
        "stdout: {stdout}"
    );
    assert!(stdout.contains("Backup lebt noch: 70"), "stdout: {stdout}");
    assert!(stdout.contains("dark? true"), "stdout: {stdout}");
    assert!(stdout.contains("div ok: Ok(5)"), "stdout: {stdout}");
    assert_eq!(stats.package_name, "hello");
    assert!(stats.cache_bytes < 50 * 1024 * 1024);

    let _ = std::fs::remove_dir_all(&cache);
}

#[test]
fn multi_module_dev_and_prod_builds_work_with_generics_auto_ok_and_fallback() {
    let cache = unique_cache("multi");
    let driver = Driver::with_cache_dir(cache.clone()).expect("driver");
    let entry = fixture_root().join("examples/multi_pkg/main.phos");

    let (dev_out, dev_stats) = driver.run(&entry, false).expect("dev build must succeed");
    assert!(dev_out.status.success());
    let stdout = String::from_utf8_lossy(&dev_out.stdout);
    assert!(stdout.contains("Name: Lukas"), "stdout: {stdout}");
    assert!(stdout.contains("Boxed: 99"), "stdout: {stdout}");
    assert!(stdout.contains("Safe ok: 120"), "stdout: {stdout}");
    assert!(stdout.contains("Fallback: 7"), "stdout: {stdout}");
    assert!(stdout.contains("Summe: 130"), "stdout: {stdout}");
    assert_eq!(dev_stats.modules_total, 13);
    assert_eq!(dev_stats.mode, "dev");

    // Verify per-function head/body pfand files exist under namespace cache
    let pfand_dir = crate::cache_tree(&cache.join("caches/multi_pkg/dev"))
        .join("mod_05.phos/functions/compute");
    assert!(
        pfand_dir.exists(),
        "expected pfand dir: {}",
        pfand_dir.display()
    );
    let names: Vec<String> = std::fs::read_dir(&pfand_dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .collect();
    assert!(
        names.iter().any(|n| n.starts_with("compute.head.")),
        "expected compute.head.*.pfand in {names:?}"
    );
    assert!(
        names.iter().any(|n| n.starts_with("compute.body.")),
        "expected compute.body.*.pfand in {names:?}"
    );

    // Prod build: single-file bundle compiled with -C opt-level=3
    let (prod_out, prod_stats) = driver.run(&entry, true).expect("prod build must succeed");
    assert!(prod_out.status.success());
    assert_eq!(
        String::from_utf8_lossy(&prod_out.stdout),
        stdout,
        "prod output must match dev output"
    );
    assert_eq!(prod_stats.mode, "prod");

    let _ = std::fs::remove_dir_all(&cache);
}

#[test]
fn head_body_split_keeps_warm_cache_on_body_and_comment_edits() {
    let cache = unique_cache("warm");
    let temp_pkg = cache.join("tmp_pkg");
    copy_dir_files(&fixture_root().join("examples/multi_pkg"), &temp_pkg);

    let driver = Driver::with_cache_dir(cache.clone()).expect("driver");

    // 1. Cold check: all 13 modules checked
    let s1 = driver.check(&temp_pkg).expect("cold check");
    assert_eq!(s1.modules_compiled, 13);

    // 2. Comment-only edit in mod_05.phos: 0 modules rechecked!
    let mod05 = temp_pkg.join("mod_05.phos");
    let orig = std::fs::read_to_string(&mod05).unwrap();
    std::fs::write(&mod05, format!("# Neuer Kommentar\n{orig}")).unwrap();
    let s2 = driver.check(&temp_pkg).expect("comment-only check");
    assert_eq!(
        s2.modules_compiled, 0,
        "comment edit must be 100% cache hit"
    );

    // 3. Body-only edit in mod_05.phos (head signature unchanged!):
    //    ONLY mod_05 rechecked (1/13); main and all other 11 modules stay cached!
    let body_edited = orig.replace("step * 2", "step * 3");
    std::fs::write(&mod05, &body_edited).unwrap();
    let s3 = driver.check(&temp_pkg).expect("body-only check");
    assert_eq!(
        s3.modules_compiled, 1,
        "body edit should only recheck mod_05 (1/13), got {s3:?}"
    );
    assert_eq!(s3.modules_cached, 12);

    // 4. Dev build cold -> then body edit in mod_05 -> only 2/13 rebuilt (mod_05.rlib + main bin)!
    let _ = driver
        .build(&temp_pkg.join("main.phos"), false, None)
        .expect("cold dev build");
    let body_edited2 = orig.replace("step * 2", "step * 4");
    std::fs::write(&mod05, &body_edited2).unwrap();
    let (_, b_warm) = driver
        .build(&temp_pkg.join("main.phos"), false, None)
        .expect("warm dev build");
    assert_eq!(
        b_warm.modules_compiled, 2,
        "body edit in mod_05 should only rebuild mod_05 + main (2/13), got {b_warm:?}"
    );
    assert_eq!(b_warm.modules_cached, 11);

    let _ = std::fs::remove_dir_all(&cache);
}

#[test]
fn interop_def_rs_def_c_link_into_single_binary_dev_and_prod() {
    let cache = unique_cache("interop");
    let driver = Driver::with_cache_dir(cache.clone()).expect("driver");
    let entry = fixture_root().join("examples/interop/main.phos");

    // Dev build (.rlib + static .a from cc/ar + explicit -lm)
    let (dev_out, _stats) = driver.run(&entry, false).expect("interop dev must succeed");
    assert!(
        dev_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&dev_out.stderr)
    );
    let stdout = String::from_utf8_lossy(&dev_out.stdout);
    assert!(stdout.contains("reverse: sohP"), "stdout: {stdout}");
    assert!(stdout.contains("checksum(ABC): 198"), "stdout: {stdout}");
    assert!(stdout.contains("hypo(3,4): 5"), "stdout: {stdout}");
    assert!(stdout.contains("counter: 15"), "stdout: {stdout}");

    // Prod build (single-file -O3 + static .a + explicit -lm)
    let (prod_out, _pstats) = driver.run(&entry, true).expect("interop prod must succeed");
    assert!(prod_out.status.success());
    assert_eq!(String::from_utf8_lossy(&prod_out.stdout), stdout);

    let _ = std::fs::remove_dir_all(&cache);
}

#[test]
fn migrated_native_interop_links_only_the_imported_stdlib_package() {
    let p = crate::cli_project::Project::new("interop-stdlib");
    let example = fixture_root().join("examples/interop");
    for name in ["checksum.c", "text_helper.rs"] {
        std::fs::copy(example.join(name), p.0.join(name)).unwrap();
    }
    let source = std::fs::read_to_string(example.join("main.phos")).unwrap();
    let main = source.replace(
        "def main():",
        "def main():\n    print(math:clamp(150, 0, 100), math:fast_sum(10))",
    );
    p.write("main.phos", &format!("import math:numbers as math\n{main}"));
    p.write(
        "lib/math/numbers/__init__.phos",
        "from .operations include clamp, fast_sum\n",
    );
    p.write(
        "lib/math/numbers/operations.phos",
        r#"def!rs clamp(value Int, low Int, high Int) -> Int:
    return rs(value, low, high) -> Int { value.clamp(low, high) }

def fast_sum(count Int) -> Int:
    return count * (count + 1) // 2
"#,
    );
    p.write("lib/fs/file.phos", "broken");
    p.write("lib/sync/thread.phos", "broken");
    let mut previous = None;
    for profile in ["dev", "prod"] {
        let out = p.invoke_with_lib("run", &["main.phos", "-p", profile]);
        assert!(out.status.success(), "{out:?}");
        let stdout = String::from_utf8(out.stdout).unwrap();
        assert!(stdout.starts_with("100 55\n"), "{stdout}");
        assert!(
            stdout.contains("checksum(ABC): 198") && stdout.contains("reverse: sohP"),
            "{stdout}"
        );
        if let Some(first) = previous {
            assert_eq!(stdout, first);
        }
        previous = Some(stdout);
        let cache = p.0.join("cache/std/pkgs");
        assert!(cache.join("math__numbers").is_dir());
        assert!(!cache.join("fs__file").exists());
        assert!(!cache.join("sync__thread").exists());
    }
}

#[test]
fn cache_mirrors_sources_and_isolates_test_cases() {
    let p = crate::cli_project::Project::new("source-mirror");
    p.write(
        "nested/json.phos",
        r#"type Value all:
    number Int

def answer() -> Int:
    return 42

test "../a/b":
    assert answer() == 42

test "../a/b":
    assert true

test "Example":
    assert true

test "example":
    assert true
"#,
    );
    let run = |cmd, args: &[&str]| {
        let out = p.invoke(cmd, args);
        assert!(out.status.success(), "{out:?}");
    };
    run("build", &["nested/json.phos"]);
    let root = crate::cache_tree(&p.0.join("cache/caches/meinproj/dev"));
    let file = root.join("nested/json.phos");
    assert!(file.join("types/Value").is_dir());
    assert!(file.join("functions/answer").is_dir());
    assert!(!file.join("tests").exists());
    run("test", &["nested/json.phos"]);
    let cases: Vec<_> = std::fs::read_dir(file.join("tests"))
        .unwrap()
        .flatten()
        .collect();
    assert_eq!(cases.len(), 4);
    for case in &cases {
        assert_eq!(
            std::fs::read_dir(case.path().join("bin")).unwrap().count(),
            1
        );
    }
    run("cache clean", &["--all"]);
    for case in &cases {
        assert_eq!(
            std::fs::read_dir(case.path().join("bin")).unwrap().count(),
            0
        );
    }
    for folder in ["types/Value", "functions/answer"] {
        assert_eq!(std::fs::read_dir(file.join(folder)).unwrap().count(), 0);
    }
}

#[test]
fn cache_mirrors_api_and_imported_templates_at_their_sources() {
    let cache = unique_cache("mirror-contracts");
    let driver = Driver::with_cache_dir(cache.clone()).unwrap();
    let examples = fixture_root().join("examples");
    for (project, package, marker) in [
        ("api", "api_demo", "main.phos/api/double"),
        ("registry", "registry", "tools.phos/templates/route"),
    ] {
        driver
            .check(&examples.join(project).join("main.phos"))
            .unwrap();
        let tree = crate::cache_tree(&cache.join("caches").join(package).join("dev"));
        let files = std::fs::read_dir(tree.join(marker))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(files.len(), 1);
        assert!(
            files[0]
                .file_name()
                .to_string_lossy()
                .starts_with("content.body.")
        );
    }
    drop(driver);
    std::fs::remove_dir_all(cache).unwrap();
}

#[cfg(unix)]
#[test]
fn cache_mirror_rejects_redirected_source_directories() {
    let p = crate::cli_project::Project::new("mirror-link");
    p.write("main.phos", "def main():\n    print(42)\n");
    assert!(p.invoke("check", &["main.phos"]).status.success());
    let root = crate::cache_tree(&p.0.join("cache/caches/meinproj/dev"));
    let outside = p.0.join("outside");
    std::fs::create_dir(&outside).unwrap();
    std::os::unix::fs::symlink(&outside, root.join("other.phos")).unwrap();
    p.write("other.phos", "def number() -> Int:\n    return 42\n");
    let out = p.invoke("check", &["other.phos"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("Kein Cache-Ordner"));
    assert_eq!(std::fs::read_dir(outside).unwrap().count(), 0);
}
