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

#[test]
fn toolchain_displays_only_the_declared_version_without_side_effects() {
    let p = Project::new("toolchain-version");
    let store = p.0.join("versions");
    p.write("a/phos.toml", &manifest(BASE));
    p.write("a/sub/main.phos", "def main():\n    print(1)\n");
    p.write("b/phos.toml", &manifest(OTHER));
    p.write("b/main.phos", "def main():\n    print(2)\n");
    let before = success(command(&p, &["--version"], Some(&store)));
    // Neither a matching nor a different declared version is a compiler path.
    assert_eq!(
        success(command(
            &p,
            &["toolchain", "version", "a/sub/main.phos"],
            Some(&store)
        )),
        format!("{BASE}\n")
    );
    assert_eq!(
        success(command(
            &p,
            &["toolchain", "version", "b/main.phos"],
            Some(&store)
        )),
        format!("{OTHER}\n")
    );
    assert_eq!(
        success(command(&p, &["toolchain", "version", "a"], None)),
        format!("{BASE}\n")
    );
    assert_eq!(success(command(&p, &["--version"], None)), before);
    assert_eq!(
        fs::read_to_string(p.0.join("a/phos.toml")).unwrap(),
        manifest(BASE)
    );
    assert_eq!(
        fs::read_to_string(p.0.join("b/phos.toml")).unwrap(),
        manifest(OTHER)
    );
    // The obsolete environment setting has no effect, even if not a directory.
    assert_eq!(
        success(command(
            &p,
            &["toolchain", "version", "b"],
            Some(Path::new("invalid/../versions"))
        )),
        format!("{OTHER}\n")
    );
    assert!(!store.exists());
    assert!(!p.0.join("home").exists());
}

#[test]
fn toolchain_hint_is_optional_and_does_not_change_builds() {
    let p = Project::new("toolchain-compatible");
    p.write("main.phos", "def main():\n    print(7)\n");
    let unpinned = failure(command(&p, &["toolchain", "version"], None));
    assert!(unpinned.contains("[package].phos"));
    assert!(!p.0.join("home").exists());
    assert_eq!(success(command(&p, &["run", "main.phos"], None)), "7\n");
    p.write("phos.toml", &manifest(OTHER));
    assert_eq!(
        success(command(&p, &["toolchain", "version"], None)),
        format!("{OTHER}\n")
    );
    // An ordinary run keeps the running compiler even with a different hint.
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
            &["toolchain", "version", "nested/main.phos"],
            Some(&store),
        ));
        assert!(
            error.contains("nested") && error.contains("phos.toml"),
            "{body}: {error}"
        );
        assert_eq!(fs::read_to_string(&nested).unwrap(), body);
    }
    p.write("nested/phos.toml", &manifest(OTHER));
    assert_eq!(
        success(command(&p, &["toolchain", "version", "nested"], None)),
        format!("{OTHER}\n")
    );
    p.write(
        "nested/phos.toml",
        &format!("{}[deps]\nphos={{ path = '../unused' }}\n", manifest(BASE)),
    );
    assert!(
        command(&p, &["toolchain", "version", "nested"], Some(&store))
            .status
            .success()
    );
    assert!(!store.exists());
    assert!(!p.0.join("home").exists());
}

#[cfg(unix)]
#[test]
fn toolchain_rejects_a_linked_nearest_manifest() {
    use std::os::unix::fs::symlink;
    let p = Project::new("toolchain-no-links");
    p.write("phos.toml", &manifest(BASE));
    p.write("nested/main.phos", "def main():\n    print(1)\n");
    symlink(p.0.join("absent.toml"), p.0.join("nested/phos.toml")).unwrap();
    let error = failure(command(
        &p,
        &["toolchain", "version", "nested/main.phos"],
        None,
    ));
    assert!(error.contains("nested") && error.contains("kein Symlink"));
    assert!(!p.0.join("home").exists());
}

#[test]
fn toolchain_help_and_size_limit() {
    let p = Project::new("toolchain-help");
    let help = success(command(&p, &["toolchain", "version", "--help"], None));
    assert!(help.contains("deklarierte Basisversion") && help.contains("phos --version"));
    assert!(!help.contains("PHOS_VERSIONS"));
    assert_eq!(
        success(command(&p, &["skill", "toolchain", "version"], None)),
        help
    );
    assert!(success(command(&p, &["--help"], None)).contains("phos toolchain version"));
    assert!(
        success(command(&p, &["toolchain", "--help"], None)).contains("phos toolchain version")
    );
    assert!(
        success(command(&p, &["skill", "--list"], None))
            .lines()
            .any(|line| line == "toolchain version")
    );
    let obsolete = failure(command(&p, &["toolchain", "resolve"], None));
    assert!(obsolete.contains("toolchain version"));
    let invalid = failure(command(&p, &["toolchain", "version", "--unknown"], None));
    assert!(invalid.contains("toolchain version"));
    p.write("phos.toml", &"#".repeat((1 << 20) + 1));
    assert!(failure(command(&p, &["toolchain", "version"], None)).contains("1 MiB"));
    assert!(!p.0.join("home").exists());
}
