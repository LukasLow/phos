use crate::cli_project::Project;
use std::process::Command;

fn assert_list(out: std::process::Output, expected: &[&str]) {
    assert!(out.status.success(), "{out:?}");
    assert!(out.stderr.is_empty(), "{out:?}");
    let expected = if expected.is_empty() {
        String::new()
    } else {
        format!("{}\n", expected.join("\n"))
    };
    assert_eq!(String::from_utf8_lossy(&out.stdout), expected);
}

#[test]
fn discovery_lists_stable_module_ids_without_running_tests_or_rustc() {
    let p = Project::new("test-list-project");
    p.write(
        "alpha.phos",
        r#"def!rs mark():
    rs() { std::fs::write("marker", b"x").unwrap(); }

test "same":
    mark()
    assert true

test "same":
    assert true
"#,
    );
    p.write("nested/beta.phos", "test \"same\":\n    assert true\n");
    p.write("zeta.phos", "test \"space: # ü\":\n    assert false\n");
    p.write(
        ".hidden/ignored.phos",
        "test \"ignored\":\n    assert false\n",
    );
    p.write(
        "target/ignored.phos",
        "test \"ignored\":\n    assert false\n",
    );
    let list = |cwd: &std::path::Path, args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_phos"))
            .current_dir(cwd)
            .env("PATH", p.0.join("no-tools"))
            .env_remove("PHOS_STDLIB")
            .env("PHOS_HOME", &p.0)
            .arg("test")
            .args(args)
            .output()
            .unwrap()
    };
    let expected = [
        "test:v1:project:meinproj:alpha.phos::same#1\t\"same\"\t\"alpha.phos\":4",
        "test:v1:project:meinproj:alpha.phos::same#2\t\"same\"\t\"alpha.phos\":8",
        "test:v1:project:meinproj:nested/beta.phos::same#1\t\"same\"\t\"nested/beta.phos\":1",
        "test:v1:project:meinproj:zeta.phos::space%3A%20%23%20%C3%BC#1\t\"space: # ü\"\t\"zeta.phos\":1",
    ];
    assert_list(list(&p.0, &["--list"]), &expected);
    assert_list(list(&p.0, &[".", "--list"]), &expected);
    assert_list(list(&p.0, &["--list", "alpha.phos"]), &expected[..2]);
    assert_list(list(&p.0, &["--list", "nested"]), &expected[2..3]);
    assert_list(
        list(&p.0.join("nested"), &["beta.phos", "--list"]),
        &expected[2..3],
    );
    assert!(!p.0.join("marker").exists());
    assert!(!p.0.join("cache").exists());
    for args in [
        &["--list", "--list"][..],
        &["--list", "alpha.phos", "nested"],
        &["--list", "--unknown"],
    ] {
        let out = list(&p.0, args);
        assert!(!out.status.success() && out.stdout.is_empty(), "{out:?}");
    }
    // Prove the fixture genuinely has a runtime side effect and existing
    // execution and exit semantics are unchanged.
    let run = p.invoke("test", &["alpha.phos"]);
    assert!(run.status.success(), "{run:?}");
    assert_eq!(std::fs::read(p.0.join("marker")).unwrap(), b"x");
    assert!(String::from_utf8_lossy(&run.stdout).contains("2 Tests, 0 fehlgeschlagen"));
    assert!(!p.invoke("test", &["zeta.phos"]).status.success());
}

#[test]
fn discovery_and_execution_include_only_the_hidden_tests_directory() {
    let p = Project::new("hidden-test-directories");
    p.write(".tests/unit.phos", "test \"unit\":\n    assert true\n");
    p.write(
        "lib/web_http/status.phos",
        "def code() -> Int:\n    return 200\n",
    );
    p.write(
        "lib/web_http/.tests/nested/http.phos",
        "import ...status\n\ntest \"http\":\n    assert status:code() == 200\n",
    );
    for dir in [
        ".dev",
        ".bench",
        "lib/web_http/.hidden",
        "lib/web_http/.tests/.dev",
    ] {
        p.write(
            &format!("{dir}/ignored.phos"),
            "test \"ignored\":\n    assert false\n",
        );
    }
    p.write(
        "lib/web_http/.tests/ignored.rs",
        "test \"ignored\":\n    assert false\n",
    );
    let expected = [
        "test:v1:project:meinproj:.tests/unit.phos::unit#1\t\"unit\"\t\".tests/unit.phos\":1",
        "test:v1:project:meinproj:lib/web_http/.tests/nested/http.phos::http#1\t\"http\"\t\"lib/web_http/.tests/nested/http.phos\":3",
    ];
    assert_list(p.invoke("test", &[".", "--list"]), &expected);
    assert_list(p.invoke("test", &[".tests", "--list"]), &expected[..1]);
    assert_list(
        p.invoke("test", &["lib/web_http", "--list"]),
        &expected[1..],
    );
    let out = p.invoke("test", &["."]);
    assert!(out.status.success(), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("2 Tests, 0 fehlgeschlagen"),
        "{out:?}"
    );
}

#[test]
fn discovery_uses_runner_template_expansion_and_preserves_id_on_line_edit() {
    let p = Project::new("test-list-template");
    let source = r#"api templ double:
    version "0.0.1"
    input:
        __body__ Str
    output Int
    errors None
    permission:
        build:templ
    test "Expansion":
        result := @double: 3
        assert result == 6

templ double:
    __output__(__body__.eval() * 2)
"#;
    p.write("demo.phos", source);
    let list = || {
        Command::new(env!("CARGO_BIN_EXE_phos"))
            .current_dir(&p.0)
            .env("PATH", p.0.join("no-tools"))
            .env_remove("PHOS_STDLIB")
            .env("PHOS_HOME", &p.0)
            .args(["test", "--list", "demo.phos"])
            .output()
            .unwrap()
    };
    assert_list(
        list(),
        &["test:v1:project:meinproj:demo.phos::Expansion#1\t\"Expansion\"\t\"demo.phos\":9"],
    );
    p.write("demo.phos", &format!("# inserted line\n{source}"));
    assert_list(
        list(),
        &["test:v1:project:meinproj:demo.phos::Expansion#1\t\"Expansion\"\t\"demo.phos\":10"],
    );
    assert!(!p.0.join("cache").exists());
    let run = p.invoke("test", &["demo.phos"]);
    assert!(run.status.success(), "{run:?}");
    assert!(String::from_utf8_lossy(&run.stdout).contains("ok Expansion"));
}

#[test]
fn name_filter_selects_same_descriptors_and_skips_rejected_test_bodies() {
    let p = Project::new("test-name-filter");
    p.write(
        "alpha.phos",
        r#"def!rs mark():
    rs() { std::fs::write("marker", b"x").unwrap(); }

test "parse":
    assert true

test "parse details":
    mark()
    assert true

test "parse":
    assert true

test "unrelated":
    assert false
"#,
    );
    p.write("nested/beta.phos", "test \"parse\":\n    assert true\n");
    let list = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_phos"))
            .current_dir(&p.0)
            .env("PATH", p.0.join("no-tools"))
            .env_remove("PHOS_STDLIB")
            .env("PHOS_HOME", &p.0)
            .arg("test")
            .arg("--list")
            .args(args)
            .output()
            .unwrap()
    };
    let all = list(&[]);
    assert!(all.status.success(), "{all:?}");
    let rendered = String::from_utf8_lossy(&all.stdout);
    let exact: Vec<_> = rendered
        .lines()
        .filter(|s| s.contains("\t\"parse\"\t"))
        .collect();
    let substring: Vec<_> = rendered
        .lines()
        .filter(|s| s.contains("\t\"parse"))
        .collect();
    assert_eq!(exact.len(), 3);
    assert_eq!(substring.len(), 4);
    assert_list(list(&["--filter", "parse", "--exact"]), &exact);
    assert_list(
        list(&["--exact", "--filter", "parse", "alpha.phos"]),
        &exact[..2],
    );
    assert_list(list(&["nested", "--filter", "parse"]), &exact[2..]);
    assert_list(list(&["--filter", "parse"]), &substring);
    for args in [
        &["--filter=parse"][..],
        &["-f", "parse"][..],
        &["-f=parse"][..],
    ] {
        assert_list(list(args), &substring);
    }
    assert_list(list(&["-f", "parse", "--exact"]), &exact);
    assert_list(list(&["--exact", "-f=parse", "alpha.phos"]), &exact[..2]);
    for alias in ["--filter", "-f"] {
        let malformed = list(&[alias, "--timings", "parse"]);
        assert!(
            !malformed.status.success() && malformed.stdout.is_empty(),
            "{malformed:?}"
        );
        assert!(!String::from_utf8_lossy(&malformed.stderr).contains("Timings (ms, wall)"));
    }
    for args in [
        &["--filter", "parse", "--timings"][..],
        &["--timings", "-f", "parse"][..],
        &["--filter=parse", "--timings"][..],
        &["--timings", "-f=parse"][..],
    ] {
        let timed = list(args);
        assert!(timed.status.success(), "{timed:?}");
        assert_eq!(
            String::from_utf8_lossy(&timed.stdout)
                .lines()
                .collect::<Vec<_>>(),
            substring
        );
        assert!(String::from_utf8_lossy(&timed.stderr).contains("Timings (ms, wall)"));
    }
    assert!(!p.0.join("marker").exists());
    assert!(!p.0.join("cache").exists());
    for args in [
        &["--exact"][..],
        &["--filter"][..],
        &["--filter", ""][..],
        &["--filter="][..],
        &["--filter", "--exact"][..],
        &["--filter", "parse", "--filter", "other"][..],
        &["-f"][..],
        &["-f", ""][..],
        &["-f="][..],
        &["-f", "--exact"][..],
        &["-f", "parse", "--filter", "other"][..],
        &["--filter=parse", "-f=other"][..],
        &["-f=parse", "--filter=other"][..],
        &["-f", "parse", "-f=other"][..],
        &["-k", "parse"][..],
        &["-k=parse"][..],
        &["--filter", "parse", "--exact", "--exact"][..],
    ] {
        let out = list(args);
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        assert!(out.stdout.is_empty(), "{out:?}");
    }
    for args in [
        &["--filter", "missing"][..],
        &["--filter", "PARSE"][..],
        &["--exact", "--filter", "pars"][..],
        &["nested", "--exact", "--filter", "parse details"][..],
    ] {
        let out = list(args);
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        assert!(out.stdout.is_empty(), "{out:?}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("Keine Tests"),
            "{out:?}"
        );
    }
    let empty = p.invoke("test", &["--filter", "missing"]);
    assert!(!empty.status.success(), "{empty:?}");
    assert!(String::from_utf8_lossy(&empty.stderr).contains("Keine Tests"));
    assert!(!p.0.join("marker").exists());

    for args in [
        &["--filter", "parse", "--exact"][..],
        &["-f", "parse", "--exact"][..],
        &["--filter=parse", "--exact"][..],
        &["-f=parse", "--exact"][..],
    ] {
        let run = p.invoke("test", args);
        assert!(run.status.success(), "{run:?}");
        assert!(String::from_utf8_lossy(&run.stdout).contains("3 Tests, 0 fehlgeschlagen"));
        assert!(!p.0.join("marker").exists());
    }
    let run = p.invoke("test", &["alpha.phos", "--filter", "parse"]);
    assert!(run.status.success(), "{run:?}");
    assert!(String::from_utf8_lossy(&run.stdout).contains("3 Tests, 0 fehlgeschlagen"));
    assert_eq!(std::fs::read(p.0.join("marker")).unwrap(), b"x");
    assert!(
        !p.invoke("test", &["alpha.phos", "--filter", "unrelated", "--exact"])
            .status
            .success()
    );
    p.write("flag.phos", "test \"--timings\":\n    assert true\n");
    for alias in ["--filter=--timings", "-f=--timings"] {
        let out = list(&[alias, "--exact", "flag.phos"]);
        assert!(!String::from_utf8_lossy(&out.stderr).contains("Timings (ms, wall)"));
        assert_list(
            out,
            &["test:v1:project:meinproj:flag.phos::--timings#1\t\"--timings\"\t\"flag.phos\":1"],
        );
    }
}

#[test]
fn slowest_ranks_executed_selected_tests_across_files_and_keeps_timings() {
    let p = Project::new("test-slowest");
    p.write("alpha.phos", "test \"chosen same\":\n    assert true\n");
    p.write(
        "beta.phos",
        "test \"chosen same\":\n    assert false\ntest \"excluded\":\n    assert true\n",
    );
    let out = p.invoke(
        "test",
        &["--filter", "chosen", "--slowest", "99", "--timings"],
    );
    assert!(!out.status.success(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stdout).contains("2 Tests, 1 fehlgeschlagen"));
    let stderr = String::from_utf8_lossy(&out.stderr);
    let rows = stderr
        .lines()
        .filter_map(|line| line.strip_prefix("slowest\t"))
        .map(|line| {
            let (ns, id) = line.split_once('\t').unwrap();
            (ns.parse::<u128>().unwrap(), id)
        })
        .collect::<Vec<_>>();
    assert_eq!(rows.len(), 2, "{stderr}");
    assert!(rows.windows(2).all(|pair| pair[0].0 >= pair[1].0));
    assert!(
        rows.iter()
            .any(|row| row.1.ends_with("alpha.phos::chosen%20same#1"))
    );
    assert!(
        rows.iter()
            .any(|row| row.1.ends_with("beta.phos::chosen%20same#1"))
    );
    assert!(stderr.contains("test-execution"), "{stderr}");
    assert!(stderr.contains("2 von 2 gemessen"), "{stderr}");
    let out = p.invoke("test", &["alpha.phos", "--slowest=1"]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        String::from_utf8_lossy(&out.stderr)
            .lines()
            .filter(|x| x.starts_with("slowest\t"))
            .count(),
        1
    );
    for args in [
        &["--slowest", "0"][..],
        &["--slowest", "--timings"],
        &["--slowest=1", "--slowest=2"],
        &["--list", "--slowest=1"],
    ] {
        let out = p.invoke("test", args);
        assert!(!out.status.success(), "{out:?}");
        assert!(out.stdout.is_empty(), "{out:?}");
    }
}

#[test]
fn execution_timeout_terminates_direct_child_and_continues() {
    let p = Project::new("test-timeout");
    p.write(
        "main.phos",
        r#"def!rs slow():
    rs() {
        std::fs::write("slow-started", b"x").unwrap();
        std::thread::sleep(std::time::Duration::from_secs(3));
        std::fs::write("slow-finished", b"x").unwrap();
    }
def!rs fast():
    rs() { std::fs::write("fast-finished", b"x").unwrap(); }
test "slow":
    slow()
    assert true
test "fast":
    fast()
    assert true
test "ordinary":
    assert false
"#,
    );
    let out = p.invoke(
        "test",
        &[
            "main.phos",
            "--timeout",
            "500",
            "--timings",
            "--slowest",
            "99",
        ],
    );
    assert!(!out.status.success(), "{out:?}");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stdout.contains("3 Tests, 2 fehlgeschlagen"), "{out:?}");
    assert!(stdout.contains("ok fast"), "{out:?}");
    assert!(
        stderr.contains("TIMEOUT test:v1:project:meinproj:main.phos::slow#1 (500 ms)"),
        "{out:?}"
    );
    assert!(stderr.contains("FAILED ordinary"), "{out:?}");
    assert_eq!(stderr.matches("TIMEOUT ").count(), 1, "{out:?}");
    assert!(stderr.contains("test-execution"), "{out:?}");
    assert!(
        stderr.contains("3 von 3 gemessen; 0 ohne Messwert"),
        "{out:?}"
    );
    let rows = stderr
        .lines()
        .filter(|line| line.starts_with("slowest\t"))
        .collect::<Vec<_>>();
    assert_eq!(rows.len(), 3, "{out:?}");
    assert!(
        rows.iter().any(|row| row.ends_with("main.phos::slow#1")),
        "{out:?}"
    );
    assert!(
        rows.iter().any(|row| row.ends_with("main.phos::fast#1")),
        "{out:?}"
    );
    assert!(
        rows.iter()
            .any(|row| row.ends_with("main.phos::ordinary#1")),
        "{out:?}"
    );
    assert!(p.0.join("slow-started").exists());
    assert!(p.0.join("fast-finished").exists());
    // Longer than the remaining sleep: an unreaped direct child would write.
    std::thread::sleep(std::time::Duration::from_secs(3));
    assert!(!p.0.join("slow-finished").exists());
    let out = p.invoke("test", &["main.phos", "--filter=fast", "--timeout=500"]);
    assert!(out.status.success(), "{out:?}");
    for args in [
        &["--timeout", "0"][..],
        &["--timeout", "-1"],
        &["--timeout", "1.5"],
        &["--timeout="],
        &["--timeout", "18446744073709551616"],
        &["--timeout"],
        &["--timeout", "--timings"],
        &["--timeout=1", "--timeout=2"],
        &["--list", "--timeout=500"],
    ] {
        let out = p.invoke("test", args);
        assert!(!out.status.success() && out.stdout.is_empty(), "{out:?}");
    }
}

#[test]
fn timeout_rejects_duplicate_project_ids_before_execution() {
    let p = Project::new("timeout-duplicate-ids");
    for sub in ["alpha", "beta"] {
        p.write(
            &format!("{sub}/phos.toml"),
            "[package]\nname = \"probe\"\nversion = \"0.1.0\"\n",
        );
        p.write(
            &format!("{sub}/main.phos"),
            r#"def!rs mark():
    rs() { std::fs::write("unexpected-marker", b"x").unwrap(); }
test "same":
    mark()
    assert true
"#,
        );
    }
    let out = p.invoke("test", &[".", "--timeout", "1000", "--slowest", "2"]);
    assert!(!out.status.success(), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("Mehrdeutige Test-ID"),
        "{out:?}"
    );
    assert!(out.stdout.is_empty());
    assert!(!p.0.join("unexpected-marker").exists());
}

#[cfg(unix)]
#[test]
fn timeout_keeps_diagnostic_when_stdout_capture_disappears() {
    let p = Project::new("timeout-output-error");
    p.write(
        "main.phos",
        r#"def!rs pause():
    rs() {
        std::fs::remove_file(std::env::var_os("PHOS_TEST_STDOUT").unwrap()).unwrap();
        eprintln!("fixture diagnostic");
        std::thread::sleep(std::time::Duration::from_secs(3));
    }
test "timeout":
    pause()
    assert true
test "following":
    assert true
"#,
    );
    let out = p.invoke("test", &["main.phos", "--timeout", "500", "--slowest", "2"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "{out:?}");
    assert!(
        stderr.contains("TIMEOUT test:v1:project:meinproj:main.phos::timeout#1"),
        "{out:?}"
    );
    assert!(stderr.contains("fixture diagnostic"), "{out:?}");
    assert!(stderr.contains("Ausgabefehler"), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("ok following"),
        "{out:?}"
    );
}

#[test]
fn execution_timeout_ranks_assertion_failure_without_unwind() {
    let p = Project::new("test-timeout-nonunwind");
    p.write(
        "main.phos",
        r#"def!rs no_unwind():
    rs() {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            previous(info);
            std::process::exit(101);
        }));
    }
test "ordinary":
    no_unwind()
    assert false
test "following":
    assert true
"#,
    );
    let out = p.invoke(
        "test",
        &["main.phos", "--timeout", "5000", "--slowest", "99"],
    );
    assert!(!out.status.success(), "{out:?}");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stdout.contains("2 Tests, 1 fehlgeschlagen"), "{out:?}");
    assert!(stdout.contains("ok following"), "{out:?}");
    assert!(stderr.contains("FAILED ordinary"), "{out:?}");
    assert!(stderr.contains("assert false fehlgeschlagen"), "{out:?}");
    assert!(!stderr.contains("TIMEOUT "), "{out:?}");
    assert!(
        stderr.contains("2 von 2 gemessen; 0 ohne Messwert"),
        "{out:?}"
    );
    assert!(
        stderr
            .lines()
            .any(|line| line.starts_with("slowest\t") && line.ends_with("main.phos::ordinary#1")),
        "{out:?}"
    );
}

#[test]
fn execution_timeout_does_not_invent_duration_for_abrupt_exit() {
    let p = Project::new("test-timeout-abrupt-exit");
    p.write(
        "main.phos",
        r#"def!rs abrupt_exit():
    rs() { std::process::exit(7); }
test "abrupt":
    abrupt_exit()
test "following":
    assert true
"#,
    );
    let out = p.invoke(
        "test",
        &["main.phos", "--timeout", "5000", "--slowest", "99"],
    );
    assert!(!out.status.success(), "{out:?}");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stdout.contains("2 Tests, 1 fehlgeschlagen"), "{out:?}");
    assert!(stdout.contains("ok following"), "{out:?}");
    assert!(stderr.contains("FAILED abrupt"), "{out:?}");
    assert!(stderr.contains("exit status: 7"), "{out:?}");
    assert!(!stderr.contains("TIMEOUT "), "{out:?}");
    assert!(
        stderr.contains("1 von 1 gemessen; 1 ohne Messwert"),
        "{out:?}"
    );
    assert!(
        !stderr
            .lines()
            .any(|line| line.starts_with("slowest\t") && line.ends_with("main.phos::abrupt#1")),
        "{out:?}"
    );
}

#[test]
fn execution_timeout_ranks_scoped_parallel_assertions() {
    let p = Project::new("test-timeout-parallel");
    p.write(
        "main.phos",
        r#"test "parallel wait":
    wait:
        assert true
        assert true
    assert true
test "parallel start":
    start:
        assert true
        assert true
    assert true
"#,
    );
    let out = p.invoke(
        "test",
        &["main.phos", "--timeout", "5000", "--slowest", "99"],
    );
    assert!(out.status.success(), "{out:?}");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stdout.contains("2 Tests, 0 fehlgeschlagen"), "{out:?}");
    assert!(
        stderr.contains("2 von 2 gemessen; 0 ohne Messwert"),
        "{out:?}"
    );
}

#[test]
fn execution_timeout_clock_names_do_not_shadow_user_locals() {
    let p = Project::new("test-timeout-clock-names");
    p.write(
        "main.phos",
        r#"test "local names":
    _phos_test_clock := 1
    _phos_test_clock_guard := 2
    assert _phos_test_clock == 1
    assert _phos_test_clock_guard == 2
"#,
    );
    let out = p.invoke(
        "test",
        &["main.phos", "--timeout", "5000", "--slowest", "99"],
    );
    assert!(out.status.success(), "{out:?}");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stdout.contains("1 Tests, 0 fehlgeschlagen"), "{out:?}");
    assert!(
        stderr.contains("1 von 1 gemessen; 0 ohne Messwert"),
        "{out:?}"
    );
}

#[test]
fn execution_timeout_ranks_concurrent_assertion_failure_without_unwind() {
    let p = Project::new("test-timeout-concurrent-failure");
    p.write(
        "main.phos",
        r#"def!rs no_unwind():
    rs() {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            previous(info);
            std::process::exit(101);
        }));
    }
def!rs fail_together() -> Bool:
    return rs() -> Bool {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        COUNT.fetch_add(1, Ordering::SeqCst);
        while COUNT.load(Ordering::SeqCst) < 2 { std::thread::yield_now(); }
        false
    }
test "parallel failure":
    no_unwind()
    wait:
        assert fail_together()
        assert fail_together()
test "following":
    assert true
"#,
    );
    let out = p.invoke(
        "test",
        &["main.phos", "--timeout", "5000", "--slowest", "99"],
    );
    assert!(!out.status.success(), "{out:?}");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stdout.contains("2 Tests, 1 fehlgeschlagen"), "{out:?}");
    assert!(stdout.contains("ok following"), "{out:?}");
    assert!(stderr.contains("FAILED parallel failure"), "{out:?}");
    assert!(
        stderr.contains("assert fail_together() fehlgeschlagen"),
        "{out:?}"
    );
    assert!(!stderr.contains("TIMEOUT "), "{out:?}");
    assert!(
        stderr.contains("2 von 2 gemessen; 0 ohne Messwert"),
        "{out:?}"
    );
}

#[test]
fn timeout_records_and_cleans_up_with_relative_cache_and_child_chdir() {
    let p = Project::new("timeout-relative-chdir");
    p.write("child/phos.toml", "name = \"child\"\n");
    p.write(
        "child/main.phos",
        r#"def!rs change_dir():
    rs() { std::env::set_current_dir("..").unwrap(); }
test "changes directory":
    change_dir()
    assert true
test "following":
    change_dir()
    print("ok")
    assert stdout() == "ok\n"
"#,
    );
    let out = Command::new(env!("CARGO_BIN_EXE_phos"))
        .current_dir(p.0.join("child"))
        .env("PHOS_HOME", ".cache")
        .args(["test", "main.phos", "--timeout", "5000", "--slowest", "99"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("2 Tests, 0 fehlgeschlagen"),
        "{out:?}"
    );
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("2 von 2 gemessen; 0 ohne Messwert"),
        "{out:?}"
    );
    fn check_artifacts(path: &std::path::Path) {
        for entry in std::fs::read_dir(path).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                check_artifacts(&path);
            } else {
                assert!(
                    !matches!(
                        path.extension().and_then(|e| e.to_str()),
                        Some("stdout" | "stderr" | "duration")
                    ),
                    "{}",
                    path.display()
                );
            }
        }
    }
    check_artifacts(&p.0);
    assert!(!p.0.join(".cache").exists());
}

#[test]
fn timeout_and_slowest_validate_only_selected_ids_before_execution() {
    let p = Project::new("timeout-filtered-duplicate-ids");
    for sub in ["alpha", "beta"] {
        p.write(&format!("{sub}/phos.toml"), "name = \"probe\"\n");
        p.write(
            &format!("{sub}/main.phos"),
            "test \"skip\":\n    assert false\n",
        );
    }
    p.write("alpha/main.phos", "test \"skip\":\n    assert false\ntest \"chosen\":\n    assert true\ntest \"chosen\":\n    assert true\n");
    for extra in [
        &[][..],
        &["--slowest", "99"],
        &["--timeout", "5000"],
        &["--timeout", "5000", "--slowest", "99"],
    ] {
        let mut args = vec![".", "--filter", "chosen", "--exact"];
        args.extend_from_slice(extra);
        let out = p.invoke("test", &args);
        assert!(out.status.success(), "{args:?} {out:?}");
        assert!(
            String::from_utf8_lossy(&out.stdout).contains("2 Tests, 0 fehlgeschlagen"),
            "{out:?}"
        );
        if extra.contains(&"--slowest") {
            let stderr = String::from_utf8_lossy(&out.stderr);
            for ordinal in ["chosen#1", "chosen#2"] {
                assert!(
                    stderr
                        .lines()
                        .any(|line| line.starts_with("slowest\t") && line.ends_with(ordinal)),
                    "{out:?}"
                );
            }
        }
    }
    for extra in [&["--slowest", "99"][..], &["--timeout", "5000"]] {
        let mut args = vec![".", "--filter", "skip", "--exact"];
        args.extend_from_slice(extra);
        let out = p.invoke("test", &args);
        assert!(!out.status.success() && out.stdout.is_empty(), "{out:?}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("Mehrdeutige Test-ID"),
            "{out:?}"
        );
    }
}

#[test]
fn discovery_relative_tmpdir_does_not_inherit_project_dependencies() {
    let p = Project::new("test-list-relative-tmp");
    p.write(
        "unrelated.phos",
        r#"def!rs mark():
    rs() { std::fs::write("marker", b"x").unwrap(); }
test "unrelated":
    mark()
"#,
    );
    p.write(
        "phos.toml",
        "name = \"meinproj\"\n[deps]\nlocal = {path = './missing'}\n",
    );
    p.write("nested/phos.toml", "name = \"child\"\n");
    p.write("nested/main.phos", "test \"child\":\n    assert true\n");
    std::fs::create_dir(p.0.join("tmp")).unwrap();
    // Sentinel proves cleanup is limited to the uniquely generated view.
    p.write("tmp/keep", "sentinel");
    let mut tmpdirs = vec![std::path::PathBuf::from("tmp")];
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(p.0.join("tmp"), p.0.join("tmp-link")).unwrap();
        tmpdirs.push(p.0.join("tmp-link"));
    }
    for tmpdir in tmpdirs {
        let out = Command::new(env!("CARGO_BIN_EXE_phos"))
            .current_dir(&p.0)
            .env("TMPDIR", tmpdir)
            .env("PATH", p.0.join("no-tools"))
            .env_remove("PHOS_STDLIB")
            .env("PHOS_HOME", &p.0)
            .args(["test", "--list", "nested/main.phos"])
            .output()
            .unwrap();
        assert_list(
            out,
            &["test:v1:project:child:main.phos::child#1\t\"child\"\t\"main.phos\":1"],
        );
        assert!(!p.0.join("cache").exists());
        assert!(!p.0.join("marker").exists());
        assert_eq!(std::fs::read_dir(p.0.join("tmp")).unwrap().count(), 1);
        assert_eq!(
            std::fs::read_to_string(p.0.join("tmp/keep")).unwrap(),
            "sentinel"
        );
    }
}

#[test]
fn test_profiles_select_imports_and_backend_for_list_and_execution() {
    let p = Project::new("test-profiles");
    p.write(
        "main.phos",
        r#"import build
comptime if build:profile == "prod":
    from .release import profile
else:
    from .debug import profile

test "profile":
    assert profile() == build:profile
"#,
    );
    p.write("debug.phos", "def profile() -> Str:\n    return \"dev\"\n");
    assert!(p.invoke("test", &["main.phos"]).status.success());
    assert!(
        !p.invoke("test", &["main.phos", "--list", "-p", "prod"])
            .status
            .success()
    );
    p.write(
        "release.phos",
        "def profile() -> Str:\n    return \"prod\"\n",
    );
    for profile in ["dev", "prod"] {
        let list = p.invoke("test", &["main.phos", "-p", profile, "--list"]);
        assert!(list.status.success() && !list.stdout.is_empty(), "{list:?}");
        let result = p.invoke("test", &["-p", profile, "main.phos", "--timeout", "5000"]);
        assert!(result.status.success(), "{result:?}");
    }
    for args in [
        vec!["-p"],
        vec!["-p", "typo"],
        vec!["-p", "dev", "-p", "prod"],
    ] {
        assert!(!p.invoke("test", &args).status.success());
    }
}

#[test]
fn migrated_api_tests_filter_removed_contracts_and_keep_duplicate_ids() {
    let p = Project::new("list-api-package");
    p.write(
        "lib/demo/double.phos",
        r#"api def double:
    version "0.0.1"
    input:
        value Int
    output Int
    errors None
    test "same":
        assert double(3) == 6

def double(value Int) -> Int:
    return value * 2

test "same":
    assert double(1) == 2
"#,
    );
    p.write("lib/demo/other.phos", "test \"other\":\n    assert false\n");
    p.write(
        "lib/demo/removed.phos",
        r#"api def obsolete:
    version "0.0.1"
    input:
        value Int
    output Int
    errors None
    removed "0.0.2"
    migration "Use another function"
    test "excluded":
        assert false
"#,
    );
    let list = |path: &str, filter: &str| {
        Command::new(env!("CARGO_BIN_EXE_phos"))
            .current_dir(&p.0)
            .env("PHOS_HOME", p.0.join("home"))
            .env("PATH", p.0.join("no-tools"))
            .args(["test", path, "--list", "--filter", filter, "--exact"])
            .output()
            .unwrap()
    };
    let expected = [
        "test:v1:project:meinproj:lib/demo/double.phos::same#1\t\"same\"\t\"lib/demo/double.phos\":7",
        "test:v1:project:meinproj:lib/demo/double.phos::same#2\t\"same\"\t\"lib/demo/double.phos\":13",
    ];
    for path in ["lib/demo", "lib/demo/double.phos"] {
        assert_list(list(path, "same"), &expected);
        let run = p.invoke("test", &[path, "--filter", "same", "--exact"]);
        assert!(run.status.success(), "{run:?}");
        assert!(String::from_utf8_lossy(&run.stdout).contains("2 Tests, 0 fehlgeschlagen"));
    }
    let removed = list("lib/demo", "excluded");
    assert!(
        !removed.status.success() && removed.stdout.is_empty(),
        "{removed:?}"
    );
    assert!(String::from_utf8_lossy(&removed.stderr).contains("Keine Tests"));
    assert!(!p.0.join("home/cache").exists());
}

#[test]
fn explicit_parallel_jobs_overlap_and_preserve_test_output() {
    let p = Project::new("parallel-process-jobs");
    p.write(
        ".tests/parallel.phos",
        r#"def!rs rendezvous(mine Str, peer Str) -> Bool:
    return rs(mine, peer) -> Bool {
        use std::{fs, path::Path, thread, time::{Duration, Instant}};
        fs::write(mine, b"ready").unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        while !Path::new(peer).exists() {
            if Instant::now() >= deadline { return false; }
            thread::sleep(Duration::from_millis(10));
        }
        true
    }

test "first":
    assert rendezvous("first.ready", "second.ready")
    print("first")
    assert stdout() == "first\n"

test "second":
    assert rendezvous("second.ready", "first.ready")
    print("second")
    assert stdout() == "second\n"
"#,
    );
    let out = p.invoke(
        "test",
        &[
            ".tests",
            "--jobs",
            "2",
            "--timeout",
            "5000",
            "--slowest",
            "99",
        ],
    );
    assert!(out.status.success(), "{out:?}");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.find("ok first").unwrap() < stdout.find("ok second").unwrap());
    assert!(stdout.contains("2 Tests, 0 fehlgeschlagen"));
    assert!(String::from_utf8_lossy(&out.stderr).contains("2 von 2 gemessen; 0 ohne Messwert"));
    assert!(p.0.join("first.ready").exists() && p.0.join("second.ready").exists());

    for args in [
        &["--jobs", "0"][..],
        &["--jobs", "3"],
        &["--jobs="],
        &["--jobs", "--timings"],
        &["--jobs", "2", "--jobs", "1"],
        &["--list", "--jobs", "2"],
    ] {
        let invalid = p.invoke("test", args);
        assert!(!invalid.status.success(), "{args:?}: {invalid:?}");
    }
}

#[test]
fn explicit_parallel_jobs_timeout_does_not_stop_other_tests() {
    let p = Project::new("parallel-process-timeout");
    p.write(
        "main.phos",
        r#"def!rs pause():
    rs() { std::thread::sleep(std::time::Duration::from_secs(2)); }

test "before":
    assert true

test "timeout":
    pause()
    assert false

test "after":
    assert true
"#,
    );
    let out = p.invoke(
        "test",
        &[
            "main.phos",
            "--jobs=2",
            "--timeout",
            "500",
            "--slowest",
            "99",
        ],
    );
    assert!(!out.status.success(), "{out:?}");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stdout.find("ok before").unwrap() < stdout.find("ok after").unwrap());
    assert!(stdout.contains("3 Tests, 1 fehlgeschlagen"));
    assert!(stderr.contains("FAILED timeout"));
    assert!(stderr.contains("TIMEOUT "));
    assert!(stderr.contains("3 von 3 gemessen; 0 ohne Messwert"));
}

#[test]
fn serial_exit_remains_available_for_resource_dependent_cases() {
    let source = r#"def!rs produce():
    rs() {
        std::thread::sleep(std::time::Duration::from_millis(100));
        std::fs::write("shared.ready", b"ready").unwrap();
    }
def!rs produced() -> Bool:
    return rs() -> Bool { std::path::Path::new("shared.ready").exists() }
test "producer":
    produce()
test "consumer":
    assert produced()
"#;
    for (tag, args) in [
        ("default-serial-jobs", &["main.phos"][..]),
        ("explicit-serial-jobs", &["main.phos", "--jobs=1"][..]),
        (
            "timed-serial-jobs",
            &["main.phos", "--jobs=2", "--timings"][..],
        ),
    ] {
        let p = Project::new(tag);
        p.write("main.phos", source);
        let out = p.invoke("test", args);
        assert!(out.status.success(), "{tag}: {out:?}");
        assert!(String::from_utf8_lossy(&out.stdout).contains("2 Tests, 0 fehlgeschlagen"));
    }
}
