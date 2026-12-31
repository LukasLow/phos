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
