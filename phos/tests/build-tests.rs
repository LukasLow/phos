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
    p.write("__init__.phos", "from .server import answer\n");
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
        "from .errors import IoErr\n",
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

#[test]
fn native_size_optimization_preserves_profile_debug_assertions() {
    let p = Project::new("native-size-debug-assertions");
    p.write(
        "helper.phos",
        "def!rs flag() -> Bool:\n    return rs() -> Bool { cfg!(debug_assertions) }\n",
    );
    p.write(
        "main.phos",
        r#"import .helper

def!rs flag() -> Bool:
    return rs() -> Bool { cfg!(debug_assertions) }

def main():
    print(flag(), helper:flag())
"#,
    );
    for (profile, expected) in [
        ("dev", "true true\n"),
        ("staging", "true true\n"),
        ("prod", "false false\n"),
    ] {
        let base = p.invoke("run", &["main.phos", "-p", profile]);
        assert!(base.status.success(), "{profile}: {base:?}");
        assert_eq!(base.stdout, expected.as_bytes(), "{profile}");
        for opt in ["s", "z"] {
            let out = p.invoke("run", &["main.phos", "-p", profile, "--opt", opt]);
            assert!(out.status.success(), "{profile} {opt}: {out:?}");
            assert_eq!(out.stdout, base.stdout, "{profile} {opt}");
        }
    }
}

#[test]
fn native_size_options_build_libraries_and_keep_checked_overflow() {
    let p = Project::new("native-size-library-overflow");
    p.write("lib.phos", "def answer() -> Int:\n    return 42\n");
    p.write(
        "main.phos",
        "def main():\n    value I8 := 127\n    print(value + 1)\n",
    );
    for profile in ["dev", "prod"] {
        for opt in ["s", "z"] {
            let args = ["lib.phos", "-p", profile, "--opt", opt];
            let artifact = build(&p, &args, false);
            assert_eq!(artifact.extension().unwrap(), "rlib");
            assert_eq!(artifact, build(&p, &args, true));
            let out = p.invoke("run", &["main.phos", "-p", profile, "--opt", opt]);
            assert_eq!(out.status.code(), Some(1), "{profile} {opt}: {out:?}");
            assert!(
                String::from_utf8_lossy(&out.stderr).contains("Überlauf"),
                "{out:?}"
            );
        }
    }
}

#[test]
fn native_size_options_reject_invalid_unsupported_and_external_targets() {
    let p = Project::new("native-size-invalid");
    p.write("main.phos", "def main():\n    print(1)\n");
    for (command, args) in [
        ("build", &["main.phos", "--opt"][..]),
        ("build", &["main.phos", "--opt="]),
        ("build", &["main.phos", "--opt=3"]),
        ("run", &["main.phos", "--opt", "S"]),
        ("build", &["main.phos", "--opt=s", "--opt", "z"]),
        ("check", &["main.phos", "--opt=s"]),
        ("emit", &["main.phos", "--opt=z"]),
        ("mod graph", &["main.phos", "--opt=s"]),
        ("run", &["example.invalid#app", "--opt=z"]),
        (
            "build",
            &["main.phos", "-p", "dev", "--opt=s", "--lto=thin"],
        ),
    ] {
        let out = p.invoke(command, args);
        assert!(!out.status.success(), "{command} {args:?}: {out:?}");
        let diagnostic = String::from_utf8_lossy(&out.stderr);
        let expected = if args.contains(&"--lto=thin") {
            "--lto"
        } else {
            "--opt"
        };
        assert!(diagnostic.contains(expected), "{diagnostic}");
        assert!(!p.0.join("cache").exists(), "{command} {args:?}");
    }

    use phos::comptime::{BuildContext, SizeOptimization};
    use phos::driver::{CompileError, Driver};
    let mut context = BuildContext::for_host("dev")
        .with_arch("wasm32")
        .with_os("wasm");
    context.size_optimization = Some(SizeOptimization::S);
    let driver = Driver::with_cache_dir(p.0.join("direct-cache")).unwrap();
    let result = driver.build_with_context(&p.0.join("missing.phos"), None, &context);
    assert!(
        matches!(result, Err(CompileError::Frontend(ref text)) if text.contains("--opt")),
        "{result:?}"
    );

    let context = BuildContext::for_host("prod");
    let unchanged = format!("ctx:strict-members-v4:prod:{}:{}", context.os, context.arch);
    assert_eq!(context.cache_key(), unchanged);
    for opt in [SizeOptimization::S, SizeOptimization::Z] {
        let mut selected = context.clone();
        selected.size_optimization = Some(opt);
        assert_eq!(
            selected.cache_key(),
            format!("{unchanged}:opt-{}", opt.level())
        );
    }
}

#[cfg(unix)]
#[test]
fn native_size_flags_and_lto_are_independent_with_warm_artifact_reuse() {
    use std::collections::{HashMap, HashSet};
    let p = Project::new("native-size-matrix");
    p.write("helper.phos", "def value() -> Int:\n    return 17\n");
    p.write("main.phos", "from fixture:io import IoErr\nimport .helper\nimport build\n\ndef main():\n    print(helper:value(), IoErr.NotFound, build:PROFILE)\n");
    let (log, logged_command) = logged_compiler(&p);
    let mut paths = HashMap::new();
    let mut runtime_flags = HashSet::new();
    let variants = [
        ("dev", None, None),
        ("dev", Some("s"), None),
        ("dev", Some("z"), None),
        ("prod", None, None),
        ("prod", Some("s"), None),
        ("prod", Some("z"), None),
        ("prod", None, Some("off")),
        ("prod", Some("s"), Some("off")),
        ("prod", Some("z"), Some("off")),
        ("prod", None, Some("thin")),
        ("prod", Some("s"), Some("thin")),
        ("prod", Some("z"), Some("thin")),
        ("staging", Some("s"), None),
    ];
    for repeat in [false, true] {
        for (profile, opt, lto) in variants {
            let effective_lto = if profile == "prod" {
                Some(lto.unwrap_or("thin"))
            } else {
                None
            };
            let key = (profile, opt, effective_lto);
            let cold = !paths.contains_key(&key);
            let mut cmd = logged_command("cache");
            cmd.args(["build", "main.phos", "-p", profile]);
            if let Some(opt) = opt {
                if repeat {
                    cmd.args(["--opt", opt]);
                } else {
                    cmd.arg(format!("--opt={opt}"));
                }
            }
            if let Some(lto) = lto {
                cmd.arg(format!("--lto={lto}"));
            }
            let out = cmd.output().unwrap();
            assert!(out.status.success(), "{key:?}: {out:?}");
            let report = String::from_utf8(out.stdout).unwrap();
            assert_eq!(report.contains("module: 0/"), !cold, "{key:?}: {report}");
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
            assert!(run.status.success(), "{key:?}: {run:?}");
            assert_eq!(run.stdout, format!("17 NotFound {profile}\n").as_bytes());
            assert!(std::fs::metadata(&artifact).unwrap().len() > 0);
            let commands = std::fs::read_to_string(&log).unwrap();
            if cold {
                assert!(!paths.values().any(|old| old == &artifact), "{key:?}");
                paths.insert(key, artifact);
            } else {
                assert_eq!(paths[&key], artifact);
                assert!(!commands.contains("--crate-name"), "{key:?}: {commands}");
                continue;
            }
            let level = opt.unwrap_or(if profile == "prod" { "3" } else { "0" });
            let thin = effective_lto == Some("thin");
            let debug_explicit = opt.is_some() && profile != "prod";
            let runtime_cold = runtime_flags.insert((level, thin, debug_explicit));
            let runtime = commands
                .lines()
                .find(|line| line.contains("--crate-name=phos_runtime"));
            assert_eq!(runtime.is_some(), runtime_cold, "{key:?}: {commands}");
            let stdlib = commands
                .lines()
                .find(|line| line.contains("--crate-name phos_std_fixture__io"))
                .expect("cold stdlib");
            for line in runtime.into_iter().chain([stdlib]) {
                assert!(
                    line.contains(&format!("-Copt-level={level}"))
                        && line.contains("-Coverflow-checks=yes"),
                    "{line}"
                );
                assert_eq!(line.contains("-Cembed-bitcode=yes"), thin, "{line}");
                assert_eq!(
                    line.contains("-Cdebug-assertions=yes"),
                    debug_explicit,
                    "{line}"
                );
                assert!(!line.contains("-Clto="), "{line}");
            }
            let app: Vec<_> = commands
                .lines()
                .filter(|line| {
                    line.contains("--crate-name meinproj")
                        || line.contains("--crate-name main ")
                        || line.contains("--crate-name helper ")
                })
                .collect();
            assert_eq!(
                app.len(),
                if profile == "prod" { 1 } else { 2 },
                "{key:?}: {commands}"
            );
            for line in app {
                assert!(line.contains("-Coverflow-checks=yes"), "{line}");
                if opt.is_some() || profile == "prod" {
                    assert!(line.contains(&format!("opt-level={level}")), "{line}");
                } else {
                    assert!(!line.contains("opt-level="), "{line}");
                }
                assert_eq!(
                    line.contains("-Cdebug-assertions=yes"),
                    debug_explicit,
                    "{line}"
                );
                assert_eq!(line.contains("-Clto=thin"), thin, "{line}");
                assert_eq!(
                    line.contains("-Clto=off"),
                    effective_lto == Some("off"),
                    "{line}"
                );
                assert_eq!(line.contains("-Cembed-bitcode=yes"), thin, "{line}");
            }
        }
    }
    // Run shares the same cache and accepts the separate value syntax.
    let out = logged_command("cache")
        .args([
            "run",
            "main.phos",
            "-p",
            "prod",
            "--opt",
            "s",
            "--lto",
            "thin",
        ])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, b"17 NotFound prod\n");
    assert!(
        !std::fs::read_to_string(&log)
            .unwrap()
            .contains("--crate-name")
    );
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
