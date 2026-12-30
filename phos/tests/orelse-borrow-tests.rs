use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use phos::driver::Driver;
use phos::lexer::lex;
use phos::parser::parse;

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn make_temp_project(tag: &str, main_src: &str) -> (PathBuf, PathBuf, Driver) {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    let root = crate::fixture_root()
        .join("phos/target/test-work")
        .join(format!("orelse-{tag}-{nanos}-{seq}"));
    let cache = root.join("cache");
    let pkg = root.join("pkg");
    std::fs::create_dir_all(&pkg).unwrap();
    std::fs::write(
        pkg.join("phos.toml"),
        format!("[package]\nname = \"orelsetest\"\nnamespace = \"tests/{tag}_{seq}\"\n"),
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

#[test]
fn optional_existing_and_fresh_borrow_with_drop_hook_dev_and_prod() {
    let src = r#"
type Resource all:
    label Str

def Resource.__before_free__(self!mut):
    print("free:" + self.label)

type Holder all:
    primary Resource?
    fallback Resource

def make_resource(label Str) -> Resource:
    print("make:" + label)
    return Resource(label=label!copy)

def find_resource(present Bool, label Str) -> Resource?:
    if present:
        return make_resource(label)
    return None

def inspect_holder(holder Holder):
    chosen := holder.primary || holder.fallback
    print("inspect:" + chosen.label + "|" + holder.fallback.label)

def run_cases():
    # 1. Existing Some || existing fallback (both stay readable, no clone/move)
    print("--case1")
    h1 := Holder(primary=Resource(label="p1"), fallback=Resource(label="f1"))
    d1 := h1.primary || h1.fallback
    print("use:" + d1.label + "|" + h1.fallback.label)
    inspect_holder(h1)

    # 2. Existing None || existing fallback
    print("--case2")
    h2 := Holder(fallback=Resource(label="f2"))
    d2 := h2.primary || h2.fallback
    print("use:" + d2.label + "|" + h2.fallback.label)

    # 3. Existing Some || fresh fallback (lazy: fallback never created)
    print("--case3")
    opt3 Resource? := Resource(label="p3")
    d3 := opt3 || make_resource("unused3")
    print("use:" + d3.label)
    if opt3 != None:
        print("still:" + opt3.label)

    # 4. Existing None || fresh fallback (fresh kept alive until scope end)
    print("--case4")
    opt4 Resource? := None
    d4 := opt4 || make_resource("fresh4")
    print("use:" + d4.label)
    print("after4:" + d4.label)

    # 5. Fresh Some || existing fallback (fresh kept alive in slot)
    print("--case5")
    fb5 := Resource(label="fb5")
    d5 := find_resource(true, "fresh5") || fb5
    print("use:" + d5.label + "|" + fb5.label)
    print("after5:" + d5.label)

    # 6. Fresh None || existing fallback
    print("--case6")
    fb6 := Resource(label="fb6")
    d6 := find_resource(false, "unused6") || fb6
    print("use:" + d6.label + "|" + fb6.label)

    # 7. Both fresh -> owned binding, explicit !drop works
    print("--case7")
    d7 := find_resource(false, "unused7") || make_resource("owned7")
    print("use:" + d7.label)
    d7!drop
    print("after_drop7")

def main():
    run_cases()
    print("--done")
"#;

    let dev = run_ok("opt_drop_dev", src, false);
    let prod = run_ok("opt_drop_prod", src, true);
    assert_eq!(dev, prod, "dev and prod outputs must match");

    let lines: Vec<&str> = dev.lines().collect();
    assert!(lines.contains(&"use:p1|f1"), "dev:\n{dev}");
    assert!(lines.contains(&"inspect:p1|f1"), "dev:\n{dev}");
    assert!(lines.contains(&"use:f2|f2"), "dev:\n{dev}");
    assert!(lines.contains(&"use:p3"), "dev:\n{dev}");
    assert!(lines.contains(&"still:p3"), "dev:\n{dev}");
    assert!(lines.contains(&"make:fresh4"), "dev:\n{dev}");
    assert!(lines.contains(&"after4:fresh4"), "dev:\n{dev}");
    assert!(lines.contains(&"use:fresh5|fb5"), "dev:\n{dev}");
    assert!(lines.contains(&"after5:fresh5"), "dev:\n{dev}");
    assert!(lines.contains(&"use:fb6|fb6"), "dev:\n{dev}");

    // Lazy fallback must never run or drop
    assert!(!dev.contains("unused3"), "fallback ran eagerly:\n{dev}");
    assert!(!dev.contains("unused6"), "dev:\n{dev}");
    assert!(!dev.contains("unused7"), "dev:\n{dev}");

    // Every created resource is freed exactly once (zero hidden clones!)
    for label in [
        "p1", "f1", "f2", "p3", "fresh4", "fresh5", "fb5", "fb6", "owned7",
    ] {
        let needle = format!("free:{label}");
        let count = lines.iter().filter(|&&l| l == needle).count();
        assert_eq!(count, 1, "expected 1x {needle}, got {count}:\n{dev}");
    }

    // Fresh values in slots must stay alive until after their last use and drop before --done
    let pos = |needle: &str| lines.iter().position(|&l| l == needle).unwrap();
    assert!(pos("after4:fresh4") < pos("free:fresh4"), "dev:\n{dev}");
    assert!(pos("after5:fresh5") < pos("free:fresh5"), "dev:\n{dev}");
    assert!(pos("free:owned7") < pos("after_drop7"), "dev:\n{dev}");
    assert!(pos("free:fresh4") < pos("--done"), "dev:\n{dev}");
}

#[test]
fn result_existing_and_fresh_borrow_with_drop_hook_dev_and_prod() {
    let src = r#"
type Resource all:
    label Str

def Resource.__before_free__(self!mut):
    print("free:" + self.label)

def make_resource(label Str) -> Resource:
    print("make:" + label)
    return Resource(label=label!copy)

def load_resource(ok Bool, label Str) -> Result[Resource, Str]:
    if ok:
        return make_resource(label)
    return Err("failed")

def show_borrowed(res Result[Resource, Str], fb Resource):
    chosen := res || fb
    print("param:" + chosen.label + "|" + fb.label)

def run_cases():
    # 1. Existing Ok || existing fallback
    r1 := load_resource(true, "r1")
    fb1 := Resource(label="fb1")
    c1 := r1 || fb1
    print("c1:" + c1.label + "|" + fb1.label)
    show_borrowed(r1, fb1)

    # 2. Existing Err || existing fallback
    r2 := load_resource(false, "unused2")
    fb2 := Resource(label="fb2")
    c2 := r2 || fb2
    print("c2:" + c2.label + "|" + fb2.label)
    show_borrowed(r2, fb2)

    # 3. Existing Ok || fresh fallback (lazy!)
    r3 := load_resource(true, "r3")
    c3 := r3 || make_resource("unused3")
    print("c3:" + c3.label)
    show_borrowed(r3, fb1)

    # 4. Existing Err || fresh fallback (kept alive until scope end)
    r4 := load_resource(false, "unused4")
    c4 := r4 || make_resource("fresh4")
    print("c4:" + c4.label)
    print("after4:" + c4.label)

    # 5. Fresh Ok || existing fallback (kept alive in slot)
    fb5 := Resource(label="fb5")
    c5 := load_resource(true, "fresh5") || fb5
    print("c5:" + c5.label + "|" + fb5.label)
    print("after5:" + c5.label)

    # 6. Fresh Err || existing fallback
    fb6 := Resource(label="fb6")
    c6 := load_resource(false, "unused6") || fb6
    print("c6:" + c6.label + "|" + fb6.label)

    # 7. Both fresh -> owned, explicit !drop works
    c7 := load_resource(false, "unused7") || make_resource("owned7")
    print("c7:" + c7.label)
    c7!drop
    print("after_drop7")

def main():
    run_cases()
    print("--done")
"#;

    let dev = run_ok("res_drop_dev", src, false);
    let prod = run_ok("res_drop_prod", src, true);
    assert_eq!(dev, prod, "dev and prod outputs must match");

    let lines: Vec<&str> = dev.lines().collect();
    assert!(lines.contains(&"c1:r1|fb1"), "dev:\n{dev}");
    assert!(lines.contains(&"param:r1|fb1"), "dev:\n{dev}");
    assert!(lines.contains(&"c2:fb2|fb2"), "dev:\n{dev}");
    assert!(lines.contains(&"param:fb2|fb2"), "dev:\n{dev}");
    assert!(lines.contains(&"c3:r3"), "dev:\n{dev}");
    assert!(lines.contains(&"param:r3|fb1"), "dev:\n{dev}");
    assert!(lines.contains(&"after4:fresh4"), "dev:\n{dev}");
    assert!(lines.contains(&"after5:fresh5"), "dev:\n{dev}");
    assert!(lines.contains(&"c6:fb6|fb6"), "dev:\n{dev}");

    for unused in ["unused2", "unused3", "unused4", "unused6", "unused7"] {
        assert!(!dev.contains(unused), "unexpected {unused}:\n{dev}");
    }

    for label in [
        "r1", "fb1", "fb2", "r3", "fresh4", "fresh5", "fb5", "fb6", "owned7",
    ] {
        let needle = format!("free:{label}");
        let count = lines.iter().filter(|&&l| l == needle).count();
        assert_eq!(count, 1, "expected 1x {needle}, got {count}:\n{dev}");
    }

    let pos = |needle: &str| lines.iter().position(|&l| l == needle).unwrap();
    assert!(pos("after4:fresh4") < pos("free:fresh4"), "dev:\n{dev}");
    assert!(pos("after5:fresh5") < pos("free:fresh5"), "dev:\n{dev}");
    assert!(pos("free:owned7") < pos("after_drop7"), "dev:\n{dev}");
    assert!(pos("free:fresh4") < pos("--done"), "dev:\n{dev}");
}

#[test]
fn primitives_lists_chaining_and_method_read_return_dev_and_prod() {
    let src = r#"
DEFAULT_NAME := "Modul-Gast"

type Profile all:
    name Str
    nickname Str?
    port Int?

def make_profile(nick Str?) -> Profile:
    return Profile(name="Temp", nickname=nick!copy)

def Profile.display_name(self) -> Str!read:
    return self.nickname || self.name

def load_port(ok Bool) -> Result[Int, Str]:
    if ok:
        return 8080
    return Err("no_port")

def lazy_port(tag Str) -> Int:
    print("lazy_port:" + tag)
    return 9090

def pick_list(opt List[Int]?, fallback List[Int]) -> Int:
    picked := opt || fallback
    copied := picked!copy
    return len(picked) + len(copied)

def find_nick(ok Bool, present Bool) -> Result[Str?, Str]:
    if not ok:
        return Err("io")
    if present:
        return "Luki"
    return None

def main():
    # Primitives: owned copies, containers remain usable, fallback lazy
    opt_p Int? := 40
    res_p := load_port(true)
    v1 := opt_p || lazy_port("never_opt")
    v2 := res_p || lazy_port("never_res")
    v1 += 2
    v2 += 1
    print("prim:", v1, v2, opt_p, res_p)

    # Profile canonical example + typed bind + module const + temp field + !take + !read method return
    p1 := Profile(name="Lukas", nickname="Luki")
    p2 := Profile(name="Ada")
    d1 Str := p1.nickname || p1.name
    d2 := p2.nickname || p2.name
    d_const := p2.nickname || DEFAULT_NAME
    d_temp := make_profile(Some("TmpNick")).nickname || p1.name
    d1_copy := d1!copy
    opt_take Str? := "OwnedA"
    fb_take := "OwnedB"
    taken := opt_take!take || fb_take!take
    taken = taken + "!"
    print("profile:", d1, d2, d_const, d_temp, d1_copy, taken, p1.display_name(), p2.display_name(), p1.name, p2.name)

    # Untyped Some(...) local keeps both alive
    some_name := Some("Mina")
    fb_name := "Gast"
    shown := some_name || fb_name
    print("some:", shown, some_name, fb_name)

    # Optional List[Int] unified with borrowed List[Int] parameter
    opt_nums List[Int]? := [1, 2, 3]
    none_nums List[Int]? := None
    fb_nums := [10, 20]
    print("lists:", pick_list(opt_nums, fb_nums), pick_list(none_nums, fb_nums))

    # Chained Result[Str?, Str] || Str? || Str without clone/move
    r_ok := find_nick(true, true)
    r_none := find_nick(true, false)
    r_err := find_nick(false, false)
    alt Str? := "Alt"
    ch1 := r_ok || alt || "Gast"
    ch2 := r_none || alt || "Gast"
    ch3 := r_err || alt || "Gast"
    print("chain:", ch1, ch2, ch3, r_ok, r_none, r_err, alt)
"#;

    let dev = run_ok("prim_list_chain_dev", src, false);
    let prod = run_ok("prim_list_chain_prod", src, true);
    assert_eq!(dev, prod, "dev and prod outputs must match");
    assert!(!dev.contains("lazy_port:"), "dev:\n{dev}");
    assert!(
        dev.contains("prim: 42 8081 Some(40) Ok(8080)"),
        "dev:\n{dev}"
    );
    assert!(
        dev.contains("profile: Luki Ada Modul-Gast TmpNick Luki OwnedA! Luki Ada Lukas Ada"),
        "dev:\n{dev}"
    );
    assert!(
        dev.contains("some: Mina Some(\"Mina\") Gast"),
        "dev:\n{dev}"
    );
    assert!(dev.contains("lists: 6 4"), "dev:\n{dev}");
    assert!(
        dev.contains("chain: Luki Gast Alt Ok(Some(\"Luki\")) Ok(None) Err(\"io\") Some(\"Alt\")"),
        "dev:\n{dev}"
    );
}

#[test]
fn rejects_parenthesized_orelse_copy_and_attach_as_syntax_error() {
    let cases = [
        "def main():\n    name Str? := \"Ada\"\n    fallback := \"Gast\"\n    display := (name || fallback)!copy\n    print(display)\n",
        "def main():\n    name Str? := \"Ada\"\n    fallback := \"Gast\"\n    display Str := (name || fallback)!copy\n    print(display)\n",
        "def main():\n    name Str? := \"Ada\"\n    fallback := \"Gast\"\n    display := (name || fallback)!take\n    print(display)\n",
        "def main():\n    name Str? := \"Ada\"\n    fallback := \"Gast\"\n    display := (name || fallback)!read\n    print(display)\n",
        "def f(name Str?, fallback Str) -> Str:\n    return (name || fallback)!copy\n",
        "def main():\n    name Str? := \"Ada\"\n    fallback := \"Gast\"\n    (name || fallback)!copy\n",
        "def main():\n    name Str? := \"Ada\"\n    fallback := \"Gast\"\n    display := (name || fallback)\n    print(display)\n",
    ];

    for (idx, src) in cases.iter().enumerate() {
        let parse_err = lex(src, "test.phos")
            .and_then(|toks| parse(toks, "test.phos"))
            .expect_err(&format!("case {idx} must be a syntax error:\n{src}"));
        let rendered = parse_err.render(src);
        assert!(
            rendered.contains("||"),
            "case {idx} expected `||` syntax error, got:\n{rendered}"
        );

        let full_err = check_err(&format!("paren_copy_{idx}"), src);
        assert!(
            full_err.contains("||"),
            "case {idx} expected `||` error from driver, got:\n{full_err}"
        );
    }
}

#[test]
fn unknown_names_in_orelse_remain_compile_errors() {
    let cases = [
        (
            "unknown_lhs_fresh_fb",
            "def main():\n    display := missing_name || \"Gast\"\n    print(display)\n",
        ),
        (
            "unknown_lhs_existing_fb",
            "def main():\n    fallback := \"Gast\"\n    display := missing_name || fallback\n    print(display)\n",
        ),
        (
            "unknown_fb_opt_str",
            "def main():\n    name Str? := \"Ada\"\n    display := name || missing_fallback\n    print(display)\n",
        ),
        (
            "unknown_fb_res_str",
            "def load() -> Result[Str, Str]:\n    return \"Ada\"\ndef main():\n    res := load()\n    display := res || missing_fallback\n    print(display)\n",
        ),
        (
            "unknown_fb_opt_int",
            "def main():\n    num Int? := 7\n    display := num || missing_num\n    print(display)\n",
        ),
        (
            "unknown_fb_none_lit",
            "def main():\n    display := None || missing_fallback\n    print(display)\n",
        ),
        (
            "unknown_assign_target",
            "def main():\n    name Str? := \"Ada\"\n    missing_target = name || \"Gast\"\n    print(missing_target)\n",
        ),
    ];

    for (tag, src) in cases {
        let err = check_err(tag, src);
        assert!(
            err.contains("Unbekannt") || err.contains("missing_"),
            "[{tag}] expected unknown-name error, got:\n{err}"
        );
    }
}

#[test]
fn enforces_borrow_ownership_and_no_hidden_clone_or_move() {
    let drop_borrowed = r#"
def main():
    name Str? := "Ada"
    fallback := "Gast"
    display := name || fallback
    display!drop
"#;
    let e_drop = check_err("drop_orelse_borrowed", drop_borrowed);
    assert!(e_drop.contains("!drop"), "got:\n{e_drop}");

    let take_borrowed = r#"
def consume(text Str!take):
    print(text)

def main():
    name Str? := "Ada"
    fallback := "Gast"
    display := name || fallback
    consume(display!take)
"#;
    let e_take = check_err("take_orelse_borrowed", take_borrowed);
    assert!(e_take.contains("!take"), "got:\n{e_take}");

    let mut_borrowed = r#"
def touch(text Str!mut):
    print(text)

def main():
    name Str? := "Ada"
    fallback := "Gast"
    display := name || fallback
    touch(display!mut)
"#;
    let e_mut = check_err("mut_orelse_borrowed", mut_borrowed);
    assert!(e_mut.contains("!mut"), "got:\n{e_mut}");

    let mutate_while_borrowed = r#"
def main():
    name Str? := "Ada"
    fallback := "Gast"
    display := name || fallback
    name = None
    print(display)
"#;
    let _ = check_err("mutate_source_while_borrowed", mutate_while_borrowed);

    let assign_owned_without_copy = r#"
def main():
    name Str? := "Ada"
    fallback := "Gast"
    target := "init"
    target = name || fallback
    print(target)
"#;
    let e_assign = check_err("assign_owned_orelse", assign_owned_without_copy);
    assert!(
        e_assign.contains("!take") || e_assign.contains("!copy"),
        "got:\n{e_assign}"
    );

    let return_borrowed_param_as_owned = r#"
def get_name(name Str?) -> Str:
    return name || "Gast"

def main():
    n Str? := "Ada"
    print(get_name(n))
"#;
    let _ = check_err(
        "return_borrowed_orelse_no_clone",
        return_borrowed_param_as_owned,
    );

    let return_borrowed_fields_as_owned = r#"
type Profile all:
    name Str
    nickname Str?

def get_name(profile Profile) -> Str:
    return profile.nickname || profile.name

def main():
    p := Profile(name="Lukas")
    print(get_name(p))
"#;
    let _ = check_err(
        "return_borrowed_fields_no_clone",
        return_borrowed_fields_as_owned,
    );
}
