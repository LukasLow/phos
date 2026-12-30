use super::macro_project::Project;
use std::fs;

#[test]
fn routes_across_modules_and_caches() {
    let examples = crate::fixture_root().join("examples/registry");
    let p = Project::new(&fs::read_to_string(examples.join("main.phos")).unwrap());
    fs::copy(examples.join("tools.phos"), p.root.join("tools.phos")).unwrap();
    let extra = p.root.join("extra.phos");
    let source = fs::read_to_string(examples.join("extra.phos")).unwrap();
    for path in ["/status", "/new"] {
        fs::write(&extra, source.replace("/status", path)).unwrap();
        for prod in [false, true] {
            assert_eq!(
                p.run(prod),
                format!("2 1 /health health\n{path} status\nok\nready\n")
            );
            let (_, stats) = p
                .driver
                .build(&p.root.join("main.phos"), prod, None)
                .unwrap();
            assert!(stats.bin_cached);
            let rust = p.driver.emit_rust(&p.root.join("main.phos"), prod).unwrap();
            assert!(rust.contains("vec![") && rust.contains(path));
            assert!(!rust.contains("http:routes"));
        }
    }
}

#[test]
fn sibling_reader_diamond_and_isolation() {
    let p = Project::new(
        "import .reader\nimport .writer\nimport .shared\ndef main():\n    reader:show()\n",
    );
    fs::write(
        p.root.join("reader.phos"),
        r#"templ labels:
    __output__(__collected__("labels"))
templ empty:
    __output__(__collected__("elsewhere"))
def show():
    first List[Str] := @labels()
    second List[Str] := @labels()
    other List[Str] := @empty()
    print(len(first), len(second), len(other))
    for label in first:
        print(label)
"#,
    )
    .unwrap();
    fs::write(
        p.root.join("writer.phos"),
        "import .shared\ndef keep():\n    print(1)\n",
    )
    .unwrap();
    let shared = p.root.join("shared.phos");
    fs::write(
        &shared,
        r#"templ label:
    text := __input__.arg(0)
    __register__("labels", text)
    __register__("labels", __body__.name)
    __output__:
        __body__
@label("one, two")
def sample():
    print(1)
"#,
    )
    .unwrap();
    assert_eq!(p.run(false), "2 2 0\none, two\nsample\n");
    fs::write(shared, "def sample():\n    print(1)\n").unwrap();
    assert_eq!(p.run(false), "0 0 0\n");
}

#[test]
fn registry_errors() {
    for (statement, expected) in [
        (r#"__register__("", 1)"#, "Stringliteral"),
        ("__register__(key, 1)", "Stringliteral"),
        (r#"__register__("k")"#, "Schlüssel und Wert"),
        (r#"__register__("k", __input__.arg(1))"#, "außerhalb"),
        (r#"__register__("k", __input__.arg("0"))"#, "i64"),
        (r#"__register__("k", __collected__("k"))"#, "nur direkt"),
        (r#"__register__("k", unknown)"#, "Template-Name"),
        (r#"__register__("k", __input__.arg(-1))"#, "außerhalb"),
        (r#"__register__("k", Entry(42))"#, "benanntes"),
        (r#"__register__("k", __input__.arg())"#, "Index"),
    ] {
        let p = Project::new(&format!(
            "templ add:\n    {statement}\n    __output__:\n        __body__\n@add(42)\ndef main():\n    print(1)\n"
        ));
        let err = p.error();
        assert!(
            err.contains(expected) && err.contains("main.phos:1"),
            "{err}"
        );
    }
    for key in ["", "false", r#""a", "b""#] {
        let p = Project::new(&format!(
            "templ get:\n    __output__(__collected__({key}))\ndef main():\n    items := @get()\n"
        ));
        assert!(p.error().contains("Schlüssel"));
    }
}
