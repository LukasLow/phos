#[cfg(unix)]
#[test]
fn affected_local_tests_keep_transitive_dependencies_filter_and_profile() {
    use crate::cli_project::Project;
    use std::{fs, os::unix::fs::PermissionsExt, process::Command};

    let p = Project::new("test-since");
    let local = Project::new("test-since-cache");
    fs::create_dir(local.0.join("lib")).unwrap();
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .current_dir(&p.0)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        out.stdout
    };
    p.write("helper.phos", "def number() -> Int:\n    return 1\n");
    p.write(
        "middle.phos",
        "from .helper import number\ndef wrapped() -> Int:\n    return number()\n",
    );
    p.write(
        "affected.phos",
        "from .middle import wrapped\ntest \"affected\":\n    assert wrapped() == 1\n",
    );
    p.write("unrelated.phos", "test \"unrelated\":\n    assert false\n");
    p.write(".gitignore", "ignored-*\n");
    p.write("README.md", "base\n");
    git(&["init", "-q"]);
    git(&["add", "."]);
    git(&[
        "-c",
        "user.name=Fixture",
        "-c",
        "user.email=fixture@example.invalid",
        "commit",
        "-qm",
        "base",
    ]);
    let invoke = |args: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_phos"));
        // Model the ordinary local invocation, independent of the test
        // runner's ambient Git policy. The selector denies Git transports.
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("GIT_") {
                cmd.env_remove(key);
            }
        }
        cmd.current_dir(&p.0)
            .env("PHOS_HOME", &local.0)
            .env("PHOS_STDLIB", local.0.join("lib"))
            .arg("test")
            .args(args)
            .output()
            .unwrap()
    };

    let clean = invoke(&["--list", "--since", "HEAD"]);
    assert!(clean.status.success(), "{clean:?}");
    assert!(
        clean.stdout.is_empty() && clean.stderr.is_empty(),
        "{clean:?}"
    );
    p.write("helper.phos", "def number() -> Int:\n    return 2\n");
    let before = git(&["status", "--porcelain"]);
    for profile in ["dev", "prod"] {
        let list = invoke(&["-p", profile, "--list", "--since=HEAD", "--explain"]);
        let stdout = String::from_utf8_lossy(&list.stdout);
        let stderr = String::from_utf8_lossy(&list.stderr);
        assert!(list.status.success(), "{list:?}");
        assert!(
            stdout.contains("affected.phos::affected#1") && !stdout.contains("unrelated"),
            "{list:?}"
        );
        assert!(
            stderr.contains("ausgewählt") && !stderr.contains("alle Tests im gewählten Umfang"),
            "{stderr}"
        );
        let failure = invoke(&[
            "-p",
            profile,
            "--since",
            "HEAD",
            "--timeout",
            "1000",
            "--slowest",
            "1",
        ]);
        assert!(!failure.status.success(), "{failure:?}");
        assert!(
            String::from_utf8_lossy(&failure.stdout).contains("1 Tests, 1 fehlgeschlagen"),
            "{failure:?}"
        );
        let explained = invoke(&[
            "-p",
            profile,
            "--since",
            "HEAD",
            "--explain",
            "--timeout",
            "1000",
            "--slowest",
            "1",
        ]);
        assert_eq!(
            explained.status.code(),
            failure.status.code(),
            "{explained:?}"
        );
        let output = String::from_utf8_lossy(&explained.stdout);
        assert!(output.contains("1 Tests, 1 fehlgeschlagen"), "{output}");
        assert!(!output.contains("--since: Basis"), "{output}");
        let report = String::from_utf8_lossy(&explained.stderr);
        assert!(report.contains("1 von 2 Tests ausgewählt."), "{report}");
        assert!(report.contains("gemeinsamer Vorfahr"), "{report}");
        let ranking: Vec<_> = report
            .lines()
            .filter(|line| line.starts_with("slowest\t"))
            .collect();
        assert_eq!(ranking.len(), 1, "{report}");
        assert!(
            ranking[0].ends_with("affected.phos::affected#1"),
            "{report}"
        );
        let filtered = invoke(&[
            "-p",
            profile,
            "--since",
            "HEAD",
            "--filter",
            "unrelated",
            "--exact",
        ]);
        assert!(filtered.status.success(), "{filtered:?}");
        assert!(
            String::from_utf8_lossy(&filtered.stdout).contains("0 Tests, 0 fehlgeschlagen"),
            "{filtered:?}"
        );
    }
    assert_eq!(git(&["status", "--porcelain"]), before);
    let no_match = invoke(&["--list", "--since", "HEAD", "--filter", "missing"]);
    assert!(!no_match.status.success(), "{no_match:?}");
    // Staged and worktree changes can cancel; each difference still matters.
    git(&["add", "helper.phos"]);
    p.write("helper.phos", "def number() -> Int:\n    return 1\n");
    let union = invoke(&["--list", "--since", "HEAD"]);
    assert!(union.status.success(), "{union:?}");
    assert!(
        String::from_utf8_lossy(&union.stdout).contains("affected.phos::affected#1"),
        "{union:?}"
    );

    // Commit the staged source, then restore the worktree to match it.
    p.write("helper.phos", "def number() -> Int:\n    return 2\n");
    git(&[
        "-c",
        "user.name=Fixture",
        "-c",
        "user.email=fixture@example.invalid",
        "commit",
        "-qm",
        "change",
    ]);
    let committed = invoke(&["--list", "--since", "HEAD~1"]);
    assert!(committed.status.success(), "{committed:?}");
    let out = String::from_utf8_lossy(&committed.stdout);
    assert!(
        out.contains("affected.phos::affected#1") && !out.contains("unrelated"),
        "{committed:?}"
    );
    let fallback = |rev: &str| {
        let out = invoke(&["--list", "--since", rev]);
        assert!(out.status.success(), "{out:?}");
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(
            stdout.contains("affected") && stdout.contains("unrelated"),
            "{out:?}"
        );
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("alle Tests im gewählten Umfang"),
            "{out:?}"
        );
    };
    fallback("missing-ref-not-real");
    p.write("README.md", "changed\n");
    fallback("HEAD");
    p.write("README.md", "base\n");
    p.write("ignored-data", "new data\n");
    fallback("HEAD");
    fs::remove_file(p.0.join("ignored-data")).unwrap();
    p.write("new.phos", "test \"new\":\n    assert true\n");
    fallback("HEAD");
    git(&["add", "new.phos"]);
    fallback("HEAD");
    git(&["rm", "--cached", "new.phos"]);
    fs::remove_file(p.0.join("new.phos")).unwrap();
    fs::set_permissions(p.0.join("helper.phos"), fs::Permissions::from_mode(0o755)).unwrap();
    fallback("HEAD");
    fs::set_permissions(p.0.join("helper.phos"), fs::Permissions::from_mode(0o644)).unwrap();
    git(&["update-index", "--assume-unchanged", "helper.phos"]);
    fallback("HEAD");
    git(&["update-index", "--no-assume-unchanged", "helper.phos"]);
    let clean_again = invoke(&["--list", "--since", "HEAD"]);
    assert!(
        clean_again.status.success()
            && clean_again.stdout.is_empty()
            && clean_again.stderr.is_empty(),
        "{clean_again:?}"
    );
    for args in [
        &["--list", "--since"][..],
        &["--list", "--since="],
        &["--list", "--since", "HEAD", "--since", "HEAD"],
        &["--explain"],
    ] {
        assert!(!invoke(args).status.success(), "{args:?}");
    }
}

#[cfg(unix)]
#[test]
fn automatic_affected_tests_use_only_local_symbolic_origin_head() {
    use crate::cli_project::Project;
    use std::{fs, process::Command};

    let p = Project::new("test-since-auto");
    let local = Project::new("test-since-auto-cache");
    fs::create_dir(local.0.join("lib")).unwrap();
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .current_dir(&p.0)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    };
    let commit = |message: &str| {
        git(&[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "commit",
            "-qm",
            message,
        ]);
        git(&["rev-parse", "HEAD"])
    };
    p.write("helper.phos", "def number() -> Int:\n    return 1\n");
    p.write(
        "affected.phos",
        "from .helper import number\ntest \"affected\":\n    assert number() == 2\n",
    );
    p.write("unrelated.phos", "test \"unrelated\":\n    assert false\n");
    git(&["init", "-q"]);
    git(&["add", "."]);
    let base = commit("base");
    p.write("helper.phos", "def number() -> Int:\n    return 2\n");
    git(&["add", "helper.phos"]);
    let head = commit("change");
    git(&["update-ref", "refs/remotes/origin/release", &base]);
    git(&["update-ref", "refs/remotes/origin/main", &head]);
    git(&[
        "symbolic-ref",
        "refs/remotes/origin/HEAD",
        "refs/remotes/origin/release",
    ]);
    // A literal ref named auto must not override the reserved automatic mode.
    git(&["update-ref", "refs/heads/auto", &head]);
    let invoke = |args: &[&str], vars: &[(&str, &str)]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_phos"));
        // deterministic local fixture even when the test itself runs on CI
        for key in [
            "CI",
            "CONTINUOUS_INTEGRATION",
            "TF_BUILD",
            "JENKINS_URL",
            "TEAMCITY_VERSION",
            "BUILDKITE",
            "TRAVIS",
            "CIRCLECI",
            "DRONE",
            "APPVEYOR",
            "GITLAB_CI",
            "CODEBUILD_BUILD_ID",
        ] {
            cmd.env_remove(key);
        }
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("GITHUB_")
                || key.to_string_lossy().starts_with("BITBUCKET_")
                || key.to_string_lossy().starts_with("GIT_")
            {
                cmd.env_remove(key);
            }
        }
        cmd.current_dir(&p.0)
            .env("PHOS_HOME", &local.0)
            .env("PHOS_STDLIB", local.0.join("lib"))
            .envs(vars.iter().copied())
            .arg("test")
            .args(args)
            .output()
            .unwrap()
    };
    let before = git(&["status", "--porcelain"]);
    let before_refs = git(&["show-ref"]);
    for profile in ["dev", "prod"] {
        let listed = invoke(
            &["-p", profile, "--list", "--since", "auto", "--explain"],
            &[],
        );
        let stdout = String::from_utf8_lossy(&listed.stdout);
        let stderr = String::from_utf8_lossy(&listed.stderr);
        assert!(
            listed.status.success()
                && stdout.contains("affected.phos::affected#1")
                && !stdout.contains("unrelated"),
            "{listed:?}"
        );
        assert!(stderr.contains(&format!("(lokaler origin/HEAD) {base}; gemeinsamer Vorfahr {base}; 1 geänderte Pfade; 1 von 2 Tests ausgewählt.")), "{stderr}");
        let filtered = invoke(
            &[
                "-p",
                profile,
                "--list",
                "--since=auto",
                "--filter",
                "unrelated",
                "--exact",
                "--explain",
            ],
            &[],
        );
        assert!(
            filtered.status.success() && filtered.stdout.is_empty(),
            "{filtered:?}"
        );
        assert!(
            String::from_utf8_lossy(&filtered.stderr).contains("0 von 1 Tests ausgewählt"),
            "{filtered:?}"
        );
        let executed = invoke(&["-p", profile, "--since=auto", "--slowest", "1"], &[]);
        assert!(executed.status.success(), "{executed:?}");
        assert!(
            String::from_utf8_lossy(&executed.stdout).contains("1 Tests, 0 fehlgeschlagen"),
            "{executed:?}"
        );
        let ranking = String::from_utf8_lossy(&executed.stderr);
        assert!(
            ranking.contains("affected.phos::affected#1") && !ranking.contains("unrelated"),
            "{ranking}"
        );
    }
    assert_eq!(git(&["status", "--porcelain"]), before);
    assert_eq!(git(&["show-ref"]), before_refs);
    let full = |vars: &[(&str, &str)]| {
        let result = invoke(&["--list", "--since=auto", "--explain"], vars);
        assert!(result.status.success(), "{result:?}");
        let stdout = String::from_utf8_lossy(&result.stdout);
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(
            stdout.contains("affected")
                && stdout.contains("unrelated")
                && stderr.contains("alle Tests im gewählten Umfang")
                && !stderr.contains("gemeinsamer Vorfahr"),
            "{result:?}"
        );
    };
    full(&[("CI", "true")]);
    full(&[("GITHUB_EVENT_NAME", "pull_request")]);
    full(&[
        ("GITHUB_EVENT_NAME", "unknown"),
        ("GITHUB_EVENT_PATH", "/not/read"),
    ]);
    full(&[("GIT_CONFIG_COUNT", "0")]);
    let graft = p.0.join(".git/info/grafts");
    fs::write(&graft, "").unwrap();
    full(&[]);
    let explicit_graft = invoke(&["--list", "--since", &base], &[]);
    assert!(
        explicit_graft.status.success()
            && String::from_utf8_lossy(&explicit_graft.stdout).contains("unrelated")
            && String::from_utf8_lossy(&explicit_graft.stderr)
                .contains("alle Tests im gewählten Umfang"),
        "{explicit_graft:?}"
    );
    fs::remove_file(&graft).unwrap();
    let explicit = invoke(&["--list", "--since", &base], &[("CI", "true")]);
    assert!(
        explicit.status.success()
            && String::from_utf8_lossy(&explicit.stdout).contains("affected")
            && !String::from_utf8_lossy(&explicit.stdout).contains("unrelated")
            && explicit.stderr.is_empty(),
        "{explicit:?}"
    );
    p.write("new.phos", "test \"new\":\n    assert true\n");
    full(&[]);
    fs::remove_file(p.0.join("new.phos")).unwrap();
    git(&[
        "symbolic-ref",
        "refs/remotes/origin/HEAD",
        "refs/heads/auto",
    ]);
    full(&[]);
    git(&[
        "symbolic-ref",
        "refs/remotes/origin/HEAD",
        "refs/remotes/origin/missing",
    ]);
    full(&[]);
    git(&[
        "update-ref",
        "--no-deref",
        "refs/remotes/origin/HEAD",
        &base,
    ]);
    full(&[]);
    git(&["update-ref", "--no-deref", "-d", "refs/remotes/origin/HEAD"]);
    full(&[]);

    // A criss-cross graph has two equally valid merge bases. Build fixture
    // commits with the same tree and different ancestry; no checkout needed.
    let tree = git(&["rev-parse", "HEAD^{tree}"]);
    let make = |parents: &[&str], message: &str| {
        let mut args = vec![
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "commit-tree",
            &tree,
            "-m",
            message,
        ];
        for parent in parents {
            args.extend(["-p", parent]);
        }
        git(&args)
    };
    let left = make(&[&head], "left");
    let right = make(&[&head], "right");
    let merge_left = make(&[&left, &right], "merge left");
    let merge_right = make(&[&right, &left], "merge right");
    git(&["update-ref", "HEAD", &merge_left]);
    git(&["update-ref", "refs/remotes/origin/release", &merge_right]);
    git(&[
        "symbolic-ref",
        "refs/remotes/origin/HEAD",
        "refs/remotes/origin/release",
    ]);
    assert_eq!(
        git(&["merge-base", "--all", &merge_left, &merge_right])
            .lines()
            .count(),
        2
    );
    full(&[]);
}

#[cfg(unix)]
#[test]
fn automatic_affected_tests_verify_github_pr_event_and_checkout() {
    use crate::cli_project::Project;
    use std::{fs, os::unix::fs::symlink, process::Command};

    let p = Project::new("test-since-github");
    let local = Project::new("test-since-github-cache");
    fs::create_dir(local.0.join("lib")).unwrap();
    let event_path = local.0.join("event.json");
    let event_path_str = event_path.to_str().unwrap();
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .current_dir(&p.0)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    };
    let commit = |message: &str| {
        git(&[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "commit",
            "-qm",
            message,
        ]);
        git(&["rev-parse", "HEAD"])
    };
    p.write("helper.phos", "def number() -> Int:\n    return 1\n");
    p.write(
        "affected.phos",
        "from .helper import number\ntest \"affected\":\n    assert number() == 2\n",
    );
    p.write("unrelated.phos", "test \"unrelated\":\n    assert true\n");
    git(&["init", "-q"]);
    git(&["add", "."]);
    let old_main = commit("old main");
    p.write("unrelated.phos", "test \"unrelated\":\n    assert false\n");
    git(&["add", "unrelated.phos"]);
    let base = commit("stacked integration branch");
    p.write("helper.phos", "def number() -> Int:\n    return 2\n");
    git(&["add", "helper.phos"]);
    let head = commit("PR head");
    git(&["update-ref", "refs/remotes/origin/main", &old_main]);
    git(&[
        "symbolic-ref",
        "refs/remotes/origin/HEAD",
        "refs/remotes/origin/main",
    ]);
    let event = |base: &str, head: &str| {
        format!(
            r#"{{"action":"synchronize","pull_request":{{"base":{{"sha":"{base}"}},"head":{{"sha":"{head}"}},"body":"PRIVATE_EVENT_MARKER"}}}}"#
        )
    };
    let valid = event(&base, &head);
    fs::write(&event_path, &valid).unwrap();
    let invoke = |args: &[&str], vars: &[(&str, &str)]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_phos"));
        for key in [
            "CI",
            "CONTINUOUS_INTEGRATION",
            "TF_BUILD",
            "JENKINS_URL",
            "TEAMCITY_VERSION",
            "BUILDKITE",
            "TRAVIS",
            "CIRCLECI",
            "DRONE",
            "APPVEYOR",
            "GITLAB_CI",
            "CODEBUILD_BUILD_ID",
        ] {
            cmd.env_remove(key);
        }
        for (key, _) in std::env::vars_os() {
            let key_str = key.to_string_lossy();
            if key_str.starts_with("GITHUB_")
                || key_str.starts_with("BITBUCKET_")
                || key_str.starts_with("GIT_")
            {
                cmd.env_remove(key);
            }
        }
        cmd.current_dir(&p.0)
            .env("PHOS_HOME", &local.0)
            .env("PHOS_STDLIB", local.0.join("lib"))
            .env("CI", "true")
            .env("GITHUB_ACTIONS", "true")
            .env("GITHUB_EVENT_NAME", "pull_request")
            .env("GITHUB_EVENT_PATH", event_path_str)
            .envs(vars.iter().copied())
            .arg("test")
            .args(args)
            .output()
            .unwrap()
    };
    let before = git(&["status", "--porcelain"]);
    let refs_before = git(&["show-ref"]);
    let selected = |profile: &str, vars: &[(&str, &str)]| {
        let list = invoke(
            &["--list", "--since=auto", "--explain", "-p", profile],
            vars,
        );
        assert!(list.status.success(), "{list:?}");
        let out = String::from_utf8_lossy(&list.stdout);
        let err = String::from_utf8_lossy(&list.stderr);
        assert!(
            out.contains("affected.phos::affected#1") && !out.contains("unrelated"),
            "{list:?}"
        );
        assert!(err.contains(&format!("(GitHub-PR-Ereignis) {base}; gemeinsamer Vorfahr {base}; 1 geänderte Pfade; 1 von 2 Tests ausgewählt.")) && !err.contains("PRIVATE_EVENT_MARKER") && !err.contains(event_path_str), "{err}");
        let run = invoke(&["--since=auto", "-p", profile], vars);
        assert!(
            run.status.success()
                && String::from_utf8_lossy(&run.stdout).contains("1 Tests, 0 fehlgeschlagen"),
            "{run:?}"
        );
    };
    for profile in ["dev", "prod"] {
        selected(profile, &[]);
        selected(profile, &[("GITHUB_EVENT_NAME", "pull_request_target")]);
    }
    assert_eq!(git(&["status", "--porcelain"]), before);
    assert_eq!(git(&["show-ref"]), refs_before);
    assert_eq!(fs::read_to_string(&event_path).unwrap(), valid);
    let full = |vars: &[(&str, &str)]| {
        let list = invoke(&["--list", "--since=auto", "--explain"], vars);
        assert!(list.status.success(), "{list:?}");
        let out = String::from_utf8_lossy(&list.stdout);
        let err = String::from_utf8_lossy(&list.stderr);
        assert!(
            out.contains("affected")
                && out.contains("unrelated")
                && err.contains("alle Tests im gewählten Umfang")
                && !err.contains("GitHub-PR-Ereignis")
                && !err.contains("PRIVATE_EVENT_MARKER")
                && !err.contains(event_path_str),
            "{list:?}"
        );
    };
    for vars in [
        &[("GITHUB_EVENT_NAME", "push")][..],
        &[("GITHUB_ACTIONS", "false")],
        &[("GITHUB_EVENT_NAME", "")],
        &[("GITHUB_EVENT_PATH", "")],
        &[("GITHUB_EVENT_PATH", "event.json")],
        &[("GIT_CONFIG_COUNT", "0")],
        &[("GITLAB_CI", "true")],
    ] {
        full(vars);
    }
    for malformed in [
        "{".to_owned(),
        format!("{valid} trailing"),
        format!(
            r#"{{"pull_request":{{"base":{{"sha":"{base}","sha":"{base}"}},"head":{{"sha":"{head}"}}}}}}"#
        ),
        format!(r#"{{"pull_request":{{"base":{{"sha":1.5}},"head":{{"sha":"{head}"}}}}}}"#),
        format!(r#"{{"pull_request":{{"base":{{"sha":"{base}"}}}}}}"#),
        event("HEAD", &head),
        event(&base[..10], &head),
        event(&"0".repeat(40), &head),
        event(&base, &"0".repeat(40)),
        event(&head, &head),
        event(&base, &old_main),
    ] {
        fs::write(&event_path, malformed).unwrap();
        full(&[]);
    }
    fs::write(&event_path, [0xff, 0xfe]).unwrap();
    full(&[]);
    fs::write(&event_path, "x".repeat(1024 * 1024 + 1)).unwrap();
    full(&[]);
    fs::remove_file(&event_path).unwrap();
    full(&[]);
    fs::create_dir(&event_path).unwrap();
    full(&[]);
    fs::remove_dir(&event_path).unwrap();
    let alternate = local.0.join("alternate.json");
    fs::write(&alternate, &valid).unwrap();
    symlink(&alternate, &event_path).unwrap();
    full(&[]);
    fs::remove_file(&event_path).unwrap();
    fs::hard_link(&alternate, &event_path).unwrap();
    full(&[]);
    fs::remove_file(&event_path).unwrap();
    fs::write(&event_path, &valid).unwrap();
    let filtered = invoke(
        &["--list", "--since=auto", "--filter", "unrelated", "--exact"],
        &[("GITHUB_EVENT_NAME", "push")],
    );
    assert!(
        filtered.status.success()
            && String::from_utf8_lossy(&filtered.stdout).contains("unrelated")
            && !String::from_utf8_lossy(&filtered.stdout).contains("affected"),
        "{filtered:?}"
    );
    let explicit = invoke(&["--list", "--since", &base], &[("GITHUB_EVENT_PATH", "")]);
    assert!(
        explicit.status.success()
            && String::from_utf8_lossy(&explicit.stdout).contains("affected")
            && !String::from_utf8_lossy(&explicit.stdout).contains("unrelated")
            && explicit.stderr.is_empty(),
        "{explicit:?}"
    );

    let tree = git(&["rev-parse", "HEAD^{tree}"]);
    let make = |parents: &[&str], message: &str| {
        let mut args = vec![
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "commit-tree",
            &tree,
            "-m",
            message,
        ];
        for parent in parents {
            args.extend(["-p", parent]);
        }
        git(&args)
    };
    let merge = make(&[&base, &head], "GitHub-style exact merge");
    git(&["update-ref", "HEAD", &merge]);
    for profile in ["dev", "prod"] {
        selected(profile, &[]);
    }
    // Even an empty graft file invalidates ancestry evidence; no need to
    // rely on Git changing its merge-base result. Nonregular or redirected
    // graft paths must also decline precision.
    let graft = p.0.join(".git/info/grafts");
    fs::write(&graft, "").unwrap();
    full(&[]);
    fs::remove_file(&graft).unwrap();
    symlink(local.0.join("missing-graft"), &graft).unwrap();
    full(&[]);
    fs::remove_file(&graft).unwrap();
    fs::create_dir(&graft).unwrap();
    full(&[]);
    fs::remove_dir(&graft).unwrap();
    let wrong = make(&[&head, &base], "reversed parent order");
    git(&["update-ref", "HEAD", &wrong]);
    full(&[]);
    let wrong = make(&[&base], "unrelated checkout");
    git(&["update-ref", "HEAD", &wrong]);
    full(&[]);
    git(&["update-ref", "HEAD", &base]);
    full(&[("GITHUB_EVENT_NAME", "pull_request_target")]);
    git(&["update-ref", "HEAD", &head]);
    assert_eq!(git(&["status", "--porcelain"]), before);
    assert_eq!(git(&["show-ref"]), refs_before);
}

#[cfg(unix)]
#[test]
fn affected_tests_select_one_isolated_tracked_addition_only() {
    use crate::cli_project::Project;
    use std::{fs, process::Command};

    let p = Project::new("test-since-addition");
    let local = Project::new("test-since-addition-cache");
    fs::create_dir(local.0.join("lib")).unwrap();
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .current_dir(&p.0)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        out.stdout
    };
    let commit = |message: &str| {
        git(&[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "commit",
            "-qm",
            message,
        ]);
        String::from_utf8(git(&["rev-parse", "HEAD"]))
            .unwrap()
            .trim()
            .to_owned()
    };
    let invoke = |args: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_phos"));
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("GIT_") {
                cmd.env_remove(key);
            }
        }
        cmd.current_dir(&p.0)
            .env("PHOS_HOME", &local.0)
            .env("PHOS_STDLIB", local.0.join("lib"))
            .arg("test")
            .args(args)
            .output()
            .unwrap()
    };
    let fallback = |base: &str| {
        for profile in ["dev", "prod"] {
            let out = invoke(&["-p", profile, "--since", base, "--list", "--explain"]);
            assert!(out.status.success(), "{out:?}");
            let stdout = String::from_utf8_lossy(&out.stdout);
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert!(
                stdout.contains("old_failed.phos::prior%20failure#1"),
                "{out:?}"
            );
            assert!(stderr.contains("alle Tests im gewählten Umfang"), "{out:?}");
        }
    };
    let isolated = |base: &str| {
        let before = (
            git(&["status", "--porcelain"]),
            git(&["ls-files", "--stage", "-z"]),
            git(&["show-ref"]),
        );
        for profile in ["dev", "prod"] {
            let out = invoke(&["-p", profile, "--since", base, "--list", "--explain"]);
            let stdout = String::from_utf8_lossy(&out.stdout);
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert!(out.status.success(), "{out:?}");
            assert_eq!(
                stdout.trim(),
                "test:v1:project:meinproj:fresh_root.phos::new%20passing#1\t\"new passing\"\t\"fresh_root.phos\":1"
            );
            assert!(
                stderr.contains("1 geänderte Pfade; 1 von 3 Tests ausgewählt"),
                "{out:?}"
            );
            assert!(
                !stderr.contains("alle Tests im gewählten Umfang"),
                "{out:?}"
            );
            let run = invoke(&["-p", profile, "--since", base, "--slowest", "1"]);
            assert!(run.status.success(), "{run:?}");
            assert!(
                String::from_utf8_lossy(&run.stdout).contains("1 Tests, 0 fehlgeschlagen"),
                "{run:?}"
            );
            let filter = invoke(&[
                "-p",
                profile,
                "--since",
                base,
                "--filter",
                "prior failure",
                "--exact",
            ]);
            assert!(filter.status.success(), "{filter:?}");
            assert!(
                String::from_utf8_lossy(&filter.stdout).contains("0 Tests, 0 fehlgeschlagen"),
                "{filter:?}"
            );
            let missing = invoke(&[
                "-p", profile, "--since", base, "--filter", "missing", "--exact",
            ]);
            assert!(!missing.status.success(), "{missing:?}");
            let explicit = invoke(&[
                "fresh_root.phos",
                "-p",
                profile,
                "--since",
                base,
                "--list",
                "--explain",
            ]);
            assert!(explicit.status.success(), "{explicit:?}");
            assert_eq!(
                String::from_utf8_lossy(&explicit.stdout).trim(),
                "test:v1:project:meinproj:fresh_root.phos::new%20passing#1\t\"new passing\"\t\"fresh_root.phos\":1"
            );
            assert!(
                !String::from_utf8_lossy(&explicit.stderr)
                    .contains("alle Tests im gewählten Umfang")
            );
            let outside = invoke(&["old_failed.phos", "-p", profile, "--since", base, "--list"]);
            assert!(outside.status.success(), "{outside:?}");
            assert!(String::from_utf8_lossy(&outside.stdout).contains("prior failure"));
            assert!(
                String::from_utf8_lossy(&outside.stderr).contains("alle Tests im gewählten Umfang")
            );
        }
        assert_eq!(
            (
                git(&["status", "--porcelain"]),
                git(&["ls-files", "--stage", "-z"]),
                git(&["show-ref"])
            ),
            before
        );
    };
    p.write("old_ok.phos", "test \"prior ok\":\n    assert true\n");
    p.write(
        "old_failed.phos",
        "test \"prior failure\":\n    assert false\n",
    );
    p.write("README.md", "unchanged\n");
    git(&["init", "-q"]);
    git(&["add", "."]);
    let base = commit("base");
    let fresh = "test \"new passing\":\n    assert true\n";
    p.write("fresh_root.phos", fresh);
    fallback(&base);
    git(&["add", "fresh_root.phos"]);
    isolated(&base);
    p.write(
        "fresh_root.phos",
        "test \"new passing\":\n    assert false\n",
    );
    fallback(&base);
    p.write("fresh_root.phos", fresh);
    p.write("README.md", "changed\n");
    fallback(&base);
    p.write("README.md", "unchanged\n");
    p.write("other.phos", "test \"other\":\n    assert true\n");
    git(&["add", "other.phos"]);
    fallback(&base);
    git(&["rm", "--cached", "other.phos"]);
    fs::remove_file(p.0.join("other.phos")).unwrap();
    commit("new test");
    isolated(&base);
    p.write("old_ok.phos", "test \"prior ok\":\n    assert false\n");
    fallback(&base);
    for profile in ["dev", "prod"] {
        let run = invoke(&["-p", profile, "--since", &base]);
        assert!(!run.status.success(), "{run:?}");
        assert!(
            String::from_utf8_lossy(&run.stdout).contains("3 Tests, 2 fehlgeschlagen"),
            "{run:?}"
        );
    }
}

#[cfg(unix)]
#[test]
fn affected_test_addition_never_hides_a_preexisting_import_consumer() {
    use crate::cli_project::Project;
    use std::{fs, process::Command};

    let p = Project::new("test-since-addition-import");
    let local = Project::new("test-since-addition-import-cache");
    fs::create_dir(local.0.join("lib")).unwrap();
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .current_dir(&p.0)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
    };
    p.write(
        "consumer.phos",
        "from .fresh_root import number\ntest \"consumer\":\n    assert number() == 1\n",
    );
    git(&["init", "-q"]);
    git(&["add", "."]);
    git(&[
        "-c",
        "user.name=Fixture",
        "-c",
        "user.email=fixture@example.invalid",
        "commit",
        "-qm",
        "base",
    ]);
    p.write(
        "fresh_root.phos",
        "def number() -> Int:\n    return 2\ntest \"new passing\":\n    assert true\n",
    );
    git(&["add", "fresh_root.phos"]);
    for profile in ["dev", "prod"] {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_phos"));
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("GIT_") {
                cmd.env_remove(key);
            }
        }
        let out = cmd
            .current_dir(&p.0)
            .env("PHOS_HOME", &local.0)
            .env("PHOS_STDLIB", local.0.join("lib"))
            .args(["test", "-p", profile, "--since", "HEAD"])
            .output()
            .unwrap();
        assert!(!out.status.success(), "{out:?}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("alle Tests im gewählten Umfang"),
            "{out:?}"
        );
        // The newly resolvable predecessor consumer is actually executed and fails.
        assert!(
            String::from_utf8_lossy(&out.stdout).contains("2 Tests, 1 fehlgeschlagen"),
            "{out:?}"
        );
    }
}

#[cfg(unix)]
#[test]
fn affected_tests_select_zero_after_one_isolated_tracked_deletion() {
    use crate::cli_project::Project;
    use std::{fs, process::Command};
    let p = Project::new("test-since-deletion");
    let local = Project::new("test-since-deletion-cache");
    fs::create_dir(local.0.join("lib")).unwrap();
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .current_dir(&p.0)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        out.stdout
    };
    let commit = |message: &str| {
        git(&[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "commit",
            "-qm",
            message,
        ]);
        String::from_utf8(git(&["rev-parse", "HEAD"]))
            .unwrap()
            .trim()
            .to_owned()
    };
    let invoke = |args: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_phos"));
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("GIT_") {
                cmd.env_remove(key);
            }
        }
        cmd.current_dir(&p.0)
            .env("PHOS_HOME", &local.0)
            .env("PHOS_STDLIB", local.0.join("lib"))
            .arg("test")
            .args(args)
            .output()
            .unwrap()
    };
    p.write("old_ok.phos", "test \"prior ok\":\n    assert true\n");
    p.write(
        "old_failed.phos",
        "test \"prior failure\":\n    assert false\n",
    );
    let removed = "test \"removed example\":\n    assert true\n";
    p.write("removed_root.phos", removed);
    p.write("README.md", "unchanged\n");
    git(&["init", "-q"]);
    git(&["add", "."]);
    let base = commit("base");
    let fallback = || {
        for profile in ["dev", "prod"] {
            let out = invoke(&["-p", profile, "--since", &base, "--list", "--explain"]);
            assert!(out.status.success(), "{out:?}");
            let stdout = String::from_utf8_lossy(&out.stdout);
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert!(
                stdout.contains("old_failed.phos::prior%20failure#1"),
                "{out:?}"
            );
            assert!(stderr.contains("alle Tests im gewählten Umfang"), "{out:?}");
        }
    };
    let isolated = || {
        let before = (
            git(&["status", "--porcelain"]),
            git(&["ls-files", "--stage", "-z"]),
            git(&["show-ref"]),
        );
        for profile in ["dev", "prod"] {
            let out = invoke(&["-p", profile, "--since", &base, "--list", "--explain"]);
            assert!(out.status.success(), "{out:?}");
            assert!(out.stdout.is_empty(), "{out:?}");
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert!(
                stderr.contains("1 geänderte Pfade; 0 von 2 Tests ausgewählt"),
                "{out:?}"
            );
            assert!(
                !stderr.contains("alle Tests im gewählten Umfang"),
                "{out:?}"
            );
            let listing = invoke(&["-p", profile, "--since", &base, "--list"]);
            assert!(
                listing.status.success() && listing.stdout.is_empty() && listing.stderr.is_empty(),
                "{listing:?}"
            );
            let ran = invoke(&[
                "-p",
                profile,
                "--since",
                &base,
                "--filter",
                "prior failure",
                "--exact",
                "--slowest",
                "1",
            ]);
            assert!(ran.status.success(), "{ran:?}");
            let stdout = String::from_utf8_lossy(&ran.stdout);
            assert!(
                stdout.contains("0 Tests, 0 fehlgeschlagen") && !stdout.contains("prior failure"),
                "{ran:?}"
            );
            assert!(
                !String::from_utf8_lossy(&ran.stderr).contains("old_failed.phos::"),
                "{ran:?}"
            );
            let missing = invoke(&[
                "-p",
                profile,
                "--since",
                &base,
                "--filter",
                "removed example",
                "--exact",
            ]);
            assert!(!missing.status.success(), "{missing:?}");
            let explicit = invoke(&["old_failed.phos", "-p", profile, "--since", &base]);
            assert!(!explicit.status.success(), "{explicit:?}");
            assert!(
                String::from_utf8_lossy(&explicit.stdout).contains("1 Tests, 1 fehlgeschlagen"),
                "{explicit:?}"
            );
            assert!(
                String::from_utf8_lossy(&explicit.stderr)
                    .contains("alle Tests im gewählten Umfang"),
                "{explicit:?}"
            );
        }
        assert_eq!(
            (
                git(&["status", "--porcelain"]),
                git(&["ls-files", "--stage", "-z"]),
                git(&["show-ref"])
            ),
            before
        );
    };
    // Missing but still tracked in index is not a trusted deletion.
    fs::remove_file(p.0.join("removed_root.phos")).unwrap();
    fallback();
    p.write("removed_root.phos", removed);
    git(&["rm", "removed_root.phos"]);
    isolated();
    p.write("removed_root.phos", removed);
    fallback();
    fs::remove_file(p.0.join("removed_root.phos")).unwrap();
    p.write("README.md", "changed\n");
    fallback();
    p.write("README.md", "unchanged\n");
    p.write("old_ok.phos", "test \"prior ok\":\n    assert false\n");
    fallback();
    p.write("old_ok.phos", "test \"prior ok\":\n    assert true\n");
    // Identical bytes would now be a provable isolated rename.
    p.write(
        "other.phos",
        "test \"different new test\":\n    assert true\n",
    );
    git(&["add", "other.phos"]);
    fallback();
    git(&["rm", "--cached", "other.phos"]);
    fs::remove_file(p.0.join("other.phos")).unwrap();
    commit("removed");
    isolated();
    p.write("old_ok.phos", "test \"prior ok\":\n    assert false\n");
    fallback();
    for profile in ["dev", "prod"] {
        let ran = invoke(&["-p", profile, "--since", &base]);
        assert!(!ran.status.success(), "{ran:?}");
        assert!(
            String::from_utf8_lossy(&ran.stdout).contains("2 Tests, 2 fehlgeschlagen"),
            "{ran:?}"
        );
    }
}

#[cfg(unix)]
#[test]
fn affected_test_deletion_falls_back_for_old_dependencies_and_renames() {
    use crate::cli_project::Project;
    use std::{fs, process::Command};
    for case in [
        "deleted importer",
        "edited dependent",
        "edited dependent plus raw change",
        "edited dependent with historical external import",
        "unresolved dependent",
        "rename edited dependent",
        "rename edited dependent extra edge",
        "rename edited dependent raw edit",
        "rename unresolved dependent",
        "rename newly resolved consumer",
        "rename edited source",
    ] {
        let p = Project::new("test-since-deletion-fallback");
        let local = Project::new("test-since-deletion-fallback-cache");
        fs::create_dir(local.0.join("lib")).unwrap();
        let git = |args: &[&str]| {
            let out = Command::new("git")
                .current_dir(&p.0)
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success(), "{out:?}");
            out.stdout
        };
        let invoke = |args: &[&str]| {
            let mut cmd = Command::new(env!("CARGO_BIN_EXE_phos"));
            for (key, _) in std::env::vars_os() {
                if key.to_string_lossy().starts_with("GIT_") {
                    cmd.env_remove(key);
                }
            }
            cmd.current_dir(&p.0)
                .env("PHOS_HOME", &local.0)
                .env("PHOS_STDLIB", local.0.join("lib"))
                .arg("test")
                .args(args)
                .output()
                .unwrap()
        };
        p.write(
            "old_failed.phos",
            "test \"prior failure\":\n    assert false\n",
        );
        if case == "deleted importer" {
            p.write(
                "removed_root.phos",
                "import .old_failed\ntest \"removed\":\n    assert true\n",
            );
        } else {
            p.write(
                "removed_root.phos",
                "NUMBER Int := 1\ntest \"removed\":\n    assert true\n",
            );
        }
        if case.contains("dependent") {
            p.write(
                "consumer.phos",
                "import .removed_root\ntest \"consumer\":\n    assert removed_root:NUMBER == 1\n",
            );
        }
        if case == "edited dependent with historical external import" {
            p.write(
                "consumer.phos",
                "import \"not_local\"\ntest \"consumer\":\n    assert false\n",
            );
        }
        if case == "rename edited dependent extra edge" {
            p.write("extra.phos", "NUMBER Int := 5\n");
        }
        if case == "rename newly resolved consumer" {
            p.write(
                "consumer.phos",
                "import .renamed_root\ntest \"consumer\":\n    assert false\n",
            );
        }
        git(&["init", "-q"]);
        git(&["add", "."]);
        git(&[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "commit",
            "-qm",
            "base",
        ]);
        let base = String::from_utf8(git(&["rev-parse", "HEAD"]))
            .unwrap()
            .trim()
            .to_owned();
        if case.starts_with("rename") {
            git(&["mv", "removed_root.phos", "renamed_root.phos"]);
            if case == "rename edited source" {
                p.write("renamed_root.phos", "test \"removed\":\n    assert false\n");
                git(&["add", "renamed_root.phos"]);
            }
        } else {
            git(&["rm", "removed_root.phos"]);
        }
        if case.starts_with("rename edited dependent") {
            p.write(
                "consumer.phos",
                if case == "rename edited dependent extra edge" {
                    "import .renamed_root\nimport .extra\ntest \"consumer\":\n    assert false\n"
                } else {
                    "import .renamed_root\ntest \"consumer\":\n    assert false\n"
                },
            );
            git(&["add", "consumer.phos"]);
            if case == "rename edited dependent raw edit" {
                p.write(
                    "consumer.phos",
                    "import .renamed_root\ntest \"consumer\":\n    assert 1 == 2\n",
                );
            }
        }
        if case.starts_with("edited dependent") {
            p.write("consumer.phos", "test \"consumer\":\n    assert false\n");
            git(&["add", "consumer.phos"]);
        }
        if case == "edited dependent plus raw change" {
            p.write(
                "old_failed.phos",
                "test \"prior failure\":\n    assert 1 == 2\n",
            );
        }
        for profile in ["dev", "prod"] {
            let listing = invoke(&["-p", profile, "--since", &base, "--list", "--explain"]);
            if case == "rename edited dependent" {
                assert!(listing.status.success(), "{listing:?}");
                let stdout = String::from_utf8_lossy(&listing.stdout);
                assert!(
                    stdout.contains("consumer.phos::consumer#1")
                        && stdout.contains("renamed_root.phos::removed#1")
                        && !stdout.contains("old_failed.phos::")
                        && !stdout.contains("removed_root.phos::"),
                    "{listing:?}"
                );
                assert!(
                    String::from_utf8_lossy(&listing.stderr)
                        .contains("3 geänderte Pfade; 2 von 3 Tests ausgewählt"),
                    "{listing:?}"
                );
                let ran = invoke(&["-p", profile, "--since", &base]);
                assert!(
                    !ran.status.success()
                        && String::from_utf8_lossy(&ran.stdout)
                            .contains("2 Tests, 1 fehlgeschlagen"),
                    "{ran:?}"
                );
                continue;
            }
            if case == "edited dependent" {
                assert!(listing.status.success(), "{listing:?}");
                let stdout = String::from_utf8_lossy(&listing.stdout);
                assert!(
                    stdout.contains("consumer.phos::consumer#1")
                        && !stdout.contains("old_failed.phos::")
                        && !stdout.contains("removed_root.phos::"),
                    "{listing:?}"
                );
                assert!(
                    String::from_utf8_lossy(&listing.stderr)
                        .contains("2 geänderte Pfade; 1 von 2 Tests ausgewählt"),
                    "{listing:?}"
                );
                let ran = invoke(&["-p", profile, "--since", &base]);
                assert!(
                    !ran.status.success()
                        && String::from_utf8_lossy(&ran.stdout)
                            .contains("1 Tests, 1 fehlgeschlagen"),
                    "{ran:?}"
                );
                continue;
            }
            assert!(
                String::from_utf8_lossy(&listing.stderr).contains("alle Tests im gewählten Umfang"),
                "{case}: {listing:?}"
            );
            if case.ends_with("unresolved dependent") {
                assert!(!listing.status.success(), "{listing:?}");
                continue;
            }
            assert!(listing.status.success(), "{case}: {listing:?}");
            let stdout = String::from_utf8_lossy(&listing.stdout);
            assert!(
                stdout.contains("old_failed.phos::prior%20failure#1")
                    && !stdout.contains("removed_root.phos::"),
                "{case}: {listing:?}"
            );
            if case.starts_with("rename") {
                assert!(
                    stdout.contains("renamed_root.phos::removed#1"),
                    "{listing:?}"
                );
            }
            if case.starts_with("edited dependent")
                || case.starts_with("rename edited dependent")
                || case == "rename newly resolved consumer"
            {
                assert!(stdout.contains("consumer.phos::consumer#1"), "{listing:?}");
            }
            let ran = invoke(&["-p", profile, "--since", &base]);
            assert!(!ran.status.success(), "{case}: {ran:?}");
            if case.starts_with("edited dependent") || case == "rename edited source" {
                assert!(
                    String::from_utf8_lossy(&ran.stdout).contains("2 Tests, 2 fehlgeschlagen"),
                    "{ran:?}"
                );
            }
            if case.starts_with("rename edited dependent")
                || case == "rename newly resolved consumer"
            {
                assert!(
                    String::from_utf8_lossy(&ran.stdout).contains("3 Tests, 2 fehlgeschlagen"),
                    "{ran:?}"
                );
            }
        }
    }
}

#[cfg(unix)]
#[test]
fn affected_tests_select_only_the_new_identity_for_an_isolated_identical_blob_rename() {
    use crate::cli_project::Project;
    use std::{fs, process::Command};
    let p = Project::new("test-since-isolated-rename");
    let local = Project::new("test-since-rename-cache");
    fs::create_dir(local.0.join("lib")).unwrap();
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .current_dir(&p.0)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        out.stdout
    };
    let commit = |message: &str| {
        git(&[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "commit",
            "-qm",
            message,
        ]);
        String::from_utf8(git(&["rev-parse", "HEAD"]))
            .unwrap()
            .trim()
            .to_owned()
    };
    let invoke = |args: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_phos"));
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("GIT_") {
                cmd.env_remove(key);
            }
        }
        cmd.current_dir(&p.0)
            .env("PHOS_HOME", &local.0)
            .env("PHOS_STDLIB", local.0.join("lib"))
            .arg("test")
            .args(args)
            .output()
            .unwrap()
    };
    p.write(
        "old_root.phos",
        "test \"renamed example\":\n    assert true\n",
    );
    p.write(
        "prior_failure.phos",
        "test \"prior failure\":\n    assert false\n",
    );
    p.write("README.md", "unchanged\n");
    git(&["init", "-q"]);
    git(&["add", "."]);
    let base = commit("base");
    let previous = invoke(&["--list"]);
    assert!(previous.status.success(), "{previous:?}");
    assert!(
        String::from_utf8_lossy(&previous.stdout).contains("old_root.phos::renamed%20example#1")
    );
    git(&["mv", "old_root.phos", "new_root.phos"]);
    let isolated = || {
        let before = (
            git(&["status", "--porcelain"]),
            git(&["ls-files", "--stage", "-z"]),
            git(&["show-ref"]),
        );
        for profile in ["dev", "prod"] {
            let out = invoke(&["-p", profile, "--since", &base, "--list", "--explain"]);
            assert!(out.status.success(), "{out:?}");
            assert_eq!(
                String::from_utf8_lossy(&out.stdout).trim(),
                "test:v1:project:meinproj:new_root.phos::renamed%20example#1\t\"renamed example\"\t\"new_root.phos\":1"
            );
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert!(
                stderr.contains("2 geänderte Pfade; 1 von 2 Tests ausgewählt")
                    && !stderr.contains("alle Tests im gewählten Umfang"),
                "{out:?}"
            );
            let listing = invoke(&["-p", profile, "--since", &base, "--list"]);
            assert!(
                listing.status.success() && listing.stderr.is_empty(),
                "{listing:?}"
            );
            assert_eq!(listing.stdout, out.stdout);
            let ran = invoke(&["-p", profile, "--since", &base, "--slowest", "1"]);
            assert!(ran.status.success(), "{ran:?}");
            assert!(String::from_utf8_lossy(&ran.stdout).contains("1 Tests, 0 fehlgeschlagen"));
            let stderr = String::from_utf8_lossy(&ran.stderr);
            assert!(
                stderr.contains("new_root.phos::renamed%20example#1")
                    && !stderr.contains("old_root.phos::")
                    && !stderr.contains("prior_failure.phos::"),
                "{ran:?}"
            );
            let filter = invoke(&[
                "-p",
                profile,
                "--since",
                &base,
                "--filter",
                "prior failure",
                "--exact",
            ]);
            assert!(filter.status.success(), "{filter:?}");
            assert!(String::from_utf8_lossy(&filter.stdout).contains("0 Tests, 0 fehlgeschlagen"));
            let missing = invoke(&[
                "-p",
                profile,
                "--since",
                &base,
                "--filter",
                "missing name",
                "--exact",
            ]);
            assert!(!missing.status.success(), "{missing:?}");
            let narrow = invoke(&["prior_failure.phos", "-p", profile, "--since", &base]);
            assert!(!narrow.status.success(), "{narrow:?}");
            assert!(
                String::from_utf8_lossy(&narrow.stderr).contains("alle Tests im gewählten Umfang")
            );
        }
        assert_eq!(
            (
                git(&["status", "--porcelain"]),
                git(&["ls-files", "--stage", "-z"]),
                git(&["show-ref"])
            ),
            before
        );
    };
    isolated();
    p.write(
        "old_root.phos",
        "test \"renamed example\":\n    assert true\n",
    );
    let fallback = invoke(&["--since", &base, "--list", "--explain"]);
    assert!(String::from_utf8_lossy(&fallback.stderr).contains("alle Tests im gewählten Umfang"));
    fs::remove_file(p.0.join("old_root.phos")).unwrap();
    commit("rename");
    isolated();
}

#[cfg(unix)]
#[test]
fn affected_tests_dependency_deletion_keeps_transitive_consumers_and_skips_proven_independent() {
    use crate::cli_project::Project;
    use std::{fs, process::Command};
    let p = Project::new("test-since-dependency-deletion");
    let local = Project::new("test-since-dependency-deletion-cache");
    fs::create_dir(local.0.join("lib")).unwrap();
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .current_dir(&p.0)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        out.stdout
    };
    let commit = |message: &str| {
        git(&[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "commit",
            "-qm",
            message,
        ]);
        String::from_utf8(git(&["rev-parse", "HEAD"]))
            .unwrap()
            .trim()
            .to_owned()
    };
    let invoke = |args: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_phos"));
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("GIT_") {
                cmd.env_remove(key);
            }
        }
        cmd.current_dir(&p.0)
            .env("PHOS_HOME", &local.0)
            .env("PHOS_STDLIB", local.0.join("lib"))
            .arg("test")
            .args(args)
            .output()
            .unwrap()
    };
    p.write("leaf.phos", "NUMBER Int := 1\n");
    p.write(
        "mid.phos",
        "import .leaf\ndef value() -> Int:\n    return leaf:NUMBER\n",
    );
    p.write(
        "consumer.phos",
        "import .mid\ntest \"consumer\":\n    assert mid:value() == 1\n",
    );
    p.write("stable_leaf.phos", "NUMBER Int := 3\nOTHER Int := 4\n");
    p.write(
        "stable.phos",
        "from .stable_leaf import NUMBER\ndef value() -> Int:\n    return NUMBER\n",
    );
    p.write(
        "unrelated.phos",
        "import .stable\ntest \"unrelated\":\n    assert stable:value() == 99\n",
    );
    // The full compiler accepts grouped imports, but the deliberately
    // narrower predecessor proof cannot skip this importing test.
    p.write("complex.phos", "from .stable_leaf import NUMBER, OTHER\ntest \"complex\":\n    assert NUMBER + OTHER == 99\n");
    p.write(
        "independent.phos",
        "test \"independent failure\":\n    assert false\n",
    );
    git(&["init", "-q"]);
    git(&["add", "."]);
    let base = commit("base");
    git(&["rm", "leaf.phos"]);
    p.write("mid.phos", "def value() -> Int:\n    return 2\n");
    git(&["add", "mid.phos"]);
    let verify = || {
        let before = (
            git(&["status", "--porcelain"]),
            git(&["ls-files", "--stage", "-z"]),
            git(&["show-ref"]),
        );
        for profile in ["dev", "prod"] {
            let listed = invoke(&["-p", profile, "--since", &base, "--list", "--explain"]);
            assert!(listed.status.success(), "{listed:?}");
            let stdout = String::from_utf8_lossy(&listed.stdout);
            assert!(
                stdout.contains("consumer.phos::consumer#1")
                    && stdout.contains("complex.phos::complex#1")
                    && !stdout.contains("unrelated.phos::")
                    && !stdout.contains("independent.phos::")
                    && !stdout.contains("leaf.phos::"),
                "{listed:?}"
            );
            assert!(
                String::from_utf8_lossy(&listed.stderr)
                    .contains("2 geänderte Pfade; 2 von 4 Tests ausgewählt"),
                "{listed:?}"
            );
            let ran = invoke(&["-p", profile, "--since", &base, "--slowest", "3"]);
            assert!(!ran.status.success(), "{ran:?}");
            assert!(
                String::from_utf8_lossy(&ran.stdout).contains("2 Tests, 2 fehlgeschlagen"),
                "{ran:?}"
            );
            let stderr = String::from_utf8_lossy(&ran.stderr);
            assert!(
                stderr.contains("consumer.phos::consumer#1")
                    && stderr.contains("complex.phos::complex#1")
                    && !stderr.contains("unrelated.phos::")
                    && !stderr.contains("independent.phos::"),
                "{ran:?}"
            );
            let narrow = invoke(&[
                "consumer.phos",
                "-p",
                profile,
                "--since",
                &base,
                "--list",
                "--explain",
            ]);
            assert!(
                narrow.status.success()
                    && String::from_utf8_lossy(&narrow.stderr)
                        .contains("alle Tests im gewählten Umfang"),
                "{narrow:?}"
            );
        }
        assert_eq!(
            before,
            (
                git(&["status", "--porcelain"]),
                git(&["ls-files", "--stage", "-z"]),
                git(&["show-ref"])
            )
        );
    };
    verify();
    commit("removed edge");
    verify();
}

#[cfg(unix)]
#[test]
fn affected_tests_dependent_identical_rename_keeps_consumer_and_proves_new_leaf() {
    use crate::cli_project::Project;
    use std::{fs, process::Command};
    let p = Project::new("test-since-dependent-rename");
    let local = Project::new("test-since-dependent-rename-cache");
    fs::create_dir(local.0.join("lib")).unwrap();
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .current_dir(&p.0)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        out.stdout
    };
    let commit = |message: &str| {
        git(&[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "commit",
            "-qm",
            message,
        ]);
        String::from_utf8(git(&["rev-parse", "HEAD"]))
            .unwrap()
            .trim()
            .to_owned()
    };
    let invoke = |args: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_phos"));
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("GIT_") {
                cmd.env_remove(key);
            }
        }
        cmd.current_dir(&p.0)
            .env("PHOS_HOME", &local.0)
            .env("PHOS_STDLIB", local.0.join("lib"))
            .arg("test")
            .args(args)
            .output()
            .unwrap()
    };
    p.write("old_leaf.phos", "NUMBER Int := 1\n");
    p.write(
        "mid.phos",
        "import .old_leaf\ndef value() -> Int:\n    return old_leaf:NUMBER\n",
    );
    p.write(
        "consumer.phos",
        "import .mid\ntest \"consumer\":\n    assert mid:value() == 99\n",
    );
    p.write("stable_leaf.phos", "NUMBER Int := 3\n");
    p.write(
        "stable.phos",
        "from .stable_leaf import NUMBER\ndef value() -> Int:\n    return NUMBER\n",
    );
    p.write(
        "unrelated.phos",
        "import .stable\ntest \"unrelated failure\":\n    assert stable:value() == 99\n",
    );
    p.write(
        "independent.phos",
        "test \"independent failure\":\n    assert false\n",
    );
    git(&["init", "-q"]);
    git(&["add", "."]);
    let base = commit("base");
    git(&["mv", "old_leaf.phos", "new_leaf.phos"]);
    p.write(
        "mid.phos",
        "import .new_leaf\ndef value() -> Int:\n    return new_leaf:NUMBER\n",
    );
    git(&["add", "mid.phos"]);
    let verify = || {
        let before = (
            git(&["status", "--porcelain"]),
            git(&["ls-files", "--stage", "-z"]),
            git(&["show-ref"]),
        );
        for profile in ["dev", "prod"] {
            let listed = invoke(&["-p", profile, "--since", &base, "--list", "--explain"]);
            assert!(listed.status.success(), "{listed:?}");
            let stdout = String::from_utf8_lossy(&listed.stdout);
            assert!(
                stdout.contains("consumer.phos::consumer#1")
                    && !stdout.contains("unrelated.phos::")
                    && !stdout.contains("independent.phos::")
                    && !stdout.contains("old_leaf.phos::")
                    && !stdout.contains("new_leaf.phos::"),
                "{listed:?}"
            );
            assert!(
                String::from_utf8_lossy(&listed.stderr)
                    .contains("3 geänderte Pfade; 1 von 3 Tests ausgewählt"),
                "{listed:?}"
            );
            let ran = invoke(&["-p", profile, "--since", &base, "--slowest", "3"]);
            assert!(!ran.status.success(), "{ran:?}");
            assert!(
                String::from_utf8_lossy(&ran.stdout).contains("1 Tests, 1 fehlgeschlagen"),
                "{ran:?}"
            );
            let stderr = String::from_utf8_lossy(&ran.stderr);
            assert!(
                stderr.contains("consumer.phos::consumer#1")
                    && !stderr.contains("unrelated.phos::")
                    && !stderr.contains("independent.phos::"),
                "{ran:?}"
            );
            let filtered = invoke(&[
                "-p",
                profile,
                "--since",
                &base,
                "--filter",
                "unrelated failure",
                "--exact",
            ]);
            assert!(
                filtered.status.success()
                    && String::from_utf8_lossy(&filtered.stdout)
                        .contains("0 Tests, 0 fehlgeschlagen"),
                "{filtered:?}"
            );
            assert!(
                !invoke(&[
                    "-p",
                    profile,
                    "--since",
                    &base,
                    "--filter",
                    "missing name",
                    "--exact"
                ])
                .status
                .success()
            );
            let narrow = invoke(&[
                "consumer.phos",
                "-p",
                profile,
                "--since",
                &base,
                "--list",
                "--explain",
            ]);
            assert!(
                narrow.status.success()
                    && String::from_utf8_lossy(&narrow.stderr)
                        .contains("alle Tests im gewählten Umfang"),
                "{narrow:?}"
            );
        }
        assert_eq!(
            before,
            (
                git(&["status", "--porcelain"]),
                git(&["ls-files", "--stage", "-z"]),
                git(&["show-ref"])
            )
        );
    };
    verify();
    commit("dependent rename");
    verify();
}

#[cfg(unix)]
#[test]
fn affected_tests_discover_hidden_test_tree_and_fallback_for_public_include() {
    use crate::cli_project::Project;
    use std::{fs, process::Command};

    let p = Project::new("test-since-module-layout");
    let local = Project::new("test-since-module-layout-cache");
    fs::create_dir(local.0.join("lib")).unwrap();
    p.write("phos.toml", "[package]\nname = \"meinproj\"\n");
    p.write("helper.phos", "def number() -> Int:\n    return 1\n");
    p.write(
        ".tests/check.phos",
        "from ..helper import number\ntest \"affected\":\n    assert number() == 1\n",
    );
    p.write(
        ".tests/other.phos",
        "test \"unrelated\":\n    assert true\n",
    );
    p.write(
        ".dev/ignored.phos",
        "test \"not selected\":\n    assert false\n",
    );
    let git = |args: &[&str]| {
        let output = Command::new("git")
            .current_dir(&p.0)
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
    };
    git(&["init", "-q"]);
    git(&["add", "."]);
    git(&[
        "-c",
        "user.name=Fixture",
        "-c",
        "user.email=fixture@example.invalid",
        "commit",
        "-qm",
        "base",
    ]);
    let invoke = || {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_phos"));
        // Model the ordinary local invocation, independent of the test
        // runner's ambient Git policy. The selector denies Git transports.
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("GIT_") {
                cmd.env_remove(key);
            }
        }
        cmd.current_dir(&p.0)
            .env("PHOS_HOME", &local.0)
            .env("PHOS_STDLIB", local.0.join("lib"))
            .args(["test", "--list", "--since", "HEAD"])
            .output()
            .unwrap()
    };
    p.write("helper.phos", "def number() -> Int:\n    return 2\n");
    let out = invoke();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{out:?}");
    assert!(stdout.contains("affected") && !stdout.contains("unrelated"));
    assert!(!stdout.contains("not selected") && out.stderr.is_empty());

    // Public include changes module API exposure. The original structural
    // proof does not cover that grammar; keep the exact full test scope.
    p.write("facade.phos", "from .helper include number\n");
    p.write(
        ".tests/check.phos",
        "from ..facade import number\ntest \"affected\":\n    assert number() == 2\n",
    );
    git(&["add", "."]);
    git(&[
        "-c",
        "user.name=Fixture",
        "-c",
        "user.email=fixture@example.invalid",
        "commit",
        "-qm",
        "public facade",
    ]);
    let out = invoke();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{out:?}");
    assert!(stdout.contains("affected") && stdout.contains("unrelated"));
    assert!(!stdout.contains("not selected"));
    assert!(String::from_utf8_lossy(&out.stderr).contains("alle Tests im gewählten Umfang"));
}

#[cfg(unix)]
#[test]
fn affected_tests_fallback_when_a_historical_public_route_disappears() {
    use crate::cli_project::Project;
    use std::{fs, process::Command};

    let p = Project::new("test-since-historical-include");
    let local = Project::new("test-since-historical-include-cache");
    fs::create_dir(local.0.join("lib")).unwrap();
    p.write("phos.toml", "[package]\nname = \"meinproj\"\n");
    let physical = "# ordinary physical module routes\n";
    let forwarded = "include .alternate as exposed\n";
    p.write("__init__.phos", physical);
    // The alternate folder has its own entry; the exposed folder has no
    // entry. Both paths can point to an existing target module depending
    // on whether the public alias is present.
    p.write("alternate/__init__.phos", "# alternate folder entry\n");
    p.write(
        "alternate/target.phos",
        "def value() -> Int:\n    return 1\n",
    );
    p.write("exposed/target.phos", "def value() -> Int:\n    return 2\n");
    p.write(
        ".tests/check.phos",
        "import ..exposed:target\ntest \"routed\":\n    assert target:value() == 2\n",
    );
    p.write(
        ".tests/other.phos",
        "test \"unrelated\":\n    assert true\n",
    );
    let git = |args: &[&str]| {
        let output = Command::new("git")
            .current_dir(&p.0)
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    };
    let commit = |message: &str| {
        git(&["add", "."]);
        git(&[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "commit",
            "-qm",
            message,
        ]);
    };
    git(&["init", "-q"]);
    commit("physical module route");
    let base = git(&["rev-parse", "HEAD"]);
    let invoke = |revision: &str| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_phos"));
        // Model the ordinary local invocation, independent of the test
        // runner's ambient Git policy. The selector denies Git transports.
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("GIT_") {
                cmd.env_remove(key);
            }
        }
        cmd.current_dir(&p.0)
            .env("PHOS_HOME", &local.0)
            .env("PHOS_STDLIB", local.0.join("lib"))
            .args(["test", "--list", "--since", revision])
            .output()
            .unwrap()
    };
    let assert_fallback = |revision: &str| {
        let out = invoke(revision);
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "{out:?}");
        assert!(stdout.contains("routed") && stdout.contains("unrelated"));
        assert!(String::from_utf8_lossy(&out.stderr).contains("alle Tests im gewählten Umfang"));
    };
    let clean = invoke(&base);
    assert!(
        clean.status.success() && clean.stdout.is_empty() && clean.stderr.is_empty(),
        "{clean:?}"
    );

    // Only the index preimage contains an include.
    p.write("__init__.phos", forwarded);
    git(&["add", "__init__.phos"]);
    p.write("__init__.phos", physical);
    assert_fallback(&base);

    // The include is committed at HEAD while the requested base and the
    // current worktree contain only physical routes.
    p.write("__init__.phos", forwarded);
    commit("public route");
    let forwarded_head = git(&["rev-parse", "HEAD"]);
    p.write("__init__.phos", physical);
    assert_fallback(&base);
    git(&["add", "__init__.phos"]);
    assert_fallback(&base);

    // The include is only in the requested historical base.
    commit("remove public route");
    assert_fallback(&forwarded_head);
}
