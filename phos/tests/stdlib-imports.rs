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
            &format!("lib/{name}/module.phos"),
            "from .value import answer\n",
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
        "lib/test/dependent/module.phos",
        "from .value import answer\n",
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
    p.write("lib/core/module.phos", "from .value import number\n");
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
    p.write("lib/outer/child/module.phos", "from .value import answer\n");
    p.write(
        "lib/outer/child/value.phos",
        "def answer() -> Int:\n    return 42\n",
    );
    p.write(
        "lib/outer/module.phos",
        "def forbidden() -> Int:\n    return 17\n",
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
fn namespace_cannot_be_imported_even_if_it_has_an_entry_file() {
    let p = Project::new("namespace-only");
    p.write(
        "lib/web/module.phos",
        "def answer() -> Int:\n    return 17\n",
    );
    p.write(
        "lib/web/http/module.phos",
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
