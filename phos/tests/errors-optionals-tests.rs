use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use phos::driver::Driver;

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn repo_root() -> PathBuf {
    crate::fixture_root()
}

fn temp_project(tag: &str, main_hl: &str) -> (PathBuf, PathBuf, Driver) {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let id = COUNTER.fetch_add(1, Ordering::Relaxed);
    let root = repo_root()
        .join("phos/target/test-work")
        .join(format!("eo-{tag}-{nanos}-{id}"));
    let pkg = root.join("pkg");
    let cache = root.join("cache");
    std::fs::create_dir_all(&pkg).unwrap();
    std::fs::write(
        pkg.join("phos.toml"),
        format!("[package]\nname = \"eo_{tag}\"\nnamespace = \"test/eo_{tag}_{id}\"\n"),
    )
    .unwrap();
    std::fs::write(pkg.join("main.phos"), main_hl).unwrap();
    let driver = Driver::with_cache_dir(cache).expect("driver");
    (root, pkg, driver)
}

fn run_hl(tag: &str, src: &str, prod: bool) -> (bool, String, String) {
    let (root, pkg, driver) = temp_project(tag, src);
    let res = driver.run(&pkg.join("main.phos"), prod);
    let _ = std::fs::remove_dir_all(&root);
    let (out, _stats) =
        res.unwrap_or_else(|e| panic!("expected `{tag}` to compile:\n{}", e.render()));
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).to_string(),
        String::from_utf8_lossy(&out.stderr).to_string(),
    )
}

fn expect_compile_err(tag: &str, src: &str) -> String {
    let (root, pkg, driver) = temp_project(tag, src);
    let res = driver.check(&pkg.join("main.phos"));
    let _ = std::fs::remove_dir_all(&root);
    match res {
        Ok(_) => panic!("expected `{tag}` to FAIL compilation, but it succeeded!"),
        Err(e) => e.render(),
    }
}

#[test]
fn rejects_old_try_and_dot_or_and_if_colon_eq() {
    let e_try = expect_compile_err(
        "no_try",
        r#"
def load() -> Result[Int, Str]:
    return 1

def run() -> Result[Int, Str]:
    coord_x := try load()
    return coord_x

def main():
    _ := run()
"#,
    );
    assert!(e_try.contains("kein `try`"), "got:\n{e_try}");

    let e_or = expect_compile_err(
        "no_dot_or",
        r#"
def load() -> Result[Int, Str]:
    return 1

def main():
    coord_x := load().or(0)
    print(coord_x)
"#,
    );
    assert!(e_or.contains(".or(...)"), "got:\n{e_or}");

    let e_or_else = expect_compile_err(
        "no_dot_or_else",
        r#"
def load() -> Result[Int, Str]:
    return 1

def main():
    coord_x := load().or_else(0)
    print(coord_x)
"#,
    );
    assert!(e_or_else.contains(".or_else(...)"), "got:\n{e_or_else}");

    let e_if_bind = expect_compile_err(
        "no_if_bind",
        r#"
def get_nick() -> Str?:
    return "Luki"

def main():
    if nick := get_nick():
        print(nick)
"#,
    );
    assert!(e_if_bind.contains(":="), "got:\n{e_if_bind}");
}

#[test]
fn rejects_pipe_pipe_inside_compound_expressions_and_other_nested_uses() {
    let e_mid = expect_compile_err(
        "mid_expr_or",
        r#"
def load() -> Result[Int, Str]:
    return 5

def main():
    coord_x := 10 + load() || 0
    print(coord_x)
"#,
    );
    assert!(e_mid.contains("||"), "got:\n{e_mid}");

    let e_arg = expect_compile_err(
        "arg_expr_or",
        r#"
def load() -> Result[Int, Str]:
    return 5

def main():
    print(load() || 0)
"#,
    );
    assert!(e_arg.contains("||"), "got:\n{e_arg}");
}

#[test]
fn split_returns_use_declared_failure_type() {
    let source = r#"
def unsigned() -> Int || U64:
    fail 1

def large() -> Int || Int:
    fail 3000000000

def empty() -> Int || None:
    fail None

def negative() -> Int || Int:
    fail -7

def main():
    first := unsigned() || match:
        1: 11
        _: 0
    second := large() || match reason:
        _: reason
    third := empty() || 33
    fourth := negative() || match reason:
        _: reason
    print(first, second, third, fourth)
"#;
    let (ok, out, err) = run_hl("error_types", source, false);
    assert!(ok, "{err}");
    assert_eq!(out.trim(), "11 3000000000 33 -7");
    let wrong = source.replace("fail 3000000000", "fail true");
    let err = expect_compile_err("no_bool_into_int", &wrong);
    assert!(err.contains("bool") || err.contains("Bool"), "{err}");
    let indirect = source.replace("def large() -> Int || Int:\n    fail 3000000000",
        "def flag() -> Int || Bool:\n    fail true\n\ndef large() -> Int || Int:\n    return flag()?");
    let err = expect_compile_err("no_bool_into_int_propagation", &indirect);
    assert!(err.contains("bool") || err.contains("Bool"), "{err}");
}

#[test]
fn split_returns_reserve_fail_like_return() {
    for source in [
        "def main():\n    fail := 1\n",
        "def read(fail Int) -> Int:\n    return fail\n",
        "def fail() -> Int:\n    return 1\n",
        "def main():\n    value := read() || match fail:\n        _: fail - 1\n",
    ] {
        let err = expect_compile_err("reserved_fail", source);
        assert!(
            err.contains("`fail` ist ein reserviertes Schlüsselwort"),
            "{err}"
        );
    }
}

#[test]
fn split_returns_keep_legacy_result_variant_resolution() {
    let source = r#"
type Value one:
    Err(code Int)
    Ok(code Int)
    Other

def legacy(ok Bool) -> Result[Value, Int]:
    if ok:
        return Ok(5)
    return Err(4)

def current() -> Value || Int:
    fail 6

def main():
    first := legacy(false) || Value.Other
    second := legacy(true) || Value.Other
    third := current() || Value.Other
    print(first, second, third)
"#;
    let (ok, out, err) = run_hl("legacy_variants", source, false);
    assert!(ok, "{err}");
    assert_eq!(out.trim(), "Err(4) Ok(5) Other");
}

#[test]
fn split_returns_and_error_patterns() {
    let source = r#"
type ReadError one:
    Missing
    Invalid

type AppError one:
    Other
    from ReadError

def read(count Int) -> Int || ReadError:
    if count == 0:
        fail Missing
    if count < 0:
        fail ReadError.Invalid
    return count

def load(count Int) -> Int || AppError:
    return read(count)?

def convert() -> Int || AppError:
    fail ReadError.Invalid

def recover(count Int) -> Int || ReadError:
    value := read(count) || match failure:
        ReadError.Missing: 42
        _: fail failure
    return value

def text(ok Bool) -> Str || Str:
    if ok:
        return "ok"
    fail "error"

def main():
    first := load(0) || match:
        AppError.ReadError(_): 15
        AppError.Other: 2
    converted := convert() || match:
        AppError.ReadError(_): 15
        _: 0
    second := recover(0) || 0
    third := recover(-1) || 3
    fourth := load(7) || 0
    good := text(true) || "bad"
    bad := text(false) || match:
        "error": "fallback"
        _: "wrong"
    print(first, converted, second, third, fourth, good, bad)
"#;
    for prod in [false, true] {
        let (ok, out, err) = run_hl("split_returns", source, prod);
        assert!(ok, "{err}");
        assert_eq!(out.trim(), "15 15 42 3 7 ok fallback");
    }
}

#[test]
fn split_returns_reject_ambiguous_or_invalid_exits() {
    for (tag, signature, body, expected) in [
        ("plain", "Int", "fail 1", "-> Wert || Fehler"),
        ("optional", "Int?", "fail 1", "-> Wert || Fehler"),
        (
            "double",
            "Int || Str || Int",
            "return 1",
            "genau ein Fehlertyp",
        ),
        (
            "union",
            "Int || Str | Int",
            "return 1",
            "genau ein Fehlertyp",
        ),
        (
            "explicit",
            "Int || Str",
            "return Err(\"error\")",
            "fail fehler",
        ),
        ("wrapped", "Int || Str", "return Ok(1)", "return wert"),
        ("wrong_ok", "Int || Str", "return \"oops\"", "Int"),
        ("wrong_err", "Int || Str", "fail 42", "Str"),
        ("missing", "Int || Str", "fail", "Fehlerwert"),
    ] {
        let src = format!(
            "def checked() -> {signature}:\n    {body}\n\ndef main():\n    _ := checked()\n"
        );
        let err = expect_compile_err(tag, &src);
        assert!(err.contains(expected), "{tag}: {err}");
    }
}

#[test]
fn split_returns_require_explicit_propagation() {
    let source = r#"
def read() -> Int || Str:
    fail "missing"

def forward() -> Int || Str:
    return read()

def main():
    _ := forward()
"#;
    let err = expect_compile_err("split_forward", source);
    assert!(err.contains("return aufruf()?"), "{err}");
}

#[test]
fn split_returns_nested_results_and_legacy_calls() {
    let source = r#"
def inner_error() -> Result[Int, Str]:
    return Err("inner")

def fallback() -> Int || Str:
    return 22

def outer(ok Bool) -> Result[Int, Str] || Str:
    if ok:
        return inner_error()
    fail "outer"

def save() -> None || Str:
    return None

def main():
    save() || None
    good := outer(true) || fallback()
    bad := outer(false) || fallback()
    inner := good || 1
    other := bad || 2
    print(inner, other)
"#;
    let (ok, out, err) = run_hl("split_nested", source, false);
    assert!(ok, "{err}");
    assert_eq!(out.trim(), "1 22");
}

#[test]
fn lazy_fallback_operator_and_ignore_forms_work() {
    let src = r#"
type IoErr one:
    NotFound(path Str)
    DiskFull

def read_file(ok Bool) -> Result[Str, IoErr]:
    if not ok:
        return Err(IoErr.NotFound("missing.txt"))
    return "inhalt"

def delete_file(ok Bool) -> Result[None, IoErr]:
    if not ok:
        return Err(IoErr.NotFound("tmp.txt"))
    return None

def expensive_fallback(tag Str) -> Str:
    print("FALLBACK:", tag)
    return "ersatz-" + tag

def get_opt(present Bool) -> Str?:
    if present:
        return "vorhanden"
    return None

def load_guest(ok Bool) -> Str:
    return read_file(ok) || expensive_fallback("ret")

def main():
    first_arg := read_file(true) || expensive_fallback("never_result")
    second_arg := read_file(false) || expensive_fallback("used_result")
    counter := get_opt(true) || expensive_fallback("never_opt")
    item_d := get_opt(false) || expensive_fallback("used_opt")
    item_e := load_guest(true)
    item_f := load_guest(false)

    delete_file(false) || None
    _ := delete_file(false)

    print("a:", first_arg)
    print("b:", second_arg)
    print("c:", counter)
    print("d:", item_d)
    print("e:", item_e)
    print("f:", item_f)
"#;
    let (ok, stdout, stderr) = run_hl("lazy_fallback", src, false);
    assert!(ok, "stderr:\n{stderr}");
    assert!(
        !stdout.contains("FALLBACK: never_result"),
        "stdout:\n{stdout}"
    );
    assert!(!stdout.contains("FALLBACK: never_opt"), "stdout:\n{stdout}");
    assert!(
        stdout.contains("FALLBACK: used_result"),
        "stdout:\n{stdout}"
    );
    assert!(stdout.contains("FALLBACK: used_opt"), "stdout:\n{stdout}");
    assert!(stdout.contains("FALLBACK: ret"), "stdout:\n{stdout}");
    assert!(stdout.contains("a: inhalt"), "stdout:\n{stdout}");
    assert!(
        stdout.contains("b: ersatz-used_result"),
        "stdout:\n{stdout}"
    );
    assert!(stdout.contains("c: vorhanden"), "stdout:\n{stdout}");
    assert!(stdout.contains("d: ersatz-used_opt"), "stdout:\n{stdout}");
    assert!(stdout.contains("e: inhalt"), "stdout:\n{stdout}");
    assert!(stdout.contains("f: ersatz-ret"), "stdout:\n{stdout}");
}

#[test]
fn or_match_supports_value_return_break_continue_and_exhaustiveness() {
    let src = r#"
type IoErr one:
    NotFound(path Str)
    PermissionDenied(path Str)
    DiskFull

def load(code Int) -> Result[Str, IoErr]:
    if code == 1:
        return Err(IoErr.NotFound("a.txt"))
    if code == 2:
        return Err(IoErr.PermissionDenied("b.txt"))
    if code == 3:
        return Err(IoErr.DiskFull)
    return "ok"

def load_or_recover(code Int) -> Result[Str, IoErr]:
    text := load(code) || match err:
        IoErr.NotFound(_): "leer"
        IoErr.PermissionDenied(profile):
            print("denied:", profile)
            "gesperrt"
        _:
            print("fatal:", err)
            return Err(err)
    return text

def scan_loop() -> Int:
    total := 0
    for index_i in 0..5:
        val := load(index_i) || match failure:
            IoErr.NotFound(_): continue
            IoErr.PermissionDenied(_): "skip_ok"
            IoErr.DiskFull: break
        print("loop", index_i, val)
        total += 1
    return total

def main():
    r0 := load_or_recover(0) || "err"
    r1 := load_or_recover(1) || "err"
    r2 := load_or_recover(2) || "err"
    r3 := load_or_recover(3) || "propagated"
    cnt := scan_loop()
    print("r0:", r0, "r1:", r1, "r2:", r2, "r3:", r3, "cnt:", cnt)
"#;
    let (ok, stdout, stderr) = run_hl("or_match", src, false);
    assert!(ok, "stderr:\n{stderr}");
    assert!(stdout.contains("denied: b.txt"), "stdout:\n{stdout}");
    assert!(stdout.contains("fatal: DiskFull"), "stdout:\n{stdout}");
    assert!(stdout.contains("loop 0 ok"), "stdout:\n{stdout}");
    assert!(!stdout.contains("loop 1"), "stdout:\n{stdout}");
    assert!(stdout.contains("loop 2 skip_ok"), "stdout:\n{stdout}");
    assert!(!stdout.contains("loop 3"), "stdout:\n{stdout}");
    assert!(
        stdout.contains("r0: ok r1: leer r2: gesperrt r3: propagated cnt: 2"),
        "stdout:\n{stdout}"
    );

    let incomplete = r#"
type IoErr one:
    NotFound
    DiskFull

def load() -> Result[Str, IoErr]:
    return Err(IoErr.DiskFull)

def main():
    coord_x := load() || match err:
        IoErr.NotFound: "leer"
    print(coord_x)
"#;
    for src in [
        incomplete.to_owned(),
        incomplete.replace("match err:", "match:"),
    ] {
        let err = expect_compile_err("or_match_non_exhaustive", &src);
        assert!(err.contains("IoErr.DiskFull"), "got:\n{err}");
    }
}

#[test]
fn enforces_explicit_return_no_silent_discard_and_question_legality() {
    // Missing `return None` at end of `Result[None, E]`
    let e_ret_none = expect_compile_err(
        "missing_ret_none",
        r#"
type IoErr one:
    DiskFull

def save() -> Result[None, IoErr]:
    print("saving")

def main():
    save() || None
"#,
    );
    assert!(e_ret_none.contains("return None"), "got:\n{e_ret_none}");

    // `?` forbidden in non-failable function
    let e_q = expect_compile_err(
        "q_in_plain_fn",
        r#"
def load() -> Result[Int, Str]:
    return 1

def bad() -> Int:
    coord_x := load()?
    return coord_x

def main():
    print(bad())
"#,
    );
    assert!(e_q.contains("`?`"), "got:\n{e_q}");

    // `return Err(...)` forbidden in non-Result function
    let e_err = expect_compile_err(
        "err_in_plain_fn",
        r#"
def bad() -> Int:
    return Err("nope")

def main():
    print(bad())
"#,
    );
    assert!(e_err.contains("return Err(...)"), "got:\n{e_err}");

    // Silent Result discard forbidden
    let e_discard = expect_compile_err(
        "silent_discard",
        r#"
def delete_file() -> Result[None, Str]:
    return None

def main():
    delete_file()
"#,
    );
    assert!(
        e_discard.contains("nicht still weggeworfen"),
        "got:\n{e_discard}"
    );

    // Bare `expr?` forbidden when Ok type is NOT `None`
    let e_bare_q = expect_compile_err(
        "bare_q_non_none",
        r#"
def load() -> Result[Int, Str]:
    return 42

def caller() -> Result[None, Str]:
    load()?
    return None

def main():
    caller() || None
"#,
    );
    assert!(e_bare_q.contains("Erfolgstyp `None`"), "got:\n{e_bare_q}");

    // Nested Result[Result[...]] requires explicit Ok(...)
    let e_nested = expect_compile_err(
        "nested_res_implicit",
        r#"
def inner() -> Result[Int, Str]:
    return 1

def outer() -> Result[Result[Int, Str], Str]:
    return inner()

def main():
    _ := outer()
"#,
    );
    assert!(e_nested.contains("Ok(...)"), "got:\n{e_nested}");
}

#[test]
fn from_error_conversion_transitive_and_diamond_detection() {
    let src = r#"
type IoErr one:
    NotFound(path Str)

type NetErr one:
    Timeout(ms Int)
    from IoErr

type DbErr one:
    Down

type AppErr one:
    BadInput(msg Str)
    from NetErr
    from DbErr

def step_io() -> Result[Int, IoErr]:
    return Err(IoErr.NotFound("cfg.toml"))

def step_db() -> Result[Int, DbErr]:
    return Err(DbErr.Down)

def run_app(mode Int) -> Result[Int, AppErr]:
    if mode == 1:
        first_arg := step_io()?
        return first_arg
    if mode == 2:
        second_arg := step_db()?
        return second_arg
    if mode == 3:
        return Err(AppErr.BadInput("leer"))
    return 77

def main():
    x0 := run_app(0) || -1
    x1 := run_app(1) || match err:
        AppErr.NetErr(_): 10
        _: 0
    x2 := run_app(2) || match err:
        AppErr.DbErr(_): 20
        _: 0
    x3 := run_app(3) || match err:
        AppErr.BadInput(_): 30
        _: 0
    print("from:", x0, x1, x2, x3)
"#;
    let (ok, stdout, stderr) = run_hl("from_conv", src, false);
    assert!(ok, "stderr:\n{stderr}");
    assert!(stdout.contains("from: 77 10 20 30"), "stdout:\n{stdout}");

    // `from`-diamond must fail with clear Phos error!
    let e_diamond = expect_compile_err(
        "from_diamond",
        r#"
type IoErr one:
    NotFound

type NetErr one:
    Timeout
    from IoErr

type AppErr one:
    from IoErr
    from NetErr

def main():
    print("never")
"#,
    );
    assert!(e_diamond.contains("Fehler-Diamant"), "got:\n{e_diamond}");
    assert!(e_diamond.contains("IoErr"), "got:\n{e_diamond}");
}

#[test]
fn any_err_works_in_functions_and_main_exit_status() {
    let ok_src = r#"
type IoErr one:
    NotFound(path Str)

type DbErr one:
    Down

def read_cfg() -> Result[Str, IoErr]:
    return "ok-cfg"

def connect() -> Result[None, DbErr]:
    return None

def main() -> Result[None, AnyErr]:
    cfg := read_cfg()?
    connect()?
    print("boot:", cfg)
    return None
"#;
    let (ok, stdout, stderr) = run_hl("any_err_ok", ok_src, false);
    assert!(ok, "stderr:\n{stderr}");
    assert!(stdout.contains("boot: ok-cfg"), "stdout:\n{stdout}");

    let fail_src = r#"
type IoErr one:
    NotFound(path Str)

def read_cfg() -> Result[Str, IoErr]:
    return Err(IoErr.NotFound("app.toml"))

def main() -> Result[None, AnyErr]:
    cfg := read_cfg()?
    print(cfg)
    return None
"#;
    let (ok2, _stdout2, stderr2) = run_hl("any_err_fail", fail_src, false);
    assert!(!ok2, "main returning Err(AnyErr) must exit non-zero");
    assert!(stderr2.contains("Fehler:"), "stderr:\n{stderr2}");
    assert!(stderr2.contains("NotFound"), "stderr:\n{stderr2}");
}

#[test]
fn optionals_default_none_smart_cast_match_and_chains() {
    let src = r#"
type Profile all:
    name Str
    nickname Str?
    port Int?

def Profile.clear_nickname(self!mut):
    self.nickname = None

type User all:
    profile Profile?

def trim_demo(text Str) -> Str:
    return text!copy

def chain_borrowed(user User?) -> Str?:
    name := user?.profile?.nickname?
    return trim_demo(name)

def chain_owned(user User?!take) -> Str?:
    name := user?.profile?.nickname?
    return name

def find_nick(flag Bool) -> Result[Str?, Str]:
    if not flag:
        return None
    return "Luki"

def early_exit_demo(profile Profile) -> Str:
    if profile.nickname == None:
        return profile.name!copy
    return profile.nickname!copy

def main():
    p1 := Profile(name="Lukas")
    p2 := Profile(name="Lukas", nickname="Luki", port=8080)

    # Smart-Cast on field directly (str? and Int?)
    if p2.nickname != None:
        print("field_nick:", p2.nickname)
    if p2.port != None:
        next_port := p2.port + 1
        print("next_port:", next_port)

    # Smart-Cast on local variable (2-line form)
    nick := p2.nickname!copy
    if nick != None:
        print("local_nick:", nick)

    # Early-exit guard
    print("early1:", early_exit_demo(p1))
    print("early2:", early_exit_demo(p2))

    # Normal match on T? (None: + bare value binding)
    m1 := match p1.nickname!copy:
        None: "kein-nick"
        val: val
    m2 := match p2.nickname!copy:
        None: "kein-nick"
        val: val
    print("match:", m1, m2)

    # ?-chains on T? (both borrowed and owned)
    u_some := User(profile=Profile(name="Lukas", nickname="Luki"))
    u_none := User(profile=Profile(name="Lukas"))
    u_opt_some User? := u_some!copy
    u_opt_none User? := u_none!copy
    c1 := chain_borrowed(u_opt_some) || "leer"
    c2 := chain_borrowed(u_opt_none) || "leer"
    c3 := chain_owned(u_opt_some!take) || "leer"
    print("chains:", c1, c2, c3)

    # Result[T?, E] auto-Ok(Some) / Ok(None)
    fn1 := find_nick(true) || None
    fn2 := find_nick(false) || None
    fn1_val := fn1 || "none"
    fn2_val := fn2 || "none"
    print("res_opt:", fn1_val, fn2_val)
"#;
    let (ok_dev, out_dev, err_dev) = run_hl("optionals_full_dev", src, false);
    assert!(ok_dev, "dev stderr:\n{err_dev}");
    assert!(out_dev.contains("field_nick: Luki"), "out:\n{out_dev}");
    assert!(out_dev.contains("next_port: 8081"), "out:\n{out_dev}");
    assert!(out_dev.contains("local_nick: Luki"), "out:\n{out_dev}");
    assert!(out_dev.contains("early1: Lukas"), "out:\n{out_dev}");
    assert!(out_dev.contains("early2: Luki"), "out:\n{out_dev}");
    assert!(out_dev.contains("match: kein-nick Luki"), "out:\n{out_dev}");
    assert!(
        out_dev.contains("chains: Luki leer Luki"),
        "out:\n{out_dev}"
    );
    assert!(out_dev.contains("res_opt: Luki none"), "out:\n{out_dev}");

    // Prod build must produce identical output
    let (ok_prod, out_prod, err_prod) = run_hl("optionals_full_prod", src, true);
    assert!(ok_prod, "prod stderr:\n{err_prod}");
    assert_eq!(out_prod, out_dev);
}

#[test]
fn smart_cast_rejects_mutation_before_use() {
    // 1. Direct field mutation
    let e_field_mut = expect_compile_err(
        "sc_field_mut",
        r#"
type Profile all:
    name Str
    nickname Str?

def main():
    profile := Profile(name="Lukas", nickname="Luki")
    if profile.nickname != None:
        profile.nickname = None
        print(profile.nickname)
"#,
    );
    assert!(e_field_mut.contains("Smart-Cast"), "got:\n{e_field_mut}");

    // 2. Mutation of base object via `!mut`
    let e_base_mut = expect_compile_err(
        "sc_base_mut",
        r#"
type Profile all:
    name Str
    nickname Str?

def reset(profile Profile!mut):
    profile.nickname = None

def main():
    profile := Profile(name="Lukas", nickname="Luki")
    if profile.nickname != None:
        reset(profile!mut)
        print(profile.nickname)
"#,
    );
    assert!(e_base_mut.contains("Smart-Cast"), "got:\n{e_base_mut}");

    // 3. Mutating method call (`self!mut`)
    let e_method_mut = expect_compile_err(
        "sc_method_mut",
        r#"
type Profile all:
    name Str
    nickname Str?

def Profile.clear_nick(self!mut):
    self.nickname = None

def main():
    profile := Profile(name="Lukas", nickname="Luki")
    if profile.nickname != None:
        profile.clear_nick()
        print(profile.nickname)
"#,
    );
    assert!(e_method_mut.contains("Smart-Cast"), "got:\n{e_method_mut}");

    // 4. Local variable mutation
    let e_local_mut = expect_compile_err(
        "sc_local_mut",
        r#"
def main():
    nick Str? := "Luki"
    if nick != None:
        nick = None
        print(nick)
"#,
    );
    assert!(e_local_mut.contains("Smart-Cast"), "got:\n{e_local_mut}");
}

#[test]
fn enforces_outer_wrapper_rule_for_result_of_optional() {
    // Inside `-> Result[str?, IoErr]`, `?` on inner `str?` is forbidden!
    let e_inner_opt = expect_compile_err(
        "res_opt_inner_q",
        r#"
type IoErr one:
    NotFound

def get_opt() -> Str?:
    return "Luki"

def bad() -> Result[Str?, IoErr]:
    number := get_opt()?
    return number

def main():
    _ := bad()
"#,
    );
    assert!(
        e_inner_opt.contains("äußere-Hülle-Regel"),
        "got:\n{e_inner_opt}"
    );

    // Inside `-> str?`, `?` on `Result` is forbidden!
    let e_opt_res = expect_compile_err(
        "opt_fn_res_q",
        r#"
type IoErr one:
    NotFound

def load() -> Result[Str, IoErr]:
    return "hi"

def bad() -> Str?:
    number := load()?
    return number

def main():
    _ := bad()
"#,
    );
    assert!(e_opt_res.contains("äußere Hülle"), "got:\n{e_opt_res}");

    // Nested `int??` requires explicit `Some(...)`
    let e_nested_opt = expect_compile_err(
        "nested_opt_implicit",
        r#"
def bad() -> Int??:
    return 42

def main():
    _ := bad()
"#,
    );
    assert!(e_nested_opt.contains("Some(...)"), "got:\n{e_nested_opt}");
}

#[test]
fn nested_explicit_wrappers_else_smart_cast_cycle_and_prod_parity() {
    let src = r#"
type IoErr one:
    NotFound(path Str)

type AppErr one:
    Other
    from IoErr

def nested_res(mode Int) -> Result[Result[Int, Str], IoErr]:
    if mode == 0:
        return Err(IoErr.NotFound("x"))
    if mode == 1:
        return Ok(Err("inner"))
    return Ok(Ok(99))

def nested_opt(mode Int) -> Int??:
    if mode == 0:
        return None
    if mode == 1:
        return Some(None)
    return Some(Some(42))

def else_smart_cast(val Int?) -> Int:
    if val == None:
        return -1
    else:
        return val + 10

def run_all() -> Result[None, AnyErr]:
    nr := nested_res(2)?
    nr_val := nr || -1
    print("nested_res:", nr_val)
    print("nested_opt:", nested_opt(0), nested_opt(1), nested_opt(2))
    print("else_sc:", else_smart_cast(None), else_smart_cast(Some(5)))
    return None

def main() -> Result[None, AnyErr]:
    run_all()?
    return None
"#;
    let (ok_dev, out_dev, err_dev) = run_hl("nested_dev", src, false);
    assert!(ok_dev, "dev stderr:\n{err_dev}");
    assert!(out_dev.contains("nested_res: 99"), "out:\n{out_dev}");
    assert!(
        out_dev.contains("nested_opt: None Some(None) Some(Some(42))"),
        "out:\n{out_dev}"
    );
    assert!(out_dev.contains("else_sc: -1 15"), "out:\n{out_dev}");

    let (ok_prod, out_prod, err_prod) = run_hl("nested_prod", src, true);
    assert!(ok_prod, "prod stderr:\n{err_prod}");
    assert_eq!(out_prod, out_dev);

    // Cycle in `from` must be rejected
    let e_cycle = expect_compile_err(
        "from_cycle",
        r#"
type ErrA one:
    from ErrB

type ErrB one:
    from ErrA

def main():
    print("never")
"#,
    );
    assert!(e_cycle.contains("Zyklisches `from`"), "got:\n{e_cycle}");

    // Early-exit guard followed by mutation must reject subsequent smart-cast read
    let e_early_mut = expect_compile_err(
        "early_exit_mut",
        r#"
type Profile all:
    name Str
    nickname Str?

def bad() -> Str:
    profile := Profile(name="Lukas", nickname="Luki")
    if profile.nickname == None:
        return profile.name
    profile.nickname = None
    return profile.nickname!copy

def main():
    print(bad())
"#,
    );
    assert!(e_early_mut.contains("Smart-Cast"), "got:\n{e_early_mut}");
}

#[test]
fn smart_cast_requires_recheck_after_match_mutation() {
    let source = r#"
type Profile all:
    nickname Str?
def Profile.rename(self!mut):
    self.nickname = "New"
def main():
    profile := Profile(nickname="Old")
    if profile.nickname != None:
        match:
            _: profile.rename()
        if profile.nickname != None:
            print(profile.nickname)
"#;
    let stale = source.replace(
        "        if profile.nickname != None:\n            print(profile.nickname)",
        "        print(profile.nickname)",
    );
    for prod in [false, true] {
        let (ok, output, error) = run_hl("smart_cast_after_match", source, prod);
        assert!(ok, "{error}");
        assert_eq!(output, "New\n");

        let (root, pkg, driver) = temp_project("stale_smart_cast_after_match", &stale);
        let result = driver.run(&pkg.join("main.phos"), prod);
        std::fs::remove_dir_all(root).unwrap();
        let error = result.unwrap_err().render();
        assert!(error.contains("Smart-Cast"), "{error}");
    }
}
