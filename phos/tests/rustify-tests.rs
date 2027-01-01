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

#[test]
fn rustify_inventory_matches_resolved_local_graph_and_is_relocatable() {
    let first = Project::new("rustify-inventory-first");
    let relocated = Project::new("rustify-inventory-relocated");
    const LIBRARY: &str = "import .nested:middle as bridge\nfrom .helper import add as sum_up\ndef total(value Int) -> Int:\n    return bridge:next(value) + sum_up(1)\n";
    const HELPER: &str = "def add(value Int) -> Int:\n    return value + 1\n";
    const MIDDLE: &str =
        "from ..helper import add\ndef next(value Int) -> Int:\n    return add(value)\n";
    for project in [&first, &relocated] {
        project.write("src/library.phos", LIBRARY);
        project.write("src/helper.phos", HELPER);
        project.write("src/nested/middle.phos", MIDDLE);
        project.write("unreferenced.phos", "def broken(\n");
        let out = project.invoke("rustify", &["src/library.phos", "-o", "exported"]);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let warm = first.invoke("rustify", &["src/library.phos", "-o", "warm"]);
    assert!(
        warm.status.success(),
        "{}",
        String::from_utf8_lossy(&warm.stderr)
    );
    let path = "exported/phos-export.json";
    let raw = fs::read_to_string(first.0.join(path)).unwrap();
    assert_eq!(raw, fs::read_to_string(relocated.0.join(path)).unwrap());
    assert_eq!(
        raw,
        fs::read_to_string(first.0.join("warm/phos-export.json")).unwrap()
    );
    assert!(!raw.contains(first.0.to_str().unwrap()));
    assert!(!raw.contains(relocated.0.to_str().unwrap()));
    assert!(!raw.contains("unreferenced.phos"));
    assert!(!first.0.join("exported/.Cargo.toml.pending").exists());
    let inventory = phos::json_mini::parse_json(&raw).unwrap();
    let modules = inventory.get("inline_modules").unwrap().as_array().unwrap();
    assert_eq!(modules.len(), 3);
    let expected = [
        ("src/helper.phos", HELPER),
        ("src/library.phos", LIBRARY),
        ("src/nested/middle.phos", MIDDLE),
    ];
    let ids: std::collections::BTreeMap<_, _> = modules
        .iter()
        .map(|module| {
            let source = module.get("source").unwrap().as_str().unwrap();
            let id = module.get("id").unwrap().as_str().unwrap();
            let text = expected.iter().find(|(path, _)| path == &source).unwrap().1;
            assert_eq!(
                module.get("source_fingerprint").unwrap().as_str(),
                Some(phos::cache::hash_hex(&[text.as_bytes()]).as_str())
            );
            (source, id)
        })
        .collect();
    assert_eq!(
        inventory.get("entry_module").unwrap().as_str(),
        Some(ids["src/library.phos"])
    );
    let edges: Vec<_> = inventory
        .get("imports")
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .map(|edge| {
            assert_eq!(
                edge.get("target_kind").unwrap().as_str(),
                Some("inline_module")
            );
            let span = edge.get("span").unwrap();
            assert!(span.get("column_start").unwrap().as_u64().unwrap() >= 1);
            assert!(
                span.get("column_end").unwrap().as_u64().unwrap()
                    > span.get("column_start").unwrap().as_u64().unwrap()
            );
            (
                edge.get("from").unwrap().as_str().unwrap(),
                edge.get("kind").unwrap().as_str().unwrap(),
                edge.get("target").unwrap().as_str().unwrap(),
                span.get("line").unwrap().as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        edges,
        [
            (
                ids["src/library.phos"],
                "import",
                ids["src/nested/middle.phos"],
                1
            ),
            (ids["src/library.phos"], "from", ids["src/helper.phos"], 2),
            (
                ids["src/nested/middle.phos"],
                "from",
                ids["src/helper.phos"],
                1
            ),
        ]
    );
    let packages = inventory.get("cargo_packages").unwrap().as_array().unwrap();
    assert_eq!(packages.len(), 2);
    assert_eq!(
        packages[0].get("name").unwrap().as_str(),
        Some("phos_export_meinproj")
    );
    let deps = packages[0].get("dependencies").unwrap().as_array().unwrap();
    assert_eq!(deps.len(), 1);
    assert_eq!(deps[0].as_str(), Some("phos_runtime"));
    assert_eq!(
        packages[1].get("name").unwrap().as_str(),
        Some("phos_runtime")
    );
    assert!(
        packages[1]
            .get("dependencies")
            .unwrap()
            .as_array()
            .unwrap()
            .is_empty()
    );
    let runtime_source = fs::read(first.0.join("exported/deps/phos_runtime/src/lib.rs")).unwrap();
    assert_eq!(
        packages[1].get("source_fingerprint").unwrap().as_str(),
        Some(phos::cache::hash_hex(&[&runtime_source]).as_str())
    );
    let generated = fs::read(first.0.join("exported/src/lib.rs")).unwrap();
    assert_eq!(
        inventory
            .get("generated_rust_fingerprint")
            .unwrap()
            .as_str(),
        Some(phos::cache::hash_hex(&[&generated]).as_str())
    );

    // Validate the actual Cargo package graph as well as the inventory.
    let metadata = Command::new(env!("CARGO"))
        .current_dir(first.0.join("exported"))
        .args(["metadata", "--offline", "--format-version", "1"])
        .output()
        .unwrap();
    assert!(
        metadata.status.success(),
        "{}",
        String::from_utf8_lossy(&metadata.stderr)
    );
    let metadata =
        phos::json_mini::parse_json(std::str::from_utf8(&metadata.stdout).unwrap()).unwrap();
    let names = metadata
        .get("packages")
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .map(|package| package.get("name").unwrap().as_str().unwrap())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(
        names,
        std::collections::BTreeSet::from(["phos_export_meinproj", "phos_runtime"])
    );

    fs::remove_dir_all(first.0.join("src")).unwrap();
    first.write("consumer/Cargo.toml", "[package]\nname = \"consumer\"\nversion = \"0.0.0\"\nedition = \"2024\"\n[workspace]\n[dependencies]\nlib = { package = \"phos_export_meinproj\", path = \"../exported\" }\n");
    first.write(
        "consumer/src/main.rs",
        "fn main() { assert_eq!(lib::total(40), 43); }",
    );
    for release in [false, true] {
        let mut cargo = Command::new(env!("CARGO"));
        cargo
            .current_dir(first.0.join("consumer"))
            .env("PHOS_HOME", first.0.join("not-available"))
            .env_remove("PHOS_STDLIB")
            .args(["run", "--offline", "--quiet", "--target-dir"])
            .arg(first.0.join("consumer-target"));
        if release {
            cargo.arg("--release");
        }
        let out = cargo.output().unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[test]
fn rustify_direct_local_library_packages_keep_identity_and_attribution() {
    fn fixture(project: &Project) {
        project.write("app/phos.toml", "[package]\nname = \"app\"\n[deps]\nalpha = { path = \"../libraries/one\" }\nagain = { path = \"../libraries/one\" }\nbeta = { path = \"../libraries/two\" }\n");
        project.write("app/__init__.phos", "import \"alpha\" as alpha\nimport \"again\" as again\nimport \"beta\" as beta\ndef total() -> Int:\n    return alpha:read(again:make(20)) + beta:read(beta:make(2))\n");
        for (dir, increment) in [("one", 19), ("two", 1)] {
            project.write(
                &format!("libraries/{dir}/phos.toml"),
                "[package]\nname = \"shared\"\n",
            );
            project.write(
                &format!("libraries/{dir}/__init__.phos"),
                "from .helper include Value, make, read\n",
            );
            project.write(&format!("libraries/{dir}/helper.phos"), &format!("type Value all:\n    amount Int\ndef make(amount Int) -> Value:\n    return Value(amount=amount)\ndef read(value Value) -> Int:\n    return value.amount + {increment}\n"));
        }
        project.write("libraries/LICENSE", "Synthetic fixture license text\n");
        project.write("libraries/one/NOTICE", "Synthetic first package notice\n");
        project.write(
            "libraries/two/LICENSE",
            "Synthetic second package-specific license\n",
        );
    }
    let project = Project::new("rustify-direct-libraries");
    let relocated = Project::new("rustify-direct-libraries-relocated");
    for p in [&project, &relocated] {
        fixture(p);
        let denied = p.invoke("rustify", &["app/__init__.phos", "-o", "denied"]);
        assert!(!denied.status.success());
        assert!(!p.0.join("denied").exists());
        let exported = p.invoke(
            "rustify",
            &[
                "app/__init__.phos",
                "-o",
                "exported",
                "--local-library-root",
                "libraries",
            ],
        );
        assert!(
            exported.status.success(),
            "{}",
            String::from_utf8_lossy(&exported.stderr)
        );
    }
    let export = project.0.join("exported");
    for name in [
        "Cargo.toml",
        "src/lib.rs",
        "phos-export.json",
        "source-packages/export_dep_00_/LICENSE",
        "source-packages/export_dep_01_/LICENSE",
        "source-packages/export_dep_00_/source/helper.phos",
        "source-packages/export_dep_01_/source/helper.phos",
        "source-packages/export_dep_00_/package/NOTICE",
    ] {
        let local = fs::read(export.join(name)).unwrap();
        assert_eq!(
            local,
            fs::read(relocated.0.join("exported").join(name)).unwrap(),
            "{name}"
        );
    }
    let inventory = fs::read_to_string(export.join("phos-export.json")).unwrap();
    assert!(inventory.contains("\"schema\": 2"));
    assert!(inventory.contains("\"aliases\":[\"again\",\"alpha\"]"));
    assert!(inventory.contains("\"aliases\":[\"beta\"]"));
    assert!(!inventory.contains(project.0.to_str().unwrap()));
    assert_eq!(
        fs::read_to_string(export.join("source-packages/export_dep_00_/LICENSE")).unwrap(),
        "Synthetic fixture license text\n"
    );
    assert_eq!(
        fs::read_to_string(export.join("source-packages/export_dep_01_/LICENSE")).unwrap(),
        "Synthetic second package-specific license\n"
    );
    // Same-name types in distinct canonical source packages remain distinct.
    project.write("app/__init__.phos", "import \"alpha\" as alpha\nimport \"beta\" as beta\ndef total() -> Int:\n    return alpha:read(beta:make(20))\n");
    let mismatch = project.invoke(
        "rustify",
        &[
            "app/__init__.phos",
            "-o",
            "mismatched",
            "--local-library-root",
            "libraries",
        ],
    );
    assert!(
        !mismatch.status.success(),
        "distinct package type was accepted"
    );
    assert!(!project.0.join("mismatched").exists());
    fs::remove_dir_all(project.0.join("app")).unwrap();
    fs::remove_dir_all(project.0.join("libraries")).unwrap();
    project.write("consumer/Cargo.toml", "[package]\nname = \"consumer\"\nversion = \"0.0.0\"\nedition = \"2024\"\n[workspace]\n[dependencies]\nlib = { package = \"phos_export_app\", path = \"../exported\" }\n");
    project.write(
        "consumer/src/main.rs",
        "fn main() { assert_eq!(lib::total(), 42); }\n",
    );
    for release in [false, true] {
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
        let out = cargo.output().unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let metadata = Command::new(env!("CARGO"))
        .current_dir(project.0.join("consumer"))
        .args(["metadata", "--offline", "--format-version", "1"])
        .output()
        .unwrap();
    assert!(metadata.status.success());
    let metadata =
        phos::json_mini::parse_json(std::str::from_utf8(&metadata.stdout).unwrap()).unwrap();
    let names = metadata
        .get("packages")
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .map(|package| package.get("name").unwrap().as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(names.len(), 3);
    assert_eq!(
        names.iter().filter(|name| **name == "phos_runtime").count(),
        1
    );
    assert!(names.contains(&"phos_export_app"));
    assert!(names.contains(&"consumer"));
}

#[test]
fn rustify_rejects_unsupported_direct_library_inputs_before_output() {
    let project = Project::new("rustify-direct-library-rejections");
    project.write(
        "app/__init__.phos",
        "import \"other\" as other\ndef total() -> Int:\n    return other:value()\n",
    );
    project.write(
        "libraries/leaf/__init__.phos",
        "def value() -> Int:\n    return 42\n",
    );
    project.write("libraries/leaf/phos.toml", "name = \"leaf\"\n");
    project.write(
        "app/phos.toml",
        "name = \"app\"\n[deps]\nother = { path = \"../libraries/leaf\" }\n",
    );
    let invoke = || {
        project.invoke(
            "rustify",
            &[
                "app/__init__.phos",
                "-o",
                "exported",
                "--local-library-root",
                "libraries",
            ],
        )
    };
    let reject = |needle: &str| {
        let result = invoke();
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(!result.status.success(), "{needle}");
        assert!(stderr.contains(needle), "{stderr}");
        assert!(!project.0.join("exported").exists());
    };
    reject("LICENSE");
    project.write("libraries/LICENSE", "fixture license\n");
    project.write(
        "libraries/leaf/phos.toml",
        "name = \"leaf\"\n[deps]\nnext = { path = \".\" }\n",
    );
    reject("Zyklische Export-Paketabhängigkeit");
    project.write("libraries/leaf/phos.toml", "name = \"leaf\"\n");
    project.write("outside/phos.toml", "name = \"outside\"\n");
    project.write(
        "outside/__init__.phos",
        "def value() -> Int:\n    return 99\n",
    );
    project.write(
        "app/phos.toml",
        "name = \"app\"\n[deps]\nother = { path = \"../outside\" }\n",
    );
    reject("getrennten lokalen Bibliothekspaket");
    project.write(
        "app/phos.toml",
        "name = \"app\"\n[deps]\nother = \"example.invalid/repo#leaf@1.0.0\"\n",
    );
    reject("lokale path");
    project.write(
        "app/phos.toml",
        "name = \"app\"\n[deps]\nother = { path = \"../libraries/leaf\" }\n",
    );
    project.write(
        "libraries/leaf/__init__.phos",
        "def value() -> Int:\n    return @example()\n",
    );
    reject("Templates");
    project.write(
        "libraries/outside.phos",
        "def value() -> Int:\n    return 99\n",
    );
    project.write(
        "libraries/leaf/__init__.phos",
        "from ..outside import value\n",
    );
    reject("verlässt das Projektverzeichnis");
    project.write(
        "libraries/leaf/__init__.phos",
        "def value() -> Int:\n    return 42\n",
    );
    #[cfg(unix)]
    {
        project.write("outside/NOTICE", "synthetic unrelated notice\n");
        std::os::unix::fs::symlink(
            project.0.join("outside/NOTICE"),
            project.0.join("libraries/leaf/NOTICE"),
        )
        .unwrap();
        reject("unterhalb des Projekts");
        fs::remove_file(project.0.join("libraries/leaf/NOTICE")).unwrap();
        fs::remove_file(project.0.join("libraries/leaf/__init__.phos")).unwrap();
        std::os::unix::fs::symlink(
            project.0.join("outside/__init__.phos"),
            project.0.join("libraries/leaf/__init__.phos"),
        )
        .unwrap();
        reject("unterhalb des Projekts");
    }
}

#[test]
fn rustify_transitive_local_diamond_has_one_shared_source_type_and_runtime() {
    fn fixture(project: &Project) {
        project.write("app/phos.toml", "[package]\nname = \"app\"\n[deps]\nleft = { path = \"../libraries/a\" }\nright = { path = \"../libraries/b\" }\nunused = { path = \"../libraries/z\" }\n");
        project.write("app/__init__.phos", "import \"left\" as left\nimport \"right\" as right\ndef answer() -> Int:\n    return right:read(left:make_left(42))\n");
        for (dir, body) in [
            (
                "a",
                "from \"shared\" import Shared, make\ndef make_left(amount Int) -> Shared:\n    return make(amount)\n",
            ),
            (
                "b",
                "from \"shared\" import Shared\ndef read(value Shared) -> Int:\n    return value.amount\n",
            ),
        ] {
            project.write(
                &format!("libraries/{dir}/phos.toml"),
                "name = \"side\"\n[deps]\nshared = { path = \"../c\" }\n",
            );
            project.write(&format!("libraries/{dir}/__init__.phos"), body);
        }
        project.write(
            "libraries/c/phos.toml",
            "name = \"bridge\"\n[deps]\ndatum = { path = \"../d\" }\n",
        );
        project.write(
            "libraries/c/__init__.phos",
            "from \"datum\" import passed\ntype Shared all:\n    amount Int\ndef make(amount Int) -> Shared:\n    return Shared(amount=passed(amount))\n",
        );
        project.write("libraries/d/phos.toml", "name = \"datum\"\n");
        project.write(
            "libraries/d/__init__.phos",
            "def passed(amount Int) -> Int:\n    return amount\n",
        );
        project.write("libraries/z/phos.toml", "name = \"unused\"\n");
        // Valid declared leaf but not imported: this deliberately cannot be
        // exported as source. No source or license artifact may be emitted.
        project.write(
            "libraries/z/__init__.phos",
            "def!rs native_value() -> Int:\n    return rs() -> Int { 99 }\n",
        );
        project.write("libraries/LICENSE", "Synthetic library root license\n");
        project.write("libraries/d/LICENSE", "Synthetic datum package license\n");
    }
    let project = Project::new("rustify-transitive-diamond");
    let relocated = Project::new("rustify-transitive-diamond-relocated");
    for p in [&project, &relocated] {
        fixture(p);
        if p.0 == relocated.0 {
            p.write("app/phos.toml", "[package]\nname = \"app\"\n[deps]\nunused = { path = \"../libraries/z\" }\nright = { path = \"../libraries/b\" }\nleft = { path = \"../libraries/a\" }\n");
        }
        let out = p.invoke(
            "rustify",
            &[
                "app/__init__.phos",
                "-o",
                "exported",
                "--local-library-root",
                "libraries",
            ],
        );
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let export = project.0.join("exported");
    for name in [
        "Cargo.toml",
        "src/lib.rs",
        "phos-export.json",
        "source-packages/export_dep_00_/source/__init__.phos",
        "source-packages/export_dep_01_/source/__init__.phos",
        "source-packages/export_dep_02_/source/__init__.phos",
        "source-packages/export_dep_03_/source/__init__.phos",
        "source-packages/export_dep_03_/LICENSE",
    ] {
        assert_eq!(
            fs::read(export.join(name)).unwrap(),
            fs::read(relocated.0.join("exported").join(name)).unwrap(),
            "{name}"
        );
    }
    assert!(!export.join("source-packages/export_dep_04_").exists());
    assert_eq!(
        fs::read_to_string(export.join("source-packages/export_dep_03_/LICENSE")).unwrap(),
        "Synthetic datum package license\n"
    );
    let text = fs::read_to_string(export.join("phos-export.json")).unwrap();
    assert!(!text.contains(project.0.to_str().unwrap()));
    let inventory = phos::json_mini::parse_json(&text).unwrap();
    assert_eq!(inventory.get("schema").unwrap().as_u64(), Some(3));
    let packages = inventory
        .get("source_packages")
        .unwrap()
        .as_array()
        .unwrap();
    assert_eq!(packages.len(), 6);
    assert_eq!(packages[5].get("compiled").unwrap().as_bool(), Some(false));
    assert!(matches!(
        packages[5].get("license"),
        Some(phos::json_mini::JsonValue::Null)
    ));
    let edges = inventory
        .get("declared_package_edges")
        .unwrap()
        .as_array()
        .unwrap();
    let declared = edges
        .iter()
        .map(|edge| {
            (
                edge.get("from").unwrap().as_str().unwrap(),
                edge.get("alias").unwrap().as_str().unwrap(),
                edge.get("target").unwrap().as_str().unwrap(),
            )
        })
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(
        declared,
        std::collections::BTreeSet::from([
            ("root", "left", "export_dep_00_"),
            ("root", "right", "export_dep_01_"),
            ("root", "unused", "export_dep_04_"),
            ("export_dep_00_", "shared", "export_dep_02_"),
            ("export_dep_01_", "shared", "export_dep_02_"),
            ("export_dep_02_", "datum", "export_dep_03_"),
        ])
    );
    let modules = inventory.get("inline_modules").unwrap().as_array().unwrap();
    assert_eq!(modules.len(), 5);
    assert_eq!(
        modules
            .iter()
            .filter(|module| module.get("package").unwrap().as_str() == Some("export_dep_03_"))
            .count(),
        1
    );
    assert!(
        !modules
            .iter()
            .any(|module| module.get("package").unwrap().as_str() == Some("export_dep_04_"))
    );
    assert_eq!(
        inventory.get("imports").unwrap().as_array().unwrap().len(),
        5
    );
    fs::remove_dir_all(project.0.join("app")).unwrap();
    fs::remove_dir_all(project.0.join("libraries")).unwrap();
    project.write("consumer/Cargo.toml", "[package]\nname = \"consumer\"\nversion = \"0.0.0\"\nedition = \"2024\"\n[workspace]\n[dependencies]\nlib = { package = \"phos_export_app\", path = \"../exported\" }\n");
    project.write(
        "consumer/src/main.rs",
        "fn main() { assert_eq!(lib::answer(), 42); }\n",
    );
    for release in [false, true] {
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
        let out = cargo.output().unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let metadata = Command::new(env!("CARGO"))
        .current_dir(project.0.join("consumer"))
        .args(["metadata", "--offline", "--format-version", "1"])
        .output()
        .unwrap();
    assert!(metadata.status.success());
    let metadata =
        phos::json_mini::parse_json(std::str::from_utf8(&metadata.stdout).unwrap()).unwrap();
    let names = metadata
        .get("packages")
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .map(|package| package.get("name").unwrap().as_str().unwrap())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(
        names,
        std::collections::BTreeSet::from(["consumer", "phos_export_app", "phos_runtime"])
    );
}

#[test]
fn rustify_transitive_declared_graph_rejects_cycles_escape_and_nonlocal_sources() {
    let project = Project::new("rustify-transitive-graph-rejections");
    project.write(
        "app/phos.toml",
        "name = \"app\"\n[deps]\nfirst = { path = \"../libraries/a\" }\n",
    );
    // All declarations must be safe even when the root imports none of them.
    project.write("app/__init__.phos", "def answer() -> Int:\n    return 42\n");
    for dir in ["a", "b", "a/nested"] {
        project.write(&format!("libraries/{dir}/phos.toml"), "name = \"leaf\"\n");
        project.write(
            &format!("libraries/{dir}/__init__.phos"),
            "def value() -> Int:\n    return 99\n",
        );
    }
    project.write("libraries/LICENSE", "fixture license\n");
    let reject = |needle: &str| {
        let result = project.invoke(
            "rustify",
            &[
                "app/__init__.phos",
                "-o",
                "exported",
                "--local-library-root",
                "libraries",
            ],
        );
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(!result.status.success(), "{needle}");
        assert!(stderr.contains(needle), "{stderr}");
        assert!(!project.0.join("exported").exists());
    };
    project.write(
        "libraries/a/phos.toml",
        "name = \"a\"\n[deps]\nnext = { path = \"../b\" }\n",
    );
    project.write(
        "libraries/b/phos.toml",
        "name = \"b\"\n[deps]\nnext = { path = \"../a\" }\n",
    );
    reject("Zyklische Export-Paketabhängigkeit");
    project.write(
        "libraries/b/phos.toml",
        "name = \"b\"\n[deps]\nnext = { path = \"../../app\" }\n",
    );
    reject("getrennten lokalen Bibliothekspaket");
    project.write(
        "libraries/b/phos.toml",
        "name = \"b\"\n[deps]\nnext = \"example.invalid/repo#leaf@1.0.0\"\n",
    );
    reject("lokale path");
    project.write(
        "libraries/b/phos.toml",
        "name = \"b\"\n[deps]\nb = { path = \"../a\" }\n",
    );
    reject("Mehrdeutige");
    project.write(
        "libraries/a/phos.toml",
        "name = \"a\"\n[deps]\nnext = { path = \"nested\" }\n",
    );
    reject("Überlappende Export-Paketwurzeln");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(
            project.0.join("libraries/b"),
            project.0.join("libraries/linked"),
        )
        .unwrap();
        project.write(
            "libraries/a/phos.toml",
            "name = \"a\"\n[deps]\nnext = { path = \"../linked\" }\n",
        );
        reject("ohne Symlink");
    }
    for i in 0..33 {
        project.write(
            &format!("libraries/chain_{i}/__init__.phos"),
            "def value() -> Int:\n    return 1\n",
        );
        project.write(
            &format!("libraries/chain_{i}/phos.toml"),
            &format!(
                "name = \"leaf\"\n[deps]\nnext = {{ path = \"../chain_{}\" }}\n",
                i + 1
            ),
        );
    }
    project.write("libraries/chain_16/phos.toml", "name = \"leaf\"\n");
    project.write(
        "app/phos.toml",
        "name = \"app\"\n[deps]\nfirst = { path = \"../libraries/chain_0\" }\n",
    );
    reject("zu tief");
    project.write(
        "libraries/chain_16/phos.toml",
        "name = \"leaf\"\n[deps]\nnext = { path = \"../chain_17\" }\n",
    );
    project.write("libraries/chain_32/phos.toml", "name = \"leaf\"\n");
    reject("Zu viele lokale Export-Pakete");
    project.write(
        "app/phos.toml",
        &format!(
            "name = \"app\"\n[deps]\n{}",
            (0..17)
                .map(|i| format!("alias_{i} = {{ path = \"../libraries/a\" }}\n"))
                .collect::<String>()
        ),
    );
    reject("Zu viele Aliasnamen");
    project.write(
        "app/phos.toml",
        "name = \"app\"\n[deps]\nfirst = { path = \"../libraries/chain_0\" }\n",
    );
    for i in 0..8 {
        project.write(
            &format!("libraries/chain_{i}/phos.toml"),
            &format!(
                "name = \"leaf\"\n[deps]\n{}",
                (0..16)
                    .map(|alias| format!("alias_{alias} = {{ path = \"../chain_{}\" }}\n", i + 1))
                    .collect::<String>()
            ),
        );
    }
    project.write("libraries/chain_8/phos.toml", "name = \"leaf\"\n");
    reject("zu viele Export-Abhängigkeiten");
}

#[test]
fn rustify_transitive_aliases_are_owner_scoped_and_used_leaf_needs_license() {
    let project = Project::new("rustify-transitive-owner-alias");
    project.write("app/phos.toml", "name = \"app\"\n[deps]\nleft = { path = \"../libraries/a\" }\nright = { path = \"../libraries/b\" }\n");
    project.write("app/__init__.phos", "import \"left\" as left\nimport \"right\" as right\ndef answer() -> Int:\n    return left:read()*10 + right:read()\n");
    for (owner, target, value) in [("a", "x", 2), ("b", "y", 3)] {
        project.write(
            &format!("libraries/{owner}/phos.toml"),
            &format!("name = \"side\"\n[deps]\nleaf = {{ path = \"../{target}\" }}\n"),
        );
        project.write(
            &format!("libraries/{owner}/__init__.phos"),
            "import \"leaf\" as leaf\ndef read() -> Int:\n    return leaf:value()\n",
        );
        project.write(
            &format!("libraries/{owner}/LICENSE"),
            "Synthetic owner license\n",
        );
        project.write(
            &format!("libraries/{target}/phos.toml"),
            "name = \"value_pkg\"\n",
        );
        project.write(
            &format!("libraries/{target}/__init__.phos"),
            &format!("def value() -> Int:\n    return {value}\n"),
        );
    }
    // No library-root fallback: a reachable transitive leaf lacks LICENSE.
    project.write("libraries/x/LICENSE", "Synthetic first leaf license\n");
    let invoke = || {
        project.invoke(
            "rustify",
            &[
                "app/__init__.phos",
                "-o",
                "exported",
                "--local-library-root",
                "libraries",
            ],
        )
    };
    let denied = invoke();
    assert!(!denied.status.success());
    assert!(String::from_utf8_lossy(&denied.stderr).contains("benötigt lokale LICENSE"));
    assert!(!project.0.join("exported").exists());
    project.write("libraries/y/LICENSE", "Synthetic second leaf license\n");
    let exported = invoke();
    assert!(
        exported.status.success(),
        "{}",
        String::from_utf8_lossy(&exported.stderr)
    );
    let inventory = fs::read_to_string(project.0.join("exported/phos-export.json")).unwrap();
    let inventory = phos::json_mini::parse_json(&inventory).unwrap();
    let declared = inventory
        .get("declared_package_edges")
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .filter(|edge| edge.get("alias").unwrap().as_str() == Some("leaf"))
        .map(|edge| {
            (
                edge.get("from").unwrap().as_str().unwrap(),
                edge.get("target").unwrap().as_str().unwrap(),
            )
        })
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(
        declared,
        std::collections::BTreeSet::from([
            ("export_dep_00_", "export_dep_02_"),
            ("export_dep_01_", "export_dep_03_")
        ])
    );
    assert_eq!(
        fs::read_to_string(
            project
                .0
                .join("exported/source-packages/export_dep_02_/LICENSE")
        )
        .unwrap(),
        "Synthetic first leaf license\n"
    );
    assert_eq!(
        fs::read_to_string(
            project
                .0
                .join("exported/source-packages/export_dep_03_/LICENSE")
        )
        .unwrap(),
        "Synthetic second leaf license\n"
    );
    project.write("consumer/Cargo.toml", "[package]\nname = \"consumer\"\nversion = \"0.0.0\"\nedition = \"2024\"\n[workspace]\n[dependencies]\nlib = { package = \"phos_export_app\", path = \"../exported\" }\n");
    project.write(
        "consumer/src/main.rs",
        "fn main() { assert_eq!(lib::answer(), 23); }\n",
    );
    let out = Command::new(env!("CARGO"))
        .current_dir(project.0.join("consumer"))
        .args(["run", "--offline", "--quiet"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn rustify_resolves_contained_public_module_routes() {
    let project = Project::new("rustify-contained-routes");
    project.write("__init__.phos", "include .nested:helper as exposed\n");
    project.write("nested/helper.phos", "def value() -> Int:\n    return 42\n");
    project.write(
        "main.phos",
        "from .exposed import value\ndef answer() -> Int:\n    return value()\n",
    );
    let normal = project.invoke("check", &["main.phos"]);
    assert!(normal.status.success(), "{normal:?}");
    for (target, output) in [("main.phos", "exported"), ("meinproj:exposed", "direct")] {
        let out = project.invoke("rustify", &[target, "-o", output]);
        assert!(out.status.success(), "{out:?}");
        assert!(project.0.join(output).join("Cargo.toml").is_file());
    }
}

#[cfg(unix)]
#[test]
fn rustify_public_route_reads_are_limited_to_admitted_source_roots() {
    use std::os::unix::fs::symlink;

    let project = Project::new("rustify-public-route-boundary");
    let sibling = Project::new("rustify-public-route-synthetic-sibling");
    // Synthetic input only. Reject the package boundary before parsing or
    // reading an entry's public route; no real user data is involved.
    fs::write(sibling.0.join("__init__.phos"), [0xff]).unwrap();
    sibling.write("helper.phos", "def value() -> Int:\n    return 42\n");
    symlink(&sibling.0, project.0.join("linked")).unwrap();
    project.write("__init__.phos", "include .linked:helper as exposed\n");
    project.write(
        "main.phos",
        "from .exposed import value\ndef answer() -> Int:\n    return value()\n",
    );
    for (target, output) in [("main.phos", "exported"), ("meinproj:exposed", "direct")] {
        let out = project.invoke("rustify", &[target, "-o", output]);
        assert!(!out.status.success(), "{out:?}");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains("unterhalb des Projekts"), "{stderr}");
        assert!(!project.0.join(output).exists());
    }
}

#[test]
fn rustify_resolves_public_module_from_an_admitted_local_package() {
    let project = Project::new("rustify-local-public-package-route");
    project.write(
        "app/phos.toml",
        "[package]\nname = \"app\"\n[deps]\nother = { path = \"../libraries/provider\" }\n",
    );
    project.write(
        "app/__init__.phos",
        "from \"other\" import exposed as selected\ndef answer() -> Int:\n    return selected:value()\n",
    );
    project.write("libraries/provider/phos.toml", "name = \"provider\"\n");
    project.write(
        "libraries/provider/__init__.phos",
        "include .nested:helper as exposed\n",
    );
    project.write(
        "libraries/provider/nested/helper.phos",
        "def value() -> Int:\n    return 42\n",
    );
    project.write("libraries/LICENSE", "Synthetic test library license\n");
    let out = project.invoke(
        "rustify",
        &[
            "app/__init__.phos",
            "-o",
            "exported",
            "--local-library-root",
            "libraries",
        ],
    );
    assert!(out.status.success(), "{out:?}");
    assert!(project.0.join("exported/Cargo.toml").is_file());
}

#[test]
fn rustify_shared_library_package_can_be_the_selected_root() {
    let project = Project::new("rustify-shared-library-root");
    project.write(
        "app/phos.toml",
        "[package]\nname = \"app\"\n[deps]\nphos_libs = { path = \"../phos_libs\" }\n",
    );
    project.write(
        "app/__init__.phos",
        "import \"phos_libs\":helper\ndef answer() -> Int:\n    return helper:value()\n",
    );
    project.write("phos_libs/phos.toml", "[package]\nname = \"phos_libs\"\n");
    project.write("phos_libs/__init__.phos", "include .lib:helper\n");
    let helper = "def value() -> Int:\n    return 42\n";
    project.write("phos_libs/lib/helper.phos", helper);
    project.write("phos_libs/LICENSE", "Synthetic shared package license\n");
    for name in ["NOTICE", "NOTICE.txt", "COPYRIGHT"] {
        project.write(
            &format!("phos_libs/{name}"),
            &format!("Synthetic shared {name}\n"),
        );
    }
    let invoke = |root: &str, dest: &str| {
        Command::new(env!("CARGO_BIN_EXE_phos"))
            .current_dir(project.0.join("app"))
            .env("PHOS_HOME", project.0.join("isolated-home"))
            .env_remove("PHOS_STDLIB")
            .args([
                "rustify",
                "__init__.phos",
                "-o",
                dest,
                "--local-library-root",
                root,
            ])
            .output()
            .unwrap()
    };
    let rejected = invoke(".", "../rejected");
    assert!(!rejected.status.success());
    assert!(
        String::from_utf8_lossy(&rejected.stderr).contains("Bibliothekswurzel und Exportprojekt")
    );
    assert!(!project.0.join("rejected").exists());
    let out = invoke("../phos_libs", "../exported");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let exported = project.0.join("exported");
    let text = fs::read_to_string(exported.join("phos-export.json")).unwrap();
    assert!(!text.contains(project.0.to_str().unwrap()));
    let inventory = phos::json_mini::parse_json(&text).unwrap();
    assert_eq!(inventory.get("schema").unwrap().as_u64(), Some(2));
    let packages = inventory
        .get("source_packages")
        .unwrap()
        .as_array()
        .unwrap();
    assert_eq!(packages.len(), 2);
    let package = &packages[1];
    assert_eq!(package.get("id").unwrap().as_str(), Some("export_dep_00_"));
    assert_eq!(package.get("name").unwrap().as_str(), Some("phos_libs"));
    assert_eq!(package.get("compiled").unwrap().as_bool(), Some(true));
    assert_eq!(
        package.get("license").unwrap().as_str(),
        Some("source-packages/export_dep_00_/LICENSE")
    );
    let aliases = package.get("aliases").unwrap().as_array().unwrap();
    assert_eq!(aliases.len(), 1);
    assert_eq!(aliases[0].as_str(), Some("phos_libs"));
    let modules = inventory.get("inline_modules").unwrap().as_array().unwrap();
    assert!(modules.iter().any(|module| {
        module.get("package").and_then(|v| v.as_str()) == Some("export_dep_00_")
            && module.get("source").and_then(|v| v.as_str()) == Some("lib/helper.phos")
    }));
    let base = exported.join("source-packages/export_dep_00_");
    assert_eq!(
        fs::read_to_string(base.join("source/lib/helper.phos")).unwrap(),
        helper
    );
    assert_eq!(
        fs::read_to_string(base.join("LICENSE")).unwrap(),
        "Synthetic shared package license\n"
    );
    for name in ["NOTICE", "NOTICE.txt", "COPYRIGHT"] {
        assert_eq!(
            fs::read_to_string(base.join("library-root").join(name)).unwrap(),
            format!("Synthetic shared {name}\n")
        );
        assert!(!base.join("package").join(name).exists());
    }
    fs::remove_dir_all(project.0.join("app")).unwrap();
    fs::remove_dir_all(project.0.join("phos_libs")).unwrap();
    project.write(
        "consumer/Cargo.toml",
        "[package]\nname = \"consumer\"\nversion = \"0.0.0\"\nedition = \"2024\"\n[workspace]\n[dependencies]\nlib = { package = \"phos_export_app\", path = \"../exported\" }\n",
    );
    project.write(
        "consumer/src/main.rs",
        "fn main() { assert_eq!(lib::answer(), 42); }\n",
    );
    let out = Command::new(env!("CARGO"))
        .current_dir(project.0.join("consumer"))
        .env("PHOS_HOME", project.0.join("not-available"))
        .env_remove("PHOS_STDLIB")
        .args(["run", "--offline", "--quiet", "--target-dir"])
        .arg(project.0.join("consumer-target"))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn rustify_preserves_an_explicit_public_route_to_internal_implementation() {
    let project = Project::new("rustify-explicit-internal-public-route");
    project.write("__init__.phos", "include ._internal:helper as exposed\n");
    project.write(
        "_internal/helper.phos",
        "def value() -> Int:\n    return 42\n",
    );
    project.write(
        "main.phos",
        "from .exposed import value\ndef answer() -> Int:\n    return value()\n",
    );
    let normal = project.invoke("check", &["main.phos"]);
    assert!(normal.status.success(), "{normal:?}");
    for (target, output) in [("main.phos", "exported"), ("meinproj:exposed", "direct")] {
        let out = project.invoke("rustify", &[target, "-o", output]);
        assert!(out.status.success(), "{out:?}");
        assert!(project.0.join(output).join("Cargo.toml").is_file());
    }
}
