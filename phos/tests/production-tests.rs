use super::cli_project::Project;
use std::{fs, process::Command};

const APP: &str = "import build\ndef main():\n    print(build:profile)\n";
const MANIFEST: &str = r#"name = "meinproj"
default_profile = "staging"

[prod.server]
main = "./server/__init__.phos"
output = "./release/server"

[prod.app]
main = "./main.phos"
"#;

fn project(tag: &str) -> Project {
    let p = Project::new(tag);
    p.write("phos.toml", MANIFEST);
    p.write("main.phos", APP);
    p.write(
        "server/__init__.phos",
        "import build\ndef main():\n    print(\"server\", build:profile)\n",
    );
    p
}

fn run_output(p: &Project, name: &str) -> Vec<u8> {
    let out = Command::new(p.0.join(name)).output().unwrap();
    assert!(out.status.success(), "{out:?}");
    out.stdout
}

#[test]
fn profiles_and_explicit_output_survive_cache_hits() {
    let p = project("profile-output");
    for (args, label, warm) in [
        (&["main.phos"][..], "staging", false),
        (&["-p", "dev", "main.phos"], "dev", false),
        (&["main.phos", "-p", "prod"], "prod", false),
        (&["meinproj:main", "-p", "staging"], "staging", true),
    ] {
        let out = p.invoke("build", args);
        assert!(out.status.success(), "{out:?}");
        let report = String::from_utf8(out.stdout).unwrap();
        assert!(report.contains(&format!("|{label}]")), "{report}");
        assert_eq!(report.contains("module: 0/"), warm);
        assert!(!p.0.join(".bin").exists() && !p.0.join(".dist").exists());
        assert_eq!(
            p.invoke("run", &["meinproj/main", "-p", label]).stdout,
            format!("{label}\n").as_bytes()
        );
    }
    for _ in 0..2 {
        let out = p.invoke("build", &["main.phos", "-o", "out/app", "-p", "staging"]);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(run_output(&p, "out/app"), b"staging\n");
        fs::remove_file(p.0.join("out/app")).unwrap();
    }
}

#[test]
fn prod_selects_only_named_program_then_restores_all_from_subdirectory() {
    let p = project("prod-select");
    let out = p.invoke("prod", &["server"]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(run_output(&p, "release/server"), b"server prod\n");
    assert!(!p.0.join(".dist/app").exists());
    for warm in [false, true] {
        let out = Command::new(env!("CARGO_BIN_EXE_phos"))
            .current_dir(p.0.join("server"))
            .env("PHOS_HOME", &p.0)
            .arg("prod")
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let report = String::from_utf8(out.stdout).unwrap();
        assert_eq!(
            report.matches("module: 0/").count(),
            if warm { 2 } else { 1 },
            "{report}"
        );
        assert_eq!(run_output(&p, "release/server"), b"server prod\n");
        assert_eq!(run_output(&p, ".dist/app"), b"prod\n");
        fs::remove_file(p.0.join(".dist/app")).unwrap();
        fs::remove_file(p.0.join("release/server")).unwrap();
    }
}

#[test]
fn rejects_unsafe_outputs_invalid_options_and_invalid_programs() {
    let p = project("prod-invalid");
    for (cmd, args) in [
        ("prod", &["missing"][..]),
        ("prod", &["app", "server"]),
        ("prod", &["-p", "dev"]),
        ("build", &["main.phos", "-o", "server/__init__.phos"]),
        ("build", &["main.phos", "-o", "phos.toml"]),
        ("build", &["main.phos", "-o"]),
        ("run", &["main.phos", "--prod"]),
        ("run", &["main.phos", "-p", "../oops"]),
        ("run", &["main.phos", "-p", "dev", "-p", "prod"]),
        ("run", &["main.phos", "-o", "a"]),
    ] {
        let out = p.invoke(cmd, args);
        assert!(
            !out.status.success() && !out.stderr.is_empty(),
            "{args:?} {out:?}"
        );
    }
    assert_eq!(fs::read_to_string(p.0.join("phos.toml")).unwrap(), MANIFEST);
    p.write("lib.phos", "def f():\n    print(1)\n");
    for (config, reason) in [
        ("", "[prod."),
        ("[prod.x]", "main"),
        ("[prod.x]\nmain='lib.phos'", "eigenes"),
        ("[prod.x]\nmain='missing.phos'", "missing.phos"),
        ("[prod.x]\nmain='lib.phos'\noutput='main.phos'", "Ausgabe"),
        (
            "[prod.x]\nmain='main.phos'\n[prod.y]\nmain='main.phos'\noutput='./.dist/x'",
            "dieselbe",
        ),
        ("[prod.x]\nmain='main.phos'\nmain='lib.phos'", "Doppeltes"),
        ("[prod.x]\nmain='main.phos'\n[prod.x]", "doppeltes"),
    ] {
        p.write("phos.toml", &format!("name='meinproj'\n{config}\n"));
        let out = p.invoke("prod", &[]);
        assert!(
            !out.status.success() && String::from_utf8_lossy(&out.stderr).contains(reason),
            "{config}: {out:?}"
        );
        assert_eq!(fs::read_to_string(p.0.join("main.phos")).unwrap(), APP);
    }
}

#[cfg(unix)]
#[test]
fn output_cannot_follow_a_link_to_source() {
    let p = project("prod-link");
    std::os::unix::fs::symlink("main.phos", p.0.join("binary")).unwrap();
    assert!(
        !p.invoke("build", &["main.phos", "-o", "binary"])
            .status
            .success()
    );
    assert_eq!(fs::read_to_string(p.0.join("main.phos")).unwrap(), APP);
}

#[test]
fn identical_code_stays_separate_across_incremental_profiles() {
    let p = project("profile-identity");
    p.write("main.phos", "def main():\n    print(7)\n");
    for command in ["build", "check"] {
        for (profile, warm) in [("staging", false), ("preview", false), ("staging", true)] {
            let out = p.invoke(command, &["main.phos", "-p", profile]);
            assert!(out.status.success(), "{out:?}");
            let report = String::from_utf8(out.stdout).unwrap();
            assert_eq!(report.contains("module: 0/"), warm, "{report}");
        }
    }
}

#[test]
fn package_default_can_be_overridden_and_prod_forces_its_profile() {
    let p = project("package-default");
    p.write("phos.toml", &format!("[package]\n{MANIFEST}"));
    let out = p.invoke("emit", &["main.phos"]);
    assert!(out.status.success(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stdout).contains("staging"));
    let out = p.invoke("emit", &["main.phos", "-p", "preview"]);
    assert!(out.status.success(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stdout).contains("preview"));
    assert!(p.invoke("prod", &["app"]).status.success());
    assert_eq!(run_output(&p, ".dist/app"), b"prod\n");
}

#[test]
fn parallel_prod_codegen_preserves_serial_module_order_and_output() {
    let p = Project::new("prod-module-order");
    let padding = "# independent module\n".repeat(1200);
    for (name, value) in [("alpha", 2), ("beta", 3), ("gamma", 5)] {
        p.write(
            &format!("{name}.phos"),
            &format!("{padding}def value() -> Int:\n    return {value}\n"),
        );
    }
    p.write("main.phos", "import .gamma .beta .alpha\ndef main():\n    print(gamma:value() + beta:value() + alpha:value())\n");
    let driver = phos::driver::Driver::with_cache_dir(p.0.join("cache")).unwrap();
    let entry = p.0.join("main.phos");
    let emit = || driver.emit_rust(&entry, true).unwrap();
    let parallel = emit();
    let capture = phos::timings::Capture::start(std::time::Instant::now());
    assert_eq!(parallel, emit());
    assert_eq!(capture.report().phases["codegen"].calls, 4);
    drop(capture);
    let output = driver.run(&entry, true).unwrap().0;
    assert!(output.status.success());
    assert_eq!(output.stdout, b"10\n");

    p.write(
        "beta.phos",
        &format!(
            "{padding}def!rs value() -> Int:\n    return rs() -> Int {{ missing_symbol() }}\n"
        ),
    );
    let error = driver.build(&entry, true, None).unwrap_err();
    assert!(matches!(error, phos::driver::CompileError::Backend { .. }));
    let report = error.render();
    assert!(report.contains("beta.phos:1202"), "{report}");
}
