use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use phos::driver::Driver;

use crate::fixture_root;

fn unique_cache(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    fixture_root()
        .join("phos/target/test-work")
        .join(format!("modtest-{tag}-{nanos}"))
}

#[test]
fn init_and_main_coexist_in_same_folder_and_support_head_body_caching() {
    let cache = unique_cache("coexist-cache");
    let proj = cache.join("proj");
    std::fs::create_dir_all(proj.join("sub/inner")).unwrap();

    std::fs::write(proj.join("phos.toml"), "[package]\nname = \"coexist\"\n").unwrap();
    std::fs::write(
        proj.join("sub/inner/calc.phos"),
        "def double(coord_x Int) -> Int:\n    return coord_x * 2\n",
    )
    .unwrap();
    std::fs::write(
        proj.join("sub/module.phos"),
        "from .inner:calc import double\n",
    )
    .unwrap();
    // `sub/main.phos` coexists with `sub/module.phos`!
    std::fs::write(
        proj.join("sub/main.phos"),
        "import \"coexist\":sub\n\ndef main():\n    print(\"sub-main:\", sub:double(21))\n",
    )
    .unwrap();
    std::fs::write(
        proj.join("main.phos"),
        "from \"coexist\":sub import double as twice\n\ndef main():\n    print(\"root-main:\", twice(15))\n",
    )
    .unwrap();

    let driver = Driver::with_cache_dir(cache.clone()).expect("driver");

    // 1. Running root project imports `sub/module.phos`; `sub/main.phos` does NOT interfere
    let (root_out, _) = driver
        .run(&proj.join("main.phos"), false)
        .expect("root dev run");
    assert!(root_out.status.success());
    assert!(
        String::from_utf8_lossy(&root_out.stdout).contains("root-main: 30"),
        "stdout: {}",
        String::from_utf8_lossy(&root_out.stdout)
    );

    // 2. Explicitly run the file alongside module.phos
    let phos_bin = env!("CARGO_BIN_EXE_phos");
    let sub_run = Command::new(phos_bin)
        .current_dir(proj.join("sub"))
        .env("PHOS_HOME", &cache)
        .args(["run", "./main.phos"])
        .output()
        .expect("phos run ./main.phos in sub");
    assert!(
        sub_run.status.success(),
        "sub run ./main.phos failed:\nstderr: {}",
        String::from_utf8_lossy(&sub_run.stderr)
    );
    assert!(
        String::from_utf8_lossy(&sub_run.stdout).contains("sub-main: 42"),
        "stdout: {}",
        String::from_utf8_lossy(&sub_run.stdout)
    );

    // 3. Head/Body-Split check across nested folder re-exports:
    let s1 = driver.check(&proj).expect("cold check");
    assert_eq!(s1.modules_compiled, 3); // calc, sub/module, main

    // Body-only edit in `sub/inner/calc.phos`: ONLY calc rechecked (1/3); module and main stay cached!
    std::fs::write(
        proj.join("sub/inner/calc.phos"),
        "def double(coord_x Int) -> Int:\n    return coord_x + coord_x\n",
    )
    .unwrap();
    let s2 = driver.check(&proj).expect("body-only check");
    assert_eq!(s2.modules_compiled, 1, "expected 1/3 rechecked, got {s2:?}");
    assert_eq!(s2.modules_cached, 2);

    // Head (signature) edit in `sub/inner/calc.phos`: propagates through `sub/module.phos` and catches mismatch in `main.phos`!
    std::fs::write(
        proj.join("sub/inner/calc.phos"),
        "def double(coord_x Int, coord_y Int) -> Int:\n    return coord_x + coord_y\n",
    )
    .unwrap();
    let err = driver
        .check(&proj)
        .expect_err("head edit in re-exported submodule must invalidate main.phos");
    let rendered = err.render();
    assert!(
        rendered.contains("main.phos"),
        "expected error mapped to main.phos, got:\n{rendered}"
    );

    let _ = std::fs::remove_dir_all(&cache);
}

#[test]
fn rejects_ambiguous_file_and_init_and_supports_legacy_namespace_fallback() {
    let cache = unique_cache("edge-cases");
    let driver = Driver::with_cache_dir(cache.clone()).expect("driver");

    // 1. Ambiguous `foo.phos` + `foo/module.phos`
    let amb = cache.join("amb");
    std::fs::create_dir_all(amb.join("foo")).unwrap();
    std::fs::write(amb.join("phos.toml"), "[package]\nname = \"amb\"\n").unwrap();
    std::fs::write(
        amb.join("foo.phos"),
        "def coord_x() -> Int:\n    return 1\n",
    )
    .unwrap();
    std::fs::write(
        amb.join("foo/module.phos"),
        "def coord_x() -> Int:\n    return 2\n",
    )
    .unwrap();
    std::fs::write(
        amb.join("main.phos"),
        "import .foo\ndef main():\n    print(foo:coord_x())\n",
    )
    .unwrap();
    let err = driver.check(&amb).expect_err("ambiguous module must fail");
    assert!(
        err.render().contains("Mehrdeutiger Modul-Import"),
        "got:\n{}",
        err.render()
    );

    // 2. Legacy namespace fallback
    let legacy = cache.join("legacy");
    std::fs::create_dir_all(&legacy).unwrap();
    std::fs::write(
        legacy.join("phos.toml"),
        "[package]\nnamespace = \"org/legacy_app\"\n",
    )
    .unwrap();
    std::fs::write(legacy.join("main.phos"), "def main():\n    print(\"ok\")\n").unwrap();
    let stats = driver
        .check(&legacy)
        .expect("legacy namespace fallback must work");
    assert_eq!(stats.package_name, "legacy_app");

    let _ = std::fs::remove_dir_all(&cache);
}

#[test]
fn folder_module_runs_through_project_and_file_entries() {
    let p = crate::cli_project::Project::new("folder-module-run");
    p.write("folder/module.phos", "from .value import answer\n");
    p.write("folder/value.phos", "def answer() -> Int:\n    return 42\n");
    p.write(
        "main.phos",
        "import .folder\n\ndef main():\n    print(folder:answer())\n",
    );
    p.write(
        "smoke.phos",
        "from \"meinproj\":folder import answer\n\ndef main():\n    print(answer())\n",
    );
    let check = p.invoke("check", &["."]);
    assert!(check.status.success(), "{check:?}");
    for profile in ["dev", "prod"] {
        for target in ["meinproj/main", "smoke.phos"] {
            let out = p.invoke("run", &[target, "-p", profile]);
            assert!(out.status.success(), "{out:?}");
            assert_eq!(out.stdout, b"42\n");
        }
    }
}
