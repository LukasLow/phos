use super::cli_project::Project;
use std::fs;

const EXPECTED: &str = "phos feedback

Feedback ist willkommen!

Compiler, CLI und Werkzeuge:
  https://github.com/LukasLow/phos/issues

Bibliotheken:
  https://github.com/LukasLow/phos_libs/issues

Erstelle gerne ein Issue mit deiner Frage, Fehlermeldung oder Idee.
Sicherheitsprobleme bitte privat melden.\n";

#[test]
fn feedback_works_offline_without_project_or_stdlib() {
    let p = Project::new("feedback-outside");
    fs::remove_file(p.0.join("phos.toml")).unwrap();
    let out = p.invoke_with_lib("feedback", &[]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, EXPECTED.as_bytes());
    assert!(out.stderr.is_empty(), "{out:?}");
    assert_eq!(fs::read_dir(&p.0).unwrap().count(), 0);
}

#[test]
fn feedback_is_discoverable_and_rejects_extra_arguments() {
    let p = Project::new("feedback-help");
    let out = p.invoke("feedback", &[]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, EXPECTED.as_bytes());
    assert!(out.stderr.is_empty(), "{out:?}");
    for flag in ["-h", "--help"] {
        let help = p.invoke(flag, &[]);
        assert!(help.status.success(), "{help:?}");
        let text = String::from_utf8(help.stdout).unwrap();
        assert!(text.lines().any(|line| line.trim() == "phos feedback"));
        let help = p.invoke("feedback", &[flag]);
        assert!(help.status.success(), "{help:?}");
        assert_eq!(help.stdout, EXPECTED.as_bytes());
        assert!(help.stderr.is_empty(), "{help:?}");
    }
    let list = p.invoke("skill", &["--list"]);
    assert!(list.status.success(), "{list:?}");
    assert!(
        String::from_utf8(list.stdout)
            .unwrap()
            .lines()
            .any(|line| line == "feedback")
    );
    let skill = p.invoke("skill", &["feedback"]);
    assert!(skill.status.success(), "{skill:?}");
    assert_eq!(skill.stdout, EXPECTED.as_bytes());
    let invalid = p.invoke("feedback", &["unexpected"]);
    assert!(!invalid.status.success(), "{invalid:?}");
    assert!(invalid.stdout.is_empty(), "{invalid:?}");
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("phos feedback"));
    assert_eq!(fs::read_dir(&p.0).unwrap().count(), 1);
}
