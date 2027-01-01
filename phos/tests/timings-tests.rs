use super::cli_project::Project;
use std::process::Command;

fn run(p: &Project, command: &str, args: &[&str]) -> (String, String) {
    let out = p.invoke(command, args);
    assert!(out.status.success(), "{out:?}");
    (
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}
fn artifact(report: &str) -> &str {
    report
        .split_once("]: ")
        .unwrap()
        .1
        .split_once(" |")
        .unwrap()
        .0
}
fn has_phase(report: &str, phase: &str) -> bool {
    report
        .lines()
        .any(|line| line.starts_with(&format!("timing {phase} ")))
}
#[test]
fn check_and_build_timings_follow_actual_cache_work() {
    let p = Project::new("timings-cache");
    p.write(
        "main.phos",
        "from .helper import number\ndef main():\n    print(number())\n",
    );
    p.write("helper.phos", "def number() -> Int:\n    return 7\n");
    let (_, cold) = run(&p, "check", &[".", "--timings"]);
    for phase in [
        "cli-start",
        "toolchain-detection",
        "session-start",
        "filesystem",
        "cache-validation",
        "hashing",
        "parsing",
        "type-analysis",
        "codegen",
        "rustc-launch",
        "rustc-compile-wait",
    ] {
        assert!(has_phase(&cold, phase), "{phase}: {cold}");
    }
    assert!(
        cold.contains("cache-total check-module hits=0 misses=2 invalidated=0"),
        "{cold}"
    );
    let (_, warm) = run(&p, "check", &["--timings", "."]);
    assert!(
        warm.contains("cache-total check-module hits=2 misses=0 invalidated=0"),
        "{warm}"
    );
    assert!(!has_phase(&warm, "rustc-launch"));
    p.write("helper.phos", "def number() -> Int:\n    return 8\n");
    let (_, changed) = run(&p, "check", &[".", "--timings"]);
    assert!(
        changed.contains("cache-total check-module hits=1 misses=1 invalidated=1"),
        "{changed}"
    );
    assert!(changed.contains("previous-body-fingerprint"));
    for profile in ["dev", "prod"] {
        let (cold_stdout, cold) = run(&p, "build", &["main.phos", "-p", profile, "--timings"]);
        assert!(has_phase(&cold, "rustc-compile-link-wait"), "{cold}");
        let (warm_stdout, warm) = run(&p, "build", &["--timings", "main.phos", "-p", profile]);
        assert_eq!(artifact(&cold_stdout), artifact(&warm_stdout));
        assert!(has_phase(&warm, "codegen"), "{warm}");
        assert!(!has_phase(&warm, "rustc-launch"), "{warm}");
        let (plain_stdout, plain_err) = run(&p, "build", &["main.phos", "-p", profile]);
        assert_eq!(artifact(&plain_stdout), artifact(&cold_stdout));
        assert!(!plain_err.contains("Timings (ms, wall)"));
        assert_eq!(
            Command::new(artifact(&plain_stdout))
                .output()
                .unwrap()
                .stdout,
            b"8\n"
        );
    }
}
#[test]
fn test_timings_and_error_paths_preserve_exit_and_output() {
    let p = Project::new("timings-error");
    p.write(
        "main.phos",
        "test \"pass\":\n    assert 1 == 1\ntest \"fail\":\n    assert 1 == 2\n",
    );
    let plain = p.invoke("test", &[]);
    let timed = p.invoke("test", &["--timings"]);
    assert_eq!(plain.status.code(), Some(1));
    assert_eq!(timed.status.code(), plain.status.code());
    assert_eq!(timed.stdout, plain.stdout);
    let report = String::from_utf8(timed.stderr).unwrap();
    let normalize = |text: &str| {
        text.lines()
            .map(|line| {
                if line.starts_with("thread 'main' (")
                    && let Some((_, rest)) = line.split_once(") panicked at ")
                {
                    return format!("thread 'main' (ID) panicked at {rest}");
                }
                line.to_owned()
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    let (diagnostics, _) = report.split_once("Timings (ms, wall):").unwrap();
    assert_eq!(
        normalize(diagnostics),
        normalize(&String::from_utf8(plain.stderr).unwrap())
    );
    assert!(has_phase(&report, "test-execution"));
    assert!(
        report.contains("cache-total build-dev-module hits=2 misses=0 invalidated=0"),
        "{report}"
    );
    for source in [
        "def main(:\n",
        "def main():\n    print(unknown())\n",
        "def main():\n    value Int := \"wrong\"\n    print(value)\n",
    ] {
        p.write("main.phos", source);
        let plain = p.invoke("check", &["."]);
        let timed = p.invoke("check", &[".", "--timings"]);
        assert!(!plain.status.success());
        assert_eq!(timed.status.code(), plain.status.code());
        assert_eq!(timed.stdout, plain.stdout);
        assert!(timed.stderr.starts_with(&plain.stderr));
        assert!(String::from_utf8_lossy(&timed.stderr).contains("Timings (ms, wall)"));
    }
    let unsupported = p.invoke("run", &["main.phos", "--timings"]);
    assert!(!unsupported.status.success());
    assert!(!String::from_utf8_lossy(&unsupported.stderr).contains("Timings (ms, wall)"));
}
#[test]
fn build_stats_exposes_opt_in_structured_snapshot() {
    use phos::driver::Driver;
    let p = Project::new("timings-api");
    p.write("main.phos", "def main():\n    print(1)\n");
    let path = p.0.join("main.phos");
    let plain = Driver::with_cache_dir(p.0.join("cache")).unwrap();
    assert!(plain.check(&path).unwrap().timings.is_none());
    let capture = phos::timings::Capture::start(std::time::Instant::now());
    let stats = plain.check(&path).unwrap();
    let snapshot = stats.timings.unwrap();
    assert!(snapshot.phases.contains_key("type-analysis"));
    assert!(
        snapshot
            .cache
            .iter()
            .any(|e| e.phase == "check-module" && e.outcome == "hit")
    );
    let report = capture.report();
    let measured: std::time::Duration = report.phases.values().map(|p| p.exclusive).sum();
    assert!(measured <= report.wall);
    drop(capture);
    assert!(plain.check(&path).unwrap().timings.is_none());
}
#[test]
fn toolchain_and_backend_failures_still_report_timings() {
    let p = Project::new("timings-fail");
    p.write("main.phos", "def main():\n    print(1)\n");
    let invoke_without_toolchain = |timings| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_phos"));
        cmd.current_dir(&p.0)
            .env("PHOS_HOME", &p.0)
            .env("PATH", p.0.join("missing-toolchain"))
            .args(["check", "."]);
        if timings {
            cmd.arg("--timings");
        }
        cmd.output().unwrap()
    };
    let plain = invoke_without_toolchain(false);
    let timed = invoke_without_toolchain(true);
    assert!(!timed.status.success());
    assert_eq!(timed.status.code(), plain.status.code());
    assert_eq!(timed.stdout, plain.stdout);
    assert!(timed.stderr.starts_with(&plain.stderr));
    assert!(has_phase(
        &String::from_utf8_lossy(&timed.stderr),
        "toolchain-detection"
    ));
    assert!(
        String::from_utf8_lossy(&timed.stderr)
            .contains("process rustc-version attempted=1 launched=0 completed=0 failed=1")
    );
    let fixture = std::fs::read_to_string(
        crate::fixture_root().join("examples/errors/01_type_mismatch.phos"),
    )
    .unwrap();
    p.write("main.phos", &fixture);
    let timed = p.invoke("check", &[".", "--timings"]);
    assert!(!timed.status.success());
    let report = String::from_utf8_lossy(&timed.stderr);
    assert!(
        report.contains("process rustc-no-executable-link") && report.contains("failed=1"),
        "{report}"
    );
}

#[test]
fn timing_flag_positions_do_not_consume_option_values_or_forwarded_arguments() {
    let p = Project::new("timings-positions");
    p.write("main.phos", "def main():\n    print(1)\n");
    for (command, args) in [
        ("check", &[".", "-p", "--timings", "dev"][..]),
        ("build", &["main.phos", "-o", "--timings", "output"][..]),
        ("check", &[".", "--timings", "--timings"][..]),
    ] {
        let result = p.invoke(command, args);
        assert!(!result.status.success(), "{result:?}");
        assert!(!String::from_utf8_lossy(&result.stderr).contains("Timings (ms, wall)"));
    }
    let forwarded = p.invoke("run", &["main.phos", "--", "--timings"]);
    assert!(forwarded.status.success(), "{forwarded:?}");
    assert_eq!(forwarded.stdout, b"1\n");
    assert!(!String::from_utf8_lossy(&forwarded.stderr).contains("Timings (ms, wall)"));
    let help = Command::new(env!("CARGO_BIN_EXE_phos"))
        .arg("--help")
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&help.stdout)
            .matches("[--timings]")
            .count(),
        3
    );
}

#[cfg(unix)]
#[test]
fn independent_leaf_metadata_checks_preserve_error_order_and_cache_keys() {
    use std::{fs, os::unix::fs::PermissionsExt};
    let real_rustc = std::path::absolute(
        std::env::split_paths(&std::env::var_os("PATH").unwrap())
            .map(|dir| dir.join("rustc"))
            .find(|path| path.is_file())
            .unwrap(),
    )
    .unwrap();
    let p = Project::new("independent-checks");
    p.write(
        "main.phos",
        "import .right\nfrom .facade import number\ndef main():\n    print(right:number(), number())\n",
    );
    p.write("right.phos", "def number() -> Int:\n    return 7\n");
    p.write("left.phos", "def number() -> Int:\n    return 1\n");
    p.write("facade.phos", "from .left include number\n");
    p.write(
        "bin/rustc",
        r#"#!/bin/sh
crate=""
prev=""
for arg in "$@"; do
    if [ "$prev" = "--crate-name" ]; then crate="$arg"; break; fi
    prev="$arg"
done
if [ "$crate" = right ] && [ "$PHOS_CHECK_FAIL" != none ]; then
    sleep 0.05
    echo "right metadata failure" >&2
    exit 42
fi
if [ "$crate" = left ] && [ "$PHOS_CHECK_FAIL" != none ]; then
    for arg in "$@"; do
        case "$arg" in
            dependency=*/right) echo "pending sibling search directory" >&2; exit 44 ;;
        esac
    done
fi
if [ "$crate" = left ] && [ "$PHOS_CHECK_FAIL" = both ]; then
    echo "left metadata failure" >&2
    exit 43
fi
exec "$PHOS_TEST_RUSTC" "$@"
"#,
    );
    let wrapper = p.0.join("bin/rustc");
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).unwrap();
    let path = std::env::join_paths(
        std::iter::once(p.0.join("bin"))
            .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap();

    let invoke = |home: &str, fail: &str, timed: bool| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_phos"));
        cmd.current_dir(&p.0)
            .env("PHOS_HOME", p.0.join(home))
            .env("PATH", &path)
            .env("PHOS_TEST_RUSTC", &real_rustc)
            .env("PHOS_CHECK_FAIL", fail)
            .args(["check", "main.phos"]);
        if timed {
            cmd.arg("--timings");
        }
        cmd.output().unwrap()
    };
    let markers = |home: &str, module: &str| {
        let path =
            p.0.join(home)
                .join("cache/caches/meinproj/dev")
                .join(module);
        fs::read_dir(path)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|entry| {
                let name = entry.file_name();
                name.to_str()
                    .is_some_and(|s| s.starts_with("check-") && s.ends_with(".ok"))
            })
            .count()
    };
    let both = invoke("both-fail", "both", false);
    assert!(!both.status.success(), "{both:?}");
    let error = String::from_utf8_lossy(&both.stderr);
    assert!(error.contains("right metadata failure") && !error.contains("left metadata failure"));
    assert_eq!(markers("both-fail", "right"), 0);
    assert_eq!(markers("both-fail", "left"), 0);

    let one = invoke("one-fail", "right", false);
    assert!(!one.status.success(), "{one:?}");
    assert!(String::from_utf8_lossy(&one.stderr).contains("right metadata failure"));
    assert_eq!(markers("one-fail", "right"), 0);
    let sibling_cached = std::thread::available_parallelism().map_or(1, usize::from) > 1;
    assert_eq!(markers("one-fail", "left"), usize::from(sibling_cached));

    let repaired = invoke("one-fail", "none", false);
    assert!(repaired.status.success(), "{repaired:?}");
    let expected = format!("module: {}/4 neu", 4 - usize::from(sibling_cached));
    assert!(String::from_utf8_lossy(&repaired.stdout).contains(&expected));
    let warm = invoke("one-fail", "none", true);
    assert!(warm.status.success(), "{warm:?}");
    let report = String::from_utf8_lossy(&warm.stderr);
    assert!(report.contains("cache-total check-module hits=4 misses=0 invalidated=0"));

    // A surviving marker without its .rmeta must take the serial repair path.
    let right_cache = p.0.join("one-fail/cache/caches/meinproj/dev/right");
    let artifacts: Vec<_> = fs::read_dir(&right_cache)
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "rmeta"))
        .collect();
    assert!(!artifacts.is_empty());
    for artifact in &artifacts {
        fs::remove_file(artifact).unwrap();
    }
    let repair = invoke("one-fail", "none", false);
    assert!(repair.status.success(), "{repair:?}");
    assert!(String::from_utf8_lossy(&repair.stdout).contains("module: 1/4 neu"));
    assert!(artifacts.iter().all(|artifact| artifact.exists()));

    p.write("left.phos", "def number() -> Int:\n    return 2\n");
    let body = invoke("one-fail", "none", false);
    assert!(body.status.success(), "{body:?}");
    assert!(String::from_utf8_lossy(&body.stdout).contains("module: 1/4 neu"));

    // The effective head change must reach the facade and entry, while the
    // independent right module remains cached.
    p.write("left.phos", "def number() -> Float:\n    return 2.0\n");
    let head = invoke("one-fail", "none", false);
    assert!(head.status.success(), "{head:?}");
    assert!(String::from_utf8_lossy(&head.stdout).contains("module: 3/4 neu"));

    // Native/foreign leaf modules remain barriers even in a wide graph.
    p.write(
        "right.phos",
        "def!rs number() -> Int:\n    return rs() -> Int { 7 }\n",
    );
    let foreign = invoke("foreign-fail", "right", false);
    assert!(!foreign.status.success(), "{foreign:?}");
    assert!(String::from_utf8_lossy(&foreign.stderr).contains("right metadata failure"));
    assert_eq!(markers("foreign-fail", "right"), 0);
    assert_eq!(markers("foreign-fail", "left"), 0);
}

#[cfg(unix)]
#[test]
fn rustc_version_process_accounting_matches_wrapper() {
    use std::{fs, os::unix::fs::PermissionsExt};
    // Keep the rustc basename: a rustup proxy may be a symlink.
    let real_rustc = std::path::absolute(
        std::env::split_paths(&std::env::var_os("PATH").unwrap())
            .map(|dir| dir.join("rustc"))
            .find(|path| path.is_file())
            .unwrap(),
    )
    .unwrap();
    let p = Project::new("timings-version-wrapper");
    p.write("main.phos", "from .helper import number\ndef main():\n    print(number())\ntest \"pass\":\n    assert 1 == 1\n");
    p.write("helper.phos", "def number() -> Int:\n    return 7\n");
    p.write("bin/rustc", "#!/bin/sh\nprintf '%s\\n' \"$1\" >> \"$PHOS_TEST_LOG\"\nif [ \"$1\" = --version ] && [ \"$PHOS_TEST_FAIL\" = 1 ]; then exit 42; fi\nexec \"$PHOS_TEST_RUSTC\" \"$@\"\n");
    let wrapper = p.0.join("bin/rustc");
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).unwrap();
    let path = std::env::join_paths(
        std::iter::once(p.0.join("bin"))
            .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap();
    let log = p.0.join("rustc.log");
    let invoke = |command: &str, args: &[&str], key: &str, timed: bool, fail: bool| {
        fs::write(&log, "").unwrap();
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_phos"));
        cmd.current_dir(&p.0)
            .env("PHOS_HOME", p.0.join(key))
            .env("PATH", &path)
            .env("PHOS_TEST_RUSTC", &real_rustc)
            .env("PHOS_TEST_LOG", &log)
            .env("PHOS_TEST_FAIL", if fail { "1" } else { "0" })
            .arg(command)
            .args(args);
        if timed {
            cmd.arg("--timings");
        }
        let out = cmd.output().unwrap();
        let calls = fs::read_to_string(&log).unwrap();
        assert_eq!(
            calls.lines().filter(|line| *line == "--version").count(),
            1,
            "{calls}"
        );
        if timed {
            let report = String::from_utf8_lossy(&out.stderr);
            let expected = format!(
                "process rustc-version attempted=1 launched=1 completed=1 failed={}",
                usize::from(fail)
            );
            assert!(report.contains(&expected), "{report}");
            let launched: usize = report
                .lines()
                .filter(|line| line.starts_with("process "))
                .map(|line| {
                    line.split_once("launched=")
                        .unwrap()
                        .1
                        .split_whitespace()
                        .next()
                        .unwrap()
                        .parse::<usize>()
                        .unwrap()
                })
                .sum();
            assert_eq!(launched, calls.lines().count(), "{calls}\n{report}");
        } else {
            assert!(!String::from_utf8_lossy(&out.stderr).contains("Timings (ms, wall)"));
        }
        (out, calls)
    };
    for (command, args, key) in [
        ("check", &[".", "-p", "dev"][..], "check-dev"),
        ("check", &[".", "-p", "prod"][..], "check-prod"),
        ("build", &["main.phos", "-p", "dev"][..], "build-dev"),
        ("build", &["main.phos", "-p", "prod"][..], "build-prod"),
        ("test", &[][..], "test-cache"),
    ] {
        let (cold, cold_calls) = invoke(command, args, key, true, false);
        assert!(cold.status.success(), "{cold:?}");
        assert!(cold_calls.lines().count() > 1, "{cold_calls}");
        let (warm, warm_calls) = invoke(command, args, key, true, false);
        assert!(warm.status.success(), "{warm:?}");
        assert_eq!(warm_calls, "--version\n");
        let (plain, plain_calls) = invoke(command, args, key, false, false);
        assert_eq!(plain.status, warm.status);
        assert_eq!(plain_calls, warm_calls);
    }
    let (cold, _) = invoke("check", &["."], "version-fail", true, true);
    let (plain, plain_calls) = invoke("check", &["."], "version-fail", false, true);
    let (timed, timed_calls) = invoke("check", &["."], "version-fail", true, true);
    // Existing driver accepts nonzero version-query exit and uses its stdout.
    // Compare equally warm paths; ordinary stdout contains variable durations.
    assert_eq!(timed.status, plain.status);
    assert_eq!(timed.status, cold.status);
    assert_eq!(timed_calls, plain_calls);
    assert_eq!(timed_calls, "--version\n");
    for out in [&plain, &timed] {
        assert!(
            String::from_utf8_lossy(&out.stdout)
                .starts_with("OK [meinproj] (.) | module: 0/2 neu | rustc:")
        );
    }
    assert!(timed.stderr.starts_with(&plain.stderr));
}

#[test]
fn warm_test_capture_reads_count_once_per_output_file() {
    fn filesystem_calls(report: &str) -> usize {
        report
            .lines()
            .find_map(|line| line.strip_prefix("timing filesystem "))
            .and_then(|line| line.split_whitespace().next())
            .expect("filesystem timing")
            .parse()
            .expect("filesystem count")
    }

    let p = Project::new("timings-test-capture-files");
    p.write(
        "main.phos",
        "test \"pass\":\n    print(\"fixture stdout\")\n    assert true\ntest \"fail\":\n    print(\"fixture stdout\")\n    assert false\n",
    );
    for (timeout, expected_delta) in [(false, 1), (true, 2)] {
        let warm = |name| {
            let mut args = vec!["main.phos", "--filter", name, "--exact", "--timings"];
            if timeout {
                args.extend(["--timeout", "5000"]);
            }
            // Warm this exact selection first, including its function markers.
            let initial = p.invoke("test", &args);
            let out = p.invoke("test", &args);
            assert_eq!(out.status.success(), name == "pass", "{out:?}");
            assert_eq!(out.status, initial.status, "{initial:?} {out:?}");
            assert_eq!(out.stdout, initial.stdout);
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert!(
                stderr.contains("cache-total build-dev-module hits=1 misses=0 invalidated=0"),
                "{stderr}"
            );
            assert!(!has_phase(&stderr, "rustc-launch"), "{stderr}");
            assert!(has_phase(&stderr, "test-execution"), "{stderr}");
            assert!(!stderr.contains("TIMEOUT "), "{stderr}");
            if name == "fail" {
                assert!(stderr.contains("FAILED fail"), "{stderr}");
                assert!(stderr.contains("fixture stdout"), "{stderr}");
                assert!(stderr.contains("assert false fehlgeschlagen"), "{stderr}");
            } else {
                assert!(!stderr.contains("fixture stdout"), "{stderr}");
            }
            filesystem_calls(&stderr)
        };
        let success = warm("pass");
        let failure = warm("fail");
        // Both cases create/read/clean their ordinary timing state. The
        // failed test reads the stdout file and, only in bounded mode,
        // stderr from a second file. Unbounded stderr comes from a pipe.
        // Compare warm matched cases, not absolute counts or durations.
        assert_eq!(
            failure.checked_sub(success),
            Some(expected_delta),
            "timeout={timeout}, success={success}, failure={failure}"
        );
    }
    fn no_capture_files(dir: &std::path::Path) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                no_capture_files(&path);
            } else {
                assert!(
                    !matches!(
                        path.extension().and_then(|ext| ext.to_str()),
                        Some("stdout" | "stderr" | "duration")
                    ),
                    "leftover capture file: {}",
                    path.display()
                );
            }
        }
    }
    no_capture_files(&p.0.join("cache"));
}

#[test]
fn embedded_stdlib_hit_requires_successful_content_validation() {
    let p = Project::new("timings-embedded-validation");
    p.write("main.phos", "def main():\n    print(1)\n");
    let run = |timings| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_phos"));
        cmd.current_dir(&p.0)
            .env_remove("PHOS_STDLIB")
            .env("PHOS_HOME", &p.0)
            .args(["check", "."]);
        if timings {
            cmd.arg("--timings");
        }
        cmd.output().unwrap()
    };
    let cold = run(true);
    assert!(cold.status.success(), "{cold:?}");
    let cold_report = String::from_utf8_lossy(&cold.stderr);
    assert!(
        cold_report.contains("cache-total stdlib-source hits=0 misses=1 invalidated=0"),
        "{cold_report}"
    );
    assert!(
        cold_report.contains("matching-bundle-directory-missing"),
        "{cold_report}"
    );
    let warm = run(true);
    assert!(warm.status.success(), "{warm:?}");
    let warm_report = String::from_utf8_lossy(&warm.stderr);
    assert!(
        warm_report.contains("cache-total stdlib-source hits=1 misses=0 invalidated=0"),
        "{warm_report}"
    );
    let root = std::fs::read_dir(p.0.join("cache/stdlib"))
        .unwrap()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .find(|path| path.is_dir())
        .unwrap();
    let extra = root.join("unexpected.phos");
    assert!(!extra.exists());
    for (corruption, reason) in [
        (&b"invalid source"[..], "matching-bundle-content-invalid"),
        (&[0xff, 0xfe][..], "matching-bundle-content-unreadable"),
    ] {
        std::fs::write(&extra, corruption).unwrap();
        let plain = run(false);
        let timed = run(true);
        assert_eq!(plain.status.code(), Some(1), "{plain:?}");
        assert_eq!(timed.status.code(), plain.status.code(), "{timed:?}");
        assert_eq!(timed.stdout, plain.stdout);
        assert!(timed.stderr.starts_with(&plain.stderr), "{timed:?}");
        let report = String::from_utf8_lossy(&timed.stderr);
        assert!(
            report.contains("cache-total stdlib-source hits=0 misses=1 invalidated=1"),
            "{report}"
        );
        assert!(report.contains(reason), "{report}");
        assert_eq!(std::fs::read(&extra).unwrap(), corruption);
    }
    std::fs::remove_file(&extra).unwrap();
    let restored = run(true);
    assert!(restored.status.success(), "{restored:?}");
    assert!(
        String::from_utf8_lossy(&restored.stderr)
            .contains("cache-total stdlib-source hits=1 misses=0 invalidated=0")
    );
    assert!(
        String::from_utf8_lossy(&restored.stderr).contains("matching-bundle-content-validated")
    );
}

#[test]
fn parallel_graph_fingerprints_reuse_the_serial_cache() {
    let p = Project::new("parallel-graph-cache");
    // A project scan must never enqueue modules outside the import graph.
    p.write("unused.phos", "def broken(:\n");
    p.write("main.phos", "import .left .middle .right\ndef main():\n    print(left:number() + middle:number() + right:number())\n");
    let padding = "# padding to exercise graph scheduling\n".repeat(650);
    for (name, value) in [("left", 1), ("middle", 2), ("right", 3)] {
        p.write(
            &format!("{name}.phos"),
            &format!("{padding}def number() -> Int:\n    return {value}\n"),
        );
    }
    let (serial, _) = run(&p, "build", &["main.phos", "--timings"]);
    let (plain, _) = run(&p, "build", &["main.phos"]);
    assert_eq!(artifact(&serial), artifact(&plain));
    p.write(
        "middle.phos",
        &format!("{padding}def number() -> Int:\n    return 7\n"),
    );
    let (changed, _) = run(&p, "build", &["main.phos"]);
    assert_ne!(artifact(&plain), artifact(&changed));
    let (warm, report) = run(&p, "build", &["main.phos", "--timings"]);
    assert_eq!(artifact(&changed), artifact(&warm));
    assert!(!has_phase(&report, "rustc-launch"), "{report}");
    assert_eq!(
        Command::new(artifact(&warm)).output().unwrap().stdout,
        b"11\n"
    );
}
