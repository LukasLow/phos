use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use phos::checker::check_program;
use phos::driver::Driver;
use phos::lexer::lex;
use phos::parser::parse;

fn repo_root() -> PathBuf {
    crate::fixture_root()
}

fn temp_project(tag: &str) -> (PathBuf, PathBuf) {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let base = repo_root()
        .join("phos/target/test-work")
        .join(format!("bindtest-{tag}-{nanos}"));
    let pkg = base.join("pkg");
    let cache = base.join("cache");
    std::fs::create_dir_all(&pkg).unwrap();
    std::fs::write(
        pkg.join("phos.toml"),
        format!("[package]\nname = \"{tag}\"\nnamespace = \"test/{tag}\"\n"),
    )
    .unwrap();
    (pkg, cache)
}

fn check_frontend_err(src: &str) -> String {
    let res = lex(src, "test.phos")
        .and_then(|toks| parse(toks, "test.phos"))
        .and_then(|prog| check_program(&prog, "test.phos"));
    let err = res.expect_err(&format!("expected frontend error for:\n{src}"));
    err.render(src)
}

#[test]
fn rejects_single_letter_names_everywhere() {
    let cases = [
        ("def main():\n    x := 1\n    print(x)\n", "Ein-Buchstaben"),
        ("def f(count Int):\n    print(count)\n", "Ein-Buchstaben"),
        ("def step(a Int) -> Int:\n    return a\n", "Ein-Buchstaben"),
        ("type Boxed[T] all:\n    value T\n", "Ein-Buchstaben"),
        (
            "def main():\n    for i in 0..3:\n        print(i)\n",
            "Ein-Buchstaben",
        ),
        ("type Point all:\n    x Int\n", "Ein-Buchstaben"),
        ("def main():\n    X := 1\n    print(X)\n", "Ein-Buchstaben"),
        ("def main():\n    _x := 1\n", "Ein-Buchstaben"),
    ];

    for (src, expected) in cases {
        let rendered = check_frontend_err(src);
        assert!(
            rendered.contains(expected),
            "expected `{expected}` for:\n{src}\ngot:\n{rendered}"
        );
    }
}

#[test]
fn rejects_invalid_name_casing_for_roles() {
    let cases = [
        ("def main():\n    User := 1\n    print(User)\n", "Typen"),
        (
            "def main():\n    myVar := 1\n    print(myVar)\n",
            "Ungültiger Variablenname",
        ),
        ("type user all:\n    name Str\n", "PascalCase"),
        (
            "type MAX_USERS all:\n    name Str\n",
            "Ungültiger Struct-Name",
        ),
        ("def Compute():\n    return\n", "Typen"),
        ("def LIMIT():\n    return\n", "GROSS"),
    ];

    for (src, expected) in cases {
        let rendered = check_frontend_err(src);
        assert!(
            rendered.contains(expected),
            "expected `{expected}` for:\n{src}\ngot:\n{rendered}"
        );
    }
}

#[test]
fn rejects_gross_reassignment_field_mutation_and_mut_borrow() {
    let reassign =
        check_frontend_err("def main():\n    LIMIT := 10\n    LIMIT = 20\n    print(LIMIT)\n");
    assert!(
        reassign.contains("GROSS") && reassign.contains("LIMIT"),
        "got:\n{reassign}"
    );

    let compound =
        check_frontend_err("def main():\n    LIMIT := 10\n    LIMIT += 5\n    print(LIMIT)\n");
    assert!(
        compound.contains("GROSS") && compound.contains("LIMIT"),
        "got:\n{compound}"
    );

    let field_mut = check_frontend_err(
        "type User all:\n    score Int\n\ndef main():\n    USER := User(score=10)\n    USER.score += 1\n    print(USER.score)\n",
    );
    assert!(
        field_mut.contains("GROSS") && field_mut.contains("USER"),
        "got:\n{field_mut}"
    );

    let mut_borrow = check_frontend_err(
        "type User all:\n    score Int\n\ndef bump(user User!mut):\n    user.score += 1\n\ndef main():\n    USER := User(score=10)\n    bump(USER!mut)\n",
    );
    assert!(
        mut_borrow.contains("!mut") && mut_borrow.contains("USER"),
        "got:\n{mut_borrow}"
    );
}

#[test]
fn rejects_shadowing_in_same_and_inner_blocks() {
    let same =
        check_frontend_err("def main():\n    count := 1\n    count := 2\n    print(count)\n");
    assert!(same.contains("gibt es schon"), "got:\n{same}");

    let inner = check_frontend_err(
        "def main():\n    count := 1\n    if true:\n        count := 2\n        print(count)\n    print(count)\n",
    );
    assert!(inner.contains("gibt es schon"), "got:\n{inner}");

    let loop_shadow = check_frontend_err(
        "def main():\n    step := 0\n    for step in 0..3:\n        print(step)\n    print(step)\n",
    );
    assert!(loop_shadow.contains("gibt es schon"), "got:\n{loop_shadow}");

    let param_shadow =
        check_frontend_err("def inc(count Int):\n    count := 2\n    print(count)\n");
    assert!(
        param_shadow.contains("gibt es schon"),
        "got:\n{param_shadow}"
    );
}

#[test]
fn rejects_assign_on_unknown_variable_and_typed_eq() {
    let unknown = check_frontend_err("def main():\n    cuont = 1\n");
    assert!(
        unknown.contains("Unbekannte Variable `cuont`") && unknown.contains(":="),
        "got:\n{unknown}"
    );

    let unknown_compound = check_frontend_err("def main():\n    cuont += 1\n");
    assert!(
        unknown_compound.contains("Unbekannte Variable `cuont`") && unknown_compound.contains(":="),
        "got:\n{unknown_compound}"
    );

    let typed_eq = check_frontend_err("def main():\n    small U8 = 5\n    print(small)\n");
    assert!(
        typed_eq.contains("Typangabe bei `=`") && typed_eq.contains(":="),
        "got:\n{typed_eq}"
    );
}

#[test]
fn rejects_mutable_globals_and_runtime_calls_at_module_level() {
    let lower_colon_eq = check_frontend_err("port := 8080\n\ndef main():\n    print(port)\n");
    assert!(
        lower_colon_eq.contains("Modulebene") && lower_colon_eq.contains("GROSS"),
        "got:\n{lower_colon_eq}"
    );

    let lower_eq = check_frontend_err("port = 8080\n\ndef main():\n    print(port)\n");
    assert!(lower_eq.contains("Modulebene"), "got:\n{lower_eq}");

    let runtime_const = check_frontend_err(
        "def load_port() -> Int:\n    return 8080\n\nPORT := load_port()\n\ndef main():\n    print(PORT)\n",
    );
    assert!(
        runtime_const.contains("Compile-Time-Wert") || runtime_const.contains("Modulebene"),
        "got:\n{runtime_const}"
    );

    let top_call = check_frontend_err("print(\"hello\")\n");
    assert!(top_call.contains("Modulebene"), "got:\n{top_call}");

    let mutate_mod_const =
        check_frontend_err("PORT := 8080\n\ndef main():\n    PORT = 9000\n    print(PORT)\n");
    assert!(
        mutate_mod_const.contains("PORT") && mutate_mod_const.contains("GROSS"),
        "got:\n{mutate_mod_const}"
    );

    let mutate_borrowed_param = check_frontend_err(
        "type User all:\n    score Int\n\ndef bad(user User):\n    user.score += 1\n",
    );
    assert!(
        mutate_borrowed_param.contains("Geliehener Parameter")
            && mutate_borrowed_param.contains("!mut"),
        "got:\n{mutate_borrowed_param}"
    );
}

#[test]
fn allows_owned_parameter_reassignment_and_disjoint_sibling_scopes() {
    let (pkg, cache) = temp_project("param_reassign");
    std::fs::write(
        pkg.join("main.phos"),
        r#"type User all:
    name Str
    score Int

def step(count Int) -> Int:
    count += 1
    count = count * 2
    return count

def boost(user User!take) -> Int:
    user.score += 25
    return user.score

def pick(flag Bool) -> Str:
    if flag:
        label := "ja"
        return label
    else:
        label := "nein"
        return label

def main():
    LIMIT := 4
    total := 0
    for step_idx in 0..LIMIT:
        total += step_idx
    print("STEP:", step(5))
    user := User(name="Lukas", score=10)
    print("BOOST:", boost(user!take))
    print("PICK:", pick(true), pick(false))
    print("TOTAL:", total)
"#,
    )
    .unwrap();

    let driver = Driver::with_cache_dir(cache.clone()).expect("driver");
    let (out, stats) = driver
        .run(&pkg.join("main.phos"), false)
        .expect("param reassign must run");
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("STEP: 12"), "stdout: {stdout}");
    assert!(stdout.contains("BOOST: 35"), "stdout: {stdout}");
    assert!(stdout.contains("PICK: ja nein"), "stdout: {stdout}");
    assert!(stdout.contains("TOTAL: 6"), "stdout: {stdout}");
    assert!(
        stats.warnings.is_empty(),
        "unexpected warnings: {:?}",
        stats.warnings
    );

    let _ = std::fs::remove_dir_all(pkg.parent().unwrap());
}

#[test]
fn module_level_constants_work_across_modules_dev_prod_and_invalidate_head_hash() {
    let (pkg, cache) = temp_project("mod_consts");
    std::fs::write(
        pkg.join("config.phos"),
        r#"PORT := 8080
HOST := "127.0.0.1"
MAX_SIZE := 1024 * 64
NEXT_PORT := PORT + 1
BASE_URL := "http://" + HOST
SMALL_LIMIT U8 := 12
ENABLED := true
"#,
    )
    .unwrap();
    std::fs::write(
        pkg.join("main.phos"),
        r#"import .config

LOCAL_TAG := "phos"

def format_endpoint(host Str, path Str) -> Str:
    return host + path

def is_local(host Str) -> Bool:
    return host == config:HOST

def main():
    print("PORT:", config:PORT)
    print("HOST:", config:HOST)
    print("MAX_SIZE:", config:MAX_SIZE)
    print("NEXT_PORT:", config:NEXT_PORT)
    print("BASE_URL:", config:BASE_URL)
    print("SMALL:", config:SMALL_LIMIT)
    print("ENABLED:", config:ENABLED)
    print("TAG:", LOCAL_TAG)
    print("EQ:", config:HOST == "127.0.0.1", is_local("127.0.0.1"))
    print("CONCAT:", config:HOST + "/api")
    print("CALL:", format_endpoint(config:HOST, "/health"))
"#,
    )
    .unwrap();

    let driver = Driver::with_cache_dir(cache.clone()).expect("driver");

    // 1. Dev build & run
    let (dev_out, _) = driver
        .run(&pkg.join("main.phos"), false)
        .expect("dev build with module consts");
    assert!(
        dev_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&dev_out.stderr)
    );
    let stdout = String::from_utf8_lossy(&dev_out.stdout);
    assert!(stdout.contains("PORT: 8080"), "stdout: {stdout}");
    assert!(stdout.contains("HOST: 127.0.0.1"), "stdout: {stdout}");
    assert!(stdout.contains("MAX_SIZE: 65536"), "stdout: {stdout}");
    assert!(stdout.contains("NEXT_PORT: 8081"), "stdout: {stdout}");
    assert!(
        stdout.contains("BASE_URL: http://127.0.0.1"),
        "stdout: {stdout}"
    );
    assert!(stdout.contains("SMALL: 12"), "stdout: {stdout}");
    assert!(stdout.contains("ENABLED: true"), "stdout: {stdout}");
    assert!(stdout.contains("TAG: phos"), "stdout: {stdout}");
    assert!(stdout.contains("EQ: true true"), "stdout: {stdout}");
    assert!(stdout.contains("CONCAT: 127.0.0.1/api"), "stdout: {stdout}");
    assert!(
        stdout.contains("CALL: 127.0.0.1/health"),
        "stdout: {stdout}"
    );

    // 2. Prod build & run
    let (prod_out, _) = driver
        .run(&pkg.join("main.phos"), true)
        .expect("prod build with module consts");
    assert!(prod_out.status.success());
    assert_eq!(String::from_utf8_lossy(&prod_out.stdout), stdout);

    // 3. Changing module constant in config.phos MUST invalidate downstream main.phos (head hash!)
    let updated_cfg = std::fs::read_to_string(pkg.join("config.phos"))
        .unwrap()
        .replace("8080", "9090");
    std::fs::write(pkg.join("config.phos"), updated_cfg).unwrap();

    let (dev_out2, stats2) = driver
        .run(&pkg.join("main.phos"), false)
        .expect("rebuilt dev with updated const");
    assert!(dev_out2.status.success());
    let stdout2 = String::from_utf8_lossy(&dev_out2.stdout);
    assert!(stdout2.contains("PORT: 9090"), "stdout2: {stdout2}");
    assert!(stdout2.contains("NEXT_PORT: 9091"), "stdout2: {stdout2}");
    assert_eq!(
        stats2.modules_compiled, 2,
        "both config and main must rebuild when const changes"
    );

    let _ = std::fs::remove_dir_all(pkg.parent().unwrap());
}

#[test]
fn warns_on_unused_variables_without_failing_and_respects_underscore_prefix() {
    let (pkg, cache) = temp_project("unused_warn");
    std::fs::write(
        pkg.join("main.phos"),
        r#"def main():
    unused_val := 42
    _ignored := 99
    used_val := 10
    print(used_val)
"#,
    )
    .unwrap();

    let driver = Driver::with_cache_dir(cache.clone()).expect("driver");
    let (out, stats) = driver
        .run(&pkg.join("main.phos"), false)
        .expect("unused warning must not fail build");
    assert!(out.status.success());
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "10");
    assert_eq!(stats.warnings.len(), 1, "warnings: {:?}", stats.warnings);
    assert!(
        stats.warnings[0].contains("unused_val"),
        "warn: {}",
        stats.warnings[0]
    );
    assert!(
        !stats.warnings[0].contains("_ignored"),
        "warn: {}",
        stats.warnings[0]
    );

    let _ = std::fs::remove_dir_all(pkg.parent().unwrap());
}
