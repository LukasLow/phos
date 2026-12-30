use crate::cli_project::Project;
use std::process::Command;

#[test]
fn version_matches_package() {
    let project = Project::new("version");
    let mut expected = format!("phos {}", env!("CARGO_PKG_VERSION"));
    if env!("PHOS_DEV_BUILD") == "true" {
        expected.push_str("-WIP");
    }
    let rev = env!("PHOS_BUILD_REVISION");
    if rev.is_empty() {
        expected.push_str(&format!("+src.{}", env!("PHOS_SOURCE_ID")));
    } else {
        assert!(matches!(rev.len(), 40 | 64));
        assert!(rev.bytes().all(|c| c.is_ascii_hexdigit()));
        expected.push_str(&format!("+git.{}", &rev[..12]));
    }
    for flag in ["--version", "-V"] {
        let output = project.invoke(flag, &[]);
        assert!(output.status.success());
        assert_eq!(
            String::from_utf8(output.stdout).unwrap(),
            format!("{expected}\n")
        );
    }
}

#[cfg(unix)]
#[test]
fn cache_default_ignores_project_markers_and_accepts_explicit_home() {
    let project = Project::new("cache-default");
    project.write("flake.nix", "");
    project.write(".dotfiles/.phos/cache/marker", "unused");
    let home = project.0.join("home");
    let default = home.join(".phos");
    let custom = project.0.join("custom-home");
    for (setting, expected) in [
        (None, &default),
        (Some(""), &default),
        (custom.to_str(), &custom),
    ] {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_phos"));
        cmd.current_dir(&project.0)
            .env_remove("PHOS_HOME")
            .env("HOME", &home);
        if let Some(value) = setting {
            cmd.env("PHOS_HOME", value);
        }
        let output = cmd.args(["cache", "info"]).output().unwrap();
        assert!(output.status.success(), "{output:?}");
        let report = String::from_utf8(output.stdout).unwrap();
        assert!(
            report.contains(expected.join("cache").to_str().unwrap()),
            "{report}"
        );
        assert!(!expected.exists());
    }
}

#[test]
fn runtime_is_independent_of_the_working_directory() {
    let p = Project::new("embedded-runtime");
    p.write("main.phos", "def main():\n    print(42)\n");
    p.write("stdlib/phos_runtime.rs", "invalid");
    p.write("runtime.rs", "invalid");
    let out = Command::new(env!("CARGO_BIN_EXE_phos"))
        .current_dir(&p.0)
        .env_remove("PHOS_STDLIB")
        .env("PHOS_HOME", &p.0)
        .args(["run", "main.phos"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, b"42\n");
}
