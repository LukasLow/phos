use super::cli_project::Project;
use std::path::PathBuf;
use std::process::Command;

fn build(p: &Project, args: &[&str], warm: bool) -> PathBuf {
    let output = p.invoke("build", args);
    assert!(output.status.success(), "{args:?}: {output:?}");
    let report = String::from_utf8(output.stdout).unwrap();
    assert!(!p.0.join("started").exists(), "build ran the program");
    assert_eq!(report.contains("module: 0/"), warm, "{report}");
    let path = report
        .split_once("]: ")
        .unwrap()
        .1
        .split_once(" |")
        .unwrap()
        .0;
    let path = PathBuf::from(path);
    assert!(path.is_file());
    path
}

#[cfg(all(target_os = "linux", target_arch = "x86_64", target_env = "gnu"))]
#[test]
fn native_assembly_view_uses_real_dev_and_prod_output_without_regular_cache_changes() {
    use std::collections::BTreeMap;
    fn snapshot(root: &std::path::Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
        fn walk(
            root: &std::path::Path,
            base: &std::path::Path,
            entries: &mut BTreeMap<PathBuf, Option<Vec<u8>>>,
        ) {
            for item in std::fs::read_dir(root).unwrap() {
                let item = item.unwrap();
                let path = item.path();
                let relative = path.strip_prefix(base).unwrap().to_owned();
                if item.file_type().unwrap().is_dir() {
                    entries.insert(relative, None);
                    walk(&path, base, entries);
                } else if item.file_type().unwrap().is_file() {
                    entries.insert(relative, Some(std::fs::read(&path).unwrap()));
                }
            }
        }
        let mut entries = BTreeMap::new();
        walk(root, root, &mut entries);
        entries
    }
    let p = Project::new("assembly-local");
    p.write(
        "phos.toml",
        "[package]\nname = \"meinproj\"\nversion = \"1.2.3\"\nphos = \"987.65.43\"\ndefault_profile = \"prod\"\n",
    );
    p.write(
        "alpha.phos",
        "def value(input Int) -> Int:\n    return input + 17\n",
    );
    p.write(
        "beta.phos",
        "def value(input Int) -> Int:\n    return input + 29\n",
    );
    p.write(
        "devonly.phos",
        "def chosen(input Int) -> Int:\n    return input + 41\n",
    );
    p.write(
        "main.phos",
        r#"import .alpha
import .beta
import build

comptime if build:PROFILE == "dev":
    import .devonly

def fib(value Int) -> Int:
    if value < 2:
        return value
    return fib(value - 1) + fib(value - 2)

def main():
    print(alpha:value(7), beta:value(7), fib(7))
"#,
    );
    let scratch = p.0.join("private-tmp");
    std::fs::create_dir(&scratch).unwrap();
    // Created before taking the snapshot; all assembly scratch must be removed.
    let invoke = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_phos"))
            .current_dir(&p.0)
            .env("PHOS_HOME", &p.0)
            .env("TMPDIR", &scratch)
            .args(["asm"])
            .args(args)
            .output()
            .unwrap()
    };
    let before = snapshot(&p.0);
    let first = invoke(&["main.phos", "--fn", "alpha::value", "-p", "dev"]);
    assert!(first.status.success(), "{first:?}");
    let alpha = String::from_utf8(first.stdout).unwrap();
    assert!(
        alpha.lines().next().unwrap().contains("5alpha5value:"),
        "{alpha}"
    );
    assert!(
        alpha.contains(".size") && !alpha.contains("4beta5value:"),
        "{alpha}"
    );
    let second = invoke(&["meinproj:main", "--fn", "beta::value", "-p", "dev"]);
    assert!(second.status.success(), "{second:?}");
    let beta = String::from_utf8(second.stdout).unwrap();
    assert!(
        beta.lines().next().unwrap().contains("4beta5value:") && !beta.contains("5alpha5value:"),
        "{beta}"
    );
    assert_ne!(alpha, beta);
    let active = invoke(&[
        "--file",
        "main.phos",
        "--fn",
        "devonly::chosen",
        "-p",
        "dev",
    ]);
    assert!(active.status.success(), "{active:?}");
    assert!(
        String::from_utf8_lossy(&active.stdout)
            .lines()
            .next()
            .unwrap()
            .contains("7devonly6chosen:")
    );
    let prod = invoke(&["main.phos", "--fn", "main::fib"]);
    assert!(prod.status.success(), "{prod:?}");
    let prod = String::from_utf8(prod.stdout).unwrap();
    assert!(
        prod.lines().next().unwrap().contains("8meinproj3fib:") && prod.contains(".size"),
        "{prod}"
    );
    assert_eq!(snapshot(&p.0), before);

    // Warm regular build cache, then compare every regular file and directory
    // before/after both supported and rejected assembly requests.
    let artifact = build(&p, &["main.phos", "-p", "dev"], false);
    let before = snapshot(&p.0);
    let again = invoke(&["main.phos", "--fn", "alpha::value", "-p", "dev"]);
    assert!(again.status.success(), "{again:?}");
    for args in [
        &["main.phos", "--fn", "main::missing"][..],
        &["main.phos", "--fn", "main::main"],
        &["main.phos", "--fn", "devonly::chosen", "-p", "prod"],
        &["main.phos", "--fn", "alpha::value", "-p", "staging"],
        &["main.phos", "--fn", "alpha::value", "--wasm"],
        &["main.phos", "--fn", "alpha::value", "--opt=s"],
        &["main.phos", "--fn", "alpha::value", "--lto=off"],
        &["main.phos", "--fn", "alpha::value", "--fn", "beta::value"],
        // Small functions disappear under the real default ThinLTO. Do not
        // replace them with a different build or emit the wrong symbol.
        &["main.phos", "--fn", "alpha::value", "-p", "prod"],
    ] {
        let out = invoke(args);
        assert!(
            !out.status.success() && out.stdout.is_empty(),
            "{args:?}: {out:?}"
        );
        assert!(!out.stderr.is_empty(), "{args:?}");
    }
    assert_eq!(snapshot(&p.0), before);
    assert_eq!(build(&p, &["main.phos", "-p", "dev"], true), artifact);
    let run = Command::new(artifact).current_dir(&p.0).output().unwrap();
    assert!(run.status.success());
    assert_eq!(run.stdout, b"24 36 13\n");
}

#[cfg(all(target_os = "linux", target_arch = "x86_64", target_env = "gnu"))]
#[test]
fn assembly_view_rejects_aliased_roots_and_unbounded_manifests_before_toolchain() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let p = Project::new("assembly-path-guard");
    let sibling = Project::new("assembly-path-sibling");
    let tools = Project::new("assembly-path-tools");
    let src =
        "def value(input Int) -> Int:\n    return input + 5\n\ndef main():\n    print(value(2))\n";
    p.write("main.phos", src);
    sibling.write("main.phos", src);
    // A fake compiler is only a tripwire: unsupported input must not invoke it.
    let rustc = tools.0.join("rustc");
    std::fs::write(
        &rustc,
        "#!/bin/sh\nprintf called > \"$RUSTC_MARKER\"\nexit 19\n",
    )
    .unwrap();
    std::fs::set_permissions(&rustc, std::fs::Permissions::from_mode(0o700)).unwrap();
    let marker = tools.0.join("called");
    let search = std::env::join_paths(
        std::iter::once(tools.0.clone())
            .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap();
    let scratch = p.0.join("scratch");
    std::fs::create_dir(&scratch).unwrap();
    let reject = |target: &[&str], expected: &str| {
        let out = Command::new(env!("CARGO_BIN_EXE_phos"))
            .current_dir(&p.0)
            .env("PHOS_HOME", &p.0)
            .env("TMPDIR", &scratch)
            .env("PATH", &search)
            .env("RUSTC_MARKER", &marker)
            .arg("asm")
            .args(target)
            .args(["--fn", "main::value", "-p", "dev"])
            .output()
            .unwrap();
        assert!(
            !out.status.success() && out.stdout.is_empty(),
            "{target:?}: {out:?}"
        );
        assert!(
            String::from_utf8_lossy(&out.stderr).contains(expected),
            "{target:?}: {out:?}"
        );
        assert!(!marker.exists() && !p.0.join("cache").exists());
        assert!(std::fs::read_dir(&scratch).unwrap().next().is_none());
    };
    let entry = p.0.join("main.phos");
    std::fs::remove_file(&entry).unwrap();
    symlink(sibling.0.join("main.phos"), &entry).unwrap();
    for args in [
        &["meinproj:main"][..],
        &["main.phos"],
        &["--file", "main.phos"],
    ] {
        reject(args, "Symlink");
    }
    std::fs::remove_file(&entry).unwrap();
    p.write("main.phos", src);
    let nested = p.0.join("nested");
    std::fs::create_dir(&nested).unwrap();
    p.write("nested/main.phos", src);
    reject(
        &["nested/main.phos"],
        "Manifest muss im gewählten Quellordner",
    );
    let manifest = p.0.join("phos.toml");
    std::fs::remove_file(&manifest).unwrap();
    std::fs::create_dir(&manifest).unwrap();
    for args in [
        &["meinproj:main"][..],
        &["main.phos"],
        &["--file", "main.phos"],
    ] {
        reject(args, "Manifest muss eine reguläre lokale Datei");
    }
    std::fs::remove_dir(&manifest).unwrap();
    symlink(sibling.0.join("phos.toml"), &manifest).unwrap();
    for args in [&["meinproj:main"][..], &["main.phos"]] {
        reject(args, "Manifest muss eine reguläre lokale Datei");
    }
    std::fs::remove_file(&manifest).unwrap();
    p.write(
        "phos.toml",
        &format!("name = \"meinproj\"\n#{}\n", "x".repeat(65_536)),
    );
    for args in [&["meinproj:main"][..], &["main.phos"]] {
        reject(args, "Manifest zu groß");
    }
    p.write(
        "phos.toml",
        "[package]\nname = 'meinproj'\nversion = '1.2.3'\nphos = '987.65.43'\n[deps]\nother = { path = '../other' }\n",
    );
    for args in [&["meinproj:main"][..], &["main.phos"]] {
        reject(args, "ohne Paketabhängigkeiten");
    }
}

#[cfg(not(all(target_os = "linux", target_arch = "x86_64", target_env = "gnu")))]
#[test]
fn assembly_view_rejects_unsupported_host_without_stdout() {
    let p = Project::new("assembly-unsupported-host");
    p.write(
        "main.phos",
        "def value(input Int) -> Int:\n    return input + 1\n",
    );
    let out = p.invoke("asm", &["main.phos", "--fn", "main::value"]);
    assert!(!out.status.success() && out.stdout.is_empty(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("Linux-x86_64-GNU"));
}

#[test]
fn assembly_view_rejects_malformed_arguments_without_stdout() {
    let p = Project::new("assembly-invalid");
    p.write("main.phos", "def main():\n    print(1)\n");
    for args in [
        &["--fn", "main::value"][..],
        &["main.phos"],
        &["main.phos", "--fn"],
        &["main.phos", "--fn", "main::value", "--target=wasm32-wasip1"],
    ] {
        let out = p.invoke("asm", args);
        assert!(
            !out.status.success() && out.stdout.is_empty(),
            "{args:?}: {out:?}"
        );
    }
    assert!(!p.0.join("cache").exists());
}

#[test]
fn executable_is_built_without_running_and_reused() {
    let p = Project::new("build-bin");
    p.write(
        "app.phos",
        r#"def!rs mark():
    rs() { std::fs::write("started", b"yes").unwrap(); }

def main():
    mark()
    print("started")
"#,
    );
    for (module, file) in [
        (&["meinproj:app"][..], &["./app.phos"][..]),
        (
            &["meinproj:app", "-p", "prod"],
            &["./app.phos", "-p", "prod"],
        ),
    ] {
        let path = build(&p, module, false);
        assert_eq!(path, build(&p, file, true));
        let out = Command::new(path).current_dir(&p.0).output().unwrap();
        assert!(out.status.success());
        assert_eq!(out.stdout, b"started\n");
        std::fs::remove_file(p.0.join("started")).unwrap();
    }
}

#[test]
fn package_libraries_are_compiled_and_cached() {
    let p = Project::new("build-lib");
    p.write(
        "server/__init__.phos",
        "def answer() -> Int:\n    return 42\n",
    );
    p.write("__init__.phos", "from .server include answer\n");
    p.write(
        "consumer.rs",
        "fn main() { assert_eq!(built::answer(), 42); }",
    );
    for target in ["meinproj", "meinproj:server"] {
        for args in [&[target][..], &[target, "-p", "prod"]] {
            let path = build(&p, args, false);
            assert_eq!(path.extension().unwrap(), "rlib");
            let consumer = Command::new("rustc")
                .current_dir(&p.0)
                .args(["--edition=2024", "consumer.rs", "--extern"])
                .arg(format!("built={}", path.display()))
                .args(["-L", "dependency=cache/std/runtime"])
                .args(["-L", "dependency=cache/caches/meinproj/dev/server"])
                .output()
                .unwrap();
            assert!(consumer.status.success(), "{args:?}: {consumer:?}");
            assert!(
                Command::new(p.0.join("consumer"))
                    .status()
                    .unwrap()
                    .success()
            );
            assert_eq!(path, build(&p, args, true));
            assert!(!p.invoke("run", args).status.success());
        }
    }
}

#[test]
fn imported_main_does_not_make_a_library_executable() {
    let p = Project::new("build-import");
    p.write("app.phos", "def main():\n    print(1)\n");
    p.write("lib.phos", "import .app\n");
    for args in [&["lib.phos"][..], &["meinproj:lib", "-p", "prod"]] {
        let path = build(&p, args, false);
        assert_eq!(path.extension().unwrap(), "rlib");
        let copy = p.0.join("copy.rlib");
        let mut with_output = args.to_vec();
        with_output.extend(["-o", copy.to_str().unwrap()]);
        assert_eq!(build(&p, &with_output, true), copy);
        assert_eq!(std::fs::read(path).unwrap(), std::fs::read(copy).unwrap());
    }
}

#[test]
fn rejects_ambiguous_and_invalid_targets() {
    let p = Project::new("build-errors");
    for file in ["main.phos", "sub.phos", "sub/__init__.phos"] {
        p.write(file, "def main():\n    print(1)\n");
    }
    for args in [
        &["."][..],
        &["./sub"],
        &["meinproj/sub"],
        &["other/main"],
        &["meinproj:sub"],
        &["meinproj"],
        &["missing.phos"],
        &["main.phos", "sub.phos"],
    ] {
        let out = p.invoke("build", args);
        assert!(!out.status.success(), "{args:?}: {out:?}");
        assert!(!String::from_utf8_lossy(&out.stderr).contains("run-Ziel"));
    }
}

#[test]
fn default_build_and_graph_prefer_main_then_fall_back_to_module() {
    let p = Project::new("build-implicit");
    assert!(!p.invoke("build", &[]).status.success());
    p.write("__init__.phos", "def main():\n    print(42)\n");
    for (name, expected) in [("__init__.phos", "42\n"), ("main.phos", "17\n")] {
        if name == "main.phos" {
            p.write(name, "def main():\n    print(17)\n");
        }
        let path = build(&p, &[], false);
        assert_eq!(path, build(&p, &[name], true));
        assert_eq!(
            Command::new(path).output().unwrap().stdout,
            expected.as_bytes()
        );
        let graph = p.invoke("mod graph", &[]);
        let explicit = p.invoke("mod graph", &[name]);
        assert!(
            graph.status.success() && explicit.status.success(),
            "{graph:?} {explicit:?}"
        );
        assert_eq!(graph.stdout, explicit.stdout);
    }
}

#[test]
fn build_dot_requires_a_unique_initializer_in_the_working_directory() {
    let p = Project::new("build-dot-init");
    p.write("main.phos", "def main():\n    print(1)\n");
    let missing = p.invoke("build", &["."]);
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("__init__.phos"));
    p.write("__init__.phos", "def main():\n    print(42)\n");
    for profile in ["dev", "prod"] {
        let path = build(&p, &[".", "-p", profile], false);
        assert_eq!(path, build(&p, &["./__init__.phos", "-p", profile], true));
        assert_eq!(Command::new(path).output().unwrap().stdout, b"42\n");
    }
    assert!(!p.invoke("run", &["."]).status.success());
    p.write("__init__.phos", "def value() -> Int:\n    return 7\n");
    assert_eq!(build(&p, &["."], false).extension().unwrap(), "rlib");
}

#[test]
fn build_requires_colons_in_module_names_but_accepts_file_paths() {
    let p = Project::new("build-colon");
    p.write("tools/app.phos", "def main():\n    print(1)\n");
    p.write("main.phos", "def main():\n    print(42)\n");
    let invalid = p.invoke("build", &["meinproj/main"]);
    assert!(!invalid.status.success());
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("projekt[:modul]"));
    let path = build(&p, &["meinproj:tools:app"], false);
    assert_eq!(path, build(&p, &["./tools/app.phos"], true));
    for name in [
        "meinproj/tools/app",
        "meinproj:tools/app",
        "meinproj/tools:app",
        "meinproj::app",
        "other:tools:app",
    ] {
        assert!(!p.invoke("build", &[name]).status.success());
    }
}
#[test]
fn native_lto_rejects_unsupported_options_before_artifacts() {
    let p = Project::new("prod-lto-invalid");
    p.write("main.phos", "def main():\n    print(1)\n");
    p.write("lib.phos", "def answer() -> Int:\n    return 42\n");
    for (command, args) in [
        ("build", &["main.phos", "--lto", "thin"][..]),
        ("build", &["main.phos", "-p", "dev", "--lto=off"]),
        ("run", &["main.phos", "-p", "stage", "--lto", "thin"]),
        ("build", &["main.phos", "-p", "prod", "--lto"]),
        ("build", &["main.phos", "-p", "prod", "--lto=other"]),
        (
            "build",
            &["main.phos", "-p", "prod", "--lto=thin", "--lto", "off"],
        ),
        ("check", &["main.phos", "-p", "prod", "--lto=thin"]),
        ("emit", &["main.phos", "-p", "prod", "--lto=off"]),
        ("mod graph", &["main.phos", "-p", "prod", "--lto=thin"]),
    ] {
        let out = p.invoke(command, args);
        assert!(!out.status.success(), "{command} {args:?}: {out:?}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("--lto"),
            "{out:?}"
        );
        assert!(!p.0.join("cache").exists(), "{command} {args:?}");
    }
    let lib = p.invoke("build", &["lib.phos", "-p", "prod", "--lto=thin"]);
    assert!(!lib.status.success());
    assert!(
        String::from_utf8_lossy(&lib.stderr).contains("keine rlib"),
        "{lib:?}"
    );
    assert!(!p.0.join("cache/caches/meinproj/prod").exists());
}

#[cfg(unix)]
fn logged_compiler(p: &Project) -> (PathBuf, impl Fn(&str) -> Command + '_) {
    use std::os::unix::fs::PermissionsExt;
    p.write(
        "lib/fixture/io/__init__.phos",
        "from .errors include IoErr\n",
    );
    p.write(
        "lib/fixture/io/errors.phos",
        "type IoErr one:\n    NotFound\n",
    );
    p.write(
        "rustc",
        r#"#!/bin/sh
echo "$*" >> "$LOG"
PATH="$ORIGINAL_PATH" exec rustc "$@"
"#,
    );
    std::fs::set_permissions(p.0.join("rustc"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let original = std::env::var_os("PATH").unwrap();
    let path =
        std::env::join_paths(std::iter::once(p.0.clone()).chain(std::env::split_paths(&original)))
            .unwrap();
    let log = p.0.join("commands");
    let logged_command = move |cache: &str| {
        std::fs::write(&log, "").unwrap();
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_phos"));
        cmd.current_dir(&p.0)
            .env("PHOS_HOME", p.0.join(cache))
            .env("PHOS_STDLIB", p.0.join("lib"))
            .env("ORIGINAL_PATH", &original)
            .env("PATH", &path)
            .env("LOG", &log);
        cmd
    };
    (p.0.join("commands"), logged_command)
}

#[cfg(unix)]
#[test]
fn native_prod_defaults_to_thin_and_keeps_off_optimized_and_separate() {
    let p = Project::new("prod-lto");
    p.write(
        "main.phos",
        "from fixture:io import IoErr\nimport build\n\ndef main():\n    print(IoErr.NotFound,build:PROFILE)\n",
    );
    let (log, logged_command) = logged_compiler(&p);
    let build_mode = |cache: &str, mode: Option<&str>, cold_app: bool, cold_lib: bool| {
        let mut cmd = logged_command(cache);
        cmd.args(["build", "main.phos", "-p", "prod"]);
        if let Some(mode) = mode {
            cmd.arg(format!("--lto={mode}"));
        }
        let out = cmd.output().unwrap();
        assert!(out.status.success(), "{mode:?}: {out:?}");
        let report = String::from_utf8(out.stdout).unwrap();
        assert_eq!(report.contains("module: 0/"), !cold_app, "{report}");
        let artifact = PathBuf::from(
            report
                .split_once("]: ")
                .unwrap()
                .1
                .split_once(" |")
                .unwrap()
                .0,
        );
        let run = Command::new(&artifact).current_dir(&p.0).output().unwrap();
        assert!(run.status.success(), "{run:?}");
        assert_eq!(run.stdout, b"NotFound prod\n");

        let commands = std::fs::read_to_string(&log).unwrap();
        let app: Vec<_> = commands
            .lines()
            .filter(|line| line.contains("--crate-name meinproj"))
            .collect();
        assert_eq!(app.len(), usize::from(cold_app), "{commands}");
        if let Some(line) = app.first() {
            assert!(
                line.contains("opt-level=3") && line.contains("-Coverflow-checks=yes"),
                "{line}"
            );
            assert_eq!(line.contains("-Clto=off"), mode == Some("off"), "{line}");
            assert_eq!(line.contains("-Clto=thin"), mode != Some("off"), "{line}");
            assert_eq!(
                line.contains("-Cembed-bitcode=yes"),
                mode != Some("off"),
                "{line}"
            );
        }
        for name in [
            "--crate-name=phos_runtime",
            "--crate-name phos_std_fixture__io",
        ] {
            let libraries: Vec<_> = commands
                .lines()
                .filter(|line| line.contains(name))
                .collect();
            assert_eq!(
                libraries.len(),
                usize::from(cold_lib),
                "{mode:?}: {commands}"
            );
            if let Some(line) = libraries.first() {
                assert!(
                    line.contains("-Copt-level=3") && line.contains("-Coverflow-checks=yes"),
                    "{line}"
                );
                assert!(!line.contains("-Clto="), "{line}");
                assert_eq!(
                    line.contains("-Cembed-bitcode=yes"),
                    mode != Some("off"),
                    "{line}"
                );
            }
        }
        artifact
    };
    let default = build_mode("cache", None, true, true);
    let off = build_mode("cache", Some("off"), true, true);
    let thin = build_mode("cache", Some("thin"), false, false);
    assert_ne!(thin, off);
    assert_eq!(thin, default);
    assert_eq!(off, build_mode("cache", Some("off"), false, false));
    assert_eq!(thin, build_mode("cache", Some("thin"), false, false));
    assert_eq!(default, build_mode("cache", None, false, false));
    p.write(
        "phos.toml",
        "name = \"meinproj\"\ndefault_profile = \"prod\"\n",
    );
    for (cache, args, mode, expected) in [
        ("clean-thin", &["run", "main.phos"][..], "thin", &thin),
        (
            "clean-off",
            &["run", "main.phos", "--lto", "off"],
            "off",
            &off,
        ),
    ] {
        let run = logged_command(cache).args(args).output().unwrap();
        assert!(run.status.success(), "{run:?}");
        assert_eq!(run.stdout, b"NotFound prod\n");
        let commands = std::fs::read_to_string(&log).unwrap();
        let link = commands
            .lines()
            .find(|line| line.contains("--crate-name meinproj"))
            .expect("cold run must link the program");
        assert!(link.contains(&format!("-Clto={mode}")), "{link}");
        let reused = build_mode(cache, Some(mode), false, false);
        assert_eq!(expected.file_name(), reused.file_name());
    }
    let run = logged_command("cache")
        .args(["run", "main.phos", "--lto", "thin"])
        .output()
        .unwrap();
    assert!(run.status.success(), "{run:?}");
    assert_eq!(run.stdout, b"NotFound prod\n");
    let commands = std::fs::read_to_string(&log).unwrap();
    assert!(!commands.contains("--crate-name"), "{commands}");

    p.write("lib.phos", "def answer() -> Int:\n    return 42\n");
    for (target, profile) in [("lib.phos", "prod"), ("main.phos", "dev")] {
        let out = logged_command("other")
            .args(["build", target, "-p", profile])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let commands = std::fs::read_to_string(&log).unwrap();
        assert!(commands.contains("--crate-name"), "{commands}");
        assert!(!commands.contains("-Clto="), "{commands}");
        assert!(!commands.contains("-Cembed-bitcode=yes"), "{commands}");
    }
}

#[cfg(unix)]
#[test]
fn runtime_and_stdlib_follow_profile_and_reuse_matching_artifacts() {
    let p = Project::new("runtime-profile");
    p.write(
        "main.phos",
        "from fixture:io import IoErr\n\ndef main():\n    print(IoErr.NotFound)\n",
    );
    let (log, logged_command) = logged_compiler(&p);
    for (profile, level, cold) in [
        ("dev", 0, true),
        ("prod", 3, true),
        ("dev", 0, false),
        ("prod", 3, false),
    ] {
        let out = logged_command("home")
            .args(["run", "main.phos", "-p", profile])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        assert_eq!(out.stdout, b"NotFound\n");
        let commands = std::fs::read_to_string(&log).unwrap();
        for name in [
            "--crate-name=phos_runtime",
            "--crate-name phos_std_fixture__io",
        ] {
            let builds: Vec<_> = commands
                .lines()
                .filter(|line| line.contains(name))
                .collect();
            assert_eq!(builds.len(), usize::from(cold), "{profile}: {commands}");
            if cold {
                assert!(
                    builds[0].contains(&format!("-Copt-level={level}"))
                        && builds[0].contains("-Coverflow-checks=yes"),
                    "{profile}: {commands}"
                );
            }
        }
    }
}
