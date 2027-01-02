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
fn parameter_name_spans_preserve_exact_tokens_and_broad_diagnostic_ranges() {
    use phos::ast::Item;
    use phos::span::Span;
    for newline in ["\n", "\r\n"] {
        let source =
            format!("def choose(item Int, other Str) -> Int:{newline}    return item{newline}");
        let program = lex(&source, "test.phos")
            .and_then(|tokens| parse(tokens, "test.phos"))
            .unwrap();
        let Item::Fn(f) = &program.items[0] else {
            panic!("function")
        };
        assert_eq!(f.params[0].name_span, Some(Span::new(1, 12, 16)));
        assert_eq!(f.params[1].name_span, Some(Span::new(1, 22, 27)));
        for p in &f.params {
            let name = p.name_span.unwrap();
            assert_eq!(&source[name.col_start - 1..name.col_end - 1], p.name);
            assert_eq!(name.col_start, p.span.col_start);
            assert!(p.span.col_end > name.col_end);
        }
    }
    let source = "type Record all:\n    value Int\ndef Record.inspect(self!read, item Str!read) -> Int:\n    return 1\n";
    let program = lex(source, "test.phos")
        .and_then(|tokens| parse(tokens, "test.phos"))
        .unwrap();
    let Item::Fn(f) = &program.items[1] else {
        panic!("method")
    };
    assert!(f.params[0].is_self);
    for p in &f.params {
        let name = p.name_span.unwrap();
        let line = source.lines().nth(name.line - 1).unwrap();
        assert_eq!(&line[name.col_start - 1..name.col_end - 1], p.name);
        assert!(p.span.col_end > name.col_end);
    }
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
fn wide_decimal_keeps_digits_until_type_checking() {
    use phos::ast::{Expr, Item, Stmt, WideLiteral};
    let digits = "340282366920938463463374607431768211456";
    let source = format!("def main():\n    a U256 := {digits}\n    b Int := 42\n");
    let program = parse(lex(&source, "test.phos").unwrap(), "test.phos").unwrap();
    let Item::Fn(f) = &program.items[0] else {
        panic!("expected function")
    };
    assert!(
        matches!(&f.body[0], Stmt::Bind { value: Expr::WideNumber(WideLiteral::Decimal(text), _), .. } if text == digits)
    );
    assert!(matches!(
        &f.body[1],
        Stmt::Bind {
            value: Expr::Int(42, _),
            ..
        }
    ));
}
