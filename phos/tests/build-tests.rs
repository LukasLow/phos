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

#[test]
fn explicit_host_target_reuses_the_default_profile_artifact() {
    // The target matrix covers these ten planning triples. An unlisted host
    // remains usable without flags but must not be forced into the matrix.
    let host = env!("PHOS_COMPILED_TARGET");
    let aliases: &[&str] = match host {
        "x86_64-unknown-linux-gnu" => &["--linux", "--amd64"],
        "aarch64-unknown-linux-gnu" => &["--linux", "--arm64"],
        "x86_64-unknown-linux-musl" => &["--linux", "--amd64", "--musl"],
        "aarch64-unknown-linux-musl" => &["--linux", "--arm64", "--musl"],
        "x86_64-apple-darwin" => &["--macos", "--x86_64"],
        "aarch64-apple-darwin" => &["--darwin", "--aarch64"],
        "x86_64-pc-windows-msvc" => &["--windows", "--amd64"],
        "aarch64-pc-windows-msvc" => &["--windows", "--arm64"],
        _ => return,
    };
    let p = Project::new("explicit-host-target");
    p.write(
        "main.phos",
        "import build\ndef main():\n    print(build:OS, build:ARCH, build:PROFILE)\n",
    );
    for profile in ["dev", "prod"] {
        let artifact = build(&p, &["main.phos", "-p", profile], false);
        let mut flags = vec!["-p", profile, "main.phos"];
        flags.extend_from_slice(aliases);
        assert_eq!(artifact, build(&p, &flags, true));
        assert_eq!(
            artifact,
            build(&p, &["--target", host, "main.phos", "-p", profile], true)
        );
        let run = Command::new(artifact).output().unwrap();
        assert!(run.status.success(), "{run:?}");
        assert_eq!(
            String::from_utf8(run.stdout).unwrap().trim(),
            format!(
                "{} {} {profile}",
                phos::comptime::BuildContext::host_os(),
                phos::comptime::BuildContext::host_arch()
            )
        );
        let check = p.invoke(
            "check",
            &["--target", host, "main.phos", "--timings", "-p", profile],
        );
        assert!(check.status.success(), "{check:?}");
        assert!(
            String::from_utf8_lossy(&check.stderr)
                .contains("process rustc-target-probe attempted=2 launched=2 completed=2 failed=0")
        );
    }
}

#[test]
fn invalid_or_foreign_targets_do_not_touch_cache_or_output() {
    let p = Project::new("foreign-target");
    p.write("good-output", "unchanged");
    let foreign = if env!("PHOS_COMPILED_TARGET") == "x86_64-unknown-linux-gnu" {
        "aarch64-unknown-linux-gnu"
    } else {
        "x86_64-unknown-linux-gnu"
    };
    for (flags, detail) in [
        (&["--target", foreign][..], foreign),
        (&["--wasm"][..], "wasm32-wasip1"),
        (
            &["--target", "wasm32-unknown-unknown"],
            "wasm32-unknown-unknown",
        ),
        (&["--wasm", "--amd64"], "nicht mit nativer CPU"),
        (&["--windows", "--musl"], "--musl ist nur"),
        (&["--linux", "--linux"], "Wiederholte"),
        (&["--darwin", "--macos"], "Wiederholte"),
        (&["--arm64", "--aarch64"], "Wiederholte"),
        (
            &["--target", "x86_64-unknown-linux-gnu", "--linux"],
            "exklusiv",
        ),
        (&["--target", "unknown"], "Unbekanntes Ziel"),
        (&["--target", "--timings"], "--target benötigt"),
        (&["--target"], "--target benötigt"),
    ] {
        for command in ["build", "check"] {
            let mut args = vec!["missing.phos"];
            if command == "build" {
                args.extend(["-o", "good-output"]);
            }
            args.extend_from_slice(flags);
            let failure = p.invoke(command, &args);
            assert!(
                !failure.status.success() && failure.stdout.is_empty(),
                "{failure:?}"
            );
            let diagnostic = String::from_utf8_lossy(&failure.stderr);
            assert!(diagnostic.contains(detail), "{flags:?}: {diagnostic}");
            if matches!(flags, ["--wasm"] | ["--target", "wasm32-unknown-unknown"])
                || flags == ["--target", foreign]
            {
                assert!(diagnostic.contains("Kein Host-Fallback"), "{diagnostic}");
            }
            assert_eq!(
                std::fs::read(p.0.join("good-output")).unwrap(),
                b"unchanged"
            );
            assert!(
                !p.0.join("cache").exists(),
                "unexpected cache for {flags:?}"
            );
        }
    }
    for command in ["run", "emit", "test"] {
        assert!(
            !p.invoke(command, &["missing.phos", "--wasm"])
                .status
                .success()
        );
    }
}

#[test]
fn target_inventory_and_help_are_standalone() {
    let p = Project::new("target-inventory");
    std::fs::remove_file(p.0.join("phos.toml")).unwrap();
    for command in ["build", "check"] {
        let listed = p.invoke(command, &["--list-targets"]);
        assert!(listed.status.success(), "{listed:?}");
        let report = String::from_utf8(listed.stdout).unwrap();
        assert!(report.contains("Phos-Host: "));
        assert!(report.contains("--darwin/--macos"));
        assert_eq!(
            report
                .lines()
                .filter(|line| line.contains("\tRust-std:"))
                .count(),
            10
        );
        for triple in ["wasm32-wasip1", "wasm32-unknown-unknown"] {
            let row = report
                .lines()
                .find(|line| line.starts_with(triple))
                .unwrap();
            assert!(row.contains("check/build nicht verfügbar"), "{row}");
        }
        let help = p.invoke(command, &["--help"]);
        assert!(help.status.success());
        let help = String::from_utf8(help.stdout).unwrap();
        for flag in ["--wasm", "--target", "--list-targets"] {
            assert!(help.contains(flag), "{help}");
        }
        assert!(
            !p.invoke(command, &["--list-targets", "--timings"])
                .status
                .success()
        );
        assert!(
            !p.invoke(command, &["--list-targets", "main.phos"])
                .status
                .success()
        );
        assert!(!p.0.join("cache").exists());
    }
}

#[cfg(unix)]
#[test]
fn explicit_host_target_validates_the_actual_rustc_before_compiling() {
    use std::{fs, os::unix::fs::PermissionsExt};

    let host = env!("PHOS_COMPILED_TARGET");
    if !matches!(
        host,
        "x86_64-unknown-linux-gnu"
            | "aarch64-unknown-linux-gnu"
            | "x86_64-unknown-linux-musl"
            | "aarch64-unknown-linux-musl"
            | "x86_64-apple-darwin"
            | "aarch64-apple-darwin"
    ) {
        return;
    }
    let p = Project::new("target-toolchain");
    p.write("main.phos", "def main():\n    print(1)\n");
    p.write(
        "rustc",
        "#!/bin/sh\nprintf '%s\\n' \"$1\" >> \"$LOG\"\ncase \"$1\" in\n  -vV) printf 'host: %s\\n' \"$REPORTED_HOST\";;\n  --print) printf '%s\\n' \"$MISSING_STDLIB\";;\n  *) exit 99;;\nesac\n",
    );
    fs::set_permissions(p.0.join("rustc"), fs::Permissions::from_mode(0o755)).unwrap();
    let log = p.0.join("calls");
    for (reported_host, expected_calls, detail) in [
        ("other", "-vV\n", "Kein Host-Fallback"),
        (host, "-vV\n--print\n", "Rust-std-Komponente"),
    ] {
        fs::write(&log, "").unwrap();
        let failure = Command::new(env!("CARGO_BIN_EXE_phos"))
            .current_dir(&p.0)
            .env("PATH", &p.0)
            .env("PHOS_HOME", &p.0)
            .env("LOG", &log)
            .env("REPORTED_HOST", reported_host)
            .env("MISSING_STDLIB", p.0.join("not-installed"))
            .args(["build", "main.phos", "--target", host])
            .output()
            .unwrap();
        assert!(
            !failure.status.success() && failure.stdout.is_empty(),
            "{failure:?}"
        );
        assert!(
            String::from_utf8_lossy(&failure.stderr).contains(detail),
            "{failure:?}"
        );
        assert_eq!(fs::read_to_string(&log).unwrap(), expected_calls);
        assert!(!p.0.join("cache").exists());
    }
}
