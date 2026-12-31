use super::cli_project::Project;
use std::fs;

fn outside(tag: &str) -> Project {
    let p = Project::new(tag);
    fs::remove_file(p.0.join("phos.toml")).unwrap();
    p
}

#[test]
fn init_project_runs() {
    let p = outside("starter");
    let out = p.invoke("init", &["meinproj"]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        fs::read_to_string(p.0.join("meinproj/phos.toml")).unwrap(),
        "name = \"meinproj\"\n\n[prod.meinproj]\nmain = \"./main.phos\"\n"
    );
    assert_eq!(
        fs::read_to_string(p.0.join("meinproj/.gitignore")).unwrap(),
        ".dist/\n"
    );
    let out = p.invoke("run", &["./meinproj/main.phos"]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, b"Hello World\n");
}

#[test]
fn init_here_preserves_files() {
    let p = outside("here");
    p.write(".gitignore", "custom\n");
    p.write("main.phos", "mine");
    assert!(!p.invoke("init", &["."]).status.success());
    assert!(!p.0.join("phos.toml").exists());
    assert_eq!(fs::read(p.0.join("main.phos")).unwrap(), b"mine");
    fs::remove_file(p.0.join("main.phos")).unwrap();
    assert!(p.invoke("init", &["."]).status.success());
    let name = p.0.file_name().unwrap().to_str().unwrap();
    let manifest = fs::read_to_string(p.0.join("phos.toml")).unwrap();
    assert!(manifest.contains(&format!("[prod.{name}]")));
    assert_eq!(fs::read(p.0.join(".gitignore")).unwrap(), b"custom\n");
    fs::remove_file(p.0.join("main.phos")).unwrap();
    assert!(!p.invoke("init", &["."]).status.success());
    assert!(!p.0.join("main.phos").exists());
    assert_eq!(fs::read_to_string(p.0.join("phos.toml")).unwrap(), manifest);
}

#[test]
fn offline_skill_includes_language_topics_and_registered_commands() {
    let p = outside("manual");
    for (topic, page) in [
        (
            &["types"][..],
            include_str!("../src/cli/args/skill/static/types/index.md"),
        ),
        (
            &["types", "all"][..],
            include_str!("../src/cli/args/skill/static/types/all.md"),
        ),
    ] {
        let out = p.invoke("skill", topic);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(out.stdout, page.as_bytes());
    }
    let list = p.invoke("skill", &["--list"]);
    assert!(list.status.success(), "{list:?}");
    let list = String::from_utf8(list.stdout).unwrap();
    for command in [
        "mod get",
        "api docs",
        "api diff",
        "api search",
        "editor vscode",
        "build",
    ] {
        assert!(list.lines().any(|topic| topic == command), "{list}");
        let args: Vec<_> = command.split_whitespace().collect();
        let doc = p.invoke("skill", &args);
        let help = p.invoke(command, &["--help"]);
        assert!(
            doc.status.success() && help.status.success(),
            "{doc:?} {help:?}"
        );
        assert!(!doc.stdout.is_empty());
        assert_eq!(doc.stdout, help.stdout);
    }
    assert!(!p.0.join("cache").exists());
}

#[test]
fn invalid_arguments_and_paths() {
    let p = outside("badargs");
    p.write("secret.md", "private");
    for topic in [
        "",
        "unknown",
        "../secret.md",
        "secret.md",
        "types/all",
        "/etc/passwd",
        "--install",
    ] {
        let out = p.invoke("skill", &[topic]);
        assert!(!out.status.success() && out.stdout.is_empty(), "{out:?}");
        assert!(String::from_utf8_lossy(&out.stderr).contains("phos skill"));
    }
    for (cmd, args) in [
        ("skill", vec!["types", "--list"]),
        ("init", vec![]),
        ("init", vec!["a", "b"]),
        ("init", vec!["bad]"]),
        ("init", vec!["--prod"]),
    ] {
        let out = p.invoke(cmd, &args);
        assert!(!out.status.success() && !out.stderr.is_empty(), "{out:?}");
    }
    let usage = p.invoke("unknown", &[]);
    assert!(String::from_utf8_lossy(&usage.stderr).contains("phos skill"));
}

#[test]
fn skill_guide_and_all_topics_work_offline() {
    let p = outside("guide");
    let guide = p.invoke("skill", &[]);
    assert!(guide.status.success(), "{guide:?}");
    let guide = String::from_utf8(guide.stdout).unwrap();
    for phrase in [
        "phos init",
        "phos api docs",
        "phos mod list",
        "phos skill --list",
    ] {
        assert!(guide.contains(phrase), "missing {phrase}");
    }
    let list = p.invoke("skill", &["--list"]);
    let list = String::from_utf8(list.stdout).unwrap();
    let mut seen = std::collections::BTreeSet::new();
    for topic in list.lines() {
        assert!(seen.insert(topic), "duplicate {topic}");
        let args: Vec<_> = topic.split_whitespace().collect();
        let out = p.invoke("skill", &args);
        assert!(
            out.status.success() && !out.stdout.is_empty(),
            "{topic}: {out:?}"
        );
        let text = String::from_utf8(out.stdout).unwrap();
        for old in [
            "main.hl",
            "__init__.hl",
            "module.phos",
            "phos docs ",
            "phos find ",
        ] {
            assert!(!text.contains(old), "{topic}: {old}");
        }
    }
    assert!(seen.contains("api contracts"));
    let contracts = p.invoke("skill", &["api", "contracts"]);
    assert_eq!(contracts.stdout, p.invoke("skill", &["contracts"]).stdout);
    assert!(!p.0.join("cache").exists());
}

#[test]
fn contracts_example_has_only_two_runnable_tests() {
    let p = Project::new("contracts-guide");
    let skill = p.invoke("skill", &["api", "contracts"]);
    assert!(skill.status.success(), "{skill:?}");
    let text = String::from_utf8(skill.stdout).unwrap();
    let source = text
        .split_once("```phos\n")
        .unwrap()
        .1
        .split_once("```")
        .unwrap()
        .0;
    assert!(source.contains("docs:") && source.contains("example:"));
    p.write("main.phos", source);
    let list = p.invoke("test", &["--list", "main.phos"]);
    assert!(list.status.success(), "{list:?}");
    assert_eq!(String::from_utf8(list.stdout).unwrap().lines().count(), 2);
    let docs = p.invoke("api docs", &[".main:double"]);
    assert!(docs.status.success(), "{docs:?}");
    assert!(
        String::from_utf8(docs.stdout)
            .unwrap()
            .contains("Verdoppelt")
    );
}
