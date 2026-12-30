use crate::cli_project::Project;
#[cfg(unix)]
use std::{fs, process::Command};

#[test]
#[cfg(unix)]
fn editor_installs_embedded_vsix_and_cleans_up() {
    use std::os::unix::fs::PermissionsExt;
    let project = Project::new("editor");
    project.write(
        "code",
        r#"#!/bin/sh
test "$#" = 2 && test "$1" = --install-extension || exit 5
echo "$2" > path
/bin/cp "$2" archive
exit "$STATUS"
"#,
    );
    fs::set_permissions(project.0.join("code"), fs::Permissions::from_mode(0o755)).unwrap();
    for status in ["0", "7"] {
        let out = Command::new(env!("CARGO_BIN_EXE_phos"))
            .current_dir(&project.0)
            .args(["editor", "vscode"])
            .env("PATH", &project.0)
            .env("STATUS", status)
            .output()
            .unwrap();
        assert_eq!(out.status.success(), status == "0", "{out:?}");
        let bytes = fs::read(project.0.join("archive")).unwrap();
        assert!(bytes.starts_with(b"PK\x03\x04"));
        let text = String::from_utf8_lossy(&bytes);
        assert!(
            text.contains("extension/package.json")
                && text.contains("extension/icons/phos-pulsar.svg")
                && text.contains("extension/syntaxes/phos.tmLanguage.json")
                && text.matches("source.phos").count() == 2
                && text.contains("phos.lock")
        );
        assert!(
            !std::path::Path::new(fs::read_to_string(project.0.join("path")).unwrap().trim())
                .exists()
        );
    }
    assert!(!project.invoke("editor", &["unknown"]).status.success());
}

#[test]
fn editor_command_is_documented_and_offline() {
    let project = Project::new("editor-help");
    let help = project.invoke("editor", &["vscode", "--help"]);
    let skill = project.invoke("skill", &["editor", "vscode"]);
    assert!(help.status.success() && skill.status.success());
    assert_eq!(help.stdout, skill.stdout);
    assert!(String::from_utf8_lossy(&help.stdout).contains("phos editor vscode"));
    assert!(
        !project
            .invoke("editor", &["vscode", "extra"])
            .status
            .success()
    );
    assert!(!project.invoke("update", &[]).status.success());
}
