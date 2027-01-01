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
        proj.join("sub/__init__.phos"),
        "from .inner:calc include double\n",
    )
    .unwrap();
    // `sub/main.phos` coexists with `sub/__init__.phos`!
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

    // 1. Running root project imports `sub/__init__.phos`; `sub/main.phos` does NOT interfere
    let (root_out, _) = driver
        .run(&proj.join("main.phos"), false)
        .expect("root dev run");
    assert!(root_out.status.success());
    assert!(
        String::from_utf8_lossy(&root_out.stdout).contains("root-main: 30"),
        "stdout: {}",
        String::from_utf8_lossy(&root_out.stdout)
    );

    // 2. Explicitly run the file alongside __init__.phos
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

    // Head (signature) edit in `sub/inner/calc.phos`: propagates through `sub/__init__.phos` and catches mismatch in `main.phos`!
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

    // 1. Ambiguous `foo.phos` + `foo/__init__.phos`
    let amb = cache.join("amb");
    std::fs::create_dir_all(amb.join("foo")).unwrap();
    std::fs::write(amb.join("phos.toml"), "[package]\nname = \"amb\"\n").unwrap();
    std::fs::write(
        amb.join("foo.phos"),
        "def coord_x() -> Int:\n    return 1\n",
    )
    .unwrap();
    std::fs::write(
        amb.join("foo/__init__.phos"),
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
    p.write("folder/__init__.phos", "from .value include answer\n");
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

#[test]
fn moving_a_source_to_init_preserves_imports_and_cache_identity() {
    let p = crate::cli_project::Project::new("move-http-to-init");
    p.write("http.phos", "def status() -> Int:\n    return 200\n");
    p.write(
        "main.phos",
        "import .http\n\ndef main():\n    print(http:status())\n",
    );
    p.write(
        "named.phos",
        "from \"meinproj\":http import status\n\ndef main():\n    print(status())\n",
    );
    let verify = || {
        for entry in ["main.phos", "named.phos"] {
            let out = p.invoke("run", &[entry]);
            assert!(out.status.success(), "{out:?}");
            assert_eq!(out.stdout, b"200\n");
        }
    };
    verify();
    std::fs::create_dir(p.0.join("http")).unwrap();
    std::fs::rename(p.0.join("http.phos"), p.0.join("http/__init__.phos")).unwrap();
    verify();
    p.write(
        "http/__init__.phos",
        "def status() -> Int:\n    return 201\n",
    );
    let updated = p.invoke("run", &["main.phos"]);
    assert_eq!(updated.stdout, b"201\n", "{updated:?}");
}

#[test]
fn folder_needs_init_and_never_implicitly_exports_siblings() {
    let p = crate::cli_project::Project::new("explicit-http-exports");
    p.write(
        "main.phos",
        "import .http\n\ndef main():\n    print(http:status())\n",
    );
    p.write(
        "http/response.phos",
        "def status() -> Int:\n    return 200\n",
    );
    p.write("http/module.phos", "def status() -> Int:\n    return 404\n");
    p.write("http/main.phos", "def status() -> Int:\n    return 500\n");
    for command in ["check", "mod graph"] {
        let missing = p.invoke(command, &["main.phos"]);
        assert!(!missing.status.success(), "{missing:?}");
        assert!(
            String::from_utf8_lossy(&missing.stderr).contains("http"),
            "{missing:?}"
        );
    }
    p.write("http/__init__.phos", "");
    let hidden = p.invoke("check", &["main.phos"]);
    assert!(!hidden.status.success(), "{hidden:?}");
    assert!(
        String::from_utf8_lossy(&hidden.stderr).contains("status"),
        "{hidden:?}"
    );
    p.write("http/__init__.phos", "from .response include status\n");
    let exported = p.invoke("run", &["main.phos"]);
    assert_eq!(exported.stdout, b"200\n", "{exported:?}");
}

#[test]
fn local_package_get_requires_an_explicit_folder_entry() {
    let p = crate::cli_project::Project::new("package-needs-init");
    p.write("http/phos.toml", "name = \"http\"\n");
    p.write("http/main.phos", "def main():\n    print(1)\n");
    p.write("http/module.phos", "def status() -> Int:\n    return 404\n");
    let manifest = p.0.join("phos.toml");
    let before = std::fs::read(&manifest).unwrap();
    let missing = p.invoke("mod get", &["./http"]);
    assert!(!missing.status.success(), "{missing:?}");
    assert!(
        String::from_utf8_lossy(&missing.stderr).contains("__init__.phos"),
        "{missing:?}"
    );
    assert_eq!(std::fs::read(manifest).unwrap(), before);
    p.write(
        "http/__init__.phos",
        "def status() -> Int:\n    return 200\n",
    );
    let installed = p.invoke("mod get", &["./http"]);
    assert!(installed.status.success(), "{installed:?}");
    p.write(
        "main.phos",
        "import \"http\"\n\ndef main():\n    print(http:status())\n",
    );
    let out = p.invoke("run", &["main.phos"]);
    assert_eq!(out.stdout, b"200\n", "{out:?}");
}

#[test]
fn migrated_folder_api_reexports_types_methods_and_nested_functions() {
    let p = crate::cli_project::Project::new("api-nested");
    p.write("phos.toml", "name = \"httpapi_demo\"\n");
    p.write("lib/math/numbers.phos","def clamp(value Int, low Int, high Int) -> Int:\n    if value < low:\n        return low\n    if value > high:\n        return high\n    return value\n");
    p.write(
        "httpapi/__init__.phos",
        r#"from .types:user include User, Role
from .routes:greet include greet, boost_score, make_admin
"#,
    );
    p.write(
        "httpapi/routes/greet.phos",
        r#"import math:numbers as m
from ..types:user import User, Role

def greet(account User) -> Str:
    if account.is_admin():
        return "Hallo Admin " + account.name
    return "Hallo " + account.name

def boost_score(account User!mut, delta Int) -> Int:
    account.score = m:clamp(account.score + delta, 0, 100)
    return account.score

def make_admin(name Str) -> User:
    return User(name=name!copy, score=90, role=Role.Admin)
"#,
    );
    p.write(
        "httpapi/types/user.phos",
        r#"type Role one:
    Member
    Admin

type User all:
    name Str
    score Int
    role Role

def User.is_admin(self) -> Bool:
    return self.role == Role.Admin
"#,
    );
    p.write(
        "main.phos",
        r#"import:
    "httpapi_demo":httpapi
    math:numbers as m
from "httpapi_demo":httpapi import User, Role, greet as say_hi, boost_score

def main():
    account := User(name="Lukas", score=80, role=Role.Member)
    print("greet:", say_hi(account))
    new_score := boost_score(account!mut, 35)
    print("boosted:", new_score)

    admin := httpapi:make_admin("Ada")
    print("admin:", httpapi:greet(admin))
    print("clamped:", m:clamp(42, 0, 50))
"#,
    );
    p.write(
        "smoke.phos",
        r#"import math:numbers as math
import "httpapi_demo":httpapi:types:user
from "httpapi_demo":httpapi:routes:greet import greet

def main():
    account := user:User(name="Smoke", score=math:clamp(120, 0, 100), role=user:Role.Admin)
    print("smoke:", greet(account), account.score)
"#,
    );
    for (entry, expected) in [
        (
            "main.phos",
            "greet: Hallo Lukas\nboosted: 100\nadmin: Hallo Admin Ada\nclamped: 42\n",
        ),
        ("smoke.phos", "smoke: Hallo Admin Smoke 100\n"),
    ] {
        for profile in ["dev", "prod"] {
            let out = p.invoke_with_lib("run", &[entry, "-p", profile]);
            assert!(out.status.success(), "{out:?}");
            assert_eq!(String::from_utf8_lossy(&out.stdout), expected);
        }
    }
}

#[test]
fn explicit_nested_module_exports_preserve_names_and_reject_collisions() {
    let p = crate::cli_project::Project::new("nested-exports");
    p.write("__init__.phos", "include .api as endpoints\n");
    p.write(
        "api/__init__.phos",
        "include:\n    .handlers:auth as signin\nimport .handlers:internal as helper\n",
    );
    p.write(
        "api/handlers/auth.phos",
        "def value() -> Int:\n    return 42\n",
    );
    p.write(
        "api/handlers/internal.phos",
        "def value() -> Int:\n    return 0\n",
    );
    let imports = [
        "import \"meinproj\":endpoints:signin as route",
        "from \"meinproj\":endpoints import signin as route",
        "from .api import signin as route",
    ];
    for import in imports {
        p.write(
            "main.phos",
            &format!("{import}\n\ndef main():\n    print(route:value())\n"),
        );
        let out = p.invoke("run", &["main.phos"]);
        assert_eq!(out.stdout, b"42\n", "{out:?}");
        let graph = p.invoke("mod graph", &["main.phos", "--json"]);
        let text = String::from_utf8_lossy(&graph.stdout);
        assert!(
            graph.status.success() && text.contains("auth.phos") && !text.contains("internal.phos"),
            "{graph:?}"
        );
    }
    p.write(
        "main.phos",
        "import \"meinproj\":endpoints:helper\n\ndef main():\n    print(helper:value())\n",
    );
    assert!(!p.invoke("check", &["main.phos"]).status.success());
    p.write("api/signin.phos", "def value() -> Int:\n    return 99\n");
    for import in imports {
        p.write(
            "main.phos",
            &format!("{import}\n\ndef main():\n    print(route:value())\n"),
        );
        let out = p.invoke("check", &["main.phos"]);
        assert!(
            !out.status.success() && String::from_utf8_lossy(&out.stderr).contains("Mehrdeutig"),
            "{out:?}"
        );
    }
}

#[test]
fn symbol_imports_are_local_and_export_changes_invalidate_consumers() {
    let p = crate::cli_project::Project::new("private-symbol-imports");
    p.write("api/handlers.phos", "def login() -> Int:\n    return 42\n");
    p.write(
        "main.phos",
        "from .api import login\n\ndef main():\n    print(login())\n",
    );
    for profile in ["dev", "prod"] {
        p.write("api/__init__.phos", "from .handlers include login\n");
        let out = p.invoke("run", &["main.phos", "-p", profile]);
        assert_eq!(out.stdout, b"42\n", "{out:?}");
        p.write(
            "api/__init__.phos",
            "from .handlers import login\n\ndef local() -> Int:\n    return login()\n",
        );
        let out = p.invoke("run", &["main.phos", "-p", profile]);
        assert!(!out.status.success(), "{out:?}");
    }
}

#[test]
fn include_aliases_are_unambiguous_and_can_be_chained() {
    let p = crate::cli_project::Project::new("include-routes");
    p.write(
        "api/handlers/auth.phos",
        "def value() -> Int:\n    return 42\n",
    );
    p.write(
        "main.phos",
        "from .api import again\n\ndef main():\n    print(again:value())\n",
    );
    let start = "include .handlers:auth as signin\ninclude .signin as again\n";
    p.write("api/__init__.phos", start);
    assert_eq!(p.invoke("run", &["main.phos"]).stdout, b"42\n");
    for extra in [
        "def signin() -> Int:\n    return 1\n",
        "from .handlers:auth include value as signin\n",
    ] {
        p.write("api/__init__.phos", &format!("{start}{extra}"));
        for target in ["api/__init__.phos", "main.phos"] {
            let out = p.invoke("check", &[target]);
            assert!(
                !out.status.success()
                    && String::from_utf8_lossy(&out.stderr).contains("Mehrdeutig"),
                "{out:?}"
            );
        }
    }
}

#[test]
fn internal_imports_follow_the_owning_tree_for_local_and_quoted_paths() {
    let p = crate::cli_project::Project::new("internal-tree");
    p.write(
        "web/_internal/answer.phos",
        "def value() -> Int:\n    return 40\n",
    );
    p.write(
        "web/__init__.phos",
        "from ._internal:answer include value\n",
    );
    p.write(
        "web/client/read.phos",
        r#"from .._internal:answer import value
import "meinproj":web:_internal:answer as shared
def read() -> Int:
    return value() + shared:value()
"#,
    );
    p.write(
        "main.phos",
        "import .web\nimport .web:client:read\ndef main():\n    print(web:value(), read:read())\n",
    );
    for profile in ["dev", "prod"] {
        let run = p.invoke("run", &["main.phos", "-p", profile]);
        assert_eq!(run.stdout, b"40 80\n", "{run:?}");
    }
    assert!(p.invoke("mod graph", &["main.phos"]).status.success());
    p.write(
        "web/client/_internal/key.phos",
        "def value() -> Int:\n    return 1\n",
    );
    for (file, statement) in [
        ("main.phos", "import .web:_internal:answer as hidden"),
        (
            "main.phos",
            "from \"meinproj\":web:_internal:answer import value",
        ),
        ("cli/main.phos", "from ..web:_internal:answer include value"),
        ("web/main.phos", "import .client:_internal:key"),
        (
            "web/main.phos",
            "import \"meinproj\":web:client:_internal:key",
        ),
    ] {
        p.write(file, &format!("{statement}\n\ndef main():\n    print(1)\n"));
        for cmd in ["check", "mod graph"] {
            let out = p.invoke(cmd, &[file]);
            assert!(
                !out.status.success()
                    && String::from_utf8_lossy(&out.stderr).contains("Interner Modulpfad"),
                "{cmd}: {statement}: {out:?}"
            );
        }
    }
}

#[test]
fn internal_routes_require_permission_at_the_export_site() {
    let p = crate::cli_project::Project::new("internal-router");
    p.write(
        "web/_internal/answer.phos",
        "def value() -> Int:\n    return 42\n",
    );
    p.write(
        "web/__init__.phos",
        "include ._internal:answer as public_answer\n",
    );
    p.write(
        "main.phos",
        "import .web:public_answer\ndef main():\n    print(public_answer:value())\n",
    );
    let run = p.invoke("run", &["main.phos"]);
    assert_eq!(run.stdout, b"42\n", "{run:?}");
    p.write(
        "__init__.phos",
        "include .web:_internal:answer as invalid\n",
    );
    p.write(
        "main.phos",
        "import .invalid\ndef main():\n    print(invalid:value())\n",
    );
    let out = p.invoke("check", &["main.phos"]);
    assert!(
        !out.status.success()
            && String::from_utf8_lossy(&out.stderr).contains("Interner Modulpfad"),
        "{out:?}"
    );
}

#[test]
fn internal_dependencies_publish_only_explicit_exports() {
    let p = crate::cli_project::Project::new("internal-dep");
    p.write(
        "phos.toml",
        "name = \"app\"\n[deps.tool]\npath = \"./lib\"\n",
    );
    p.write("lib/phos.toml", "name = \"library\"\n");
    p.write("lib/__init__.phos", "from ._internal:calc include answer\n");
    p.write(
        "lib/_internal/calc.phos",
        "def answer() -> Int:\n    return 42\n\ndef hidden() -> Int:\n    return 17\n",
    );
    p.write(
        "main.phos",
        "import \"tool\"\ndef main():\n    print(tool:answer())\n",
    );
    let run = p.invoke("run", &["main.phos"]);
    assert_eq!(run.stdout, b"42\n", "{run:?}");
    let docs = p.invoke("api docs", &[r#""tool":answer"#]);
    assert!(docs.status.success(), "{docs:?}");
    let search = p.invoke("api search", &["--source", "deps", "--json"]);
    let hits = String::from_utf8_lossy(&search.stdout);
    assert!(
        search.status.success()
            && hits.contains("answer")
            && !hits.contains("hidden")
            && !hits.contains("_internal:calc"),
        "{search:?}"
    );
    assert!(
        !p.invoke("api docs", &[r#""tool":_internal:calc:answer"#])
            .status
            .success()
    );
    p.write(
        "main.phos",
        "from \"tool\":_internal:calc import answer\ndef main():\n    print(answer())\n",
    );
    for cmd in ["check", "mod graph"] {
        let out = p.invoke(cmd, &["main.phos"]);
        assert!(
            !out.status.success()
                && String::from_utf8_lossy(&out.stderr).contains("Interner Modulpfad"),
            "{cmd}: {out:?}"
        );
    }
}
