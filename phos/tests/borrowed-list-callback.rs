use crate::cli_project::Project;

#[test]
fn borrowed_list_callback() {
    let project = Project::new("borrowed-list-callback");
    let source = r#"
def apply[Item, Output](value Item, callback def(Item) -> Output) -> Output:
    return callback(value)

def size(value List[Int]!read) -> Int:
    return len(value)

def main():
    print(apply([1, 2], size))
"#;
    for profile in ["dev", "prod"] {
        project.write(
            "app.phos",
            &source.replace("apply([1, 2], size)", "size([1, 2])"),
        );
        let direct = project.invoke("run", &["app.phos", "-p", profile]);
        assert!(direct.status.success(), "{profile}: {direct:?}");
        assert_eq!(String::from_utf8_lossy(&direct.stdout).trim(), "2");

        project.write("app.phos", source);
        let output = project.invoke("run", &["app.phos", "-p", profile]);
        assert!(output.status.success(), "{profile}: {output:?}");
        assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "2");
    }
}

#[test]
fn borrowed_list_callback_shapes_and_forwarding() {
    let project = Project::new("borrowed-list-callback-shapes");
    project.write(
        "helper.phos",
        r#"
def size(value List[Int]!read) -> Int:
    return len(value)
"#,
    );
    let source = r#"
import .helper

def apply[Item, Output](value Item, callback def(Item) -> Output) -> Output:
    return callback(value)

type Handler def(List[Int]) -> Int

def direct(value List[Int]!read, callback def(List[Int]) -> Int) -> Int:
    return callback(value)

def via_alias(value List[Int]!read, callback Handler) -> Int:
    return callback(value)

def forward[Item, Output](value Item, callback def(Item) -> Output) -> Output:
    return apply(value, callback)

def size_generic[Element](value List[Element]!read) -> Int:
    return len(value)

def slice_size(value Slice[Int]) -> Int:
    return len(value)

def map[Item, Output](items Slice[Item], callback def(Item) -> Output) -> List[Output]:
    result List[Output] := []
    for item in items:
        result.append(callback(item))
    return result

def fold[Item, Accumulator](items Slice[Item], seed Accumulator!take, callback def(Accumulator, Item) -> Accumulator) -> Accumulator:
    accumulator := seed!take
    for item in items:
        accumulator = callback(accumulator, item)
    return accumulator

def append_item(accumulator List[Int]!read, item Int!read) -> List[Int]:
    result List[Int] := []
    for element in accumulator:
        result.append(element)
    result.append(item)
    return result

def scalar(value Int!read) -> Int:
    return value * 2

def main():
    empty List[Int] := []
    nested List[List[Int]] := [[1, 2], [], [3]]
    seed List[Int] := []
    print(apply(empty, helper:size))
    print(forward([1, 2], helper:size))
    print(map(nested, size_generic))
    print(map(nested, slice_size))
    print(fold([1, 2], seed!take, append_item))
    print(apply(3, scalar))
    print(len(nested))
    print(direct([1, 2], helper:size))
    print(via_alias([1, 2], helper:size))
"#;
    for profile in ["dev", "prod"] {
        project.write("app.phos", source);
        let output = project.invoke("run", &["app.phos", "-p", profile]);
        assert!(output.status.success(), "{profile}: {output:?}");
        assert_eq!(
            String::from_utf8_lossy(&output.stdout).trim(),
            "0\n2\n[2, 0, 1]\n[2, 0, 1]\n[1, 2]\n6\n3\n2\n2"
        );
    }
}

#[test]
fn borrowed_list_callback_rejects_incompatible_signatures() {
    let project = Project::new("borrowed-list-callback-errors");
    let apply = r#"
def apply[Item](value Item, callback def(Item) -> Int) -> Int:
    return callback(value)
"#;
    let cases = [
        (
            "wrong element",
            "def callback(value List[Str]!read) -> Int:\n    return len(value)\n",
            "[1, 2]",
        ),
        (
            "wrong return",
            "def callback(value List[Int]!read) -> Bool:\n    return len(value) > 0\n",
            "[1, 2]",
        ),
        (
            "owned",
            "def callback(value List[Int]!take) -> Int:\n    return len(value)\n",
            "[1, 2]",
        ),
        (
            "mutable",
            "def callback(value List[Int]!mut) -> Int:\n    return len(value)\n",
            "[1, 2]",
        ),
        (
            "escaping borrowed result",
            "def callback(value List[List[Int]]!read) -> List[Int]!read:\n    return value[0]\n",
            "[[1, 2]]",
        ),
        (
            "unannotated scalar",
            "def callback(value Int) -> Int:\n    return value\n",
            "1",
        ),
    ];
    for profile in ["dev", "prod"] {
        for (name, callback, input) in cases {
            project.write(
                "app.phos",
                &format!("{apply}{callback}def main():\n    print(apply({input}, callback))\n"),
            );
            let output = project.invoke("run", &["app.phos", "-p", profile]);
            assert!(!output.status.success(), "{profile}/{name}: {output:?}");
            assert!(output.stdout.is_empty(), "{profile}/{name}: {output:?}");
            assert!(!output.stderr.is_empty(), "{profile}/{name}: {output:?}");
        }
    }
}
