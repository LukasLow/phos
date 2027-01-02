use crate::{cli_project::Project, fixture_root};

fn both(project: &Project, expected: &str) {
    for profile in ["dev", "prod"] {
        let out = project.invoke("run", &["./main.phos", "-p", profile]);
        assert!(
            out.status.success(),
            "{profile}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(String::from_utf8(out.stdout).unwrap(), expected);
    }
}
fn rejects(project: &Project, expected: &str) {
    let out = project.invoke("check", &["./main.phos"]);
    let text = String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success() && text.contains(expected) && !text.contains("panicked"),
        "{text}"
    );
}
#[test]
fn inferred_and_declared_methods_across_modules() {
    let p = Project::new("structural");
    for file in ["main.phos", "relay.phos", "format.phos"] {
        p.write(
            file,
            &std::fs::read_to_string(fixture_root().join("examples/generics").join(file)).unwrap(),
        );
    }
    both(&p, "\"Lukas\"\n42\nLukas\n");
    let source = std::fs::read_to_string(p.0.join("format.phos")).unwrap();
    assert!(p.invoke("check", &["./main.phos"]).status.success());
    p.write(
        "format.phos",
        &source.replace("value.to_json()", "value.missing()"),
    );
    rejects(&p, "missing");
    p.write("format.phos", &source);
    both(&p, "\"Lukas\"\n42\nLukas\n");
}
#[test]
fn wrong_type_and_wrong_return_fail_at_use() {
    let p = Project::new("structural-fail");
    let source = r#"type User all:
    age Int

def User.encode(self) -> Int:
    return self.age

def respond[Item](value Item) -> Str:
    return value.encode()

def main():
    print(respond(User(42)))
"#;
    p.write("main.phos", source);
    rejects(&p, "E0308");
    p.write(
        "main.phos",
        &source.replace("respond(User(42))", "respond(42)"),
    );
    rejects(&p, "encode");
}
#[test]
fn imported_contract_requires_even_unused_methods() {
    let p = Project::new("contract-import");
    p.write(
        "traits.phos",
        "contract Printable:\n    has:\n        display(self) -> Str\n",
    );
    let source = r#"from .traits import Printable as Named
def keep[Value Named & Clone](value Value) -> Int:
    return 1

def main():
    print(keep(42))
"#;
    p.write("main.phos", source);
    rejects(&p, "display");
    p.write("main.phos", &source.replace("Named & Clone", "Unknown"));
    rejects(&p, "Unknown");
}
#[test]
fn mutable_contract_and_inferred_argument() {
    let p = Project::new("contract-mut");
    let source = r#"contract Counter:
    has:
        bump(self!mut, amount Int)

type Count all:
    value Int

def Count.bump(self!mut, amount Int):
    self.value += amount

def advance[Item Counter](data Item!mut):
    data.bump(3)

def main():
    data := Count(2)
    advance(data!mut)
    print(data.value)
"#;
    p.write("main.phos", source);
    both(&p, "5\n");
    p.write("main.phos", &source.replace("Item Counter", "Item"));
    both(&p, "5\n");
}
#[test]
fn inferred_operators_and_display() {
    let p = Project::new("generic-ops");
    p.write(
        "main.phos",
        r#"def smaller[Value](left Value!take, right Value!take) -> Value:
    if left < right:
        return left
    return right

def sum_pair[Value](left Value!take, right Value!take) -> Value:
    return left + right

type Person all:
    name Str

def Person.greet(self, prefix Str) -> Str:
    return f"{prefix} {self.name}"

def welcome[Entry](data Entry):
    print(data.greet("Hallo"))

def main():
    print(smaller(7, 3), smaller("rot", "blau"), sum_pair(2, 5))
    welcome(Person("Lukas"))
"#,
    );
    both(&p, "3 blau 7\nHallo Lukas\n");
}

#[test]
fn contracts_require_one_has_block_of_bare_method_signatures() {
    let p = Project::new("contract-syntax");
    for (source, message) in [
        (
            "type View contract:\n    has:\n        label(self) -> Str",
            "contract View:",
        ),
        (
            "contract View\n    has:\n        label(self) -> Str",
            "Contract-Namen",
        ),
        ("contract View:\n    def label(self) -> Str", "has:"),
        ("contract View:\n    label(self) -> Str", "has:"),
        ("contract View:\n    has:", "Methodensignatur"),
        (
            "contract View:\n    has:\n        def label(self) -> Str",
            "ohne `def`",
        ),
        (
            "contract View:\n    has:\n        label() -> Str",
            "Contract-Methode",
        ),
        (
            "contract View:\n    has:\n        show(self):\n            print(1)",
            "Zeilenende",
        ),
        (
            "contract View:\n    has:\n        show(self)\n    has:\n        hide(self)",
            "Ende des Contracts",
        ),
        (
            "contract View:\n    has:\n        show(self)\n    where:\n        True",
            "Ende des Contracts",
        ),
        ("contract View:\n    where:\n        True", "has:"),
    ] {
        p.write(
            "main.phos",
            &format!("{source}\n\ndef main():\n    print(1)\n"),
        );
        rejects(&p, message);
    }
}

#[test]
fn contract_is_reserved_and_separate_from_types() {
    let p = Project::new("contract-keyword");
    p.write(
        "main.phos",
        "def main():\n    contract := 1\n    print(contract)\n",
    );
    rejects(&p, "`contract` ist ein reserviertes Schlüsselwort");
    p.write(
        "main.phos",
        "def read(contract Int) -> Int:\n    return contract\n",
    );
    rejects(&p, "reserviert");
    p.write(
        "main.phos",
        "contract Printable:\n    has:\n        display(self) -> Str\n\ndef main():\n    print(42)\n",
    );
    let types = p.invoke(
        "api search",
        &["Printable", "--kind", "type", "--source", "project"],
    );
    assert!(
        types.status.success() && !String::from_utf8_lossy(&types.stdout).contains("Printable"),
        "{types:?}"
    );
}

#[test]
fn has_is_contextual_and_contract_signatures_have_no_body() {
    let p = Project::new("contract-context");
    p.write(
        "main.phos",
        r#"contract Named:
    has:
        # only a signature
        has(self, key Str) -> Bool

type Name all:
    text Str

def Name.has(self, key Str) -> Bool:
    return self.text == key

def test_name[Item Named](entry Item) -> Bool:
    return entry.has("Eva")

def main():
    has := test_name(Name("Eva"))
    if has:
        print(42)
"#,
    );
    both(&p, "42\n");
    let found = p.invoke(
        "api search",
        &["Named.has", "--source", "project", "--kind", "def"],
    );
    assert!(
        found.status.success() && String::from_utf8_lossy(&found.stdout).contains("Named.has"),
        "{found:?}"
    );
    let fmt = p.invoke("fmt", &["--check", "main.phos"]);
    assert!(fmt.status.success(), "{fmt:?}");
}

#[test]
fn contracts_are_searchable_and_reject_duplicate_signatures() {
    let p = Project::new("contract-search");
    p.write(
        "main.phos",
        "contract Printable:\n    has:\n        display(self) -> Str\n        display(self) -> Int\n",
    );
    rejects(&p, "Contract-Methode");
    let found = p.invoke(
        "api search",
        &["Printable", "--kind", "contract", "--source", "project"],
    );
    assert!(
        found.status.success() && String::from_utf8_lossy(&found.stdout).contains("Printable"),
        "{found:?}"
    );
}

#[test]
fn borrowed_returns_from_contract_methods() {
    let p = Project::new("contract-borrowed-return");
    p.write(
        "views.phos",
        "contract View:\n    has:\n        label_ref(self, context Str) -> Str!read\n        point_ref(self!mut) -> Point!mut\n\ntype Point all:\n    number Int\n",
    );
    p.write(
        "readers.phos",
        r#"from .views import View, Point

def read_label[Item View](data Item):
    text := data.label_ref("short-lived")
    print(text)

"#,
    );
    let source = r#"from .views import View, Point
from .readers import read_label

type Boxed all:
    label Str
    point Point

def Boxed.label_ref(self, context Str) -> Str!read:
    stored := self.label
    return stored

def Boxed.forward(self!mut) -> Str!read:
    again := self.label_ref("local")!read
    return again

def Boxed.point_ref(self!mut) -> Point!mut:
    return self.point

def change_point[Item View](data Item!mut):
    target := data.point_ref()
    target.number = 9

def relay[Item View](data Item!mut):
    read_label(data)
    change_point(data!mut)

def main():
    data := Boxed("held", Point(1))
    relay(data!mut)
    print(data.forward())
    print(data.point.number)
"#;
    p.write("main.phos", source);
    both(&p, "held\nheld\n9\n");

    for (from, to, expected) in [
        (
            "return stored",
            "foreign_value := context!read\n    return foreign_value",
            "muss aus `self` stammen",
        ),
        (
            "label_ref(self, context",
            "label_ref(self!take, context",
            "self!take",
        ),
        (
            "point_ref(self!mut) -> Point!mut",
            "point_ref(self) -> Point!read",
            "E0631",
        ),
        ("return stored", "return context", "muss aus `self` stammen"),
        (
            "return stored",
            "return \"fresh\"",
            "muss aus `self` stammen",
        ),
        (
            "return self.point",
            "return self.point!read",
            "Rückgabemutabilität",
        ),
        (
            "data Item!mut):\n    target",
            "data Item):\n    target",
            "`!mut`",
        ),
        (
            "-> Point!mut:\n    return self.point",
            "-> Point:\n    return Point(0)",
            "E0271",
        ),
    ] {
        p.write("main.phos", &source.replace(from, to));
        rejects_both_profiles(&p, expected);
    }
    for attachment in ["read", "mut"] {
        p.write(
            "main.phos",
            &format!("def invalid(value Str!mut) -> Str!{attachment}:\n    return value\n\ndef main():\n    print(0)\n"),
        );
        rejects_both_profiles(&p, "falls der Typ kopierbar ist");
    }
    p.write("main.phos", source);
    p.write(
        "views.phos",
        "contract View:\n    has:\n        point_ref(self) -> Int!mut\n",
    );
    rejects_both_profiles(&p, "self!mut");
}

fn rejects_both_profiles(project: &Project, expected: &str) {
    for profile in ["dev", "prod"] {
        let out = project.invoke("run", &["./main.phos", "-p", profile]);
        let text = String::from_utf8_lossy(&out.stderr);
        assert!(
            !out.status.success() && text.contains(expected) && !text.contains("panicked"),
            "{profile}: {text}",
        );
    }
}

#[test]
fn borrowed_returns_from_list_elements() {
    let p = Project::new("borrowed-return-list");
    p.write(
        "main.phos",
        r#"type Numbers all:
    values List[Int]
    fallback Int

def Numbers.at(self, index Int) -> Int!read:
    values := self.values
    if index in 0..len(values):
        return values[index]
    return self.fallback

def Numbers.slot(self!mut, index Int) -> Int!mut:
    values := self.values!mut
    if index in 0..len(values):
        return values[index]!mut
    return self.fallback

def main():
    owner := Numbers([2, 4], 0)
    slot := owner.slot(1)
    slot = 8
    print(owner.at(1))
"#,
    );
    both(&p, "8\n");
}

#[test]
fn infer_fallible_methods_with_borrowed_ranges() {
    let p = Project::new("inferred-stream");
    let source = r#"type IoErr one:
    UnexpectedEof

type ReadOutcome one:
    Data(count Int)
    Eof

type Source all:
    left Int

def Source.read(self!mut, buf Slice[U8]!mut) -> Result[ReadOutcome, IoErr]:
    if self.left == 0:
        return ReadOutcome.Eof
    pos := 0
    if pos in 0..len(buf):
        buf[pos] = 65
        self.left -= 1
        return ReadOutcome.Data(1)
    return Err(IoErr.UnexpectedEof)

type Sink all:
    bytes List[U8]

def Sink.write(self!mut, buf Slice[U8]) -> Result[Int, IoErr]:
    for offset in 0..len(buf):
        if offset in 0..len(buf):
            self.bytes.append(buf[offset])
    return len(buf)

def transfer[Reader, Writer](src Reader!mut, dst Writer!mut, buf Slice[U8]!mut) -> Result[Int, IoErr]:
    total := 0
    while true:
        outcome ReadOutcome := src.read(buf!mut)?
        match outcome:
            Data(count):
                written Int := dst.write(buf[0..count])?
                total += written
            Eof:
                return total
    return total

def main() -> Result[None, IoErr]:
    src := Source(2)
    dst := Sink([])
    buf List[U8] := [0, 0]
    print(transfer(src!mut, dst!mut, buf[0..2]!mut))
    print(dst.bytes)
    return None
"#;
    for argument in ["buf[0..count]", "chunk"] {
        let code = source.replace("written Int := dst.write(buf[0..count])?", &format!("chunk Slice[U8] := buf[0..count]\n                written Int := dst.write({argument})?"));
        p.write("main.phos", &code);
        both(&p, "Ok(2)\n[65, 65]\n");
    }
    p.write(
        "main.phos",
        &source.replace("return ReadOutcome.Eof", "return Err(IoErr.UnexpectedEof)"),
    );
    both(&p, "Err(UnexpectedEof)\n[65, 65]\n");
    p.write(
        "main.phos",
        &source.replace("src := Source(2)", "src := Sink([])"),
    );
    rejects(&p, "read");
}
