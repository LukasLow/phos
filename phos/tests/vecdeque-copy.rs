use super::cli_project::Project;

const RING: &str = r#"
type Ring[Item] all:
    items std:collections:VecDeque[Item]

def!rs empty[Item]() -> Ring[Item]:
    return rs() -> Ring[Item] { Ring { items: std::collections::VecDeque::new() } }

def Ring.push(self!mut, value Item!take):
    self.items.push_back(value!take)

def Ring.pop(self!mut) -> Item?:
    return self.items.pop_front()?

def Ring.make_contiguous(self!mut) -> Slice[Item]!read:
    return self.items.make_contiguous()

def duplicate[Item Clone](value Ring[Item]) -> Ring[Item]:
    return value!copy

def copy_buffer[Item Clone](value std:collections:VecDeque[Item]) -> std:collections:VecDeque[Item]:
    return value!copy
"#;

const HANDLE: &str = r#"
type Handle all:
    id Int

def Handle.__before_free__(self!mut):
    print("drop", self.id)
"#;

fn run(project: &Project, expected: &str) {
    for profile in ["dev", "prod"] {
        let output = project.invoke("run", &["main.phos", "-p", profile]);
        assert!(output.status.success(), "{profile}: {output:?}");
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            expected,
            "{profile}"
        );
    }
}

#[test]
fn copies_imported_ring_independently() {
    let project = Project::new("vecdeque-copy");
    project.write("ring.phos", RING);
    project.write(
        "main.phos",
        r#"import .ring

type Parcel[Value] all:
    contents ring:Ring[Value]

def main():
    original ring:Ring[Int] := ring:empty()
    original.push(7)
    duplicate := original!copy
    duplicate.push(9)
    left := duplicate.pop() || -1
    right := original.pop() || -1
    missing := original.pop() || -1
    extra := duplicate.pop() || -1
    print(left, right, missing, extra)

    words ring:Ring[Str] := ring:empty()
    words.push("first")
    cloned := ring:duplicate(words)
    saved := ring:copy_buffer(words.items)
    cloned.push("second")
    first := words.pop() || "empty"
    second := cloned.pop() || "empty"
    third := cloned.pop() || "empty"
    last := words.pop() || "empty"
    restored := ring:Ring(items=saved!take)
    snapshot := restored.pop() || "empty"
    print(first, second, third, last, snapshot)

    inner ring:Ring[List[Str]] := ring:empty()
    inner.push(["nested"])
    parcel := Parcel(contents=inner!take)
    other := parcel!copy
    list_copy := other.contents.pop() || ["bad"]
    list_original := parcel.contents.pop() || ["bad"]
    print(list_copy, list_original)
"#,
    );
    run(
        &project,
        "7 7 -1 9\nfirst first second empty first\n[\"nested\"] [\"nested\"]\n",
    );
}

#[test]
fn takes_and_borrows_non_clone_elements_and_drops_once() {
    let project = Project::new("vecdeque-take");
    project.write(
        "main.phos",
        &format!(
            r#"{RING}
{HANDLE}
def main():
    owner Ring[Handle] := empty()
    resource := Handle(id=13)
    owner.push(resource!take)
    moved := owner!take
    view := moved.make_contiguous()
    for index in 0..len(view):
        if index in 0..len(view):
            print(view[index].id)
    moved!drop
    print("done")
"#
        ),
    );
    run(&project, "13\ndrop 13\ndone\n");
}

fn reject(project: &Project, source: &str, path: &str, cause: &str) {
    project.write("main.phos", source);
    for profile in ["dev", "prod"] {
        let output = project.invoke("check", &["main.phos", "-p", profile]);
        let err = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success() && err.contains(path) && err.contains(cause),
            "{profile}: {source}\n{err}"
        );
    }
}

#[test]
fn rejects_resources_through_fields_wrappers_and_clone_bounds() {
    let project = Project::new("vecdeque-resources");
    project.write("ring.phos", RING);
    let source = |ty: &str, expr: &str| {
        format!(
            r#"import .ring
{HANDLE}
type Record all:
    handle Handle

def main():
    value ring:Ring[{ty}] := ring:empty()
    copied := {expr}
"#
        )
    };
    let cause = "__before_free__";
    reject(
        &project,
        &source("Handle", "value!copy"),
        "ring:Ring[Handle].items -> std:collections:VecDeque[Item][Element] -> Handle",
        cause,
    );
    reject(
        &project,
        &source("List[Record]", "value!copy"),
        "std:collections:VecDeque[Item][Element] -> List[Record][Element] -> Record.handle -> Handle",
        cause,
    );
    reject(
        &project,
        &source("std:collections:VecDeque[Handle]", "value!copy"),
        "std:collections:VecDeque[Item][Element] -> std:collections:VecDeque[Handle][Element] -> Handle",
        cause,
    );
    reject(
        &project,
        &source("Handle", "value.items!copy"),
        "std:collections:VecDeque[Handle][Element] -> Handle",
        cause,
    );
    reject(
        &project,
        &source("Handle", "ring:copy_buffer(value.items)"),
        "copy_buffer",
        cause,
    );
    reject(
        &project,
        &source("List[Record]", "ring:duplicate(value)"),
        "List[Record][Element] -> Record.handle -> Handle",
        cause,
    );
    reject(
        &project,
        &format!(
            r#"{HANDLE}
type VecDeque[Item] all:
    data Item
    guard Handle

def bad(value VecDeque[Int]) -> VecDeque[Int]:
    return value!copy

def main():
    print(1)
"#
        ),
        "VecDeque[Int].guard -> Handle",
        cause,
    );
}

#[test]
fn requires_element_proof_and_the_exact_std_path() {
    let project = Project::new("vecdeque-proof");
    // Resolve the modules, but leave their opaque types unproven.
    project.write("foreign.phos", "type Marker all\n");
    project.write("other.phos", "type Marker all\n");
    reject(
        &project,
        &format!(
            r#"{RING}
def bad[Entry](value Ring[Entry]) -> Ring[Entry]:
    return value!copy

def main():
    print(1)
"#
        ),
        "Ring[Entry].items -> std:collections:VecDeque[Item][Element] -> Entry",
        "Clone",
    );
    reject(
        &project,
        r#"import .foreign

def bad(value std:collections:VecDeque[foreign:Opaque]):
    copied := value!copy

def main():
    print(1)
"#,
        "std:collections:VecDeque[foreign:Opaque][Element] -> foreign:Opaque",
        "nicht nachgewiesen",
    );
    for ty in [
        "VecDeque[Int]",
        "other:VecDeque[Int]",
        "std:collections:VecDeque",
        "std:collections:VecDeque[Int, Str]",
        "std:collections:VecDeque[foreign:Opaque]",
    ] {
        let source = format!(
            r#"import .foreign
import .other

type Holder all:
    field {ty}

def bad(value Holder) -> Holder:
    return value!copy

def main():
    print(1)
"#
        );
        reject(
            &project,
            &source,
            &format!("Holder.field -> {ty}"),
            "nicht nachgewiesen",
        );
    }
}

#[test]
fn does_not_infer_std_element_from_a_foreign_namesake() {
    let project = Project::new("vecdeque-unify");
    project.write("ring.phos", RING);
    project.write(
        "foreign.phos",
        &format!("{HANDLE}\ntype VecDeque[Item] all:\n    data Item\n    guard Handle\n"),
    );
    reject(
        &project,
        "import .foreign\n\ndef bad(value foreign:VecDeque[Int]):\n    _copied := value!copy\n\ndef main():\n    print(1)\n",
        "foreign:VecDeque[Int].guard -> Handle",
        "__before_free__",
    );
    reject(
        &project,
        r#"import .ring
import .foreign

def bad(value foreign:VecDeque[Int]):
    copied := ring:copy_buffer(value)

def main():
    print(1)
"#,
        "copy_buffer",
        "Typ ist unbekannt",
    );
}

#[test]
fn ordinary_newtypes_derive_clone_only_with_a_proof() {
    let project = Project::new("newtype-deque");
    project.write("main.phos", &format!(r#"{HANDLE}
type Token Int

def Token.__before_free__(self!mut):
    print("token", self.value)

type Buffer std:collections:VecDeque[Handle]
type Number Int
type Values std:collections:VecDeque[Number]

def!rs buffer() -> Buffer:
    return rs() -> Buffer {{ Buffer {{ value: std::collections::VecDeque::from([Handle {{ id: 13 }}]) }} }}

def!rs values() -> Values:
    return rs() -> Values {{ Values {{ value: std::collections::VecDeque::new() }} }}

def main():
    token := Token(5)
    moved := token!take
    moved!drop
    owner := buffer()
    taken := owner!take
    taken!drop
    original := values()
    _copy := original!copy
    print("done")
"#));
    for profile in ["dev", "prod"] {
        let out = project.invoke("emit", &["main.phos", "-p", profile]);
        assert!(out.status.success(), "{out:?}");
        let rust = String::from_utf8(out.stdout).unwrap();
        for (name, clone, copy) in [
            ("Token", false, false),
            ("Buffer", false, false),
            ("Number", true, true),
            ("Values", true, false),
        ] {
            let (before, _) = rust.split_once(&format!("pub struct {name} {{")).unwrap();
            let derive = before.trim_end().lines().last().unwrap();
            assert!(derive.contains("derive("), "{name}: {derive}");
            assert_eq!(derive.contains("Clone"), clone, "{name}: {derive}");
            assert_eq!(derive.contains("Copy"), copy, "{name}: {derive}");
        }
    }
    run(&project, "token 5\ndrop 13\ndone\n");
}

#[test]
fn rust_deque_path_is_type_only_and_checks_element_imports() {
    let project = Project::new("vecdeque-path");
    for ty in [
        "std:collections:LinkedList[Int]",
        "foreign:collections:VecDeque[Int]",
        "std.collections:VecDeque[Int]",
        "std:collections.VecDeque[Int]",
        "std.collections.VecDeque[Int]",
        "std:collections:VecDeque:Extra[Int]",
    ] {
        reject(
            &project,
            &format!("type Holder all:\n    field {ty}\n\ndef main():\n    print(1)\n"),
            "Zu viele Pfadsegmente",
            "lokalen Importnamen",
        );
    }
    reject(
        &project,
        "def inspect(value std:collections:VecDeque[List[foreign:Opaque]]):\n    print(1)\n\ndef main():\n    print(1)\n",
        "Kein Modul `foreign`",
        "importiert",
    );
    reject(
        &project,
        "def main():\n    match 1:\n        std:collections:VecDeque: print(1)\n",
        "Varianten werden mit einem Punkt ausgewählt",
        "modul:Typ.Variante",
    );
    reject(
        &project,
        "def main():\n    std:collections:VecDeque()\n",
        "Zeilenumbruch nach der Anweisung",
        "Nur eine Anweisung pro Zeile",
    );
}

// Source syntax rejects these paths before ownership. Exercise the original
// semantic boundary independently, including types supplied through an API.
#[test]
fn foreign_three_segment_types_have_no_deque_proof() {
    use phos::ast::{Item, TypeExpr};
    use phos::codegen::ModuleApi;
    use std::collections::HashMap;

    fn parse(source: &str) -> phos::ast::Program {
        let tokens = phos::lexer::lex(source, "main.phos").unwrap();
        phos::parser::parse(tokens, "main.phos").unwrap()
    }

    fn set_path(ty: &mut TypeExpr, foreign: &str) {
        let TypeExpr::Named { path, .. } = ty else {
            panic!("expected named type")
        };
        *path = foreign.split(':').map(str::to_owned).collect();
    }

    let ring = ModuleApi::from_program(&parse(RING));
    let imports = HashMap::from([("ring".to_owned(), ring)]);
    for foreign in ["std:collections:LinkedList", "foreign:collections:VecDeque"] {
        let mut program = parse(
            r#"
type Holder all:
    field std:collections:VecDeque[Int]

def bad(value Holder):
    _copied := value!copy
"#,
        );
        let Item::TypeAll(holder) = &mut program.items[0] else {
            panic!("missing Holder")
        };
        set_path(&mut holder.fields[0].ty, foreign);
        let err =
            phos::ownership::check_program(&program, "main.phos", &HashMap::new()).unwrap_err();
        assert!(
            err.message
                .contains(&format!("Holder.field -> {foreign}[Int]"))
                && err.message.contains("nicht nachgewiesen"),
            "{err}"
        );

        let mut call = parse(
            r#"import .ring

def bad(value std:collections:VecDeque[Int]):
    _copied := ring:copy_buffer(value)
"#,
        );
        let Item::Fn(function) = &mut call.items[0] else {
            panic!("missing function")
        };
        set_path(function.params[0].ty.as_mut().unwrap(), foreign);
        let err = phos::ownership::check_program(&call, "main.phos", &imports).unwrap_err();
        assert!(
            err.message.contains("copy_buffer") && err.message.contains("Typ ist unbekannt"),
            "{err}"
        );
    }
}
