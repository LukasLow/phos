use super::cli_project::Project;

fn check(project: &Project, source: &str, rejected: Option<&str>) {
    project.write("main.phos", source);
    for profile in ["dev", "prod"] {
        let output = project.invoke("check", &["main.phos", "-p", profile]);
        let err = String::from_utf8_lossy(&output.stderr);
        match rejected {
            None => assert!(output.status.success(), "{profile}: {source}\n{err}"),
            Some(reason) => assert!(
                !output.status.success() && err.contains(reason) && err.contains("__before_free__"),
                "{profile}: {source}\n{err}"
            ),
        }
    }
}

const ITEM: &str = r#"
type Item all:
    id Int
"#;
const DROP_ITEM: &str = r#"
def Item.__before_free__(self!mut):
    print(self.id)
"#;
const RING: &str = r#"
type Ring[Item] all:
    buf std:collections:VecDeque[Item]

def Ring.buffer(self) -> std:collections:VecDeque[Item]!read:
    return self.buf

def pass_through[Item](value Ring[Item]!take) -> Ring[Item]:
    return value!take
"#;

#[test]
fn imported_ring_parameter_shadows_resource() {
    let project = Project::new("shadow-resource");
    project.write("shadow.phos", &format!("{ITEM}{DROP_ITEM}{RING}"));
    for (import, ty, pass) in [
        ("import .shadow", "shadow:Ring", "shadow:pass_through"),
        (
            "from .shadow import Ring, pass_through",
            "Ring",
            "pass_through",
        ),
    ] {
        check(
            &project,
            &format!(
                r#"{import}

def copy_it(value {ty}[Int]) -> std:collections:VecDeque[Int]:
    return value.buf!copy

def indirect(value {ty}[Int]!take):
    _buffer := value.buffer()!copy
    result := {pass}(value!take)
    _copied := result.buf!copy

def main():
    print(1)
"#
            ),
            None,
        );
    }
}

#[test]
fn imported_ring_cannot_hide_actual_resource() {
    let project = Project::new("shadow-copyable");
    project.write("shadow.phos", &format!("{ITEM}{RING}"));
    for (import, ty, pass) in [
        ("import .shadow", "shadow:Ring", "shadow:pass_through"),
        (
            "from .shadow import Ring, pass_through",
            "Ring",
            "pass_through",
        ),
    ] {
        for (expr, expected) in [
            (
                "value.buf!copy",
                "std:collections:VecDeque[Item][Element] -> Item",
            ),
            (
                "value.buffer()!copy",
                "std:collections:VecDeque[Item][Element] -> Item",
            ),
            (
                &format!("{pass}(value!take).buf!copy"),
                "std:collections:VecDeque[Item][Element] -> Item",
            ),
            ("duplicate(value.buf)", "Typparameter `Entry`"),
        ] {
            check(
                &project,
                &format!(
                    r#"{import}
{ITEM}
{DROP_ITEM}
def duplicate[Entry Clone](value std:collections:VecDeque[Entry]) -> std:collections:VecDeque[Entry]:
    return value!copy

def inspect(value {ty}[Item]!take):
    _copied := {expr}

def main():
    print(1)
"#
                ),
                Some(expected),
            );
        }
    }
}

#[test]
fn imported_fields_retain_their_defining_module() {
    let project = Project::new("imported-field-origin");
    let handle = "type Handle all:\n    id Int\n";
    let drop = "def Handle.__before_free__(self!mut):\n    print(self.id)\n";
    let resource = Some("std:collections:VecDeque[source:Handle][Element] -> Handle");
    for (origin, local, rejection) in [
        ("", "", None),
        ("", &format!("{handle}\n{drop}"), None),
        (drop, "", resource),
        (drop, handle, resource),
    ] {
        project.write(
            "source.phos",
            &format!(
                r#"{handle}
{origin}
type Bag all:
    buf std:collections:VecDeque[Handle]

def Bag.buffer(self) -> std:collections:VecDeque[Handle]!read:
    return self.buf
"#
            ),
        );
        for (import, name) in BAG_IMPORTS {
            for access in ["value.buffer()", "value.buf"] {
                check(
                    &project,
                    &format!(
                        r#"{import}
{local}
def inspect(value {name}):
    _copied := {access}!copy

def main():
    print(1)
"#
                    ),
                    rejection,
                );
            }
        }
    }
}

const BAG_IMPORTS: [(&str, &str); 3] = [
    ("import .source", "source:Bag"),
    ("from .source import Bag", "Bag"),
    ("from .source import Bag as Packet", "Packet"),
];

#[test]
fn imported_method_parameter_shadows_defining_module_type() {
    let project = Project::new("imported-method-generics");
    project.write("source.phos", r#"
type Handle all:
    id Int

def Handle.__before_free__(self!mut):
    print(self.id)

type Bag all:
    id Int

def Bag.forward[Handle](self, items std:collections:VecDeque[Handle]!take) -> std:collections:VecDeque[Handle]:
    return items!take
"#);
    for (import, name) in BAG_IMPORTS {
        for (ty, rejection) in [
            ("Int", None),
            (
                "Item",
                Some("std:collections:VecDeque[Item][Element] -> Item"),
            ),
        ] {
            check(
                &project,
                &format!(
                    r#"{import}
{ITEM}
{DROP_ITEM}
def inspect(value {name}, items std:collections:VecDeque[{ty}]!take):
    _copied := value.forward(items!take)!copy

def main():
    print(1)
"#
                ),
                rejection,
            );
        }
    }
}

#[test]
fn imported_variant_and_newtype_keep_element_origin() {
    let project = Project::new("imported-payload");
    let drop = "def Handle.__before_free__(self!mut):\n    print(self.value)\n";
    for (origin, local, rejection) in [
        (drop, "", Some("VecDeque[source:Handle][Element] -> Handle")),
        ("", drop, None),
    ] {
        project.write(
            "source.phos",
            &format!(
                r#"
type Handle Int

{origin}
type Packet one:
    Data(items std:collections:VecDeque[Handle])
    Empty

type Buffer std:collections:VecDeque[Handle]

type Generic[Handle] one:
    Data(items std:collections:VecDeque[Handle])
    Empty
"#
            ),
        );
        for (import, packet, buffer, generic) in [
            (
                "import .source",
                "source:Packet",
                "source:Buffer",
                "source:Generic",
            ),
            (
                "from .source import Packet, Buffer, Generic",
                "Packet",
                "Buffer",
                "Generic",
            ),
            (
                "from .source import Packet as Message, Buffer as Queue, Generic as Choice",
                "Message",
                "Queue",
                "Choice",
            ),
        ] {
            let program = |body: &str| {
                format!(
                    r#"{import}

type Handle Int

{local}
{body}

def main():
    print(1)
"#
                )
            };
            let inspect = |owner: &str, args: &str| {
                program(&format!(
                    r#"def inspect(packet {owner}{args}!take):
    match packet!take:
        {owner}.Data(items):
            _copied := items!copy
        {owner}.Empty:
            print(0)"#
                ))
            };
            check(&project, &inspect(packet, ""), rejection);
            check(
                &project,
                &program(&format!(
                    "def inspect(buffer {buffer}):\n    _copied := buffer.value!copy"
                )),
                rejection,
            );
            // The generic shadows the source type and binds the caller's Handle.
            check(
                &project,
                &inspect(generic, "[Handle]"),
                (!local.is_empty()).then_some("VecDeque[Handle][Element] -> Handle"),
            );
        }
    }
}

#[test]
fn reexported_ring_ignores_consumer_module_collision() {
    let project = Project::new("reexported-ring");
    let handle = "type Handle all:\n    id Int\n";
    let drop = "def Handle.__before_free__(self!mut):\n    print(self.id)\n";
    project.write("facade.phos", "from .source include Bag\n");
    for (origin, other) in [(drop, ""), ("", drop)] {
        project.write(
            "source.phos",
            &format!(
                r#"{handle}
{origin}
type Bag all:
    buf std:collections:VecDeque[Handle]

def Bag.buffer(self) -> std:collections:VecDeque[Handle]!read:
    return self.buf
"#
            ),
        );
        project.write("other.phos", &format!("{handle}\n{other}"));
        for (import, name) in [
            ("import .facade", "facade:Bag"),
            ("from .facade import Bag as Packet", "Packet"),
        ] {
            for (expr, reason) in [
                (
                    "value.buf!copy",
                    "VecDeque[facade:source:Handle][Element] -> Handle",
                ),
                (
                    "value.buffer()!copy",
                    "VecDeque[facade:source:Handle][Element] -> Handle",
                ),
                ("duplicate(value.buf)", "Typparameter `Entry`"),
            ] {
                check(
                    &project,
                    &format!(
                        r#"{import}
import .other as source

def duplicate[Entry Clone](value std:collections:VecDeque[Entry]) -> std:collections:VecDeque[Entry]:
    return value!copy

def inspect(value {name}):
    _copied := {expr}

def main():
    print(1)
"#
                    ),
                    (!origin.is_empty()).then_some(reason),
                );
            }
        }
    }
}

// Emit stops before rustc. An unknown type or a backend Clone error must
// never count as a successful rejection of an imported resource.
fn reject_nested_resource(project: &Project, source: &str, container: &str, route: &str) {
    reject_resource_path(
        project,
        source,
        &format!("{container}[{route}:Handle][Element] -> Handle"),
    );
}

fn reject_resource_path(project: &Project, source: &str, path: &str) {
    project.write("main.phos", source);
    let diagnostic = format!("Pfad `{path}` (`Handle` definiert `__before_free__`)");
    for profile in ["dev", "prod"] {
        let out = project.invoke("emit", &["main.phos", "-p", profile]);
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(
            !out.status.success() && err.contains(&diagnostic),
            "{profile}: {source}\n{err}"
        );
    }
}

const NESTED_HANDLE: &str = r#"
type Handle all:
    id Int

def Handle.__before_free__(self!mut):
    print(self.id)
"#;

#[test]
fn nested_module_field_follows_declaring_import() {
    let project = Project::new("nested-envelope");
    project.write(
        "facade.phos",
        "import .source\n\ntype Envelope all:\n    bag source:Bag\n",
    );
    for container in ["List", "std:collections:VecDeque"] {
        let bag = |item: &str| format!("type Bag all:\n    words {container}[{item}]\n");
        let resource = format!("{NESTED_HANDLE}\n{}", bag("Handle"));
        project.write("source.phos", &bag("Str"));
        project.write("other.phos", &resource);
        let direct = r#"import .source
import .facade

def inspect(value facade:Envelope, direct source:Bag):
    _first := direct.words!copy
    _second := value.bag.words!copy

def main():
    print(1)
"#;
        check(&project, direct, None);
        let indirect = |extra: &str| {
            format!(
                r#"import .facade
{extra}
def inspect(value facade:Envelope):
    _copied := value.bag.words!copy

def main():
    print(1)
"#
            )
        };
        for extra in ["", "import .other as source"] {
            check(&project, &indirect(extra), None);
        }
        project.write("source.phos", &resource);
        project.write("other.phos", &bag("Str"));
        reject_nested_resource(&project, direct, container, "source");
        for extra in ["", "import .source", "import .other as source"] {
            reject_nested_resource(&project, &indirect(extra), container, "facade:source");
        }
    }
}

#[test]
fn nested_reexport_resolves_fields_methods_variants_and_newtypes() {
    let project = Project::new("nested-outer");
    project.write("facade.phos", "from .source include Outer, Packet\n");
    for container in ["std:collections:VecDeque", "List"] {
        let types = |item: &str| {
            format!(
                r#"
type Inner all:
    buf {container}[{item}]

def Inner.view(self) -> {container}[{item}]!read:
    return self.buf

type Packet one:
    Data(items {container}[{item}])
    Empty

type Buffer {container}[{item}]

type Outer all:
    inner Inner
    packet Packet
    buffer Buffer
"#
            )
        };
        let resource = format!("{NESTED_HANDLE}\n{}", types("Handle"));
        let plain = types("Int");
        for (origin, other, reject) in [(&plain, &resource, false), (&resource, &plain, true)] {
            project.write("source.phos", origin);
            project.write("other.phos", other);
            for (imports, owner, packet) in [
                ("import .facade", "facade:Outer", "facade:Packet"),
                (
                    "from .facade import Outer as Wrapped, Packet as Choice\nimport .other as source",
                    "Wrapped",
                    "Choice",
                ),
            ] {
                let pattern = format!(
                    "match value.packet:\n        {packet}.Data(items):\n            _copied := items!copy\n        {packet}.Empty:\n            print(0)"
                );
                for body in [
                    "_copied := value.inner.buf!copy",
                    "_copied := value.inner.view()!copy",
                    "_copied := value.buffer.value!copy",
                    pattern.as_str(),
                ] {
                    let source = format!(
                        r#"{imports}

def inspect(value {owner}):
    {body}

def main():
    print(1)
"#
                    );
                    if reject {
                        reject_nested_resource(&project, &source, container, "facade:source");
                    } else {
                        check(&project, &source, None);
                    }
                }
            }
        }
    }
}

#[test]
fn indirect_method_arguments_use_declaring_signature() {
    let project = Project::new("indirect-method-passes");
    project.write(
        "facade.phos",
        "import .source\n\ntype Envelope all:\n    bag source:Bag\n    holder source:Holder\n",
    );
    let imports = [
        ("import .facade", "facade:Envelope"),
        ("import .facade\nimport .source", "facade:Envelope"),
        ("import .facade\nimport .other as source", "facade:Envelope"),
        (
            "from .facade import Envelope as Wrapped\nimport .other as source",
            "Wrapped",
        ),
    ];
    let consumer = |import: &str, owner: &str, calls: &str| {
        format!(
            r#"{import}

def inspect(value {owner}):
    {calls}

def main():
    print(1)
"#
        )
    };
    let bag = |words: &str, view: &str, consume: &str| {
        format!(
            r#"
type Bag all:
    words {words}

type Holder all:
    bag Bag

def Bag.view(self, label {view}) -> {words}!read:
    print(label)
    return self.words

def Bag.consume(self, label {consume}) -> {words}!read:
    print(label)
    return self.words
"#
        )
    };
    // The consumer's 'source' alias deliberately reverses both pass modes.
    project.write("other.phos", &bag("List[Int]", "Str!take", "Str"));
    for words in [
        "std:collections:VecDeque[Int]",
        "std:collections:VecDeque[Str]",
        "List[Int]",
    ] {
        project.write("source.phos", &bag(words, "Str", "Str!take"));
        for (import, owner) in imports {
            let main = consumer(
                import,
                owner,
                r#"_copied := value.bag.view("snapshot")!copy
    label := "owned"
    _second := value.bag.consume(label!take)!copy
    saved := value.bag!copy
    _saved := saved.view("snapshot")!copy
    again := saved!copy
    other_label := "second"
    _again := again.consume(other_label!take)!copy
    borrowed := value.bag!read
    _borrowed := borrowed.view("probe")!copy
    forwarded := borrowed!read
    last_label := "last"
    _forwarded := forwarded.consume(last_label!take)!copy
    holder := value.holder!copy
    _nested := holder.bag.view("nested")!copy
    child := holder.bag!read
    _child := child.view("child")!copy"#,
            );
            build_consumer(&project, &main, words);
        }
    }
    for container in ["std:collections:VecDeque", "List"] {
        let resource = bag(&format!("{container}[Handle]"), "Str", "Str!take");
        project.write("source.phos", &format!("{NESTED_HANDLE}\n{resource}"));
        for (import, owner) in imports {
            let main = consumer(
                import,
                owner,
                r#"_copied := value.bag.view("snapshot")!copy"#,
            );
            reject_nested_resource(&project, &main, container, "facade:source");
            let borrowed = consumer(
                import,
                owner,
                r#"saved := value.bag!read
    _view := saved.view("snapshot")
    forwarded := saved!read
    label := "owned"
    _other := forwarded.consume(label!take)
    holder := value.holder!read
    _nested := holder.bag.view("nested")"#,
            );
            build_consumer(&project, &borrowed, container);
            let copied_view = consumer(
                import,
                owner,
                r#"saved := value.bag!read
    forwarded := saved!read
    _copied := forwarded.view("snapshot")!copy"#,
            );
            reject_nested_resource(&project, &copied_view, container, "facade:source");
            for body in [
                "_copied := value.bag!copy",
                "saved := value.bag!read\n    _copied := saved!copy",
            ] {
                let copied_bag = consumer(import, owner, body);
                reject_resource_path(
                    &project,
                    &copied_bag,
                    &format!("Bag.words -> {container}[Handle][Element] -> Handle"),
                );
            }
        }
    }
}

fn build_consumer(project: &Project, main: &str, words: &str) {
    project.write("main.phos", main);
    for profile in ["dev", "prod"] {
        let output = project.invoke("build", &["main.phos", "-p", profile, "-o", "app"]);
        assert!(
            output.status.success(),
            "{profile}: {words}\n{main}\n{output:?}"
        );
    }
}

#[test]
fn module_alias_and_symbol_import_keep_independent_copy_proofs() {
    check_import_collision(
        "module-symbol-collision",
        (
            "source.phos",
            "from .source import Bag as Packet",
            "Packet",
            ".source",
        ),
        (
            "other.phos",
            "import .other as source",
            "source:Bag",
            "source",
        ),
    );
}

#[test]
fn same_leaf_symbol_imports_keep_independent_copy_proofs() {
    check_import_collision(
        "symbol-symbol-collision",
        (
            "left/source.phos",
            "from .left:source import Bag as Packet",
            "Packet",
            ".left__source",
        ),
        (
            "right/source.phos",
            "from .right:source import Bag as Parcel",
            "Parcel",
            ".right__source",
        ),
    );
}

fn check_import_collision(
    tag: &str,
    (left_file, left_import, left_type, left_route): (&str, &str, &str, &str),
    (right_file, right_import, right_type, right_route): (&str, &str, &str, &str),
) {
    let project = Project::new(tag);
    for container in ["std:collections:VecDeque", "List"] {
        let plain = format!("type Bag all:\n    words {container}[Int]\n");
        let resource = format!("{NESTED_HANDLE}\ntype Bag all:\n    words {container}[Handle]\n");
        for (left, right, left_owns_resource) in
            [(&resource, &plain, true), (&plain, &resource, false)]
        {
            project.write(left_file, left);
            project.write(right_file, right);
            for imports in [
                format!("{right_import}\n{left_import}"),
                format!("{left_import}\n{right_import}"),
            ] {
                for (ty, route, owns_resource) in [
                    (right_type, right_route, !left_owns_resource),
                    (left_type, left_route, left_owns_resource),
                ] {
                    for access in ["value", "value.words"] {
                        let main = format!(
                            r#"{imports}

def inspect(value {ty}):
    _copied := {access}!copy

def main():
    print(1)
"#
                        );
                        if !owns_resource {
                            build_consumer(&project, &main, container);
                        } else if access == "value" {
                            reject_resource_path(
                                &project,
                                &main,
                                &format!("Bag.words -> {container}[Handle][Element] -> Handle"),
                            );
                        } else {
                            reject_nested_resource(&project, &main, container, route);
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn repeated_symbol_target_can_share_a_visible_module_route() {
    let project = Project::new("repeated-symbol-origin");
    project.write(
        "left/source.phos",
        &format!("{NESTED_HANDLE}\ntype Bag all:\n    words List[Handle]\n"),
    );
    project.write("right/source.phos", "type Bag all:\n    words List[Int]\n");
    let first = "from .left:source import Bag as Packet";
    let again = "from .left:source import Bag as Again";
    let other = "from .right:source import Bag as Parcel";
    let mixed = format!("{first}\n{other}\n{again}");
    let visible = format!("{mixed}\nimport .left:source");
    for (imports, route) in [
        (format!("{first}\n{again}"), "source"),
        (mixed.clone(), ".left__source"),
        (visible.clone(), "source"),
    ] {
        for ty in ["Packet", "Again"] {
            let main = format!(
                "{imports}\n\ndef inspect(value {ty}):\n    _copied := value.words!copy\n\ndef main():\n    print(1)\n"
            );
            reject_nested_resource(&project, &main, "List", route);
        }
    }
    for imports in [mixed, visible] {
        let main = format!(
            "{imports}\n\ndef inspect(value Parcel):\n    _copied := value.words!copy\n\ndef main():\n    print(1)\n"
        );
        build_consumer(&project, &main, "List");
    }
}
