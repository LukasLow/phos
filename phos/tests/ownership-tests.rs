use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use phos::driver::Driver;
use phos::fingerprint::compute_module_fingerprint;
use phos::lexer::lex;
use phos::parser::parse;

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn repo_root() -> PathBuf {
    crate::fixture_root()
}

fn make_temp_project(tag: &str, main_src: &str) -> (PathBuf, PathBuf, Driver) {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    let root = repo_root()
        .join("phos/target/test-work")
        .join(format!("owntest-{tag}-{nanos}-{seq}"));
    let cache = root.join("cache");
    let pkg = root.join("pkg");
    std::fs::create_dir_all(&pkg).unwrap();
    std::fs::write(
        pkg.join("phos.toml"),
        format!("[package]\nname = \"owntest\"\nnamespace = \"tests/{tag}_{seq}\"\n"),
    )
    .unwrap();
    std::fs::write(pkg.join("main.phos"), main_src).unwrap();
    let driver = Driver::with_cache_dir(cache).expect("driver");
    (root, pkg, driver)
}

fn run_ok(tag: &str, src: &str, prod: bool) -> String {
    let (root, pkg, driver) = make_temp_project(tag, src);
    let res = driver.run(&pkg.join("main.phos"), prod);
    let output = match res {
        Ok((out, _)) => {
            assert!(
                out.status.success(),
                "[{tag}] binary failed (prod={prod}):\nstderr:\n{}",
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8_lossy(&out.stdout).to_string()
        }
        Err(e) => {
            let _ = std::fs::remove_dir_all(&root);
            panic!(
                "[{tag}] expected compile success (prod={prod}), got:\n{}",
                e.render()
            );
        }
    };
    let _ = std::fs::remove_dir_all(&root);
    output
}

fn check_err(tag: &str, src: &str) -> String {
    let (root, pkg, driver) = make_temp_project(tag, src);
    let res = driver.check(&pkg.join("main.phos"));
    let rendered = match res {
        Ok(_) => {
            let _ = std::fs::remove_dir_all(&root);
            panic!("[{tag}] expected compile error, but succeeded!\nsource:\n{src}");
        }
        Err(e) => e.render(),
    };
    let _ = std::fs::remove_dir_all(&root);
    rendered
}

// ============================================================================
// 1. 0 Ausnahmen bei `self`: `self`/`self!read`, `self!mut`, `self!take`
// ============================================================================

#[test]
fn self_modes_read_mut_take_work_cleanly() {
    let src = r#"
type Counter all:
    value Int

def Counter.read_default(self) -> Int:
    return self.value

def Counter.read_explicit(self!read) -> Int:
    return self.value

def Counter.bump(self!mut, delta Int):
    self.value += delta

def Counter.bump_twice(self!mut, delta Int):
    self.bump(delta)
    self.bump(delta)

def Counter.into_value(self!take) -> Int:
    self.value += 1
    return self.value

def main():
    counter := Counter(value=10)
    print("r1:", counter.read_default(), "r2:", counter.read_explicit())
    counter.bump_twice(5)
    print("after:", counter.read_default())
    final_val := counter.into_value()
    print("final:", final_val)
"#;
    let out = run_ok("self_modes", src, false);
    assert!(out.contains("r1: 10 r2: 10"), "got:\n{out}");
    assert!(out.contains("after: 20"), "got:\n{out}");
    assert!(out.contains("final: 21"), "got:\n{out}");
}

#[test]
fn rejects_mutating_self_without_self_mut() {
    let cases = [
        (
            "self_field_assign",
            r#"
type Counter all:
    value Int

def Counter.inc(self, step Int):
    self.value = self.value + step

def main():
    counter := Counter(value=0)
    counter.inc(1)
"#,
        ),
        (
            "self_compound_assign",
            r#"
type Counter all:
    value Int

def Counter.inc(self, step Int):
    self.value += step

def main():
    counter := Counter(value=0)
    counter.inc(1)
"#,
        ),
        (
            "self_explicit_read_mutate",
            r#"
type Counter all:
    value Int

def Counter.inc(self!read, step Int):
    self.value += step

def main():
    counter := Counter(value=0)
    counter.inc(1)
"#,
        ),
        (
            "self_calls_self_mut_method",
            r#"
type Counter all:
    value Int

def Counter.inc(self!mut, step Int):
    self.value += step

def Counter.sneak(self):
    self.inc(1)

def main():
    counter := Counter(value=0)
    counter.sneak()
"#,
        ),
        (
            "self_passed_as_mut",
            r#"
type Counter all:
    value Int

def touch(counter Counter!mut):
    counter.value += 1

def Counter.sneak(self):
    touch(self!mut)

def main():
    counter := Counter(value=0)
    counter.sneak()
"#,
        ),
    ];

    for (tag, src) in cases {
        let err = check_err(tag, src);
        assert!(
            err.contains("self!mut"),
            "[{tag}] expected hint/error mentioning `self!mut`, got:\n{err}"
        );
    }
}

#[test]
fn rejects_self_mut_method_on_gross_and_read_param() {
    let gross_src = r#"
type Counter all:
    value Int

def Counter.inc(self!mut, step Int):
    self.value += step

def main():
    LIMIT := Counter(value=10)
    LIMIT.inc(5)
"#;
    let err_gross = check_err("self_mut_on_gross", gross_src);
    assert!(err_gross.contains("GROSS"), "got:\n{err_gross}");
    assert!(err_gross.contains("self!mut"), "got:\n{err_gross}");

    let read_param_src = r#"
type Counter all:
    value Int

def Counter.inc(self!mut, step Int):
    self.value += step

def try_mutate(counter Counter):
    counter.inc(5)

def main():
    counter := Counter(value=10)
    try_mutate(counter)
"#;
    let err_param = check_err("self_mut_on_read_param", read_param_src);
    assert!(err_param.contains("!read"), "got:\n{err_param}");
    assert!(err_param.contains("self!mut"), "got:\n{err_param}");
}

// ============================================================================
// 2. Klare Auto-Copy-Grenze (Primitive vs. kleine Structs wie Point/FileHandle)
// ============================================================================

#[test]
fn primitives_auto_copy_while_small_structs_read_borrow_and_never_copy_silently() {
    let src = r#"
type Point all:
    coord_x Int
    coord_y Int

type FileHandle all:
    fd I64

type Wrapper all:
    point Point
    handle FileHandle

def make_point(coord_x Int, coord_y Int) -> Point:
    return Point(coord_x=coord_x, coord_y=coord_y)

def take_handle(item_h FileHandle!take) -> I64:
    return item_h.fd

def main():
    # Primitives copy automatically and independently
    first_arg Int := 10
    second_arg := first_arg
    first_arg = 99
    item_f Float := 1.5
    item_g := item_f
    item_f = 9.5
    flag Bool := true
    flag_copy := flag
    flag = false
    print("prim:", first_arg, second_arg, item_f, item_g, flag, flag_copy)

    # Small structs (Point, FileHandle(fd I64)):
    # `other := profile` is first_arg Read-Borrow (`&profile`), `profile` stays alive!
    profile := Point(coord_x=3, coord_y=4)
    alias := profile
    print("borrow:", alias.coord_x, alias.coord_y, profile.coord_x, profile.coord_y)

    # After Read-Borrow is no longer used, `profile` can be mutated again
    copy_p := profile!copy
    profile.coord_x = 30
    print("after_copy_mut:", profile.coord_x, copy_p.coord_x)

    # Fresh values need NO `!take`; variables need `!take` or `!copy`
    items := [Point(coord_x=1, coord_y=2), make_point(5, 6)]
    items.append(Point(coord_x=7, coord_y=8))
    items.append(copy_p!take)
    items.append(profile!copy)

    sum := 0
    for item in items:
        sum += item.coord_x
    # `items` is still alive after `for item in items:` (Read-Borrow!)
    print("list_len:", len(items), "sum_x:", sum)

    # Struct fields & `!take` params accept fresh values without `!take` and vars with `!take`
    fh := FileHandle(fd=42)
    item_w := Wrapper(point=Point(coord_x=11, coord_y=22), handle=fh!take)
    print("wrapped:", item_w.point.coord_x, item_w.handle.fd)
    print("fresh_take:", take_handle(FileHandle(fd=77)))
"#;
    let dev_out = run_ok("autocopy_dev", src, false);
    assert!(
        dev_out.contains("prim: 99 10 9.5 1.5 false true"),
        "got:\n{dev_out}"
    );
    assert!(dev_out.contains("borrow: 3 4 3 4"), "got:\n{dev_out}");
    assert!(dev_out.contains("after_copy_mut: 30 3"), "got:\n{dev_out}");
    assert!(dev_out.contains("list_len: 5 sum_x: 46"), "got:\n{dev_out}");
    assert!(dev_out.contains("wrapped: 11 42"), "got:\n{dev_out}");
    assert!(dev_out.contains("fresh_take: 77"), "got:\n{dev_out}");

    let prod_out = run_ok("autocopy_prod", src, true);
    assert_eq!(prod_out, dev_out);
}

#[test]
fn rejects_mutating_small_struct_while_read_borrow_alias_is_active() {
    let src = r#"
type FileHandle all:
    fd I64

def main():
    fh := FileHandle(fd=7)
    alias := fh
    fh.fd = 8
    print(alias.fd)
"#;
    let err = check_err("small_struct_borrow_conflict", src);
    assert!(
        err.contains("E0506") || err.contains("E0502") || err.contains("Lesezugriff"),
        "expected borrow conflict error for small struct FileHandle(fd I64), got:\n{err}"
    );
}

#[test]
fn rejects_mutating_through_read_borrow_alias() {
    let src = r#"
type Point all:
    coord_x Int
    coord_y Int

def main():
    profile := Point(coord_x=1, coord_y=2)
    alias := profile
    alias.coord_x = 5
    print(alias.coord_x)
"#;
    let err = check_err("mutate_read_alias", src);
    assert!(err.contains("!read"), "got:\n{err}");
}

#[test]
fn rejects_passing_non_primitive_var_without_take_to_take_param_struct_field_or_append() {
    let take_param_src = r#"
type FileHandle all:
    fd I64

def store(item_h FileHandle!take):
    print(item_h.fd)

def main():
    fh := FileHandle(fd=9)
    store(fh)
"#;
    let err1 = check_err("missing_take_param", take_param_src);
    assert!(err1.contains("!take"), "got:\n{err1}");

    let struct_field_src = r#"
type Point all:
    coord_x Int
    coord_y Int

type Holder all:
    pt Point

def main():
    profile := Point(coord_x=1, coord_y=2)
    item_h := Holder(pt=profile)
    print(item_h.pt.coord_x)
"#;
    let err2 = check_err("missing_take_struct_field", struct_field_src);
    assert!(err2.contains("!take"), "got:\n{err2}");
    assert!(err2.contains("Struct-Feld"), "got:\n{err2}");

    let append_src = r#"
type Point all:
    coord_x Int
    coord_y Int

def main():
    profile := Point(coord_x=1, coord_y=2)
    items := [Point(coord_x=0, coord_y=0)]
    items.append(profile)
    print(len(items))
"#;
    let err3 = check_err("missing_take_append", append_src);
    assert!(err3.contains("!take"), "got:\n{err3}");
}

// ============================================================================
// 3. Übergabe-Modi & Attachments (`!read`, `!mut`, `!take`, `!copy`, `!drop`)
// ============================================================================

#[test]
fn gross_allows_read_copy_take_drop_but_rejects_mut() {
    let ok_src = r#"
type User all:
    name Str
    score Int

def render(person User!read):
    print("read:", person.name)

def consume(person User!take):
    print("take:", person.name)

def main():
    ADMIN := User(name="Ada", score=99)
    render(ADMIN)
    BACKUP := ADMIN!copy
    consume(ADMIN!take)
    print("backup:", BACKUP.name)
    BACKUP!drop
"#;
    let out = run_ok("gross_valid", ok_src, false);
    assert!(out.contains("read: Ada"), "got:\n{out}");
    assert!(out.contains("take: Ada"), "got:\n{out}");
    assert!(out.contains("backup: Ada"), "got:\n{out}");

    let bad_src = r#"
type User all:
    name Str
    score Int

def level_up(person User!mut):
    person.score += 10

def main():
    ADMIN := User(name="Ada", score=99)
    level_up(ADMIN!mut)
"#;
    let err = check_err("gross_mut_rejected", bad_src);
    assert!(err.contains("GROSS"), "got:\n{err}");
    assert!(err.contains("!mut"), "got:\n{err}");
}

#[test]
fn rejects_missing_mut_at_callsite_and_drop_on_borrowed_and_use_after_drop() {
    let missing_mut = r#"
type User all:
    score Int

def bump(person User!mut):
    person.score += 1

def main():
    person := User(score=1)
    bump(person)
"#;
    let err1 = check_err("missing_mut_call", missing_mut);
    assert!(err1.contains("!mut"), "got:\n{err1}");

    let drop_borrowed = r#"
type User all:
    score Int

def peek(person User):
    person!drop

def main():
    person := User(score=1)
    peek(person)
"#;
    let err2 = check_err("drop_borrowed", drop_borrowed);
    assert!(err2.contains("!drop"), "got:\n{err2}");

    let use_after_drop = r#"
type User all:
    name Str

def main():
    person := User(name="Ada")
    person!drop
    print(person.name)
"#;
    let err3 = check_err("use_after_drop", use_after_drop);
    assert!(err3.contains("E0382"), "got:\n{err3}");
    assert!(err3.contains("!drop"), "got:\n{err3}");
}

#[test]
fn nested_mut_borrow_forwarding_works() {
    let src = r#"
type User all:
    score Int

def inner(person User!mut):
    person.score += 5

def outer(person User!mut):
    inner(person!mut)
    inner(person!mut)

def main():
    person := User(score=10)
    outer(person!mut)
    print("score:", person.score)
"#;
    let out = run_ok("nested_mut", src, false);
    assert!(out.contains("score: 20"), "got:\n{out}");
}

// ============================================================================
// 4. Rückgabetypen (`!read` / `!mut` nur bei Methoden) & Struct-/Enum-Felder
// ============================================================================

#[test]
fn method_borrowed_read_and_mut_returns_work() {
    let src = r#"
type Point all:
    coord_x Int
    coord_y Int

type Holder all:
    label Str
    pt Point

def Holder.label_ref(self) -> Str!read:
    return self.label

def Holder.point_mut(self!mut) -> Point!mut:
    return self.pt

def make_label() -> Str!take:
    return "owned"

def main():
    item_h := Holder(label="alpha", pt=Point(coord_x=1, coord_y=2))
    lbl := item_h.label_ref()
    print("lbl:", lbl)
    p_ref := item_h.point_mut()
    p_ref.coord_x = 42
    print("pt:", item_h.pt.coord_x, item_h.pt.coord_y)
    print("owned:", make_label())
"#;
    let out = run_ok("method_borrowed_returns", src, false);
    assert!(out.contains("lbl: alpha"), "got:\n{out}");
    assert!(out.contains("pt: 42 2"), "got:\n{out}");
    assert!(out.contains("owned: owned"), "got:\n{out}");
}

#[test]
fn rejects_borrowed_return_on_free_fns_and_mismatched_self_and_borrow_fields() {
    let free_read = r#"
def first(first_arg Str) -> Str!read:
    return first_arg

def main():
    item_s := "hi"
    print(first(item_s))
"#;
    let err1 = check_err("free_fn_read_ret", free_read);
    assert!(err1.contains("!read"), "got:\n{err1}");
    assert!(err1.contains("Methoden mit `self`"), "got:\n{err1}");

    let free_mut = r#"
def mut_first(first_arg Str!mut) -> Str!mut:
    return first_arg

def main():
    item_s := "hi"
    print(mut_first(item_s!mut))
"#;
    let err2 = check_err("free_fn_mut_ret", free_mut);
    assert!(err2.contains("!mut"), "got:\n{err2}");

    let bad_self_for_mut_ret = r#"
type Holder all:
    name Str

def Holder.name_mut(self) -> Str!mut:
    return self.name

def main():
    item_h := Holder(name="x")
    print(item_h.name_mut())
"#;
    let err3 = check_err("mut_ret_without_self_mut", bad_self_for_mut_ret);
    assert!(err3.contains("self!mut"), "got:\n{err3}");

    let struct_borrow_field = r#"
type User all:
    name Str

type View all:
    owner User!read

def main():
    print("x")
"#;
    let err4 = check_err("struct_read_field", struct_borrow_field);
    assert!(err4.contains("!read"), "got:\n{err4}");
    assert!(err4.contains("Struct-Feld"), "got:\n{err4}");

    let enum_borrow_field = r#"
type User all:
    name Str

type Ref one:
    Held(owner User!mut)

def main():
    print("x")
"#;
    let err5 = check_err("enum_mut_field", enum_borrow_field);
    assert!(err5.contains("!mut"), "got:\n{err5}");
    assert!(err5.contains("Enum-Feld"), "got:\n{err5}");
}

// ============================================================================
// 5. `__before_free__(self!mut)` & `close(self!take) -> Result[None, Err]`
// ============================================================================

#[test]
fn before_free_and_close_self_take_prevent_double_close_in_dev_and_prod() {
    let src = r#"
type FileHandle all:
    fd I64
    closed Bool

def FileHandle.__before_free__(self!mut):
    if not self.closed:
        print("before_free fd:", self.fd)
        self.closed = true

def FileHandle.close(self!take) -> Result[None, Str]:
    if self.closed:
        return Err("bereits geschlossen")
    print("explicit_close fd:", self.fd)
    self.closed = true
    return None

def open_handle(fd I64) -> FileHandle:
    # Return transfers ownership: __before_free__ must NOT run here!
    fh := FileHandle(fd=fd, closed=false)
    return fh

def sink_handle(item_h FileHandle!take):
    print("in_sink fd:", item_h.fd)

def fail_early() -> Result[Int, Str]:
    return Err("boom")

def run_with_early_err() -> Result[Int, Str]:
    temp := open_handle(30)
    print("opened_temp:", temp.fd)
    val := fail_early()?
    return val

def main():
    # 1. Explicit !drop runs __before_free__ immediately (before "after_drop")
    h1 := open_handle(10)
    h1!drop
    print("after_drop_10")

    # 2. Ownership transfer (!take) runs __before_free__ only at sink'item_s block end
    h2 := open_handle(20)
    print("before_sink_20")
    sink_handle(h2!take)
    print("after_sink_20")

    # 3. Early error via `?` still runs __before_free__ on temp (fd 30)
    res := run_with_early_err() || -1
    print("early_err_res:", res)

    # 4. Explicit close(self!take) marks closed -> __before_free__ does NOT double-close!
    h4 := open_handle(40)
    close_res := h4.close()
    print("close_res:", close_res)
"#;
    let dev_out = run_ok("drop_close_dev", src, false);
    let lines: Vec<&str> = dev_out.lines().collect();
    assert_eq!(
        lines,
        vec![
            "before_free fd: 10",
            "after_drop_10",
            "before_sink_20",
            "in_sink fd: 20",
            "before_free fd: 20",
            "after_sink_20",
            "opened_temp: 30",
            "before_free fd: 30",
            "early_err_res: -1",
            "explicit_close fd: 40",
            "close_res: Ok(())",
        ],
        "unexpected lifecycle trace:\n{dev_out}"
    );

    let prod_out = run_ok("drop_close_prod", src, true);
    assert_eq!(prod_out, dev_out);
}

#[test]
fn rejects_invalid_before_free_and_use_after_close_self_take() {
    let missing_mut = r#"
type FileHandle all:
    fd I64

def FileHandle.__before_free__(self):
    print(self.fd)

def main():
    item_f := FileHandle(fd=1)
    print(item_f.fd)
"#;
    let err1 = check_err("before_free_no_mut", missing_mut);
    assert!(err1.contains("self!mut"), "got:\n{err1}");

    let with_ret = r#"
type FileHandle all:
    fd I64

def FileHandle.__before_free__(self!mut) -> Int:
    return 0

def main():
    item_f := FileHandle(fd=1)
    print(item_f.fd)
"#;
    let err2 = check_err("before_free_with_ret", with_ret);
    assert!(err2.contains("__before_free__"), "got:\n{err2}");

    let manual_call = r#"
type FileHandle all:
    fd I64

def FileHandle.__before_free__(self!mut):
    print(self.fd)

def main():
    item_f := FileHandle(fd=1)
    item_f.__before_free__()
"#;
    let err3 = check_err("before_free_manual_call", manual_call);
    assert!(err3.contains("__before_free__"), "got:\n{err3}");

    let use_after_close = r#"
type FileHandle all:
    fd I64
    closed Bool

def FileHandle.close(self!take) -> Result[None, Str]:
    self.closed = true
    return None

def main():
    item_f := FileHandle(fd=1, closed=false)
    _result := item_f.close()
    print(item_f.fd)
"#;
    let err4 = check_err("use_after_close_take", use_after_close);
    assert!(err4.contains("E0382"), "got:\n{err4}");
}

#[test]
fn inline_before_free_and_owned_resource_field_drop_order() {
    let src = r#"
type Resource all:
    name Str

def Resource.__before_free__(self!mut):
    print("drop_res:", self.name)

type Session all:
    first Resource
    second Resource

def Session.__before_free__(self!mut):
    print("drop_session:", self.first.name, self.second.name)

def main():
    item_s := Session(first=Resource(name="A"), second=Resource(name="B"))
    print("active:", item_s.first.name, item_s.second.name)
"#;
    let out = run_ok("drop_field_order", src, false);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(
        lines,
        vec![
            "active: A B",
            "drop_session: A B",
            "drop_res: A",
            "drop_res: B",
        ],
        "expected outer hook while fields intact, then fields dropped deterministically:\n{out}"
    );
}

#[test]
fn rejects_mutating_owner_while_method_read_return_is_active_and_self_take_borrowed_return() {
    let mutate_while_ret_borrowed = r#"
type Holder all:
    label Str

def Holder.label_ref(self) -> Str!read:
    return self.label

def main():
    item_h := Holder(label="alpha")
    lbl := item_h.label_ref()
    item_h.label = "beta"
    print(lbl)
"#;
    let err1 = check_err(
        "mutate_while_method_ret_borrowed",
        mutate_while_ret_borrowed,
    );
    assert!(
        err1.contains("E0506") || err1.contains("E0502") || err1.contains("Lesezugriff"),
        "got:
{err1}"
    );

    let self_take_ret_read = r#"
type Holder all:
    label Str

def Holder.bad_ref(self!take) -> Str!read:
    return self.label

def main():
    item_h := Holder(label="alpha")
    print(item_h.bad_ref())
"#;
    let err2 = check_err("self_take_ret_read", self_take_ret_read);
    assert!(
        err2.contains("self!take"),
        "got:
{err2}"
    );
    assert!(
        err2.contains("!read"),
        "got:
{err2}"
    );
}

#[test]
fn primitive_mut_param_updates_caller_variable() {
    let src = r#"
def add_ten(number Int!mut):
    number += 10

def set_val(number Int!mut, val Int):
    number = val

def main():
    coord_x := 5
    add_ten(coord_x!mut)
    print("after_add:", coord_x)
    set_val(coord_x!mut, 42)
    print("after_set:", coord_x)
"#;
    let out = run_ok("primitive_mut_param", src, false);
    assert!(
        out.contains("after_add: 15"),
        "got:
{out}"
    );
    assert!(
        out.contains("after_set: 42"),
        "got:
{out}"
    );
}

// ============================================================================
// 6. Fingerprint Head-Hash Integration
// ============================================================================

#[test]
fn head_hash_reflects_self_param_and_return_ownership_modes() {
    let parse_fp = |src: &str| {
        let toks = lex(src, "fp.phos").unwrap();
        let prog = parse(toks, "fp.phos").unwrap();
        compute_module_fingerprint(&prog).module_head_hash
    };

    let h_self_default = parse_fp(
        "type S all:\n    coord_x Int\ndef S.item_m(self) -> Int:\n    return self.coord_x\n",
    );
    let h_self_read = parse_fp(
        "type S all:\n    coord_x Int\ndef S.item_m(self!read) -> Int:\n    return self.coord_x\n",
    );
    let h_self_mut = parse_fp(
        "type S all:\n    coord_x Int\ndef S.item_m(self!mut) -> Int:\n    return self.coord_x\n",
    );
    let h_self_take = parse_fp(
        "type S all:\n    coord_x Int\ndef S.item_m(self!take) -> Int:\n    return self.coord_x\n",
    );

    assert_eq!(
        h_self_default, h_self_read,
        "`self` and `self!read` must share head hash"
    );
    assert_ne!(h_self_default, h_self_mut);
    assert_ne!(h_self_default, h_self_take);
    assert_ne!(h_self_mut, h_self_take);

    let h_ret_owned = parse_fp(
        "type S all:\n    coord_x Str\ndef S.item_g(self) -> Str:\n    return self.coord_x!copy\n",
    );
    let h_ret_take = parse_fp(
        "type S all:\n    coord_x Str\ndef S.item_g(self) -> Str!take:\n    return self.coord_x!copy\n",
    );
    let h_ret_read = parse_fp(
        "type S all:\n    coord_x Str\ndef S.item_g(self) -> Str!read:\n    return self.coord_x\n",
    );

    assert_eq!(
        h_ret_owned, h_ret_take,
        "`-> str` and `-> str!take` must share head hash"
    );
    assert_ne!(h_ret_owned, h_ret_read);
}

#[test]
fn third_acquisition_failure_releases_locals_in_reverse_order() {
    let src = r#"
type Resource all:
    name Str

def Resource.__before_free__(self!mut):
    print("release", self.name)

type Session all:
    first Resource
    second Resource
    third Resource

def Session.__before_free__(self!mut):
    print("release session")

def acquire(name Str) -> Result[Resource, Str]:
    print("acquire", name)
    if name == "C":
        return Err("failed")
    return Resource(name=name!copy)

def open_session() -> Result[Session, Str]:
    first := acquire("A")?
    second := acquire("B")?
    third := acquire("C")?
    return Session(first=first!take, second=second!take, third=third!take)

def main():
    result := open_session()
    print("returned", result)
"#;
    for prod in [false, true] {
        let out = run_ok("third_acquisition_failure", src, prod);
        assert_eq!(
            out.lines().collect::<Vec<_>>(),
            [
                "acquire A",
                "acquire B",
                "acquire C",
                "release B",
                "release A",
                r#"returned Err("failed")"#
            ],
        );
    }
}
