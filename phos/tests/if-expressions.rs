use super::cli_project::Project;
use std::process::Command;

const PROGRAM: &str = r#"def probe(number Int) -> Int:
    print(number)
    return number

def choose(flag Bool) -> Int:
    value := if flag:
                 probe(1)
             elseif probe(2) == 2:
                 local := 3
                 local
             else:
                 probe(4)
    return value

def main():
    print(choose(true))
    print(choose(false))
    relative := if false:
        probe(5)
    elseif true:
        6
    else:
        probe(7)
    print(relative)
    matched := match relative:
                   6: 8
                   _: 9
    print(matched)
    nested := if true:
        match matched:
            8:
                if false:
                    probe(14)
                else:
                    15
            _: 16
    else:
        probe(17)
    print(nested)
    fallback := if false:
        probe(18)
    elseif false:
        probe(19)
    else:
        20
    print(fallback)
    if false:
        probe(10)
    elseif true:
        print(11)
    elseif probe(12) == 12:
        probe(13)
"#;

#[test]
fn if_expressions_and_statements_are_lazy_in_dev_and_prod() {
    let project = Project::new("if-expressions");
    project.write(
        "phos.toml",
        "name = \"conditionals\"\n[prod.app]\nmain = \"./main.phos\"\n",
    );
    project.write("main.phos", PROGRAM);

    let expected = b"1\n1\n2\n3\n6\n8\n15\n20\n11\n";
    let dev = project.invoke("run", &["main.phos", "-p", "dev"]);
    assert!(dev.status.success(), "{dev:?}");
    assert_eq!(dev.stdout, expected);

    let build = project.invoke("prod", &["app"]);
    assert!(build.status.success(), "{build:?}");
    let prod = Command::new(project.0.join(".dist/app")).output().unwrap();
    assert!(prod.status.success(), "{prod:?}");
    assert_eq!(prod.stdout, expected);
}

#[test]
fn if_expressions_report_missing_else_and_mismatched_results() {
    for (source, diagnostic) in [
        (
            "    value := if true:\n        1\n",
            "benötigt einen `else:`-Zweig",
        ),
        (
            "    value := if true:\n        1\n    elseif false:\n        \"text\"\n    else:\n        2\n",
            "Unterschiedliche Ergebnistypen",
        ),
        (
            "    if false:\n        print(1)\n    elif true:\n        print(2)\n",
            "kein `elif`",
        ),
    ] {
        let project = Project::new("if-diagnostic");
        project.write("phos.toml", "name = \"conditionals\"\n");
        project.write("main.phos", &format!("def main():\n{source}"));
        let out = project.invoke("build", &["main.phos"]);
        assert!(!out.status.success(), "{out:?}");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains(diagnostic), "{stderr}");
    }
}
