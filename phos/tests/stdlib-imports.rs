use crate::cli_project::Project;

#[test]
fn transitive_std_imports_track_changes_and_reject_cycles() {
    let p = Project::new("stdlib-import-chain");
    p.write(
        "main.phos",
        "from outer:child import answer\n\ndef main():\n    print(answer())\n",
    );
    for name in ["outer/parent", "outer/child", "inner/base"] {
        p.write(
            &format!("lib/{name}/__init__.phos"),
            "from .value include answer\n",
        );
    }
    p.write("lib/outer/child/value.phos", "from outer:parent import answer as parent_answer\n\ndef answer() -> Int:\n    return parent_answer()\n");
    p.write(
        "lib/outer/parent/value.phos",
        "import inner:base\n\ndef answer() -> Int:\n    return base:answer()\n",
    );
    let run = |profile: &str| p.invoke_with_lib("run", &["main.phos", "-p", profile]);
    for answer in [41, 42] {
        p.write(
            "lib/inner/base/value.phos",
            &format!("def answer() -> Int:\n    return {answer}\n"),
        );
        for profile in ["dev", "prod"] {
            let out = run(profile);
            assert!(out.status.success(), "{out:?}");
            assert_eq!(String::from_utf8_lossy(&out.stdout), format!("{answer}\n"));
        }
    }
    p.write(
        "lib/inner/base/value.phos",
        "import outer:child\n\ndef answer() -> Int:\n    return 0\n",
    );
    let out = run("dev");
    assert!(
        !out.status.success() && String::from_utf8_lossy(&out.stderr).contains("Importzyklus"),
        "{out:?}"
    );
}

#[test]
fn namespaces_cannot_shadow_builtin_core() {
    let p = Project::new("stdlib-core-package");
    p.write(
        "main.phos",
        "import test:dependent\n\ndef main():\n    print(dependent:answer())\n",
    );
    p.write(
        "lib/test/dependent/__init__.phos",
        "from .value include answer\n",
    );
    let run = |profile: &str| p.invoke_with_lib("run", &["main.phos", "-p", profile]);
    // An override without a core package continues to accept the built-in
    // core marker; it must not try to build a nonexistent package.
    p.write(
        "lib/test/dependent/value.phos",
        "import core\n\ndef answer() -> Int:\n    return 40\n",
    );
    for profile in ["dev", "prod"] {
        let out = run(profile);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(String::from_utf8_lossy(&out.stdout), "40\n");
    }
    p.write("lib/core/__init__.phos", "from .value include number\n");
    p.write(
        "lib/core/value.phos",
        "def number() -> Int:\n    return 41\n",
    );
    let names = phos::stdlib_loader::available_std_packages(&p.0.join("lib"));
    assert!(!names.contains("core"));
    p.write(
        "lib/test/dependent/value.phos",
        "import core\n\ndef answer() -> Int:\n    return core:number()\n",
    );
    assert!(!run("dev").status.success());
}

#[test]
fn namespace_is_not_an_importable_module() {
    let p = Project::new("stdlib-planned-parent");
    p.write(
        "main.phos",
        "import outer:child\n\ndef main():\n    print(child:answer())\n",
    );
    p.write(
        "lib/outer/child/__init__.phos",
        "from .value include answer\n",
    );
    p.write(
        "lib/outer/child/value.phos",
        "def answer() -> Int:\n    return 42\n",
    );
    let packages = phos::stdlib_loader::available_std_packages(&p.0.join("lib"));
    assert!(packages.contains("outer__child"));
    assert!(!packages.contains("outer"));
    for profile in ["dev", "prod"] {
        let out = p.invoke_with_lib("run", &["main.phos", "-p", profile]);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(String::from_utf8_lossy(&out.stdout), "42\n");
    }
}

#[test]
fn namespace_without_an_entry_cannot_be_imported() {
    let p = Project::new("namespace-only");
    p.write(
        "lib/web/http/__init__.phos",
        "def answer() -> Int:\n    return 42\n",
    );
    p.write(
        "main.phos",
        "import web\ndef main():\n    print(web:answer())\n",
    );
    for command in ["check", "mod graph"] {
        let out = p.invoke_with_lib(command, &["main.phos"]);
        assert!(
            !out.status.success() && String::from_utf8_lossy(&out.stderr).contains("web"),
            "{out:?}"
        );
    }
}

#[test]
fn stdlib_file_and_folder_have_the_same_import_at_any_depth() {
    for name in ["bit", "web:http", "bindings:linux:window"] {
        let p = Project::new("stdlib-move");
        let stem = name.replace(':', "/");
        let file = format!("lib/{stem}.phos");
        p.write(
            "main.phos",
            &format!("import {name} as api_mod\n\ndef main():\n    print(api_mod:status())\n"),
        );
        p.write("lib/shared.phos", "def success() -> Int:\n    return 200\n");
        let source = "from shared import success\n\napi module:\n    docs:\n        summary \"Statusprobe\"\n\ndef status() -> Int:\n    return success()\n";
        p.write(&file, source);
        let verify = || {
            let out = p.invoke_with_lib("run", &["main.phos"]);
            assert!(out.status.success(), "{out:?}");
            assert_eq!(out.stdout, b"200\n");
            let graph = p.invoke_with_lib("mod graph", &["main.phos"]);
            assert!(graph.status.success(), "{graph:?}");
            assert!(String::from_utf8_lossy(&graph.stdout).contains(name));
            let docs = p.invoke_with_lib("api docs", &[name]);
            assert!(
                docs.status.success()
                    && String::from_utf8_lossy(&docs.stdout).contains("Statusprobe"),
                "{docs:?}"
            );
            let hits = p.invoke_with_lib("api search", &["Statusprobe", "--source", "stdlib"]);
            assert!(
                hits.status.success() && String::from_utf8_lossy(&hits.stdout).contains(name),
                "{hits:?}"
            );
        };
        verify();
        std::fs::create_dir(p.0.join(format!("lib/{stem}"))).unwrap();
        std::fs::rename(
            p.0.join(&file),
            p.0.join(format!("lib/{stem}/__init__.phos")),
        )
        .unwrap();
        verify();
        p.write(&file, source);
        for (command, arg) in [("check", "main.phos"), ("api docs", name)] {
            let ambiguous = p.invoke_with_lib(command, &[arg]);
            assert!(
                !ambiguous.status.success()
                    && String::from_utf8_lossy(&ambiguous.stderr).contains("Mehrdeutig"),
                "{ambiguous:?}"
            );
        }
    }
}

#[test]
fn flat_module_exports_only_explicit_helpers_and_keeps_local_imports_distinct() {
    let p = Project::new("stdlib-flat");
    p.write(
        "lib/bit/__init__.phos",
        "from ._internal:helper include answer\n",
    );
    p.write(
        "lib/bit/_internal/helper.phos",
        "def answer() -> Int:\n    return 41\n",
    );
    p.write(
        "lib/bit/_internal/private.phos",
        "def hidden() -> Int:\n    return 9\n",
    );
    p.write("bit.phos", "def local() -> Int:\n    return 1\n");
    p.write("main.phos", "from bit import answer\nimport .bit as other\n\ndef main():\n    print(answer() + other:local())\n");
    for profile in ["dev", "prod"] {
        let out = p.invoke_with_lib("run", &["main.phos", "-p", profile]);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(out.stdout, b"42\n");
    }
    std::fs::create_dir(p.0.join("lib/bit/_internal/helper")).unwrap();
    std::fs::rename(
        p.0.join("lib/bit/_internal/helper.phos"),
        p.0.join("lib/bit/_internal/helper/__init__.phos"),
    )
    .unwrap();
    let packages = phos::stdlib_loader::available_std_packages(&p.0.join("lib"));
    assert_eq!(packages, ["bit".to_owned()].into());
    let out = p.invoke_with_lib("run", &["main.phos"]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, b"42\n");
    for target in [
        "bit:helper",
        "bit:_internal",
        "bit:_internal:helper",
        "bit:_internal:private",
    ] {
        p.write(
            "main.phos",
            &format!("import {target}\n\ndef main():\n    print(1)\n"),
        );
        assert!(
            !p.invoke_with_lib("check", &["main.phos"]).status.success(),
            "{target}"
        );
        assert!(
            !p.invoke_with_lib("api docs", &[target]).status.success(),
            "{target}"
        );
    }
}

#[test]
fn nested_stdlib_reexports_distinguish_same_named_leaves() {
    let p = Project::new("stdlib-private-leaves");
    p.write("lib/bit/__init__.phos", "from ._internal:count include ones\nfrom ._internal:other:count include zeros\nfrom ._internal:total include total\n");
    p.write(
        "lib/bit/_internal/other/count.phos",
        "def zeros() -> Int:\n    return 1\n",
    );
    p.write("lib/bit/_internal/total.phos", "from .count import ones\nfrom .other:count import zeros\n\ndef total() -> Int:\n    return ones() + zeros()\n");
    p.write(
        "main.phos",
        "import bit\n\ndef main():\n    print(bit:total() + bit:zeros())\n",
    );
    for expected in [42, 43] {
        p.write(
            "lib/bit/_internal/count.phos",
            &format!("def ones() -> Int:\n    return {}\n", expected - 2),
        );
        let out = p.invoke_with_lib("run", &["main.phos"]);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(
            String::from_utf8_lossy(&out.stdout),
            format!("{expected}\n")
        );
    }
}

#[test]
fn stdlib_bounds_are_checked_in_entries_and_reexported_files() {
    let p = Project::new("stdlib-proof");
    p.write(
        "main.phos",
        "import demo:probe\n\ndef main():\n    print(probe:read([11], 0))\n",
    );
    let path = "lib/demo/probe/__init__.phos";
    let unchecked = "def read(items List[Int], index Int) -> Int:\n    return items[index]\n";
    for file in [path, "lib/demo/probe/logic.phos"] {
        p.write(path, "from .logic include read\n");
        p.write(file, unchecked);
        for profile in ["dev", "prod"] {
            let out = p.invoke_with_lib("check", &["main.phos", "-p", profile]);
            assert!(
                !out.status.success()
                    && String::from_utf8_lossy(&out.stderr).contains("Indexgrenze"),
                "{out:?}"
            );
        }
        p.write(
            file,
            r#"def read(items List[Int], index Int) -> Int:
    if index in 0..len(items):
        return items[index]
    return -1
"#,
        );
        let out = p.invoke_with_lib("run", &["main.phos"]);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(out.stdout, b"11\n");
    }
}

#[test]
fn migrated_offline_catalogue_matches_visible_modules_and_ignores_dev_fixtures() {
    let p = Project::new("stdlib-catalogue");
    p.write(
        "lib/web/http/__init__.phos",
        "def status() -> Int:\n    return 200\n",
    );
    p.write("lib/web/http/.dev/tests/__init__.phos", "broken");
    p.write("lib/web/http/.dev/sample.phos", "broken");
    p.write("lib/web/http/bench.phos", "broken");
    p.write("lib/web/.dev/__init__.phos", "broken");
    p.write("lib/web/planned/TODO.md", "planned");
    p.write(
        "lib/web/url.phos",
        "def name() -> Str:\n    return \"url\"\n",
    );
    let names = phos::stdlib_loader::available_std_packages(&p.0.join("lib"));
    assert_eq!(
        names,
        ["web__http".to_owned(), "web__url".to_owned()].into()
    );
    assert!(!p.0.join("cache").exists());
    p.write(
        "main.phos",
        "import web:http\n\ndef main():\n    print(http:status())\n",
    );
    let out = p.invoke_with_lib("run", &["main.phos"]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, b"200\n");
}

#[test]
fn stdlib_entry_resolves_direct_imports() {
    let mut failures = Vec::new();
    for entry in ["lib/web/http.phos", "lib/web/http/__init__.phos"] {
        let p = Project::new("stdlib-entry-import");
        p.write(
            "main.phos",
            "import web:http\n\ndef main():\n    print(http:answer())\n",
        );
        p.write("lib/net/ip.phos", "def answer() -> Int:\n    return 42\n");
        p.write(
            entry,
            "import net:ip\n\ndef answer() -> Int:\n    return ip:answer()\n",
        );
        for profile in ["dev", "prod"] {
            let out = p.invoke_with_lib("run", &["main.phos", "-p", profile]);
            if !out.status.success() || out.stdout != b"42\n" {
                failures.push(format!("{entry} ({profile}): {out:?}"));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn stdlib_entry_alias_tracks_dependency_changes_and_cycles() {
    let p = Project::new("stdlib-entry-alias");
    p.write(
        "main.phos",
        "import web:http\n\ndef main():\n    print(http:answer())\n",
    );
    p.write(
        "lib/web/http.phos",
        "import net:ip as address\n\ndef answer() -> Int:\n    return address:answer()\n",
    );
    let run = |profile: &str| p.invoke_with_lib("run", &["main.phos", "-p", profile]);
    for value in [41, 42] {
        p.write(
            "lib/net/ip.phos",
            &format!("def answer() -> Int:\n    return {value}\n"),
        );
        for profile in ["dev", "prod"] {
            let out = run(profile);
            assert!(out.status.success(), "{profile}: {out:?}");
            assert_eq!(String::from_utf8_lossy(&out.stdout), format!("{value}\n"));
        }
    }
    p.write(
        "lib/net/ip.phos",
        "import web:http\n\ndef answer() -> Int:\n    return http:answer()\n",
    );
    let out = run("dev");
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("Stdlib-Importzyklus"),
        "{out:?}"
    );
}

#[test]
fn flat_stdlib_import_preserves_unit_metadata() {
    let p = Project::new("stdlib-flat-unit-metadata");
    p.write(
        "lib/measure/__init__.phos",
        "type Money unit I64:\n    base Cent \"ct\"\n    Euro := 100 Cent \"€\"\n",
    );
    p.write(
        "main.phos",
        "import measure\ndef main():\n    print(2 Money.Euro)\n",
    );
    for profile in ["dev", "prod"] {
        let out = p.invoke_with_lib("run", &["main.phos", "-p", profile]);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(String::from_utf8_lossy(&out.stdout), "200\n");
    }
}
