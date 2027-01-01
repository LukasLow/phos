use super::cli_project::Project;
use std::process::Command;

impl Project {
    fn succeeds(&self, args: &[&str], expected: &str) {
        let out = self.invoke("run", args);
        assert!(out.status.success(), "{args:?}: {out:?}");
        assert_eq!(String::from_utf8_lossy(&out.stdout), expected);
        assert!(out.stderr.is_empty(), "{out:?}");
    }

    fn rejects(&self, args: &[&str], message: &str) {
        let out = self.invoke("run", args);
        assert!(!out.status.success(), "{args:?}: {out:?}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains(message),
            "{args:?}: {out:?}"
        );
    }
}

#[test]
fn explicit_file_module_and_package_entries() {
    let p = Project::new("entries");
    p.write("__init__.phos", "def main():\n    print(\"root\")\n");
    p.write("tools/__init__.phos", "def main():\n    print(\"tools\")\n");
    p.write(
        "tools/lib.phos",
        "def main():\n    print(\"lib\")\n\ndef _helper() -> Int:\n    return 42\n",
    );
    p.write("app.phos", "import \"meinproj\":tools\nfrom .tools:lib import _helper\n\ndef main():\n    print(_helper())\n");
    p.succeeds(&["./app.phos"], "42\n");
    p.succeeds(&["meinproj/app"], "42\n");
    p.succeeds(&["meinproj/app", "-p", "prod"], "42\n");
    p.succeeds(&["meinproj"], "root\n");
    p.succeeds(&["meinproj/tools"], "tools\n");
    p.succeeds(&["meinproj/tools/lib"], "lib\n");
}

#[test]
fn no_implicit_entry_or_path_fallback() {
    let p = Project::new("targets");
    for path in [
        "main.phos",
        "__main__.phos",
        "sub/main.phos",
        "sub/__main__.phos",
    ] {
        p.write(path, "def main():\n    print(1)\n");
    }
    for args in [
        &[][..],
        &["."],
        &["./sub"],
        &["meinproj:sub"],
        &["meinproj/../main"],
        &["meinproj//main"],
        &["main.phos", "main.phos"],
    ] {
        p.rejects(args, "run");
    }
    let nested = Command::new(env!("CARGO_BIN_EXE_phos"))
        .current_dir(p.0.join("sub"))
        .env("PHOS_HOME", &p.0)
        .args(["run", "meinproj/main"])
        .output()
        .unwrap();
    assert!(!nested.status.success());
    assert!(String::from_utf8_lossy(&nested.stderr).contains("phos.toml"));
    p.rejects(&["other/main"], "meinproj");
    p.rejects(&["meinproj"], "__init__.phos");
    p.rejects(&["meinproj/sub"], "__init__.phos");
    p.write("sub.phos", "def main():\n    print(2)\n");
    p.write("sub/__init__.phos", "def main():\n    print(3)\n");
    p.rejects(&["meinproj/sub"], "Mehrdeutig");
    p.succeeds(&["./sub.phos"], "2\n");
}

#[test]
fn main_must_be_local_and_cannot_be_forwarded() {
    let p = Project::new("imports");
    p.write(
        "lib.phos",
        "def main():\n    print(1)\n\ndef other():\n    print(2)\n",
    );
    for source in ["import .lib\n", "def main(x Int):\n    print(x)\n"] {
        p.write("app.phos", source);
        p.rejects(&["app.phos"], "eigenes ");
    }
    p.write("app.phos", "from .lib import main\n");
    p.rejects(&["meinproj/app"], "darf weder importiert");
    for symbol in ["main", "main as launch", "other as main"] {
        p.write(
            "sub/__init__.phos",
            &format!("from ..lib import {symbol}\n"),
        );
        p.write("app.phos", "import .sub\n\ndef main():\n    print(0)\n");
        p.rejects(&["app.phos"], "darf weder importiert");
    }
    p.write("app.phos", "import .lib\n\ndef main():\n    lib:main()\n");
    p.rejects(&["app.phos"], "main");
    p.rejects(&["app.phos", "-p", "prod"], "main");
}

#[test]
fn modules_and_tools() {
    let p = Project::new("long-mixed");
    p.write(
        "phos.toml",
        "name='meinproj'\n[prod.server]\nmain='./app.phos'\n",
    );
    p.write(
        "app.phos",
        "from .mail import answer\ndef main():\n    print(answer())\n",
    );
    p.write("mail/__init__.phos", "from .model include answer\n");
    p.write("mail/model.phos", "def answer() -> Int:\n    return 42\n");
    p.succeeds(&["./app.phos"], "42\n");
    p.succeeds(&["meinproj/app", "-p", "prod"], "42\n");
    for (cmd, args) in [
        ("check", &["app.phos"][..]),
        ("emit", &["app.phos"]),
        ("prod", &["server"]),
        ("build", &["meinproj:mail"]),
    ] {
        let out = p.invoke(cmd, args);
        assert!(out.status.success(), "{cmd} {out:?}");
    }
    assert!(p.0.join(".dist/server").is_file());
    for (cmd, args, path) in [
        (
            "mod graph",
            &["meinproj/app", "--json"][..],
            "mail/__init__.phos",
        ),
        (
            "api search",
            &["--source", "project", "main", "--json"],
            "app.phos",
        ),
    ] {
        let out = p.invoke(cmd, args);
        assert!(
            out.status.success() && String::from_utf8_lossy(&out.stdout).contains(path),
            "{cmd} {out:?}"
        );
    }
    let out = p.invoke("build", &["app.phos", "-o", "keep.phos"]);
    assert!(!out.status.success() && !p.0.join("keep.phos").exists());
}

#[test]
fn templates_and_local_dependencies() {
    let p = Project::new("long-deps");
    p.write("phos.toml", "name='meinproj'\n[deps]\nlib={path='./lib'}\n");
    p.write("lib/phos.toml", "name='lib'\n");
    p.write("lib/__init__.phos", "def number() -> Int:\n    return 40\n");
    p.write(
        "tools.phos",
        "templ const:\n    __output__(__body__.eval())\n",
    );
    p.write("app.phos","from .tools import const\nimport \"lib\" as lib\ndef main():\n    extra := @const: 1 + 1\n    print(lib:number() + extra)\n");
    p.succeeds(&["meinproj/app"], "42\n");
}

#[cfg(unix)]
#[test]
fn dangling_manifest_symlink_blocks_parent_and_standalone_fallback() {
    let p = Project::new("dangling-manifest");
    p.write("sub/main.phos", "def main():\n    print(1)\n");
    std::os::unix::fs::symlink("missing.toml", p.0.join("sub/phos.toml")).unwrap();

    let check = || p.rejects(&["sub/main.phos"], "sub/phos.toml` nicht lesen");
    check();
    std::fs::remove_file(p.0.join("phos.toml")).unwrap();
    check();
}

#[test]
fn manifestless_neighbor_cache_and_manifest_transition() {
    let p = Project::new("standalone-neighbor");
    std::fs::remove_file(p.0.join("phos.toml")).unwrap();
    let source = "from .near import value\n\ndef main():\n    print(value())\n";
    p.write("first/main.phos", source);
    p.write("second/main.phos", source);
    p.write("first/near.phos", "def value() -> Int:\n    return 11\n");
    p.write("second/near.phos", "def value() -> Int:\n    return 22\n");
    for profile in ["dev", "prod"] {
        p.succeeds(&["first/main.phos", "-p", profile], "11\n");
        p.succeeds(&["second/main.phos", "-p", profile], "22\n");
    }
    p.write("first/near.phos", "def value() -> Int:\n    return 33\n");
    for profile in ["dev", "prod"] {
        p.succeeds(&["first/main.phos", "-p", profile], "33\n");
        p.succeeds(&["second/main.phos", "-p", profile], "22\n");
    }
    for dir in ["first", "second"] {
        for name in ["phos.toml", "phos.lock"] {
            assert!(!p.0.join(dir).join(name).exists());
        }
    }
    let packages = std::fs::read_dir(p.0.join("cache/caches"))
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with("phos_script_")
        })
        .count();
    assert_eq!(packages, 2);
    p.write(
        "first/main.phos",
        "from \"official\":near import value\n\ndef main():\n    print(value())\n",
    );
    for profile in ["dev", "prod"] {
        p.rejects(
            &["first/main.phos", "-p", profile],
            "benötigen eine `phos.toml`",
        );
    }
    p.write(
        "first/phos.toml",
        "name = \"official\"\ndefault_profile = \"prod\"\n",
    );
    p.succeeds(&["first/main.phos"], "33\n");
    assert!(p.0.join("cache/caches/official").is_dir());
    p.write("first/phos.toml", "[broken\n");
    for cmd in ["run", "check", "build", "lint"] {
        let out = p.invoke(cmd, &["first/main.phos"]);
        assert!(!out.status.success(), "{cmd}: {out:?}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("Ungültige Tabelle"),
            "{cmd}: {out:?}"
        );
    }
}

#[test]
fn manifestless_lint_preview_and_existing_target_boundaries() {
    let p = Project::new("standalone-lint");
    std::fs::remove_file(p.0.join("phos.toml")).unwrap();
    p.write("near.phos", "def value() -> Int:\n    return 42\n");
    let source = "import near\n\ndef main():\n    print(near:value())\n";
    p.write("main.phos", source);
    let preview = p.invoke("lint", &["main.phos"]);
    assert!(preview.status.success(), "{preview:?}");
    assert_eq!(
        String::from_utf8_lossy(&preview.stdout),
        "1:8-12: near -> .near\n"
    );
    assert_eq!(
        std::fs::read_to_string(p.0.join("main.phos")).unwrap(),
        source
    );
    assert!(!p.0.join("cache").exists());
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        let fixed = p.invoke("lint", &["--fix", "main.phos"]);
        assert!(fixed.status.success(), "{fixed:?}");
        p.succeeds(&["main.phos"], "42\n");
    }
    p.write("__init__.phos", "def main():\n    print(1)\n");
    for (cmd, target) in [
        ("run", "."),
        ("build", "."),
        ("run", "project"),
        ("check", "."),
        ("emit", "main.phos"),
        ("mod graph", "main.phos"),
    ] {
        let out = p.invoke(cmd, &[target]);
        assert!(!out.status.success(), "{cmd}: {out:?}");
    }
    p.write(
        "ordinary.phos",
        "test \"ordinary arithmetic\":\n    assert 20 + 22 == 42\n",
    );
    let test = p.invoke("test", &["ordinary.phos"]);
    assert!(test.status.success(), "{test:?}");
    let formatted = p.invoke("fmt", &["--check", "ordinary.phos"]);
    assert!(formatted.status.success(), "{formatted:?}");
    assert!(!p.0.join("phos.toml").exists());
    assert!(!p.0.join("phos.lock").exists());
}

#[test]
fn manifestless_explicit_file_targets_and_arguments() {
    let p = Project::new("standalone-file-targets");
    std::fs::remove_file(p.0.join("phos.toml")).unwrap();
    let name = "hello.phos";
    let expected = "[\"eins\", \"zwei\"]\n";
    p.write(
        name,
        r#"def!rs arguments() -> List[Str]:
    return rs() -> List[Str] { std::env::args().skip(1).collect() }

def main():
    print(arguments())
"#,
    );
    for profile in ["dev", "prod"] {
        let check = p.invoke("check", &[name, "-p", profile]);
        assert!(check.status.success(), "{check:?}");
        p.succeeds(&[name, "-p", profile, "--", "eins", "zwei"], expected);
        let dest = format!("program-{name}-{profile}.bin");
        let build = p.invoke("build", &[name, "-p", profile, "-o", &dest]);
        assert!(build.status.success(), "{build:?}");
        let output = Command::new(p.0.join(dest))
            .args(["eins", "zwei"])
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        assert_eq!(String::from_utf8_lossy(&output.stdout), expected);
    }
    assert!(!p.0.join("phos.toml").exists());
    assert!(!p.0.join("phos.lock").exists());
    let packages = std::fs::read_dir(p.0.join("cache/caches"))
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with("phos_script_")
        })
        .count();
    assert_eq!(packages, 1);
}

#[test]
fn explicit_file_uses_original_path_and_any_extension() {
    let p = Project::new("source-flag");
    std::fs::remove_file(p.0.join("phos.toml")).unwrap();
    let src = "from .helper import answer\n\ndef main():\n    print(answer())\n";
    p.write("src/helper.phos", "def answer() -> Int:\n    return 42\n");
    for name in ["src/script.hl", "src/a #name.txt", "src/plain"] {
        p.write(name, src);
        p.succeeds(&["--file", name], "42\n");
    }
    p.rejects(&["src/script.hl"], "phos.toml");
    let file = "src/script.hl";
    for cmd in ["build", "check", "emit"] {
        let out = p.invoke(cmd, &["--file", file]);
        assert!(out.status.success(), "{cmd}: {out:?}");
        if cmd == "emit" {
            assert!(String::from_utf8_lossy(&out.stdout).contains("fn main"));
        }
    }
    let out = p.invoke(
        "bench",
        &[
            "--file",
            file,
            "--samples",
            "1",
            "--warmup-ms",
            "0",
            "--json",
        ],
    );
    assert!(out.status.success(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stdout).contains("\"verified\":true"));
    assert!(!p.0.join("src/script.phos").exists());
    assert!(!p.0.join("src/phos.toml").exists());
    assert!(
        !p.invoke("build", &["--file", file, "-o", "./src/script.hl"])
            .status
            .success()
    );
    assert_eq!(std::fs::read_to_string(p.0.join(file)).unwrap(), src);
}

#[test]
fn explicit_file_is_local_and_exclusive() {
    let p = Project::new("source-flag-invalid");
    p.write("main.phos", "def main():\n    print(1)\n");
    p.write("bad.input", "def main():\n    VALUE :=\n");
    p.rejects(&["--file", "bad.input"], "bad.input");
    for cmd in ["run", "build", "check", "emit", "bench"] {
        for args in [
            &["--file"][..],
            &["--file", "."],
            &["--file", "not-a-package#tool"],
            &["main.phos", "--file", "main.phos"],
            &["--file", "main.phos", "main.phos"],
            &["--file", "main.phos", "--file", "main.phos"],
        ] {
            let out = p.invoke(cmd, args);
            assert!(!out.status.success(), "{cmd} {args:?}: {out:?}");
        }
    }
}
