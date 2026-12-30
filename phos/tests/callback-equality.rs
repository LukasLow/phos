use crate::cli_project::Project;

const FUNCTIONS: &str = r#"
def first(value Int) -> Int:
    return value

def second(value Int) -> Int:
    return value

type Handler def(Int) -> Int

type Record all:
    data Int
    callback Handler

type Wrapper[Item] all:
    item Item
"#;

fn rejected(project: &Project, source: &str, comparison: &str, path: &str) {
    project.write("app.phos", source);
    for profile in ["dev", "prod"] {
        let output = project.invoke("run", &["app.phos", "-p", profile]);
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{profile}: {comparison}");
        for expected in [comparison, "Funktionswert", path, "Datenfelder"] {
            assert!(
                error.contains(expected),
                "{profile}: {expected:?} fehlt in {error}"
            );
        }
    }
}

#[test]
fn direct_and_contained_functions() {
    let project = Project::new("callback-equality");
    for (comparison, path) in [
        ("first == second", "Funktionswert"),
        ("left != right", "Record.callback"),
        ("left.callback == right.callback", "Handler"),
        (
            "Wrapper(item=first) != Wrapper(item=second)",
            "Wrapper.item",
        ),
        ("[left!take] == [right!take]", "Record.callback"),
        ("same(left, right)", "Record.callback"),
    ] {
        rejected(
            &project,
            &format!(
                r#"{FUNCTIONS}
def same[Item](left Item, right Item) -> Bool:
    return left == right

def main():
    left := Record(data=1, callback=first)
    right := Record(data=1, callback=second)
    print({comparison})
"#
            ),
            comparison,
            path,
        );
    }
}

#[test]
fn imported_recursive_type() {
    let project = Project::new("callback-recursion");
    project.write(
        "model.phos",
        &format!(
            r#"{FUNCTIONS}
type Node all:
    children List[Node]
    entry Wrapper[Record]
"#
        ),
    );
    rejected(
        &project,
        r#"from .model import Node

def compare(left Node, right Node) -> Bool:
    return left != right

def main():
    print(1)
"#,
        "left != right",
        "Node.entry -> Wrapper.item -> Record.callback",
    );
}

#[test]
fn imported_factory_and_function_references() {
    let project = Project::new("callback-factory");
    project.write(
        "model.phos",
        &format!(
            r#"{FUNCTIONS}
def make(callback def(Int) -> Int) -> Record:
    return Record(data=1, callback=callback)
"#
        ),
    );
    for (comparison, path) in [
        ("model:first != model:second", "Funktionswert"),
        ("left == right", "Record.callback"),
    ] {
        rejected(
            &project,
            &format!(
                r#"import .model

def main():
    left := model:make(model:first)
    right := model:make(model:second)
    print({comparison})
"#
            ),
            comparison,
            path,
        );
    }
}

#[test]
fn callbacks_in_variants_and_containers() {
    let project = Project::new("callback-variants");
    for (ty, path) in [
        ("def(Int) -> Int", "Funktionswert"),
        ("Result[Choice, Str]", "Choice.Run.action"),
        ("Map[Str, Wrapper[Handler]]", "Wrapper.item -> Handler"),
        ("Record?", "Record.callback"),
        ("Wrapped", "Wrapped.value -> Record.callback"),
    ] {
        rejected(
            &project,
            &format!(
                r#"{FUNCTIONS}
type Choice one:
    Run(action Handler)
    Skip

type Wrapped Record

def compare(left {ty}, right {ty}) -> Bool:
    return left == right

def main():
    print(1)
"#
            ),
            "left == right",
            path,
        );
    }
}

#[test]
fn data_comparison_and_callback_forwarding() {
    let project = Project::new("callback-data");
    project.write(
        "app.phos",
        &format!(
            r#"{FUNCTIONS}
def apply(callback Handler, value Int) -> Int:
    return callback(value)

def main():
    left := Record(data=1, callback=first)
    right := Record(data=1, callback=second)
    if left.data == right.data and Wrapper(item=1) != Wrapper(item=2):
        print(apply(left.callback, right.data))
"#
        ),
    );
    prints_one(&project);
}

fn prints_one(project: &Project) {
    for profile in ["dev", "prod"] {
        let output = project.invoke("run", &["app.phos", "-p", profile]);
        assert!(output.status.success(), "{profile}: {output:?}");
        assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "1");
    }
}

#[test]
fn callback_alias_return_type() {
    let project = Project::new("callback-alias-return");
    let source = format!(
        r#"{FUNCTIONS}
type Factory def(Int) -> Handler

def compare(left Factory, right Factory) -> Bool:
    return left(1) == right(1)

def main():
    print(1)
"#
    );
    rejected(&project, &source, "left(1) == right(1)", "Handler");
    project.write(
        "factory.phos",
        &format!("{FUNCTIONS}\ntype Factory def(Int) -> Handler\n"),
    );
    rejected(
        &project,
        r#"from .factory import Factory

def compare(left Factory, right Factory) -> Bool:
    return left(1) != right(1)

def main():
    print(1)
"#,
        "left(1) != right(1)",
        "Handler",
    );
    project.write(
        "app.phos",
        &format!(
            r#"{FUNCTIONS}
def compare(left Handler, right Handler) -> Bool:
    return left(1) == right(1)

def main():
    if compare(first, second):
        print(1)
"#
        ),
    );
    prints_one(&project);
}

#[test]
fn generic_equality_uses_all_arguments() {
    let project = Project::new("callback-partial-result");
    let source = r#"
def same[Item](left Item, right Item) -> Bool:
    return left == right

def compare(callback def(Int) -> Int) -> Bool:
    return same(Ok(1), Err(callback))

def main():
    print(1)
"#;
    rejected(&project, source, "same(Ok(1), Err(callback))", "Result");
    project.write(
        "app.phos",
        r#"
def same[Item](left Item, right Item) -> Bool:
    return left == right

def main():
    if not same(Ok(1), Err(2)):
        print(1)
"#,
    );
    prints_one(&project);
}
