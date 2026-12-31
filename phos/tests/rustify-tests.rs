use crate::cli_project::Project;
use std::{fs, process::Command};

#[test]
fn rustify_local_library_builds_in_independent_cargo_consumer() {
    let project = Project::new("rustify-consumer");
    project.write(
        "main.phos",
        "from .helper import combine, Point\ndef total(value Int) -> Int:\n    return combine(Point(posx=value, posy=1))\ndef label() -> Str:\n    return \"file!\"\n",
    );
    project.write(
        "helper.phos",
        "type Point all:\n    posx Int\n    posy Int\ndef combine(point Point) -> Int:\n    return point.posx + point.posy\n",
    );
    let out = project.invoke("rustify", &["main.phos", "-o", "exported"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let root = project.0.join("exported");
    assert!(root.join("PHOS-LICENSE").is_file());
    assert!(root.join("deps/phos_runtime/LICENSE").is_file());
    assert!(root.join("src/lib.rs").is_file());
    let manifest = fs::read_to_string(root.join("Cargo.toml")).unwrap();
    assert!(manifest.contains("publish = false"));
    assert!(!manifest.contains(project.0.to_str().unwrap()));
    // Cargo needs only the export; neither the original sources nor compiler cache.
    fs::remove_file(project.0.join("main.phos")).unwrap();
    fs::remove_file(project.0.join("helper.phos")).unwrap();
    fs::remove_dir_all(project.0.join("cache")).unwrap();
    project.write(
        "consumer/Cargo.toml",
        "[package]\nname = \"consumer\"\nversion = \"0.0.0\"\nedition = \"2024\"\n[workspace]\n[dependencies]\nlib = { package = \"phos_export_meinproj\", path = \"../exported\" }\n",
    );
    project.write(
        "consumer/src/main.rs",
        r#"fn main() {
    if std::env::args().nth(1).as_deref() == Some("overflow") {
        let _ = lib::total(i64::MAX);
        unreachable!("fatal runtime arithmetic should exit");
    }
    assert_eq!(lib::total(41), 42);
    assert_eq!(lib::label(), "file!");
}"#,
    );
    for release in [false, true] {
        let run = |fail: bool| {
            let mut cargo = Command::new(env!("CARGO"));
            cargo
                .current_dir(project.0.join("consumer"))
                .env("PHOS_HOME", project.0.join("not-available"))
                .env_remove("PHOS_STDLIB")
                .args(["run", "--offline", "--quiet", "--target-dir"])
                .arg(project.0.join("consumer-target"));
            if release {
                cargo.arg("--release");
            }
            if fail {
                cargo.args(["--", "overflow"]);
            }
            cargo.output().unwrap()
        };
        let out = run(false);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let out = run(true);
        assert_eq!(out.status.code(), Some(1));
        assert!(String::from_utf8_lossy(&out.stderr).contains("Ganzzahl-Überlauf"));
    }
}

#[test]
fn rustify_rejects_unsupported_inputs_without_output() {
    let project = Project::new("rustify-reject");
    project.write("exe.phos", "def main():\n    print(42)\n");
    project.write("valid.phos", "def value() -> Int:\n    return 42\n");
    project.write("bad.phos", "def value() -> Int:\n    return \"wrong\"\n");
    project.write(
        "native.phos",
        "def!rs native_value(value Int) -> Int:\n    return rs(value) -> Int { value }\n",
    );
    project.write("asset.txt", "example");
    project.write("embed.phos", "def embedded() -> List[U8]:\n    data List[U8] := @embed(\"asset.txt\")\n    return data\n");
    project.write("missing-embed.phos", "def embedded() -> List[U8]:\n    data List[U8] := @embed(\"missing.bin\")\n    return data\n");
    // Normal compiler use of a local asset remains available.
    let normal = project.invoke("check", &["embed.phos"]);
    assert!(
        normal.status.success(),
        "{}",
        String::from_utf8_lossy(&normal.stderr)
    );
    for (target, needle) in [
        ("exe.phos", "Bibliothek"),
        ("native.phos", "Native Funktionen"),
        ("embed.phos", "@embed wird beim Rust-Export"),
        ("missing-embed.phos", "@embed wird beim Rust-Export"),
        ("bad.phos", "Int"),
    ] {
        let out = project.invoke("rustify", &[target, "-o", "new"]);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success(), "{target}");
        assert!(stderr.contains(needle), "{target}: {stderr}");
        assert!(!project.0.join("new").exists());
    }
    project.write("existing/keep", "sentinel");
    let out = project.invoke("rustify", &["valid.phos", "-o", "existing"]);
    assert!(!out.status.success());
    assert_eq!(
        fs::read_to_string(project.0.join("existing/keep")).unwrap(),
        "sentinel"
    );
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(project.0.join("missing"), project.0.join("alias")).unwrap();
        let out = project.invoke("rustify", &["valid.phos", "-o", "alias"]);
        assert!(!out.status.success());
        assert!(
            fs::symlink_metadata(project.0.join("alias"))
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert!(!project.0.join("missing").exists());
    }
    project.write(
        "phos.toml",
        "name = \"meinproj\"\n[deps]\nother = { path = \"missing\" }\n",
    );
    let out = project.invoke("rustify", &["valid.phos", "-o", "new"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("Paket-Abhängigkeiten"));
    assert!(!project.0.join("new").exists());
}

#[cfg(unix)]
#[test]
fn rustify_checks_local_source_boundaries_before_reading_entry_graph_and_template_sources() {
    use std::os::unix::fs::symlink;
    let project = Project::new("rustify-source-boundary");
    project.write("nested/phos.toml", "name = \"nested\"\n");
    project.write("nested/pkg/placeholder", "");
    // These are synthetic sibling fixture files, not personal or system data.
    // An invalid UTF-8 input distinguishes an attempted read from a policy rejection.
    fs::write(project.0.join("outside-invalid.phos"), [0xffu8]).unwrap();
    project.write(
        "outside-template.phos",
        "templ make_value:\n    __output__(__body__.eval())\n",
    );
    symlink(
        project.0.join("outside-invalid.phos"),
        project.0.join("nested/entry.phos"),
    )
    .unwrap();
    symlink(
        project.0.join("outside-invalid.phos"),
        project.0.join("nested/pkg/ordinary.phos"),
    )
    .unwrap();
    symlink(
        project.0.join("outside-invalid.phos"),
        project.0.join("nested/unreadable.phos"),
    )
    .unwrap();
    symlink(
        project.0.join("outside-template.phos"),
        project.0.join("nested/helper.phos"),
    )
    .unwrap();
    project.write(
        "nested/ordinary.phos",
        "from .pkg:ordinary import value\ndef f() -> Int:\n    return value()\n",
    );
    project.write(
        "nested/template-read.phos",
        "from .unreadable import value\ndef f() -> Int:\n    return value()\n",
    );
    project.write("nested/template-only.phos", "from .helper import make_value\ndef f() -> Int:\n    number := @make_value: 42\n    return number\n");
    for path in [
        "nested/entry.phos",
        "nested/ordinary.phos",
        "nested/template-read.phos",
        "nested/template-only.phos",
    ] {
        let out = project.invoke("rustify", &[path, "-o", "rejected"]);
        assert!(!out.status.success(), "{path}");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains("Quelldateien unterhalb des Projekts"),
            "{path}: {stderr}"
        );
        assert!(!stderr.contains("UTF-8"), "{path}: {stderr}");
        assert!(!project.0.join("rejected").exists());
    }
}

#[cfg(unix)]
#[test]
fn rustify_named_module_does_not_follow_symlink_into_another_project() {
    use std::os::unix::fs::symlink;
    let project = Project::new("rustify-named-boundary");
    project.write("inside/phos.toml", "name = \"inside\"\n");
    project.write("inside/valid.phos", "def value() -> Int:\n    return 12\n");
    // This other project is a synthetic sibling with its own valid manifest.
    project.write("outside/phos.toml", "name = \"outside\"\n");
    project.write(
        "outside/target.phos",
        "def value() -> Int:\n    return 99\n",
    );
    symlink(
        project.0.join("outside/target.phos"),
        project.0.join("inside/linked.phos"),
    )
    .unwrap();
    let invoke = |target: &str, dest: &str| {
        Command::new(env!("CARGO_BIN_EXE_phos"))
            .current_dir(project.0.join("inside"))
            .env("PHOS_HOME", project.0.join("isolated-home"))
            .args(["rustify", target, "-o", dest])
            .output()
            .unwrap()
    };
    let reject = || {
        let out = invoke("inside:linked", "rejected");
        assert!(!out.status.success());
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains("Quelldateien unterhalb des Projekts"),
            "{stderr}"
        );
        assert!(!stderr.contains("UTF-8"), "{stderr}");
        assert!(!project.0.join("inside/rejected").exists());
    };
    reject();
    // Invalid bytes in the secondary manifest and source must not alter the
    // rejection, which happens before either of those files is opened.
    fs::write(project.0.join("outside/phos.toml"), [0xffu8]).unwrap();
    fs::write(project.0.join("outside/target.phos"), [0xffu8]).unwrap();
    reject();
    let out = invoke("inside:valid", "exported");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(project.0.join("inside/exported/src/lib.rs").is_file());
}

#[cfg(unix)]
#[test]
fn rustify_rejects_symlinked_manifest_before_reading_other_project() {
    use std::os::unix::fs::symlink;
    let project = Project::new("rustify-manifest-boundary");
    project.write("inside/valid.phos", "def value() -> Int:\n    return 12\n");
    project.write("outside/phos.toml", "name = \"outside\"\n");
    symlink(
        project.0.join("outside/phos.toml"),
        project.0.join("inside/phos.toml"),
    )
    .unwrap();
    let reject = || {
        for (dir, target) in [
            (project.0.clone(), "inside/valid.phos"),
            (project.0.join("inside"), "inside:valid"),
        ] {
            let out = Command::new(env!("CARGO_BIN_EXE_phos"))
                .current_dir(dir)
                .env("PHOS_HOME", project.0.join("isolated-home"))
                .args(["rustify", target, "-o", "rejected"])
                .output()
                .unwrap();
            assert!(!out.status.success());
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert!(
                stderr.contains("Export-Manifest") && stderr.contains("ohne Symlink"),
                "{stderr}"
            );
            assert!(!stderr.contains("UTF-8"), "{stderr}");
        }
        assert!(!project.0.join("rejected").exists());
        assert!(!project.0.join("inside/rejected").exists());
    };
    reject();
    fs::write(project.0.join("outside/phos.toml"), [0xffu8]).unwrap();
    reject();
}

#[test]
fn rustify_help_is_available_through_the_command_registry() {
    let project = Project::new("rustify-help");
    for (cmd, args) in [("rustify", vec!["--help"]), ("skill", vec!["rustify"])] {
        let out = project.invoke(cmd, &args);
        assert!(out.status.success());
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(stdout.contains("phos rustify"));
        assert!(stdout.contains("Rust-API"));
    }
    let help = project.invoke("--help", &[]);
    assert!(help.status.success());
    assert!(String::from_utf8_lossy(&help.stdout).contains("phos rustify"));
}
