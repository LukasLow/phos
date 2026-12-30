use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use phos::driver::Driver;

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn repo_root() -> PathBuf {
    crate::fixture_root()
}

fn make_temp_project(tag: &str, files: &[(&str, &str)]) -> (PathBuf, PathBuf, Driver) {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    let root = repo_root()
        .join("phos/target/test-work")
        .join(format!("matchtest-{tag}-{nanos}-{seq}"));
    let cache = root.join("cache");
    let pkg = root.join("pkg");
    std::fs::create_dir_all(&pkg).unwrap();
    std::fs::write(
        pkg.join("phos.toml"),
        format!("[package]\nname = \"matchtest\"\nnamespace = \"tests/{tag}_{seq}\"\n"),
    )
    .unwrap();
    for (rel, content) in files {
        let full = pkg.join(rel);
        if let Some(parent) = full.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(full, content).unwrap();
    }
    let driver = Driver::with_cache_dir(cache).expect("driver");
    (root, pkg, driver)
}

fn run_with_warnings(tag: &str, files: &[(&str, &str)], prod: bool) -> (String, Vec<String>) {
    let (root, pkg, driver) = make_temp_project(tag, files);
    let res = driver.run(&pkg.join("main.phos"), prod);
    let out = match res {
        Ok((output, stats)) => {
            assert!(
                output.status.success(),
                "[{tag}] binary failed (prod={prod}):\nstderr:\n{}",
                String::from_utf8_lossy(&output.stderr)
            );
            (
                String::from_utf8_lossy(&output.stdout).to_string(),
                stats.warnings,
            )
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
    out
}

fn run_dev_and_prod(tag: &str, files: &[(&str, &str)]) -> (String, Vec<String>) {
    let (dev_out, dev_warnings) = run_with_warnings(&format!("{tag}_dev"), files, false);
    let (prod_out, prod_warnings) = run_with_warnings(&format!("{tag}_prod"), files, true);
    assert_eq!(
        prod_out, dev_out,
        "[{tag}] prod output differed from dev output"
    );
    assert_eq!(
        prod_warnings.len(),
        dev_warnings.len(),
        "[{tag}] warning count differed between dev and prod: dev={dev_warnings:?} prod={prod_warnings:?}"
    );
    (dev_out, dev_warnings)
}

fn check_ok_warnings(tag: &str, src: &str) -> Vec<String> {
    let (root, pkg, driver) = make_temp_project(tag, &[("main.phos", src)]);
    let res = driver.check(&pkg.join("main.phos"));
    let warnings = match res {
        Ok(stats) => stats.warnings,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&root);
            panic!("[{tag}] expected check success, got:\n{}", e.render());
        }
    };
    let _ = std::fs::remove_dir_all(&root);
    warnings
}

fn check_err(tag: &str, src: &str) -> String {
    let (root, pkg, driver) = make_temp_project(tag, &[("main.phos", src)]);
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
// 1. Default read-borrow match on existing non-primitives (Dev & Prod + Hook)
// ============================================================================

#[test]
fn match_default_borrows_sum_and_optional_with_release_hook_in_dev_and_prod() {
    let src = r#"
type Handle all:
    fd I64

def Handle.__before_free__(self!mut):
    print("free:", self.fd)

type Slot one:
    Open(handle Handle)
    Closed

type Wrapper all:
    slot Slot

def read_slot(slot Slot) -> I64:
    return match slot:
        Open(handle): handle.fd
        Closed: -1

def main():
    slot Slot := Open(Handle(fd=10))
    match slot:
        Open(handle): print("stmt_sum:", handle.fd)
        Closed: print("closed")
    val_sum := match slot:
        Open(handle): handle.fd + 1
        Closed: 0
    print("expr_sum:", val_sum)
    print("param_sum:", read_slot(slot))
    match slot!read:
        Open(handle): print("explicit_read:", handle.fd)
        Closed: print("closed")
    slot!drop
    print("after_slot_drop")

    opt_handle Handle? := Handle(fd=20)
    match opt_handle:
        None: print("none")
        handle: print("stmt_opt:", handle.fd)
    val_opt := match opt_handle:
        None: -1
        Some(handle): handle.fd + 2
    print("expr_opt:", val_opt)
    opt_handle!drop
    print("after_opt_drop")

    wrap := Wrapper(slot=Slot.Open(Handle(fd=30)))
    match wrap.slot:
        Open(handle): print("field_sum:", handle.fd)
        Closed: print("closed")
    wrap!drop
    print("after_wrap_drop")
"#;
    let (out, warnings) = run_dev_and_prod("match_default_borrow_hook", &[("main.phos", src)]);
    assert!(warnings.is_empty(), "unexpected warnings: {warnings:?}");
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(
        lines,
        vec![
            "stmt_sum: 10",
            "expr_sum: 11",
            "param_sum: 10",
            "explicit_read: 10",
            "free: 10",
            "after_slot_drop",
            "stmt_opt: 20",
            "expr_opt: 22",
            "free: 20",
            "after_opt_drop",
            "field_sum: 30",
            "free: 30",
            "after_wrap_drop",
        ],
        "unexpected lifecycle trace:\n{out}"
    );
}

// ============================================================================
// 2. Ownership transfer via `!take` + binding `!drop` (Dev & Prod + Hook)
// ============================================================================

#[test]
fn match_take_transfers_ownership_and_allows_binding_drop_in_dev_and_prod() {
    let src = r#"
type Handle all:
    fd I64

def Handle.__before_free__(self!mut):
    print("free:", self.fd)

type Slot one:
    Open(handle Handle)
    Closed

def sink(handle Handle!take):
    print("sink:", handle.fd)

def open_handle(fd I64) -> Handle:
    return Handle(fd=fd)

def main():
    # 1. Sum type with `!take` + immediate `!drop` on binding
    s1 Slot := Open(open_handle(11))
    match s1!take:
        Open(handle):
            print("before_drop_11:", handle.fd)
            handle!drop
            print("after_drop_11")
        Closed: print("closed")

    # 2. Optional with `!take` + bare binding `!drop`
    o1 Handle? := open_handle(22)
    match o1!take:
        None: print("none")
        handle:
            print("before_drop_22:", handle.fd)
            handle!drop
            print("after_drop_22")

    # 3. Optional with `!take` + `Some(handle)` forwarding via `!take`
    o2 Handle? := open_handle(33)
    match o2!take:
        Some(handle):
            sink(handle!take)
            print("after_sink_33")
        None: print("none")

    # 4. Expression match with `!take` returning moved binding
    o3 Handle? := open_handle(44)
    extracted := match o3!take:
        None: open_handle(99)
        handle: handle
    print("extracted:", extracted.fd)
    extracted!drop
    print("after_extracted_drop")
"#;
    let (out, warnings) = run_dev_and_prod("match_take_drop_hook", &[("main.phos", src)]);
    assert!(warnings.is_empty(), "unexpected warnings: {warnings:?}");
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(
        lines,
        vec![
            "before_drop_11: 11",
            "free: 11",
            "after_drop_11",
            "before_drop_22: 22",
            "free: 22",
            "after_drop_22",
            "sink: 33",
            "free: 33",
            "after_sink_33",
            "extracted: 44",
            "free: 44",
            "after_extracted_drop",
        ],
        "unexpected lifecycle trace:\n{out}"
    );
}

#[test]
fn match_rejects_drop_and_take_on_borrowed_bindings_and_use_after_take() {
    let drop_on_default_borrow = r#"
type Handle all:
    fd I64

type Slot one:
    Open(handle Handle)
    Closed

def main():
    slot Slot := Open(Handle(fd=1))
    match slot:
        Open(handle): handle!drop
        Closed: print("closed")
"#;
    let err1 = check_err("drop_default_match", drop_on_default_borrow);
    assert!(err1.contains("!drop"), "got:\n{err1}");

    let take_on_default_borrow = r#"
type Handle all:
    fd I64

type Slot one:
    Open(handle Handle)
    Closed

def sink(handle Handle!take):
    print(handle.fd)

def main():
    slot Slot := Open(Handle(fd=1))
    match slot:
        Open(handle): sink(handle!take)
        Closed: print("closed")
"#;
    let err2 = check_err("take_default_match", take_on_default_borrow);
    assert!(err2.contains("!take"), "got:\n{err2}");

    let use_after_match_take = r#"
type Handle all:
    fd I64

type Slot one:
    Open(handle Handle)
    Closed

def main():
    slot Slot := Open(Handle(fd=1))
    match slot!take:
        Open(handle): print(handle.fd)
        Closed: print("closed")
    match slot:
        Open(handle): print(handle.fd)
        Closed: print("closed")
"#;
    let err3 = check_err("use_after_match_take", use_after_match_take);
    assert!(err3.contains("E0382"), "got:\n{err3}");

    let take_on_borrowed_param = r#"
type Handle all:
    fd I64

type Slot one:
    Open(handle Handle)
    Closed

def consume(slot Slot):
    match slot!take:
        Open(handle): handle!drop
        Closed: print("closed")

def main():
    slot Slot := Open(Handle(fd=1))
    consume(slot)
"#;
    let err4 = check_err("take_on_read_param", take_on_borrowed_param);
    assert!(err4.contains("!take"), "got:\n{err4}");
}

// ============================================================================
// 3. Mutable borrow via `!mut` (Dev & Prod + Hook + Rejections)
// ============================================================================

#[test]
fn match_mut_borrows_mutably_across_sum_optional_primitives_and_hook_in_dev_and_prod() {
    let src = r#"
type Account all:
    name Str
    score I64

def Account.__before_free__(self!mut):
    print("free_acc:", self.name, self.score)

def Account.add_points(self!mut, delta I64):
    self.score += delta

def boost(acc Account!mut, delta I64):
    acc.score += delta

type Entry one:
    UserEntry(account Account)
    Counter(count Int)
    Empty

def main():
    # 1. Sum type with `self!mut` method and primitive mutation
    e1 Entry := UserEntry(Account(name="Ada", score=10))
    updated := match e1!mut:
        UserEntry(account):
            account.add_points(15)
            true
        Counter(count):
            count += 1
            true
        Empty: false
    print("updated:", updated)
    match e1:
        UserEntry(account): print("after_method:", account.name, account.score)
        Counter(count): print("count:", count)
        Empty: print("empty")
    e1!drop
    print("after_e1_drop")

    # 2. Primitive variant mutated in place
    e2 Entry := Counter(5)
    match e2!mut:
        UserEntry(account): account.add_points(1)
        Counter(count): count += 7
        Empty: print("empty")
    match e2:
        UserEntry(_): print("user")
        Counter(count): print("counter_after:", count)
        Empty: print("empty")

    # 3. Optional non-primitive forwarded to `!mut` function
    opt_acc Account? := Account(name="Grace", score=20)
    match opt_acc!mut:
        None: print("none")
        account: boost(account!mut, 5)
    match opt_acc:
        None: print("none")
        account: print("opt_acc_after:", account.name, account.score)
    opt_acc!drop
    print("after_opt_acc_drop")

    # 4. Optional primitive direct assignment and compound assignment
    opt_num Int? := 4
    match opt_num!mut:
        None: print("none")
        val: val = val + 38
    num_after := opt_num || 0
    print("opt_num_after:", num_after)

    # 5. Built-in mutating method on Optional List
    opt_list List[Int]? := [1, 2]
    match opt_list!mut:
        None: print("none")
        items: items.append(3)
    match opt_list:
        None: print("none")
        items: print("opt_list_len:", len(items))
"#;
    let (out, warnings) = run_dev_and_prod("match_mut_full", &[("main.phos", src)]);
    assert!(
        warnings.is_empty(),
        "expected zero warnings when mutating, got: {warnings:?}"
    );
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(
        lines,
        vec![
            "updated: true",
            "after_method: Ada 25",
            "free_acc: Ada 25",
            "after_e1_drop",
            "counter_after: 12",
            "opt_acc_after: Grace 25",
            "free_acc: Grace 25",
            "after_opt_acc_drop",
            "opt_num_after: 42",
            "opt_list_len: 3",
        ],
        "unexpected output:\n{out}"
    );
}

#[test]
fn match_mut_rejects_invalid_targets_and_drop_on_mut_binding() {
    let mut_on_default_borrow = r#"
type User all:
    score I64

def User.add(self!mut, delta I64):
    self.score += delta

type Box one:
    One(user User)

def main():
    box Box := One(User(score=1))
    match box:
        One(user): user.add(2)
"#;
    let err1 = check_err("mut_in_read_match", mut_on_default_borrow);
    assert!(
        err1.contains("!read") || err1.contains("!mut"),
        "got:\n{err1}"
    );

    let mut_on_const = r#"
type User all:
    score I64

type Box one:
    One(user User)

def main():
    BOX Box := One(User(score=1))
    match BOX!mut:
        One(user): user.score += 1
"#;
    let err2 = check_err("mut_match_on_const", mut_on_const);
    assert!(
        err2.contains("GROSS") || err2.contains("!mut"),
        "got:\n{err2}"
    );

    let mut_on_read_param = r#"
type User all:
    score I64

type Box one:
    One(user User)

def touch(box Box):
    match box!mut:
        One(user): user.score += 1

def main():
    box Box := One(User(score=1))
    touch(box)
"#;
    let err3 = check_err("mut_match_on_read_param", mut_on_read_param);
    assert!(
        err3.contains("!read") || err3.contains("!mut"),
        "got:\n{err3}"
    );

    let drop_on_mut_binding = r#"
type User all:
    score I64

type Box one:
    One(user User)

def main():
    box Box := One(User(score=1))
    match box!mut:
        One(user): user!drop
"#;
    let err4 = check_err("drop_on_mut_binding", drop_on_mut_binding);
    assert!(err4.contains("!drop"), "got:\n{err4}");
}

// ============================================================================
// 4. Unused `!mut` match warning (non-blocking) & zero false positives
// ============================================================================

#[test]
fn match_mut_without_mutation_emits_non_blocking_warning_in_stmt_and_expr() {
    let src = r#"
type User all:
    name Str
    score I64

type State one:
    Active(user User)
    Inactive

def main():
    state State := Active(User(name="Ada", score=7))
    other := 0
    match state!mut:
        Active(user):
            other += 1
            print("stmt:", user.name)
        Inactive: print("inactive")

    opt_user User? := User(name="Lin", score=9)
    shown := match opt_user!mut:
        None: "leer"
        user: user.name!copy
    print("expr:", shown, other)
"#;
    let (out, warnings) = run_dev_and_prod("match_mut_unused_warn", &[("main.phos", src)]);
    assert!(out.contains("stmt: Ada"), "out:\n{out}");
    assert!(out.contains("expr: Lin 1"), "out:\n{out}");
    assert_eq!(
        warnings.len(),
        2,
        "expected 2 non-blocking `!mut` warnings, got: {warnings:?}"
    );
    for w in &warnings {
        assert!(w.contains("Warnung"), "warning missing label: {w}");
        assert!(w.contains("!mut"), "warning missing !mut mention: {w}");
        assert!(w.contains("Hinweis"), "warning missing hint: {w}");
    }
}

#[test]
fn match_mut_forwarding_mut_and_mut_methods_produce_no_false_warnings() {
    let src = r#"
type User all:
    name Str
    score I64

def User.bump(self!mut):
    self.score += 1

def level_up(user User!mut):
    user.score += 10

type State one:
    Primary(user User)
    Backup(user User)

type Holder all:
    state State

def Holder.user_mut(self!mut) -> User!mut:
    return match self.state!mut:
        Primary(user): user
        Backup(user): user

def main():
    s1 State := Primary(User(name="A", score=1))
    match s1!mut:
        Primary(user): user.bump()
        Backup(_): print("backup")

    s2 State := Backup(User(name="B", score=2))
    match s2!mut:
        Primary(_): print("primary")
        Backup(user): level_up(user!mut)

    holder := Holder(state=State.Primary(User(name="C", score=3)))
    holder.user_mut().bump()
    match holder.state:
        Primary(user): print("holder:", user.score)
        Backup(user): print("backup:", user.score)
"#;
    let warnings = check_ok_warnings("match_mut_no_false_warnings", src);
    assert!(
        warnings.is_empty(),
        "expected zero false-positive warnings, got: {warnings:?}"
    );
}

// ============================================================================
// 5. Temporaries and primitives preserved sensibly
// ============================================================================

#[test]
fn match_preserves_temporaries_and_primitives_in_dev_and_prod() {
    let src = r#"
type Handle all:
    fd I64

def Handle.__before_free__(self!mut):
    print("free_temp:", self.fd)

type Slot one:
    Open(handle Handle)
    Closed

type Color one:
    Rgb(red Int, green Int, blue Int)
    Hex(code Str)
    Black

def make_slot(fd I64) -> Slot:
    return Slot.Open(Handle(fd=fd))

def make_opt_str(empty Bool) -> Str?:
    if empty:
        return None
    return "fresh"

def sum_rgb(color Color) -> Int:
    return match color:
        Rgb(red, green, blue): red + green + blue
        Hex(_): 0
        Black: 0

def main():
    # Owned temporary allows immediate !drop without !take
    match make_slot(77):
        Open(handle):
            print("temp_fd:", handle.fd)
            handle!drop
            print("after_temp_drop")
        Closed: print("closed")

    # Temporary optional returns owned Str
    s1 := match make_opt_str(false):
        None: "fallback"
        val: val
    s2 := match make_opt_str(true):
        None: "fallback"
        val: val
    print("temp_opt:", s1, s2)

    # Primitive scrutinee & primitive fields inside non-primitive match
    count := 3
    doubled := match count:
        1: 10
        other: other * 2
    print("prim:", count, doubled)

    color Color := Rgb(10, 20, 30)
    total := sum_rgb(color)
    direct := match color:
        Rgb(red, _, _): red
        Hex(_): -1
        Black: -2
    print("rgb:", total, direct)

    opt_num Int? := 41
    bumped := match opt_num:
        None: 0
        val: val + 1
    opt_orig := opt_num || 0
    print("opt_int:", opt_orig, bumped)
"#;
    let (out, warnings) = run_dev_and_prod("match_temps_and_prims", &[("main.phos", src)]);
    assert!(warnings.is_empty(), "unexpected warnings: {warnings:?}");
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(
        lines,
        vec![
            "temp_fd: 77",
            "free_temp: 77",
            "after_temp_drop",
            "temp_opt: fresh fallback",
            "prim: 3 6",
            "rgb: 60 10",
            "opt_int: 41 42",
        ],
        "unexpected output:\n{out}"
    );
}

// ============================================================================
// 6. Concrete `match name` with `"": fallback` and `_: name` on `Str` (E0308 fix)
// ============================================================================

#[test]
fn match_str_literals_and_name_fallback_work_in_dev_and_prod() {
    let src = r#"
type Token one:
    Word(text Str)
    Empty

def choose_param(name Str, fallback Str):
    chosen := match name:
        "": fallback
        _: name
    print("param:", chosen)

def choose_mixed(name Str):
    fallback := "Gast"
    chosen := match name:
        "": fallback
        _: name
    print("mixed:", chosen, fallback)

def pick_owned_copy(name Str, fallback Str) -> Str:
    return match name:
        "": fallback!copy
        _: name!copy

def pick_local_owned(use_empty Bool) -> Str:
    name := ""
    if not use_empty:
        name = "Ada"
    fallback := "Gast"
    return match name:
        "": fallback
        _: name

def main():
    choose_param("", "Gast")
    choose_param("Lukas", "Gast")
    choose_mixed("")
    choose_mixed("Ada")
    print("owned_copy:", pick_owned_copy("", "Gast"), pick_owned_copy("Ada", "Gast"))
    print("local_owned:", pick_local_owned(true), pick_local_owned(false))

    # Local owned strings stay alive when matched as borrow expression
    local_name := ""
    local_fallback := "Default"
    picked := match local_name:
        "": local_fallback
        _: local_name
    print("local_borrow:", picked == "Default", local_name == "", local_fallback)

    # Statement match on Str
    match local_fallback:
        "": print("stmt_empty")
        _: print("stmt_str:", local_fallback)

    # Str match with `!take` + binding `!drop`
    owned_str := "hello"
    match owned_str!take:
        "": print("was_empty")
        text:
            print("take_str:", text)
            text!drop

    # Str match with `!mut` mutating string in place
    mut_str := "hi"
    match mut_str!mut:
        "": print("empty")
        text: text = text + "!"
    print("mut_str:", mut_str)

    # Optional Str with literal pattern
    opt_empty Str? := ""
    opt_val Str? := "ok"
    r1 := match opt_empty:
        None: "none"
        "": "empty"
        val: val!copy
    r2 := match opt_val:
        None: "none"
        "": "empty"
        val: val!copy
    print("opt_str:", r1, r2)

    # Sum type variant containing Str literal pattern
    t1 Token := Word("")
    t2 Token := Word("phos")
    s1 := match t1:
        Word(""): "blank_word"
        Word(text): text!copy
        Empty: "empty"
    s2 := match t2:
        Word(""): "blank_word"
        Word(text): text!copy
        Empty: "empty"
    print("token_str:", s1, s2)
"#;
    let (out, warnings) = run_dev_and_prod("match_str_literals", &[("main.phos", src)]);
    assert!(warnings.is_empty(), "unexpected warnings: {warnings:?}");
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(
        lines,
        vec![
            "param: Gast",
            "param: Lukas",
            "mixed: Gast Gast",
            "mixed: Ada Gast",
            "owned_copy: Gast Ada",
            "local_owned: Gast Ada",
            "local_borrow: true true Default",
            "stmt_str: Default",
            "take_str: hello",
            "mut_str: hi!",
            "opt_str: empty ok",
            "token_str: blank_word phos",
        ],
        "unexpected output:\n{out}"
    );
}

// ============================================================================
// 7. Cross-module sum type matching (read / mut / take)
// ============================================================================

#[test]
fn match_cross_module_sum_type_modes_work_in_dev_and_prod() {
    let model = r#"
type Item all:
    title Str
    count Int

def Item.inc(self!mut):
    self.count += 1

type Bucket one:
    Filled(item Item)
    Empty
"#;
    let main = r#"
import "matchtest":model

def main():
    bucket model:Bucket := model:Bucket.Filled(model:Item(title="Book", count=1))
    match bucket:
        Filled(item): print("read:", item.title, item.count)
        Empty: print("empty")
    match bucket!mut:
        Filled(item): item.inc()
        Empty: print("empty")
    match bucket!take:
        Filled(item):
            print("take:", item.title, item.count)
            item!drop
        Empty: print("empty")
"#;
    let (out, warnings) = run_dev_and_prod(
        "match_cross_mod",
        &[("model.phos", model), ("main.phos", main)],
    );
    assert!(warnings.is_empty(), "unexpected warnings: {warnings:?}");
    assert_eq!(
        out.lines().collect::<Vec<_>>(),
        vec!["read: Book 1", "take: Book 2"]
    );
}

// ============================================================================
// 8. Corner cases: List index, !mut param reborrow, -> Str!read, nested ??, Result return
// ============================================================================

#[test]
fn match_handles_indexed_places_mut_param_reborrow_read_return_and_nested_optionals() {
    let src = r#"
type Entry one:
    Value(num Int)
    Empty

type Greeting all:
    name Str
    fallback Str

def Greeting.display_name(self) -> Str!read:
    return match self.name:
        "": self.fallback
        _: self.name

def bump_entry(entry Entry!mut):
    match entry!mut:
        Value(num): num += 5
        Empty: print("empty")

def inspect_entry(entry Entry!mut) -> Int:
    return match entry:
        Value(num): num
        Empty: -1

def pick_result(name Str) -> Result[Str, Str]:
    fallback := "Gast"
    return match name:
        "": fallback
        _: name!copy

def main():
    # Indexed non-primitive list element: read & mut
    entries List[Entry] := [Entry.Value(10)]
    match entries[0]:
        Value(num): print("idx_read:", num)
        Empty: print("empty")
    match entries[0]!mut:
        Value(num): num += 4
        Empty: print("empty")
    match entries[0]:
        Value(num): print("idx_after:", num)
        Empty: print("empty")

    # !mut parameter reborrowed as !mut and as !read
    entry Entry := Value(20)
    bump_entry(entry!mut)
    print("param_reborrow:", inspect_entry(entry!mut))

    # Method returning Str!read from `match self.name:`
    first := Greeting(name="", fallback="Gast")
    second := Greeting(name="Ada", fallback="Gast")
    print("method_read:", first.display_name(), second.display_name())

    # Nested optional Str??
    nested Str?? := Some(Some("hi"))
    match nested:
        Some(inner):
            match inner:
                None: print("inner_none")
                val: print("nested_val:", val)
        None: print("outer_none")

    # Result return from `match name:`
    r1 := pick_result("") || "err"
    r2 := pick_result("Phos") || "err"
    print("res_match:", r1, r2)
"#;
    let (out, warnings) = run_dev_and_prod("match_corner_cases", &[("main.phos", src)]);
    assert!(warnings.is_empty(), "unexpected warnings: {warnings:?}");
    assert_eq!(
        out.lines().collect::<Vec<_>>(),
        vec![
            "idx_read: 10",
            "idx_after: 14",
            "param_reborrow: 25",
            "method_read: Gast Ada",
            "nested_val: hi",
            "res_match: Gast Phos",
        ],
        "unexpected output:
{out}"
    );
}
