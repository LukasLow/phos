use super::macro_project::Project;
use std::fs;

#[test]
fn constants() {
    let p = Project::new(
        r#"def main():
    total := @const: 4 * 5
    nested := @const: 2 + @const: 4 * 5
    ok := @test: true and not false
    text := @raw: hello world
    print(total, nested, ok, text)

templ const:
    value := __body__.eval()
    __output__(value)
templ test:
    if __body__.eval():
        __output__(true)
    else:
        __output__(false)
templ raw:
    __output__(__body__.raw)
"#,
    );
    assert_eq!(p.run(false), "20 22 true hello world\n");
}
#[test]
fn constant_errors() {
    for (body, msg) in [
        ("runtime + 1", "Laufzeitvariable"),
        ("9223372036854775807 + 1", "Überlauf"),
        ("5 / 0", "null"),
    ] {
        let p = Project::new(&format!(
            "templ const:\n    __output__(__body__.eval())\ndef main():\n    runtime := 4\n    number := @const: {body}\n"
        ));
        let e = p.error();
        assert!(
            e.contains(msg) && e.contains("main.phos:5") && e.contains("main.phos:1"),
            "{e}"
        );
    }
}
#[test]
fn modules_and_hygiene() {
    let p = Project::new(
        r#"import .tools
from .tools import const
def main():
    label := "caller"
    @tools:trace("A"):
        total := @const: 4 * 5
        print(label, total)
    @tools:trace("B"):
        print(label)
"#,
    );
    fs::write(
        p.root.join("tools.phos"),
        r#"templ const:
    __output__(__body__.eval())
templ trace:
    __output__:
        label := __input__
        for step in 0..2:
            print(f"{label}:{step}")
        __body__
        print(f"end {label}")
"#,
    )
    .unwrap();
    let rs = p
        .driver
        .emit_rust(&p.root.join("main.phos"), false)
        .unwrap();
    assert!(
        rs.contains("__hl_t1_label") && rs.contains("__hl_t1_step"),
        "{rs}"
    );
    assert_eq!(
        p.run(false),
        "A:0\nA:1\ncaller 20\nend A\nB:0\nB:1\ncaller\nend B\n"
    );
}
#[test]
fn decorators() {
    let p = Project::new(
        r#"templ rename_fn:
    changed := __body__.rename(__input__.raw)
    if __body__.kind == "def" and __body__.name == "hello" and __body__.params.count == 1 and __body__.params.at(0) == "number":
        __output__:
            changed
    else:
        __output__:
            __body__
templ model:
    changed := __body__.rename("New")
    if __body__.fields.at(0) == "size" and __body__.kind == "type":
        __output__:
            changed
    else:
        __output__:
            __body__
@rename_fn("hello_v2")
def hello(number Int):
    print(number)
@model
type Old all:
    size Int
def main():
    item_m := New(size=42)
    hello_v2(item_m.size)
"#,
    );
    assert_eq!(p.run(false), "42\n");
}
#[test]
fn import_errors() {
    let p = Project::new("import .tools\ndef main():\n    print(1)\n");
    fs::write(p.root.join("tools.phos"), "import .main\n").unwrap();
    assert!(p.error().contains("Zyklisch"));
    fs::create_dir(p.root.join("tools")).unwrap();
    fs::write(p.root.join("tools/__init__.phos"), "").unwrap();
    assert!(p.error().contains("Mehrdeutig"));
}
#[test]
fn diagnostics() {
    for code in ["let n = 1", "number Int := \"wrong\""] {
        let p = Project::new("from .tools import bad\ndef main():\n    @bad:\n        print(42)\n");
        fs::write(
            p.root.join("tools.phos"),
            format!("# tools\ntempl bad:\n    __output__:\n        {code}\n"),
        )
        .unwrap();
        for e in [
            p.error(),
            p.driver
                .build(&p.root.join("main.phos"), true, None)
                .unwrap_err()
                .render(),
        ] {
            assert!(
                e.contains("main.phos:3") && e.contains("templ bad") && e.contains("tools.phos:2"),
                "{e}"
            );
        }
    }
}
#[test]
fn embed_cache() {
    let p = Project::new(
        r#"def main():
    logo List[U8] := @embed("assets/logo.bin")
    print(len(logo), logo[0], logo[1])
"#,
    );
    fs::create_dir(p.root.join("assets")).unwrap();
    let path = p.root.join("assets/logo.bin");
    for first in [255, 7] {
        fs::write(&path, [first, 0, 13]).unwrap();
        for prod in [false, true] {
            assert_eq!(p.run(prod), format!("3 {first} 0\n"));
            let (binary, stats) = p
                .driver
                .build(&p.root.join("main.phos"), prod, None)
                .unwrap();
            assert!(stats.bin_cached);
            let stem = binary.file_name().unwrap().to_str().unwrap();
            let dir = binary.parent().unwrap();
            let source = if prod {
                dir.join(format!(
                    "bundle-{}.rs",
                    stem.strip_prefix("macros-").unwrap()
                ))
            } else {
                let (name, _) = stem.rsplit_once('-').unwrap();
                dir.parent()
                    .unwrap()
                    .join("module")
                    .join(name)
                    .join(format!("{stem}.rs"))
            };
            let rs = fs::read_to_string(source).unwrap();
            assert!(
                rs.contains(&format!(
                    "include_bytes!({:?}).to_vec()",
                    path.canonicalize().unwrap()
                )) && !rs.contains("vec![")
                    && !rs.contains("[255,"),
                "{rs}"
            );
        }
    }
}
#[test]
fn embed_sandbox() {
    let p = Project::new("");
    let check = |arg: &str| {
        fs::write(
            p.root.join("main.phos"),
            format!("def main():\n    coord_x := @embed({arg})\n"),
        )
        .unwrap();
        p.error()
    };
    for arg in [
        "\"../escape\"",
        "\"/etc/passwd\"",
        "\"a//b\"",
        "\"a/./b\"",
        "\"a:b\"",
        "\"a\\b\"",
        "path",
        "\"a\" + \"b\"",
    ] {
        let e = check(arg);
        assert!(e.contains("Stringliteral"), "{arg}: {e}");
    }
    let file = fs::File::create(p.root.join("big")).unwrap();
    file.set_len(16 * 1024 * 1024 + 1).unwrap();
    assert!(check("\"big\"").contains("16 MiB"));
    file.set_len(9 * 1024 * 1024).unwrap();
    fs::write(
        p.root.join("main.phos"),
        "def main():\n    first_arg := @embed(\"big\")\n    second_arg := @embed(\"big\")\n",
    )
    .unwrap();
    assert!(p.error().contains("16 MiB"));
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("big", p.root.join("link")).unwrap();
        std::os::unix::fs::symlink(".", p.root.join("dir")).unwrap();
        for s in ["\"link\"", "\"dir/big\""] {
            assert!(check(s).contains("Symlink"));
        }
    }
    fs::write(
        p.root.join("main.phos"),
        "templ bad:\n    __output__:\n        coord_x := @embed(\"big\")\ndef main():\n    @bad: 0\n",
    )
    .unwrap();
    assert!(p.error().contains("direkt"));
}

#[test]
fn nested_module_scope_and_embeds() {
    let p = Project::new(
        r#"import .wrap
templ doubled:
    __output__(__body__.eval() * 2)
def main():
    @wrap:trace:
        data := @embed("local")
        value := @doubled: (@doubled: 5) + 1
        print(len(data), value)
"#,
    );
    fs::write(p.root.join("local"), [1, 2]).unwrap();
    fs::write(
        p.root.join("wrap.phos"),
        "templ trace:\n    __output__:\n        __body__\n",
    )
    .unwrap();
    assert_eq!(p.run(false), "2 22\n");
}

#[test]
fn recursion_stops() {
    let p = Project::new(
        "templ again:\n    __output__:\n        @again: 1\ndef main():\n    @again: 1\n",
    );
    assert!(p.error().contains("Rekursive"));
}

#[test]
fn raw_text_and_input_evaluation() {
    let p = Project::new(
        r#"templ raw:
    __output__(__input__.raw + "|" + __body__.raw)
templ add:
    __output__(__input__.eval() + __body__.eval())
def main():
    text := @raw("A"):
        <tag @unknown>
            body
    value := @add(6 * 7): -2
    print(text)
    print(value)
    print("@embed(ignored)")
"#,
    );
    assert_eq!(
        p.run(false),
        "\"A\"|<tag @unknown>\n    body\n40\n@embed(ignored)\n"
    );
}

#[test]
fn imported_template_cannot_generate_an_embed() {
    let p = Project::new("import .tools\ndef main():\n    @tools:read(\"private\"): 0\n");
    fs::write(p.root.join("private"), "secret").unwrap();
    fs::write(
        p.root.join("tools.phos"),
        "templ read:\n    __output__:\n        data := @embed(__input__)\n",
    )
    .unwrap();
    let msg = p.error();
    assert!(
        msg.contains("direkt") && msg.contains("tools.phos:1"),
        "{msg}"
    );
}

#[test]
fn template_package_and_ambiguous_names() {
    let p = Project::new(
        "from .tools import number\ndef main():\n    number := @number: 6\n    print(number)\n",
    );
    fs::create_dir(p.root.join("tools")).unwrap();
    fs::write(
        p.root.join("tools/__init__.phos"),
        "from .math include number\n",
    )
    .unwrap();
    fs::write(
        p.root.join("tools/math.phos"),
        "templ number:\n    __output__(__body__.eval() * 7)\n",
    )
    .unwrap();
    assert_eq!(p.run(false), "42\n");
    fs::write(
        p.root.join("main.phos"),
        "from .tools import number\ntempl number:\n    __output__(0)\n",
    )
    .unwrap();
    assert!(p.error().contains("Mehrdeutig"));
}

#[test]
fn decorator_keeps_raw_source_while_parsing_nested_calls() {
    let p = Project::new(
        r#"templ decorate:
    changed := __body__.rename("render")
    if __body__.raw == "def original():\n    answer := @const: 6 * 7\n    print(answer)" and __body__.name == "original":
        __output__:
            changed
    else:
        __output__:
            __body__
templ const:
    __output__(__body__.eval())
@decorate
def original():
    answer := @const: 6 * 7
    print(answer)
def main():
    render()
"#,
    );
    assert_eq!(p.run(false), "42\n");
}

#[test]
fn standalone_after_removing_inputs() {
    let p = crate::cli_project::Project::new("code-embed-standalone");
    p.write(
        "main.phos",
        r#"def main():
    data List[U8] := @embed("data")
    print(len(data), data[1048572..1048576])
"#,
    );
    for profile in ["dev", "prod"] {
        let data = p.0.join("data");
        let binary =
            p.0.join(format!("program-{profile}{}", std::env::consts::EXE_SUFFIX));
        let bytes: Vec<_> = (0..=u8::MAX).cycle().take(1 << 20).collect();
        std::fs::write(&data, bytes).unwrap();
        let out = p.invoke(
            "build",
            &["./main.phos", "-p", profile, "-o", binary.to_str().unwrap()],
        );
        assert!(out.status.success(), "{out:?}");
        std::fs::remove_file(data).unwrap();
        let out = std::process::Command::new(binary)
            .current_dir(&p.0)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");

        assert_eq!(out.stdout, b"1048576 [252, 253, 254, 255]\n");
    }
}
