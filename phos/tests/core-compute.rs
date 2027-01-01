use crate::cli_project::Project;

#[test]
fn scalar_operations_in_dev_and_prod() {
    let p = Project::new("core-compute-ops");
    p.write("main.phos", r#"import core:compute
from core:compute import popcount as ones
import .helper

def main():
    one U64 := 1
    high := one << 63
    full := high | (high - 1)
    print(ones(0), ones(full), compute:popcount(13))
    print(compute:leading_zeros(0), compute:trailing_zeros(0))
    print(compute:leading_zeros(13), compute:trailing_zeros(12))
    print(compute:reverse_bits(1) == high, compute:swap_bytes(1) == (one << 56))
    print(compute:rotate_left(high, 1), compute:rotate_right(2, 65))
    print(compute:rotate_left(2, -1), compute:rotate_right(1, -1))
    print(compute:rotate_left(1, 64), compute:rotate_right(2, 0))
    print(helper:answer(full))
    print(compute:rotate_right(1, 9223372036854775807), compute:rotate_left(1, -9223372036854775807))
    print(compute:swap_bytes(compute:swap_bytes(1234567)))
"#);
    p.write("helper.phos", "import core:compute as ops\n\ndef answer(value U64) -> Int:\n    return ops:popcount(value)\n");
    for profile in ["dev", "prod"] {
        let out = p.invoke("run", &["main.phos", "-p", profile]);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(
            String::from_utf8_lossy(&out.stdout),
            "0 64 3\n64 64\n60 2\ntrue true\n1 1\n1 2\n1 2\n64\n2 2\n1234567\n"
        );
    }
}

#[test]
fn builtin_is_available_inside_stdlib_and_cannot_be_shadowed() {
    let p = Project::new("core-compute-stdlib");
    p.write(
        "lib/core/compute.phos",
        "def popcount(value U64) -> Int:\n    return 99\n",
    );
    p.write(
        "lib/fixture/bits/__init__.phos",
        "from .count include answer\n",
    );
    p.write(
        "lib/fixture/bits/count.phos",
        "from core:compute import popcount\n\ndef answer() -> Int:\n    return popcount(7)\n",
    );
    p.write(
        "core/compute.phos",
        "def popcount(value U64) -> Int:\n    return 42\n",
    );
    p.write("main.phos", "import core:compute\nimport .core:compute as local\nimport fixture:bits\n\ndef main():\n    print(compute:popcount(7), local:popcount(7), bits:answer())\n");
    let search = p.invoke_with_lib("api search", &["--source", "stdlib", "popcount", "--json"]);
    assert!(search.status.success(), "{search:?}");
    assert_eq!(String::from_utf8_lossy(&search.stdout).trim(), "[]");
    for profile in ["dev", "prod"] {
        let out = p.invoke_with_lib("run", &["main.phos", "-p", profile]);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(String::from_utf8_lossy(&out.stdout), "3 42 3\n");
    }
}

#[test]
fn check_rejects_invalid_calls() {
    let p = Project::new("core-compute-check");
    for expr in [
        "compute:missing(1)",
        "compute:popcount()",
        "compute:rotate_right(1)",
        "compute:popcount(true)",
        "compute:rotate_left(1, false)",
    ] {
        p.write(
            "main.phos",
            &format!("import core:compute\n\ndef main():\n    print({expr})\n"),
        );
        let out = p.invoke("check", &["main.phos"]);
        assert_eq!(out.status.code(), Some(1), "{expr}: {out:?}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains(expr),
            "{out:?}"
        );
    }
}

#[test]
fn offline_tools_agree_on_builtin_identity() {
    let p = Project::new("core-compute-tools");
    p.write(
        "main.phos",
        "import core:compute\n\ndef main():\n    print(compute:popcount(42))\n",
    );
    for (command, args, expected) in [
        (
            "mod graph",
            &["main.phos", "--json"][..],
            r#""path":"core:compute","origin":"builtin""#,
        ),
        ("api docs", &["core:compute"], "Compiler-Hooks"),
        ("api docs", &["core:compute:popcount"], "value U64"),
        ("api search", &["bit operatoren"], "core:compute"),
        (
            "api search",
            &["--source", "core", "popcount"],
            "core:compute:popcount",
        ),
    ] {
        let out = p.invoke(command, args);
        assert!(
            out.status.success() && String::from_utf8_lossy(&out.stdout).contains(expected),
            "{out:?}"
        );
    }
}

#[test]
fn stdlib_entry_can_use_the_builtin_without_a_package() {
    let p = Project::new("core-compute-entry");
    p.write("lib/demo/word.phos", "import core:compute as ops\nfrom core:compute import leading_zeros as zeros\n\ndef width(value U64) -> Int:\n    return 64 - zeros(ops:reverse_bits(value))\n");
    p.write(
        "main.phos",
        "import demo:word\n\ndef main():\n    print(word:width(8))\n",
    );
    let out = p.invoke_with_lib("run", &["main.phos"]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(String::from_utf8_lossy(&out.stdout), "61\n");
}

#[test]
fn all_bit_positions_match_rust_in_both_profiles() {
    use std::fmt::Write;
    let p = Project::new("core-compute-positions");
    p.write(
        "main.phos",
        r#"import core:compute as ops

def main():
    word U64 := 1234567
    for index in 0..256:
        word = word ^ (word << 13)
        word = word ^ (word >> 7)
        word = word ^ (word << 17)
        print(ops:popcount(word), ops:leading_zeros(word), ops:trailing_zeros(word))
        print(ops:reverse_bits(word), ops:swap_bytes(word))
        print(ops:rotate_left(word, index - 128), ops:rotate_right(word, index - 64))
"#,
    );
    let mut expected = String::new();
    let mut word = 1234567u64;
    for index in 0..256u32 {
        word ^= word << 13;
        word ^= word >> 7;
        word ^= word << 17;
        writeln!(
            expected,
            "{} {} {}",
            word.count_ones(),
            word.leading_zeros(),
            word.trailing_zeros()
        )
        .unwrap();
        writeln!(expected, "{} {}", word.reverse_bits(), word.swap_bytes()).unwrap();
        writeln!(
            expected,
            "{} {}",
            word.rotate_left(index % 64),
            word.rotate_right(index % 64)
        )
        .unwrap();
    }
    for profile in ["dev", "prod"] {
        let out = p.invoke("run", &["main.phos", "-p", profile]);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(String::from_utf8_lossy(&out.stdout), expected);
    }
}
