use super::cli_project::Project;
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

const BASE: &str = phos::version::VERSION;
const OTHER: &str = "987.65.43";

fn command(p: &Project, args: &[&str], store: Option<&Path>) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_phos"));
    command
        .current_dir(&p.0)
        .env("PHOS_HOME", p.0.join("home"))
        .env_remove("PHOS_VERSIONS")
        .env_remove("PHOS_STDLIB")
        .args(args);
    if let Some(store) = store {
        command.env("PHOS_VERSIONS", store);
    }
    command.output().unwrap()
}

fn success(out: Output) -> String {
    assert!(out.status.success(), "{out:?}");
    assert!(out.stderr.is_empty(), "{out:?}");
    String::from_utf8(out.stdout).unwrap()
}

fn failure(out: Output) -> String {
    assert!(!out.status.success(), "{out:?}");
    assert!(out.stdout.is_empty(), "{out:?}");
    let error = String::from_utf8(out.stderr).unwrap();
    assert!(!error.is_empty());
    error
}

fn manifest(version: &str) -> String {
    format!("[package]\nname='app'\nversion='1.2.3'\nphos='{version}'\n")
}

fn bin_name() -> &'static str {
    if cfg!(windows) { "phos.exe" } else { "phos" }
}

fn write_candidate(path: &Path) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    // Deliberately inert bytes, not a compiler or script. A version probe
    // or execution would fail; successful lookup is only path inspection.
    fs::write(path, b"not an executable program\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    }
}

#[test]
fn toolchain_resolves_current_and_local_candidate_without_side_effects() {
    let p = Project::new("toolchain-local");
    let store = p.0.join("versions");
    let candidate = store.join(OTHER).join("bin").join(bin_name());
    p.write("a/phos.toml", &manifest(BASE));
    p.write("a/sub/main.phos", "def main():\n    print(1)\n");
    p.write("b/phos.toml", &manifest(OTHER));
    p.write("b/main.phos", "def main():\n    print(2)\n");
    let before = success(command(&p, &["--version"], Some(&store)));
    let current = success(command(
        &p,
        &["toolchain", "resolve", "a/sub/main.phos"],
        Some(&store),
    ));
    assert_eq!(
        Path::new(current.trim_end()).canonicalize().unwrap(),
        Path::new(env!("CARGO_BIN_EXE_phos"))
            .canonicalize()
            .unwrap()
    );
    let missing = failure(command(
        &p,
        &["toolchain", "resolve", "b/main.phos"],
        Some(&store),
    ));
    assert!(missing.contains(OTHER) && missing.contains("phos.toml"));
    assert!(!store.exists());
    write_candidate(&candidate);
    let found = success(command(
        &p,
        &["toolchain", "resolve", "b/main.phos"],
        Some(&store),
    ));
    assert_eq!(Path::new(found.trim_end()), candidate);
    assert_eq!(
        success(command(&p, &["toolchain", "resolve", "a"], Some(&store))),
        current
    );
    assert_eq!(success(command(&p, &["--version"], Some(&store))), before);
    assert_eq!(
        fs::read_to_string(p.0.join("a/phos.toml")).unwrap(),
        manifest(BASE)
    );
    assert_eq!(
        fs::read_to_string(p.0.join("b/phos.toml")).unwrap(),
        manifest(OTHER)
    );
    assert_eq!(
        fs::read(&candidate).unwrap(),
        b"not an executable program\n"
    );
    assert!(!p.0.join("home").exists());
}

#[test]
fn toolchain_hint_is_optional_and_does_not_change_builds() {
    let p = Project::new("toolchain-compatible");
    p.write("main.phos", "def main():\n    print(7)\n");
    let unpinned = failure(command(&p, &["toolchain", "resolve"], None));
    assert!(unpinned.contains("[package].phos"));
    assert!(!p.0.join("home").exists());
    assert_eq!(success(command(&p, &["run", "main.phos"], None)), "7\n");
    p.write("phos.toml", &manifest(OTHER));
    let candidate =
        p.0.join("home/versions")
            .join(OTHER)
            .join("bin")
            .join(bin_name());
    write_candidate(&candidate);
    assert_eq!(
        Path::new(success(command(&p, &["toolchain", "resolve"], None)).trim_end()),
        candidate
    );
    // An ordinary run keeps the running compiler; the inert file is never
    // dispatched to, even though its declared version differs.
    assert_eq!(success(command(&p, &["run", "main.phos"], None)), "7\n");
    fs::remove_file(p.0.join("phos.toml")).unwrap();
    assert_eq!(success(command(&p, &["run", "main.phos"], None)), "7\n");
}

#[test]
fn toolchain_rejects_missing_ambiguous_or_malformed_nearest_hint() {
    let p = Project::new("toolchain-invalid");
    let store = p.0.join("versions");
    p.write("phos.toml", &manifest(BASE));
    p.write("nested/main.phos", "def main():\n    print(1)\n");
    let nested = p.0.join("nested/phos.toml");
    for body in [
        "[package]\nname='nested'\nversion='1.2.3'\n".to_owned(),
        manifest(&format!("{BASE}-WIP")),
        manifest("0.00.2"),
        manifest("../bad"),
        manifest("0.2"),
        manifest("18446744073709551616.0.0"),
        format!("{}phos='{OTHER}'\n", manifest(BASE)),
        format!("{}'phos'='{OTHER}'\n", manifest(BASE)),
        format!("{}\"ph\\u006fs\"='{OTHER}'\n", manifest(BASE)),
        format!("{}[package]\nphos='{OTHER}'\n", manifest(BASE)),
        format!("[\"package\"]\nphos='{BASE}'\n"),
        format!("package.phos='{BASE}'\n"),
        format!("{}[package.phos]\nname='bad'\n", manifest(BASE)),
        format!("description=\"\"\"\n{}\"\"\"\n", manifest(BASE)),
        "[package\nphos='0.0.2'\n".to_owned(),
    ] {
        p.write("nested/phos.toml", &body);
        let error = failure(command(
            &p,
            &["toolchain", "resolve", "nested/main.phos"],
            Some(&store),
        ));
        assert!(
            error.contains("nested") && error.contains("phos.toml"),
            "{body}: {error}"
        );
        assert_eq!(fs::read_to_string(&nested).unwrap(), body);
    }
    p.write("nested/phos.toml", &manifest(OTHER));
    for invalid in [Path::new("relative"), &p.0.join("a/../versions")] {
        assert!(
            failure(command(
                &p,
                &["toolchain", "resolve", "nested"],
                Some(invalid)
            ))
            .contains("PHOS_VERSIONS")
        );
    }
    p.write(
        "nested/phos.toml",
        &format!("{}[deps]\nphos={{ path = '../unused' }}\n", manifest(BASE)),
    );
    assert!(
        command(&p, &["toolchain", "resolve", "nested"], Some(&store))
            .status
            .success()
    );
    assert!(!store.exists());
    assert!(!p.0.join("home").exists());
}

#[cfg(unix)]
#[test]
fn toolchain_rejects_links_and_non_executable_candidates() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let p = Project::new("toolchain-no-links");
    let store = p.0.join("versions");
    let candidate = store.join(OTHER).join("bin").join(bin_name());
    p.write("phos.toml", &manifest(OTHER));
    write_candidate(&candidate);
    fs::set_permissions(&candidate, fs::Permissions::from_mode(0o600)).unwrap();
    assert!(
        failure(command(&p, &["toolchain", "resolve"], Some(&store))).contains("Ausführungsbits")
    );
    fs::remove_file(&candidate).unwrap();
    let real = p.0.join("real");
    write_candidate(&real);
    symlink(&real, &candidate).unwrap();
    assert!(failure(command(&p, &["toolchain", "resolve"], Some(&store))).contains("kein Symlink"));
    fs::remove_file(&candidate).unwrap();
    fs::remove_dir(candidate.parent().unwrap()).unwrap();
    let outside = p.0.join("outside");
    write_candidate(&outside.join(bin_name()));
    symlink(&outside, candidate.parent().unwrap()).unwrap();
    assert!(failure(command(&p, &["toolchain", "resolve"], Some(&store))).contains("kein Symlink"));
    fs::remove_file(candidate.parent().unwrap()).unwrap();
    write_candidate(&candidate);
    let linked = p.0.join("linked");
    symlink(&store, &linked).unwrap();
    for suffix in ["", "/", "/."] {
        let path = format!("{}{suffix}", linked.display());
        assert!(
            failure(command(
                &p,
                &["toolchain", "resolve"],
                Some(Path::new(&path))
            ))
            .contains("kein Symlink")
        );
        let path = format!("{}{suffix}", store.display());
        assert_eq!(
            Path::new(
                success(command(
                    &p,
                    &["toolchain", "resolve"],
                    Some(Path::new(&path))
                ))
                .trim_end()
            ),
            candidate
        );
    }
    p.write("nested/main.phos", "def main():\n    print(1)\n");
    symlink(p.0.join("absent.toml"), p.0.join("nested/phos.toml")).unwrap();
    let error = failure(command(
        &p,
        &["toolchain", "resolve", "nested/main.phos"],
        Some(&store),
    ));
    assert!(error.contains("nested") && error.contains("kein Symlink"));
    assert!(!p.0.join("home").exists());
}

#[test]
fn toolchain_help_and_size_limit() {
    let p = Project::new("toolchain-help");
    let help = success(command(&p, &["toolchain", "resolve", "--help"], None));
    assert!(help.contains("NICHT verifizierten") && help.contains("PHOS_VERSIONS"));
    assert_eq!(
        success(command(&p, &["skill", "toolchain", "resolve"], None)),
        help
    );
    assert!(success(command(&p, &["--help"], None)).contains("phos toolchain resolve"));
    assert!(
        success(command(&p, &["toolchain", "--help"], None)).contains("phos toolchain resolve")
    );
    assert!(
        success(command(&p, &["skill", "--list"], None))
            .lines()
            .any(|line| line == "toolchain resolve")
    );
    let invalid = failure(command(&p, &["toolchain", "resolve", "--unknown"], None));
    assert!(invalid.contains("toolchain resolve"));
    p.write("phos.toml", &"#".repeat((1 << 20) + 1));
    assert!(failure(command(&p, &["toolchain", "resolve"], None)).contains("1 MiB"));
    assert!(!p.0.join("home").exists());
}
