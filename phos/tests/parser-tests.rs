use phos::lexer::lex;
use phos::parser::parse;

#[test]
fn rejects_rust_noise_symbols() {
    let cases = [
        ("fn main():\n    let x = 1\n", "kein `let`"),
        ("fn main():\n    x := 1;\n", "Semikolons"),
        ("fn main() {\n}\n", "geschweiften Klammern"),
        ("fn main():\n    x := std::fs\n", "kein `::`"),
        ("fn f(x &Int):\n    return\n", "kein `&`"),
        ("fn f(x Result<Int, Str>):\n    return\n", "[...]"),
        ("struct User:\n    name Str\n", "type Name all:"),
        ("enum Color:\n    Red\n", "type Name one:"),
        ("type Pair all:\n    a, b Int\n", "ein Feld pro Zeile"),
        ("type UserId = Str\n", "ohne `=`"),
    ];

    for (src, expected) in cases {
        let res = lex(src, "test.phos").and_then(|toks| parse(toks, "test.phos"));
        let err = res.expect_err(&format!("should reject: {src}"));
        let rendered = err.render(src);
        assert!(
            rendered.contains(expected),
            "expected `{expected}` in:\n{rendered}"
        );
    }
}

#[test]
fn parses_all_module_import_forms() {
    let src = "\
import http math .types:user ..common
import math as m
import \"myapp\":httpapi:routes as r
import:
    fs
    thread as th
    \"myapp\":httpapi
    .local_mod as loc
from \"myapp\":httpapi import User, greet as say_hi
from ..types:user import Role

def main():
    return
";
    let toks = lex(src, "test.phos").expect("lex");
    let prog = parse(toks, "test.phos").expect("parse");

    assert_eq!(prog.imports.len(), 10);
    assert_eq!(prog.imports[0].path.display_str(), "http");
    assert_eq!(prog.imports[1].path.display_str(), "math");
    assert_eq!(prog.imports[2].path.display_str(), ".types:user");
    assert_eq!(prog.imports[2].path.relative_dots, 1);
    assert_eq!(prog.imports[2].local_name(), "user");
    assert_eq!(prog.imports[3].path.display_str(), "..common");
    assert_eq!(prog.imports[3].path.relative_dots, 2);
    assert_eq!(prog.imports[4].local_name(), "m");
    assert_eq!(
        prog.imports[5].path.display_str(),
        "\"myapp\":httpapi:routes"
    );
    assert_eq!(prog.imports[5].local_name(), "r");
    assert_eq!(prog.imports[6].path.display_str(), "fs");
    assert_eq!(prog.imports[7].path.display_str(), "thread");
    assert_eq!(prog.imports[7].local_name(), "th");
    assert_eq!(prog.imports[8].path.display_str(), "\"myapp\":httpapi");
    assert_eq!(prog.imports[8].local_name(), "httpapi");
    assert_eq!(prog.imports[9].local_name(), "loc");

    assert_eq!(prog.from_imports.len(), 2);
    assert_eq!(prog.from_imports[0].path.display_str(), "\"myapp\":httpapi");
    assert_eq!(prog.from_imports[0].symbols.len(), 2);
    assert_eq!(prog.from_imports[0].symbols[0].name, "User");
    assert_eq!(prog.from_imports[0].symbols[0].alias, None);
    assert_eq!(prog.from_imports[0].symbols[1].name, "greet");
    assert_eq!(
        prog.from_imports[0].symbols[1].alias.as_deref(),
        Some("say_hi")
    );
    assert_eq!(prog.from_imports[1].path.display_str(), "..types:user");
    assert_eq!(prog.from_imports[1].path.relative_dots, 2);
}

#[test]
fn rejects_invalid_import_forms() {
    let cases = [
        ("from math import *\n", "Wildcard-Imports"),
        ("import math as m http\n", "`as` darf nur"),
        ("import http math as m\n", "`as` darf nur"),
        ("import http, math\n", "Leerzeichen getrennt"),
    ];

    for (src, expected) in cases {
        let res = lex(src, "test.phos").and_then(|toks| parse(toks, "test.phos"));
        let err = res.expect_err(&format!("should reject: {src}"));
        let rendered = err.render(src);
        assert!(
            rendered.contains(expected),
            "expected `{expected}` in:\n{rendered}"
        );
    }
}

#[test]
fn direct_wide_header_prepass_uses_actual_forward_signature_and_validates_body() {
    use phos::ast::{Expr, Item, Stmt, WideIntKind};
    let src = concat!(
        "def main():\n",
        "    show(1, -2)\n",
        "\n# comment before provider\n",
        "def show(\n",
        "    first I256,\n",
        "    second I256!read\n",
        "):\n",
        "    print(first, second)\n",
    );
    let program = lex(src, "test.phos")
        .and_then(|tokens| parse(tokens, "test.phos"))
        .unwrap();
    let Item::Fn(main) = &program.items[0] else {
        panic!("main")
    };
    let Stmt::Expr {
        expr: Expr::Call { args, .. },
        ..
    } = &main.body[0]
    else {
        panic!("call")
    };
    assert!(
        matches!(&args[0].value, Expr::WideInt(WideIntKind::I256, decimal, _) if decimal == "1")
    );
    assert!(
        matches!(&args[1].value, Expr::WideInt(WideIntKind::I256, decimal, _) if decimal == "-2")
    );
    for invalid in [
        "def main():\n    show(1)\n\ndef show(value U256):\n    if true:\n        print(value)\n",
        "def main():\n    show(1)\n\ndef show(value U256):\n    print(value\n",
        "def main():\n    show(1)\n\ndef show(value U256):\n    print(value)\n\ndef show(value U256):\n    print(value)\n",
        "def main():\n    show(1)\n\ndef show(value U256):\n    print(value)\n\nCOUNT := 1\n",
        "def main():\n    show(1)\n\ndef show(value U256):\n    print(value)\n\ndef other():\n    print(f\"{show(1)}\")\n",
    ] {
        assert!(
            lex(invalid, "test.phos")
                .and_then(|tokens| parse(tokens, "test.phos"))
                .is_err(),
            "{invalid}"
        );
    }
    let ordinary = "def main():\n    show(1)\n\ndef show(value Int):\n    print(value)\n";
    let program = lex(ordinary, "test.phos")
        .and_then(|tokens| parse(tokens, "test.phos"))
        .unwrap();
    let Item::Fn(main) = &program.items[0] else {
        panic!("main")
    };
    let Stmt::Expr {
        expr: Expr::Call { args, .. },
        ..
    } = &main.body[0]
    else {
        panic!("call")
    };
    assert!(matches!(args[0].value, Expr::Int(1, _)));
}
