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
        Command::new(env!("CARGO_BIN_EXE_phos"))
            .current_dir(&p.0)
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
