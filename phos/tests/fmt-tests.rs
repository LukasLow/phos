use super::cli_project::Project;
use phos::fmt::format_source;
use std::fs;
use std::path::Path;

fn assert_fmt(input: &str, expected: &str) {
    let once = format_source(input);
    assert_eq!(once, expected, "first format pass mismatch");
    let twice = format_source(&once);
    assert_eq!(twice, expected, "formatter is not idempotent");
    assert_same_non_indent_content(input, &once);
}

fn assert_same_non_indent_content(before: &str, after: &str) {
    let a: Vec<&str> = before.split('\n').collect();
    let b: Vec<&str> = after.split('\n').collect();
    assert_eq!(a.len(), b.len(), "line count changed");
    for (idx, (la, lb)) in a.iter().zip(b.iter()).enumerate() {
        assert_eq!(
            la.trim_start_matches(' '),
            lb.trim_start_matches(' '),
            "non-indentation content changed on line {}",
            idx + 1
        );
    }
}

#[test]
fn cli_help_and_docs() {
    let p = Project::new("fmt-help");
    for flag in ["-h", "--help"] {
        let out = p.invoke("fmt", &[flag]);
        assert!(out.status.success(), "{out:?}");
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(stdout.contains("--check"), "{stdout}");
        assert!(stdout.contains("phos fmt"), "{stdout}");

        let root_help = p.invoke(flag, &[]);
        assert!(root_help.status.success(), "{root_help:?}");
        assert!(
            String::from_utf8_lossy(&root_help.stdout).contains("phos fmt"),
            "{root_help:?}"
        );
    }
    let doc = p.invoke("skill", &["fmt"]);
    assert!(
        doc.status.success() && String::from_utf8_lossy(&doc.stdout).contains("--check"),
        "{doc:?}"
    );
}

#[test]
fn cli_check_and_format_idempotent() {
    let p = Project::new("fmt-cli");
    let unformatted = "\
display := if name == None:
    fallback
elseif other:
    alternative
else:
    name
display := match name:
    None: fallback
    value: value
";
    let expected = "\
display := if name == None:
               fallback
           elseif other:
               alternative
           else:
               name
display := match name:
               None: fallback
               value: value
";

    for filename in ["sample.phos", "alt.phos"] {
        p.write(filename, unformatted);

        // --check before formatting fails with exit 1 and does not modify file
        let check1 = p.invoke("fmt", &["--check", filename]);
        assert_eq!(check1.status.code(), Some(1), "{check1:?}");
        assert_eq!(fs::read_to_string(p.0.join(filename)).unwrap(), unformatted);

        // Reversed argument order (`<file> --check`) also works
        let check_rev = p.invoke("fmt", &[filename, "--check"]);
        assert_eq!(check_rev.status.code(), Some(1), "{check_rev:?}");
        assert_eq!(fs::read_to_string(p.0.join(filename)).unwrap(), unformatted);

        // Formatting writes expected output
        let fmt1 = p.invoke("fmt", &[filename]);
        assert!(fmt1.status.success(), "{fmt1:?}");
        assert_eq!(fs::read_to_string(p.0.join(filename)).unwrap(), expected);

        // --check now succeeds with exit 0
        let check2 = p.invoke("fmt", &["--check", filename]);
        assert!(check2.status.success(), "{check2:?}");

        // Second formatting pass is idempotent
        let fmt2 = p.invoke("fmt", &[filename]);
        assert!(fmt2.status.success(), "{fmt2:?}");
        assert_eq!(fs::read_to_string(p.0.join(filename)).unwrap(), expected);
    }
}

#[test]
fn cli_rejects_invalid_targets_and_flags() {
    let p = Project::new("fmt-invalid");
    p.write("a.phos", "x := 1\n");
    p.write("b.phos", "y := 2\n");
    p.write("sub/mod.phos", "z := 3\n");

    let cases: &[&[&str]] = &[
        &[],
        &["--check"],
        &["."],
        &["sub"],
        &["phos.toml"],
        &["missing.phos"],
        &["a.phos", "./a.phos"],
        &["--unknown", "a.phos"],
        &["--check", "--check", "a.phos"],
        &["--help", "a.phos"],
    ];

    for args in cases {
        let out = p.invoke("fmt", args);
        assert_eq!(
            out.status.code(),
            Some(2),
            "expected exit 2 for {args:?}, got {out:?}"
        );
        assert!(
            !out.stderr.is_empty(),
            "expected stderr message for {args:?}"
        );
    }
    assert_eq!(fs::read_to_string(p.0.join("a.phos")).unwrap(), "x := 1\n");
}

#[test]
fn regression_def_nesting_and_block_variants() {
    let input = "\
def compute(flag Bool, name Str?, items List[Int]) -> Str:
    typed Str := if flag:
        nested := match name:
            None: if flag:
                \"a\"
            elseif name == None:
                \"b\"
            else:
                \"c\"
            value:
                inner := if value == \"\":
                             \"empty\"
                         else:
                             value
                inner
        nested
    else:
        \"fallback\"
    typed = match:
        flag: typed
        _: \"other\"
    total := 0
    total += if flag:
        1
    else:
        2
    res := wait:
        work()
    loop_val := for item in items:
        item
    while_val := while flag:
        break
    return load() || if flag:
        typed
    else:
        \"err\"
";
    let expected = "\
def compute(flag Bool, name Str?, items List[Int]) -> Str:
    typed Str := if flag:
                     nested := match name:
                                   None: if flag:
                                             \"a\"
                                         elseif name == None:
                                             \"b\"
                                         else:
                                             \"c\"
                                   value:
                                       inner := if value == \"\":
                                                    \"empty\"
                                                else:
                                                    value
                                       inner
                     nested
                 else:
                     \"fallback\"
    typed = match:
                flag: typed
                _: \"other\"
    total := 0
    total += if flag:
                 1
             else:
                 2
    res := wait:
               work()
    loop_val := for item in items:
                    item
    while_val := while flag:
                     break
    return load() || if flag:
                         typed
                     else:
                         \"err\"
";
    assert_fmt(input, expected);
}

#[test]
fn regression_negative_shift_and_statement_match_inline_arm() {
    let over_indented = "\
display := if name == None:
                       fallback
               elseif other:
                       alternative
               else:
                       name
";
    let expected_over = "\
display := if name == None:
               fallback
           elseif other:
               alternative
           else:
               name
";
    assert_fmt(over_indented, expected_over);

    let stmt_match_arm = "\
def show(name Str?, ok Bool) -> Str:
    match name:
        None: if ok:
            return \"yes\"
        else:
            return \"no\"
        mod:Kind.Val(v): return v
";
    let expected_stmt_match = "\
def show(name Str?, ok Bool) -> Str:
    match name:
        None: if ok:
                  return \"yes\"
              else:
                  return \"no\"
        mod:Kind.Val(v): return v
";
    assert_fmt(stmt_match_arm, expected_stmt_match);

    // Unicode characters before keyword count visual columns (chars), not UTF-8 bytes
    let unicode_prefix = "\
def f() -> Str:
    x := \"äöü\" || match err:
        A: \"1\"
        B: \"2\"
    return x
";
    let expected_unicode = "\
def f() -> Str:
    x := \"äöü\" || match err:
                      A: \"1\"
                      B: \"2\"
    return x
";
    assert_fmt(unicode_prefix, expected_unicode);
}

#[test]
fn split_returns_and_unnamed_error_match_formatting() {
    assert_fmt(
        "def read() -> Int || Str:\n    fail match code:\n        _: \"error\"\n",
        "def read() -> Int || Str:\n    fail match code:\n             _: \"error\"\n",
    );
    assert_fmt(
        "def run() -> Int:\n    return read() || match:\n        _: 0\n",
        "def run() -> Int:\n    return read() || match:\n                         _: 0\n",
    );
}

#[test]
fn regression_comments_strings_and_multiline_calls() {
    let input = "\
def f(name Str?, other Bool) -> Str:
    display := if name == None: # none branch:
        # fallback comment
# column zero comment stays put
        call(
            \"if a:\",
            f\"else: {name}\"
        ) # trailing comment
    # comment attached to else
    else: # else branch
        # name comment
        \"\"\"inline triple\"\"\"
    # comment for next statement
    return display
";
    let expected = "\
def f(name Str?, other Bool) -> Str:
    display := if name == None: # none branch:
                   # fallback comment
# column zero comment stays put
                   call(
                       \"if a:\",
                       f\"else: {name}\"
                   ) # trailing comment
               # comment attached to else
               else: # else branch
                   # name comment
                   \"\"\"inline triple\"\"\"
    # comment for next statement
    return display
";
    assert_fmt(input, expected);
}

#[test]
fn regression_ffi_and_object_blocks_and_unsafe_cases() {
    // Sibling Phos block expression formats while multi-line FFI blocks stay untouched
    let ffi_sibling = "\
def!rs mixed(ok Bool, x Int) -> Int:
    raw := rs(x) -> Int {
        // if x > 0:
        let s: &'static str = r#\"
        display := if a:
            1
        else:
            2
        \"#;
        let ch = '}';
        if x > 0 { x } else { 0 }
    }
    res := if ok:
        rs(raw) -> Int { raw + 1 }
    else:
        0
    return res
";
    let expected_ffi_sibling = "\
def!rs mixed(ok Bool, x Int) -> Int:
    raw := rs(x) -> Int {
        // if x > 0:
        let s: &'static str = r#\"
        display := if a:
            1
        else:
            2
        \"#;
        let ch = '}';
        if x > 0 { x } else { 0 }
    }
    res := if ok:
               rs(raw) -> Int { raw + 1 }
           else:
               0
    return res
";
    assert_fmt(ffi_sibling, expected_ffi_sibling);

    // Object blocks (non-keyword) stay untouched
    let object_block = "\
def main():
    user := User:
        if active:
            name = \"Lukas\"
        else:
            name = \"Anna\"
    counter := Button(\"C\"):
        width = 240
";
    assert_fmt(object_block, object_block);

    // Unsafe/malformed cases stay untouched
    let unsafe_cases = [
        // Empty branch
        "display := if ok:\nelse:\n    1\n",
        // Inconsistent dedent between header and branch
        "display := if ok:\n        1\n    oops\nelse:\n    2\n",
        // Mismatched brackets
        "display := (if ok:]:\n    1\nelse:\n    2\n",
        // Unclosed triple-quoted string
        "note := \"\"\"\ndisplay := if ok:\n    1\n",
        // Unclosed foreign block
        "def!rs f(x Int) -> Int:\n    return rs(x) -> Int {\n        x + 1\n",
        // Tab before keyword on header line
        "display :=\tif ok:\n    1\nelse:\n    2\n",
        // Match arm without colon
        "display := match name:\n    None\n    value: value\n",
        // Orphan else inside branch
        "display := if ok:\n    1\n    else:\n        2\n",
    ];
    for case in unsafe_cases {
        assert_fmt(case, case);
    }
}

#[test]
fn repo_fixtures_are_idempotent_and_preserve_content() {
    let root = crate::fixture_root();
    let sample_files = [
        "examples/hello/main.phos",
        "examples/interop/main.phos",
        "examples/concurrency/main.phos",
        "examples/comptime_profile/main.phos",
    ];
    for rel in sample_files {
        let path: &Path = &root.join(rel);
        let src = fs::read_to_string(path).unwrap();
        let once = format_source(&src);
        let twice = format_source(&once);
        assert_eq!(once, twice, "not idempotent on {rel}");
        assert_same_non_indent_content(&src, &once);
    }
}

#[test]
fn import_origins_keep_quotes_and_colons() {
    assert_fmt(
        "import:\n  math:si\n  \"database\":client as db\n  .local\nfrom \"app\":api import read as load\n",
        "import:\n    math:si\n    \"database\":client as db\n    .local\nfrom \"app\":api import read as load\n",
    );
}

#[test]
fn cli_multiple_explicit_files_in_argument_order() {
    let p = Project::new("fmt-multiple");
    let source = "display := if ready:\n    title\nelse:\n    fallback\n";
    let expected = format_source(source);
    assert_ne!(source, expected);
    p.write("a.phos", source);
    p.write("z.phos", source);
    p.write("unchanged.phos", "x := 1\n");
    let args = ["z.phos", "unchanged.phos", "a.phos"];
    let check = p.invoke("fmt", &["z.phos", "--check", "unchanged.phos", "a.phos"]);
    assert_eq!(check.status.code(), Some(1), "{check:?}");
    assert_eq!(
        String::from_utf8_lossy(&check.stdout),
        "z.phos: Formatierung weicht ab\na.phos: Formatierung weicht ab\n"
    );
    for name in ["a.phos", "z.phos"] {
        assert_eq!(fs::read_to_string(p.0.join(name)).unwrap(), source);
    }
    for _ in 0..2 {
        assert!(p.invoke("fmt", &args).status.success());
        for name in ["a.phos", "z.phos"] {
            assert_eq!(fs::read_to_string(p.0.join(name)).unwrap(), expected);
        }
        assert_eq!(
            fs::read_to_string(p.0.join("unchanged.phos")).unwrap(),
            "x := 1\n"
        );
    }
    let check = p.invoke("fmt", &["--check", "z.phos", "unchanged.phos", "a.phos"]);
    assert!(check.status.success());
    assert!(check.stdout.is_empty());
}

#[test]
fn cli_multiple_preflight_failure_leaves_all_files_unchanged() {
    let p = Project::new("fmt-preflight");
    let source = "display := if ready:\n    title\nelse:\n    fallback\n";
    p.write("a.phos", source);
    p.write("b.phos", source);
    fs::write(p.0.join("invalid.phos"), [0xff]).unwrap();
    p.write("notes.txt", source);
    fs::create_dir(p.0.join("folder.phos")).unwrap();
    for args in [
        vec!["a.phos", "b.phos", "missing.phos"],
        vec!["a.phos", "b.phos", "invalid.phos"],
        vec!["a.phos", "b.phos", "./a.phos"],
        vec!["a.phos", "b.phos", "notes.txt"],
        vec!["a.phos", "b.phos", "folder.phos"],
        vec!["--check", "a.phos", "b.phos", "missing.phos"],
        vec!["--check", "a.phos", "b.phos", "./a.phos"],
    ] {
        let out = p.invoke("fmt", &args);
        assert_eq!(out.status.code(), Some(2), "{out:?}");
        assert!(out.stdout.is_empty(), "{out:?}");
        for name in ["a.phos", "b.phos"] {
            assert_eq!(fs::read_to_string(p.0.join(name)).unwrap(), source);
        }
    }
}

#[cfg(unix)]
#[test]
fn cli_multiple_link_aliases_are_duplicates() {
    let p = Project::new("fmt-alias");
    let source = "display := if ready:\n    title\nelse:\n    fallback\n";
    p.write("a.phos", source);
    fs::hard_link(p.0.join("a.phos"), p.0.join("hard.phos")).unwrap();
    std::os::unix::fs::symlink("a.phos", p.0.join("soft.phos")).unwrap();
    for alias in ["hard.phos", "soft.phos"] {
        let out = p.invoke("fmt", &["a.phos", alias]);
        assert_eq!(out.status.code(), Some(2), "{out:?}");
        assert!(String::from_utf8_lossy(&out.stderr).contains("Doppelter Dateipfad"));
        assert_eq!(fs::read_to_string(p.0.join("a.phos")).unwrap(), source);
    }
}
