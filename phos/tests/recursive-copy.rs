use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use super::cli_project::Project;

const HANDLE: &str = r#"
type Handle all:
    id Int

def Handle.__before_free__(self!mut):
    print(self.id)
"#;

fn check(project: &Project, source: &str, rejected_path: Option<&str>) {
    check_profile(project, source, rejected_path, "dev");
}

// Bound the compiler process itself so a non-converging summary cannot hang the suite.
fn check_profile(project: &Project, source: &str, rejected_path: Option<&str>, profile: &str) {
    project.write("main.phos", source);
    let mut child = Command::new(env!("CARGO_BIN_EXE_phos"))
        .current_dir(&project.0)
        .env("PHOS_HOME", &project.0)
        .args(["check", "main.phos", "-p", profile])
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let start = Instant::now();
    while child.try_wait().unwrap().is_none() {
        if start.elapsed() > Duration::from_secs(10) {
            let _ = child.kill();
            child.wait().unwrap();
            panic!("recursive copyability check timed out:\n{source}");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let output = child.wait_with_output().unwrap();
    let err = String::from_utf8_lossy(&output.stderr);
    match rejected_path {
        None => assert!(output.status.success(), "{source}\n{err}"),
        Some(path) => {
            assert!(!output.status.success(), "{source}");
            assert!(err.contains(&format!("Pfad `{path}`")), "{source}\n{err}");
            assert!(
                err.contains("`Handle` definiert `__before_free__`"),
                "{err}"
            );
        }
    }
}

#[test]
fn recursive_containers_keep_the_shortest_resource_path() {
    let project = Project::new("recursive-containers");
    project.write(
        "deque.phos",
        "type Deque[Item] all:\n    items std:collections:VecDeque[Item]\n",
    );
    for container in ["std:collections:VecDeque", "List", "deque:Deque"] {
        for (element, branch, copied, prefix) in [
            ("Node", "", "Node", ""),
            (
                "Branch",
                "type Branch all:\n    root Node\n",
                "Branch",
                "Branch.root -> ",
            ),
        ] {
            let children = format!("children {container}[{element}]");
            let copy =
                format!("def duplicate(value {copied}) -> {copied}:\n    return value!copy\n");
            let program = |fields: &str, function: &str| {
                format!(
                    r#"import .deque
{HANDLE}
type Node all:
    {fields}

{branch}
{function}
def main():
    print(1)
"#
                )
            };
            check(&project, &program(&children, &copy), None);
            for fields in [
                format!("{children}\n    handle Handle"),
                format!("handle Handle\n    {children}"),
            ] {
                check(&project, &program(&fields, ""), None);
                check(
                    &project,
                    &program(&fields, &copy),
                    Some(&format!("{prefix}Node.handle -> Handle")),
                );
            }
        }
    }
}

#[test]
fn recursive_generic_arguments_converge() {
    let project = Project::new("recursive-generics");
    check(
        &project,
        r#"
type Node[Left, Right] all:
    children std:collections:VecDeque[Node[Right, Left]]
    first Left
    second Right

def duplicate(value Node[Int, Str]) -> Node[Int, Str]:
    return value!copy

def main():
    print(1)
"#,
        None,
    );
}

#[test]
fn concrete_arguments_can_give_a_shorter_resource_path() {
    let project = Project::new("recursive-arguments");
    let node = format!(
        r#"{HANDLE}
type Node[Item] all:
    children std:collections:VecDeque[Node[Handle]]
    payload Item
"#
    );
    for profile in ["dev", "prod"] {
        check_profile(
            &project,
            &format!("{node}\ndef main():\n    print(1)\n"),
            None,
            profile,
        );
        for (arg, path) in [
            (
                "Int",
                "Node[Int].children -> std:collections:VecDeque[Node[Handle]][Element] -> Node[Handle].payload -> Handle",
            ),
            ("Handle", "Node[Handle].payload -> Handle"),
        ] {
            check_profile(
                &project,
                &format!(
                    r#"{node}
def duplicate(value Node[{arg}]) -> Node[{arg}]:
    return value!copy

def main():
    print(1)
"#
                ),
                Some(path),
                profile,
            );
        }
    }
}

#[test]
fn wrapped_recursive_arguments_keep_the_shortest_resource_path() {
    let project = Project::new("wrapped-recursive-arguments");
    for profile in ["dev", "prod"] {
        for (arg, inner) in [
            ("Handle", "Node[Handle].payload -> Handle"),
            ("Int", "Node[Int].backup -> List[Handle][Element] -> Handle"),
        ] {
            let types = format!(
                r#"{HANDLE}
type Node[Item] all:
    children std:collections:VecDeque[Node[Item]]
    backup List[Handle]
    payload Item

type Envelope all:
    node Node[{arg}]
"#
            );
            check_profile(
                &project,
                &format!("{types}\ndef main():\n    print(1)\n"),
                None,
                profile,
            );
            for (ty, prefix) in [
                (format!("Node[{arg}]"), ""),
                ("Envelope".to_owned(), "Envelope.node -> "),
            ] {
                check_profile(
                    &project,
                    &format!(
                        r#"{types}
def duplicate(value {ty}) -> {ty}:
    return value!copy

def main():
    print(1)
"#
                    ),
                    Some(&format!("{prefix}{inner}")),
                    profile,
                );
            }
        }
    }
}
