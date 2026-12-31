use phos::comptime::BuildContext;
use phos::driver::{CompileError, Driver};
use std::{
    fs,
    path::PathBuf,
    process::Output,
    sync::atomic::{AtomicUsize, Ordering},
};

struct Project {
    dir: PathBuf,
    driver: Driver,
}
impl Project {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "data-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("phos.toml"),
            "[package]\nname = \"data\"\nnamespace = \"tests/data\"\n",
        )
        .unwrap();
        Self {
            driver: Driver::with_cache_dir(dir.join("cache")).unwrap(),
            dir,
        }
    }
    fn run(&self, src: &str, prod: bool) -> Output {
        fs::write(self.dir.join("main.phos"), src).unwrap();
        self.driver
            .run(&self.dir.join("main.phos"), prod)
            .unwrap_or_else(|e| panic!("{src}\n{}", e.render()))
            .0
    }
    fn both(&self, src: &str, expected: &str) {
        for prod in [false, true] {
            let out = self.run(src, prod);
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
            assert_eq!(String::from_utf8_lossy(&out.stdout), expected);
        }
    }
    fn rejects(&self, src: &str, hint: &str) {
        fs::write(self.dir.join("main.phos"), src).unwrap();
        let err = self
            .driver
            .check(&self.dir.join("main.phos"))
            .unwrap_err()
            .render();
        assert!(err.contains(hint), "{src}\n{err}");
    }
}
impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn arithmetic_and_context() {
    Project::new().both(r#"MAX := 65535

def widen(value I32) -> I32:
    return value

def main():
    LIMIT := 100
    first_arg U8 := LIMIT
    second_arg I64 := LIMIT
    counter F32 := LIMIT
    item_d U16 := MAX
    item_e I128 := -170141183460469231731687303715884105728
    item_f U128 := 340282366920938463463374607431768211455
    print(first_arg, second_arg, counter, widen(item_d), item_e, item_f)
    print(5 / 2, 5 // 2, -5 % 2, 7 & 3, 5 | 2, 3 ^ 1, 1 << 4, 16 >> 2)
    selected := Some(9) || 1
    print(selected, counter + counter)
    ratio Float := 5.0
    ratio /= 2
    print(ratio)
"#,"100 100 100 65535 -170141183460469231731687303715884105728 340282366920938463463374607431768211455\n2.5 2 -1 3 7 2 16 4\n9 200\n2.5\n");
}

#[test]
fn loops_and_conditions() {
    Project::new().both(
        r#"def main():
    score Int := 0
    for index_i in 0..3:
        score += index_i
    for index_j in 0..=3:
        score += index_j
    while true:
        score += 1
        if score < 11:
            continue
        break
    label := match:
        score > 10: "pro"
        score > 5: "mid"
        _: "new"
    match:
        score == 11: print(label)
        score > 0: print("unexpected")
    match:
        score < 0: print("negative")
        _:
            print(score)
"#,
        "pro\n11\n",
    );
}

#[test]
fn borrowed_slices_support_generic_calls_and_mutation() {
    Project::new().both(
        r#"def size[Item](items Slice[Item]) -> Int:
    return len(items)

def!rs clear(items Slice[Int]!mut):
    rs(items) { let items: &mut [i64] = items; items.fill(0); }

def!rs first(items Slice[Int]) -> Int:
    return rs(items) -> Int { let items: &[i64] = items; items[0] }

def clear_inner(items Slice[Int]!mut):
    clear(items[1..3][0..1]!mut)

def write(items Slice[Int]!mut, index_i Int):
    if index_i in 0..len(items):
        items[index_i] = 7

def main():
    buffer := [1, 2, 3, 4]
    print(size(buffer), size(buffer[1..4]), size(["a", "b"]))
    clear(buffer[1..4]!mut)
    clear_inner(buffer!mut)
    view Slice[Int] := buffer[0..2]
    print(view[0], view[1], first(view[1..2]))
    write(buffer[1..3]!mut, 0)
    tail Slice[Int] := buffer[1..3]!mut
    tail[1] = 8
    print(first(buffer[1..2]), buffer[1..3][1])
"#,
        "4 3 2\n1 0 0\n7 8\n",
    );
}

#[test]
fn static_errors() {
    let p = Project::new();
    for expr in [
        "1 / 0",
        "1 / 0.0",
        "1 // 0",
        "1 % 0",
        "1 / ZERO",
        "9 % (3 - 3)",
    ] {
        p.rejects(
            &format!("def main():\n    ZERO := 0\n    print({expr})\n"),
            "Division durch 0",
        );
    }
    for (body, hint) in [
        ("LIMIT := 300\n    value U8 := LIMIT", "U8"),
        ("for coord_x in 0.0..1.0:\n        print(coord_x)", "Float"),
        (
            "if true:\n        print(1)\n    elif false:\n        print(2)",
            "match:",
        ),
        ("coord_x := match:\n        true: 1", "_:"),
        ("print(\"Name: \" user.name)", "Erwartet"),
        ("break", "Schleifen"),
        ("items := [1]\n    print(items[0..=1])", "Slice"),
        (
            "items := [1]\n    items.clear()\n    print(items[0])",
            "list:get",
        ),
        (
            "coord_x F32 := 1.0\n    for index_i in 0..coord_x:\n        print(index_i)",
            "Float",
        ),
        (
            "items := [1]\n    index_i := 0\n    if index_i in 0..len(items):\n        if true:\n            index_i += 1\n        print(items[index_i])",
            "list:get",
        ),
        (
            "items := [1]\n    index_i := 0\n    if index_i in 0..len(items):\n        while true:\n            print(items[index_i])\n            index_i += 1",
            "list:get",
        ),
        ("items := [1]\n    print(items[1])", "list:get"),
        (
            "items := [1]\n    index_i := 0\n    print(items[index_i])",
            "list:get",
        ),
        (
            "items := [1]\n    index_i := 0\n    if index_i in 0..len(items):\n        index_i += 1\n        print(items[index_i])",
            "list:get",
        ),
        (
            "items := [1]\n    index_i := 0\n    if index_i in 0..len(items):\n        items = []\n        print(items[index_i])",
            "list:get",
        ),
        (
            "items := [1]\n    for coord_x in items!take:\n        print(coord_x)\n    print(items)",
            "!take",
        ),
    ] {
        p.rejects(&format!("def main():\n    {body}\n"), hint);
    }
    p.rejects(
        "def small(coord_x I32):\n    print(coord_x)\ndef main():\n    large I64 := 1\n    small(large)\n",
        "verlustfreie",
    );
}

#[test]
fn checked_in_both_profiles() {
    let p = Project::new();
    for (decl, expr, msg) in [
        ("coord_x I8 := 127", "coord_x + 1", "Überlauf"),
        ("coord_x U8 := 0", "coord_x - 1", "Überlauf"),
        ("coord_x I16 := 300", "coord_x * coord_x", "Überlauf"),
        ("coord_x I8 := -128", "-coord_x", "Überlauf"),
        ("coord_x I8 := -128", "coord_x // -1", "Überlauf"),
        ("coord_x I8 := -128", "coord_x % -1", "Überlauf"),
        ("coord_x Int := 0", "1 // coord_x", "Division durch 0"),
        ("coord_x Int := 0", "1 % coord_x", "Division durch 0"),
        ("coord_x Float := 0.0", "1 / coord_x", "Division durch 0"),
        (
            "coord_x U8 := 1\n    distance Int := 8",
            "coord_x << distance",
            "Shift",
        ),
        (
            "coord_x I32 := 1\n    distance Int := -1",
            "coord_x >> distance",
            "Shift",
        ),
    ] {
        for prod in [false, true] {
            let out = p.run(
                &format!("def main():\n    {decl}\n    print({expr})\n"),
                prod,
            );
            assert_eq!(out.status.code(), Some(1), "{expr}");
            assert!(String::from_utf8_lossy(&out.stderr).contains(msg), "{expr}");
        }
    }
}

#[test]
fn invalid_constant_arithmetic_fails_before_running_in_both_profiles() {
    let p = Project::new();
    for (body, diagnostic) in [
        ("print(10.0 / 0.0)", "Division durch 0"),
        ("print(10.0 / -0.0)", "Division durch 0"),
        ("print(10.0 / (2.5 - 2.5))", "Division durch 0"),
        ("print(10 // (4 - 4))", "Division durch 0"),
        ("value I8 := 127 + 1", "Überlauf"),
        ("value U8 := 0 - 1", "Überlauf"),
        ("value Int := 3037000500 * 3037000500", "Überlauf"),
        ("value I8 := -(-128)", "Überlauf"),
        ("value I8 := -128 // -1", "Überlauf"),
        ("value I8 := -128 % -1", "Überlauf"),
        (
            "value U128 := 340282366920938463463374607431768211455 + 1",
            "Überlauf",
        ),
    ] {
        let src = format!("def main():\n    {body}\n");
        p.rejects(&src, diagnostic);
        let path = p.dir.join("main.phos");
        for prod in [false, true] {
            let CompileError::Frontend(err) = p.driver.run(&path, prod).unwrap_err() else {
                panic!("expected a Phos diagnostic for {src}");
            };
            assert!(err.contains(diagnostic), "{src}\n{err}");
        }
    }
}

#[test]
fn valid_constant_arithmetic_respects_the_numeric_context() {
    Project::new().both(
        r#"
def main():
    wide I16 := 127 + 1
    minimum I8 := -128
    unsigned U128 := 340282366920938463463374607431768211454 + 1
    print(wide, minimum, unsigned, 10.0 / (3.0 - 1.0))
    print(10.0 / ((16777216.0 + 1.0) - 16777216.0))
"#,
        "128 -128 340282366920938463463374607431768211455 5\n10\n",
    );
}

#[test]
fn slices_borrow_from_contract_receiver() {
    Project::new().both(
        r#"contract Views:
    def view(self) -> Slice[Int]!read
    def edit(self!mut) -> Slice[Int]!mut

type Buffer all:
    data List[Int]

def Buffer.view(self) -> Slice[Int]!read:
    return self.data[1..3]

def Buffer.edit(self!mut) -> Slice[Int]!mut:
    return self.data[1..3]

def update[Item Views](buffer Item!mut):
    target := buffer.edit()
    index Int := 0
    if index in 0..len(target):
        target[index] = 9
    print(buffer.view())

def main():
    buffer := Buffer([1, 2, 3])
    print(buffer.view())
    update(buffer!mut)
    print(buffer.data)
"#,
        "[2, 3]\n[9, 3]\n[1, 9, 3]\n",
    );
}

#[test]
fn slice_returns_cannot_escape_or_overlap_writes() {
    let project = Project::new();
    for prod in [false, true] {
        for (body, expected) in [
            (
                "def Buffer.wrong(self, other List[Int]) -> Slice[Int]!read:\n    return other[0..1]\n\ndef main():\n    print(0)",
                "aus `self`",
            ),
            (
                "def main():\n    buffer := Buffer([1, 2, 3])\n    view := buffer.view()\n    buffer.data = [4, 5, 6]\n    print(view)",
                "E0506",
            ),
        ] {
            let path = project.dir.join("main.phos");
            fs::write(&path, format!("type Buffer all:\n    data List[Int]\n\ndef Buffer.view(self) -> Slice[Int]!read:\n    return self.data[0..1]\n\n{body}\n")).unwrap();
            let err = project.driver.run(&path, prod).unwrap_err().render();
            assert!(err.contains(expected), "{err}");
        }
    }
}

#[test]
fn borrowed_slices_reject_conflicting_mutation() {
    let project = Project::new();
    let main_file = project.dir.join("main.phos");
    for mutation in ["clear(buffer!mut)", "buffer.append(4)"] {
        fs::write(
            &main_file,
            format!(
                r#"def clear(items Slice[Int]!mut):
    print(len(items))

def main():
    buffer := [1, 2, 3]
    view := buffer[0..2]
    {mutation}
    print(len(view))
"#
            ),
        )
        .unwrap();
        for prod in [false, true] {
            let error = project.driver.run(&main_file, prod).unwrap_err().render();
            assert!(error.contains("borrow"), "{error}");
        }
    }
    project.rejects(
        r#"def mutate(items Slice[Int], index_i Int):
    if index_i in 0..len(items):
        items[index_i] = 0

def main():
    print(0)
"#,
        "ausgeliehen",
    );
    project.rejects(
        r#"def escape(items List[Int]) -> Slice[Int]:
    return items[0..1]

def main():
    print(0)
"#,
        "Parameter oder lokale Bindung",
    );
}

#[test]
fn borrowed_slices_and_mutation_guards() {
    let p = Project::new();
    p.both(
        r#"
def show(items List[Int], idx U16):
    if idx in 0..len(items):
        print(items[idx])

def main():
    items List[Int] := [1, 2, 3]
    view := items[1..3]
    show(view, 1)
    print(view[0])
    items.append(4)
    print(len(items))
"#,
        "3\n2\n4\n",
    );
    p.rejects(
        r#"def main():
    items := [1, 2]
    index_i := 1
    if index_i in 0..len(items):
        items.append(4)
        print(items[index_i])
"#,
        "list:get",
    );
}

#[test]
fn collections_and_text() {
    Project::new().both(r#"def main():
    text := """Grüße
世界"""
    print(text)
    names List[Str] := []
    names.append("Mira")
    names.append("Lukas")
    scores Map[Str, Int] := {"Mira": 95, "Lukas": 70}
    for key, val in scores:
        print(f"{key}: {val}")
    items := [5, 12, 20]
    print(items[1], items[1..3], items[0..=2])
    slice := items[0..2]
    print(len(slice))
    index Int := 1
    if index in 0..len(items):
        print(items[index])
    total Int := 0
    for item in items:
        total += item
        print(item)
    print(len(items), total)
    for name in names!take:
        print(name)
"#,"Grüße\n世界\nLukas: 70\nMira: 95\n12 [12, 20] [5, 12, 20]\n2\n12\n5\n12\n20\n3 37\nMira\nLukas\n");
}

#[test]
fn bounds_follow_exact_field_paths_branches_and_fresh_loop_indices() {
    Project::new().both(
        r#"type Bucket all:
    heads List[Int]
    links List[Int]

type State all:
    bucket Bucket
    cursor Int

def read(state State, index Int) -> Int:
    if index in 0..len(state.bucket.heads) and state.bucket.heads[index] > 0:
        return state.bucket.heads[index]
    return -1

def append_head(state State!mut):
    if not (state.cursor in 0..len(state.bucket.heads)):
        return
    state.bucket.links.append(state.bucket.heads[state.cursor])
    state.bucket.heads[state.cursor] = 9

def sum_heads(state State) -> Int:
    total := 0
    for index in 0..len(state.bucket.heads):
        total += state.bucket.heads[index]
    return total

def sum_both(left List[Int], right List[Int]) -> Int:
    total := 0
    index := 0
    while index in 0..len(left) and index in 0..len(right):
        total += left[index] + right[index]
        index += 1
    return total

def first(values List[Int]) -> Int:
    count := len(values)
    if count == 0:
        return -1
    return values[0]

def tail_sum(values List[Int]) -> Int:
    count := len(values)
    total := 0
    for pos in 1..count:
        total += values[pos]
    return total

def pair(values List[Int]) -> Int:
    count := len(values)
    if count != 2:
        return -1
    return values[0] + values[1]

def main():
    empty List[Int] := []
    state := State(Bucket([7, 8], empty!take), 1)
    print(read(state, 1), read(state, -1), read(state, 2))
    append_head(state!mut)
    print(sum_heads(state), first(state.bucket.links))
    print(sum_both([2, 3], [4, 5, 6]), pair([4, 2]), pair([4]), tail_sum([7, 2, 4]))
"#,
        "8 -1 -1\n16 8\n14 6 -1 6\n",
    );
}

#[test]
fn bounds_are_revoked_by_writes_and_never_cross_fields_or_branches() {
    let p = Project::new();
    for body in [
        "if index in 0..len(state.items):\n        return state.other[index]",
        "if index in 0..len(state.items):\n        state.items.clear()\n        return state.items[index]",
        "if index in 0..len(state.items):\n        state.items = []\n        return state.items[index]",
        "if index in 0..len(state.items):\n        clear(state!mut)\n        return state.items[index]",
        "if index in 0..len(state.items) and clear(state!mut):\n        return state.items[index]",
        "if state.cursor in 0..len(state.items):\n        state.cursor += 1\n        return state.items[state.cursor]",
        "if index in 0..len(state.items) or index == 0:\n        return state.items[index]",
        "if index in 0..=len(state.items):\n        return state.items[index]",
        "count := len(state.items)\n    clear(state!mut)\n    if count == 2:\n        return state.items[1]",
        "count := len(state.items)\n    count = 2\n    if count == 2:\n        return state.items[1]",
        "if len(state.items) == 2:\n        return state.items[2]",
        "for pos in 0..len(state.items):\n        print(state.items[pos])\n        state.items.clear()",
        "if index in 0..len(state.items):\n        print(state.items[index])\n    return state.items[index]",
    ] {
        let source = format!(
            r#"type State all:
    items List[Int]
    other List[Int]
    cursor Int

def clear(state State!mut) -> Bool:
    state.items.clear()
    return true

def value(state State!mut, index Int) -> Int:
    {body}
    return -1

def main():
    print(1)
"#
        );
        p.rejects(&source, "Indexgrenze");
    }
}

fn rejects_literal_shift(p: &Project, src: &str, line: usize, token: &str) {
    let path = p.dir.join("main.phos");
    fs::write(&path, src).unwrap();
    let column = src.lines().nth(line - 1).unwrap().rfind(token).unwrap() + 1;
    let location = format!("main.phos:{line}:{column}");
    for profile in ["dev", "prod"] {
        let context = BuildContext::for_host(profile);
        let check = p.driver.check_with_context(&path, &context);
        let build = p.driver.build_with_context(&path, None, &context);
        for err in [check.unwrap_err(), build.unwrap_err()] {
            let CompileError::Frontend(diagnostic) = err else {
                panic!("expected frontend error ({profile}): {src}");
            };
            assert!(
                diagnostic.contains("Ungültiger Shift-Abstand in konstantem Ausdruck")
                    && diagnostic.contains(&location),
                "{profile}: {src}\n{diagnostic}\nexpected {location}"
            );
        }
    }
}

#[test]
fn local_free_scalar_arguments_reject_literal_shift_width_at_the_distance() {
    let p = Project::new();
    for (ty, width) in [
        ("U8", 8),
        ("I8", 8),
        ("U16", 16),
        ("I64", 64),
        ("U128", 128),
    ] {
        for op in ["<<", ">>"] {
            let distance = width.to_string();
            // Both a reachable call and an uncalled function body are checked.
            for caller in ["main", "unused"] {
                let suffix = if caller == "main" {
                    ""
                } else {
                    "\ndef main():\n    print(0)\n"
                };
                let source = format!(
                    "def accept(value {ty}) -> {ty}:\n    return value\n\ndef {caller}():\n    print(accept(1 {op} {distance}))\n{suffix}"
                );
                rejects_literal_shift(&p, &source, 5, &distance);
            }
        }
    }
    rejects_literal_shift(
        &p,
        "def accept(wide U128, narrow U8) -> U8:\n    print(wide)\n    return narrow\n\ndef main():\n    print(accept(1 << 127, (1 << 8) | 1))\n",
        6,
        "8",
    );
    rejects_literal_shift(
        &p,
        "def accept(value U8) -> U8:\n    return value\n\ndef main():\n    print(accept(1 >> -1))\n",
        5,
        "-1",
    );
}

#[test]
fn local_free_scalar_argument_bounds_do_not_leak_into_other_call_contexts() {
    let p = Project::new();
    fs::write(
        p.dir.join("helper.phos"),
        "def accept(value U128) -> U128:\n    return value\n",
    )
    .unwrap();
    p.both(
        r#"import .helper

def accept(value U8) -> U8:
    return value

def wide(value U128) -> U128:
    return value

def pair(first U8, second U128):
    print(first, second)

def len(value U8) -> Int:
    return 17

def invoke(accept def(U128) -> U128) -> U128:
    return accept(1 << 127)

def generic[Item](_value Item) -> Int:
    return 23

type Holder all:
    value U128 = 0

def Holder.accept(self!mut, value U128):
    self.value = value

def main():
    pair((1 << 7) | 1, 1 << 127)
    print(accept(1 << 7), wide(1 << 127), helper:accept(1 << 127))
    print(invoke(wide), 1 << 8, len([1 << 8]), generic(1 << 8))
    item := Holder:
        accept(1 << 127)
    print(item.value)
    item!with:
        accept(1 << 126)
    print(item.value)
"#,
        concat!(
            "129 170141183460469231731687303715884105728\n",
            "128 170141183460469231731687303715884105728 170141183460469231731687303715884105728\n",
            "170141183460469231731687303715884105728 256 1 23\n",
            "170141183460469231731687303715884105728\n",
            "85070591730234615865843651857942052864\n",
        ),
    );
    // The existing numeric analysis also sees the same-named print
    // declaration. Keep the builtin control a plain literal tree, rather
    // than unrelated typed print arguments subject to that older lookup.
    p.both(
        "def print(value U8):\n    print(value)\n\ndef main():\n    print(1 << 8)\n",
        "256\n",
    );
}

#[test]
fn opaque_and_indirect_scalar_arguments_keep_runtime_shift_checks() {
    let p = Project::new();
    fs::write(
        p.dir.join("helper.phos"),
        "def accept(value U8) -> U8:\n    return value\n",
    )
    .unwrap();
    for (source, expected) in [
        (
            "def accept(value U8) -> U8:\n    return value\n\ndef small_value() -> U8:\n    print(\"left\")\n    return 1\n\ndef main():\n    print(accept(small_value() << 128))\n",
            "left\n",
        ),
        (
            "import .helper\n\ndef main():\n    print(helper:accept(1 << 8))\n",
            "",
        ),
        (
            "def accept(value U8) -> U8:\n    return value\n\ndef invoke(accept def(U8) -> U8) -> U8:\n    return accept(1 << 8)\n\ndef main():\n    print(invoke(accept))\n",
            "",
        ),
        (
            "def accept(value U8) -> U8:\n    return value\n\ndef distance() -> Int:\n    print(\"right\")\n    return 8\n\ndef main():\n    print(accept(1 << distance()))\n",
            "right\n",
        ),
    ] {
        for prod in [false, true] {
            let out = p.run(source, prod);
            assert_eq!(out.status.code(), Some(1), "{source}\n{out:?}");
            assert!(
                String::from_utf8_lossy(&out.stderr).contains("Ungültiger Shift-Abstand"),
                "{source}\n{out:?}"
            );
            assert_eq!(String::from_utf8_lossy(&out.stdout), expected, "{source}");
        }
    }
}

#[test]
fn literal_shifts_reject_declared_scalar_widths_before_building() {
    let p = Project::new();
    for (ty, width) in [
        ("I8", 8),
        ("U8", 8),
        ("I16", 16),
        ("U16", 16),
        ("I32", 32),
        ("U32", 32),
        ("I64", 64),
        ("Int", 64),
        ("U64", 64),
        ("Usize", usize::BITS),
        ("I128", 128),
        ("U128", 128),
    ] {
        for op in ["<<", ">>"] {
            // The bad function is deliberately unused.
            let distance = width.to_string();
            rejects_literal_shift(
                &p,
                &format!(
                    "def unused(value {ty}) -> {ty}:\n    return value {op} {distance}\n\ndef main():\n    print(0)\n"
                ),
                2,
                &distance,
            );
        }
    }
    for (body, line, token) in [
        (
            "def main():\n    value U8 := 1\n    print(value << 8)\n",
            3,
            "8",
        ),
        (
            "def main():\n    value U8 := 1 >> 8\n    print(value)\n",
            2,
            "8",
        ),
        (
            "def main():\n    value U8 := (1 << 8) | 1\n    print(value)\n",
            2,
            "8",
        ),
        (
            "def main():\n    value U8 := 1\n    value = 1 << 8\n    print(value)\n",
            3,
            "8",
        ),
        (
            "def main():\n    left U8 := 1\n    right U8 := 2\n    print((left + right) << 8)\n",
            4,
            "8",
        ),
        (
            "def unused() -> U8:\n    return (1 << 8) + 1\n\ndef main():\n    print(0)\n",
            2,
            "8",
        ),
        (
            "type Wide all:\n    width U128\n\ndef main():\n    width U8 := 1\n    item := Wide:\n        width = width << 8\n    print(item.width)\n",
            7,
            "8",
        ),
        ("def main():\n    print(1 << 128)\n", 2, "128"),
        ("def main():\n    print(1 >> -1)\n", 2, "-1"),
        (
            "def main():\n    print(1 << 340282366920938463463374607431768211455)\n",
            2,
            "340282366920938463463374607431768211455",
        ),
        (
            "DISTANCE := 4294967296\n\ndef main():\n    print(1 << DISTANCE)\n",
            4,
            "DISTANCE",
        ),
        (
            "def unknown_width() -> U128:\n    return 1\n\ndef main():\n    print(unknown_width() << 4294967296)\n",
            5,
            "4294967296",
        ),
    ] {
        rejects_literal_shift(&p, body, line, token);
    }
}

#[test]
fn literal_shifts_preserve_valid_native_boundaries_and_distance_types() {
    Project::new().both(
        r#"type Wide all:
    width U128

def wide_value() -> U128:
    return 1

def main():
    byte U8 := 1
    byte = (1 << 7) | 1
    signed I128 := -8
    wide U128 := 1 << 127
    nested U128 := (1 << 3) << 124
    distance U8 := 1
    inferred := 1 << distance
    contextual U128 := inferred << 127
    print(byte >> 7, byte << -0, signed >> 127)
    print(wide, nested, contextual, wide_value() << 127)
    width U8 := 1
    item := Wide:
        width = 1 << 127
    conditional := Wide:
        if true:
            width = 1 << 127
        else:
            width = 0
    print(width, item.width, conditional.width)
"#,
        "1 129 -1\n170141183460469231731687303715884105728 170141183460469231731687303715884105728 0 170141183460469231731687303715884105728\n1 170141183460469231731687303715884105728 170141183460469231731687303715884105728\n",
    );
}

#[test]
fn literal_shifts_in_with_entries_do_not_inherit_lexical_target_width() {
    let p = Project::new();
    let source = r#"type Wide all:
    width U128

def main():
    width U8 := 1
    item := Wide(0)
    item!with:
        width = 1 << 127
    print(width, item.width)
"#;
    p.both(source, "1 170141183460469231731687303715884105728\n");
    rejects_literal_shift(&p, &source.replace("1 << 127", "width << 8"), 8, "8");
}

#[test]
fn unknown_or_dynamic_shift_distances_still_use_the_runtime_guard() {
    let p = Project::new();
    for src in [
        r#"def small_value() -> U8:
    print("left")
    return 1

def main():
    print(small_value() << 128)
"#,
        r#"def left_value() -> U8:
    print("left")
    return 1

def distance() -> I64:
    print("right")
    return 4294967296

def main():
    print(left_value() << distance())
"#,
        r#"def main():
    value U8 := 1
    print(value << (2 + 6))
"#,
    ] {
        for prod in [false, true] {
            let out = p.run(src, prod);
            assert_eq!(out.status.code(), Some(1), "{src}");
            assert!(
                String::from_utf8_lossy(&out.stderr).contains("Ungültiger Shift-Abstand"),
                "{src}\n{out:?}"
            );
            let expected = if src.contains("def distance()") {
                "left\nright\n"
            } else if src.contains("def small_value()") {
                "left\n"
            } else {
                ""
            };
            assert_eq!(String::from_utf8_lossy(&out.stdout), expected, "{src}");
        }
    }
}

#[test]
fn literal_shifts_respect_explicit_local_list_literal_elements() {
    let p = Project::new();
    for (ty, value, token) in [
        ("List[U8]", "[1 << 8]", "8"),
        ("List[U8]", "[1 >> 8]", "8"),
        ("List[List[U8]]", "[[1 << 8]]", "8"),
        ("List[U8]", "[(1 << 8) | 1]", "8"),
        ("List[U8]", "[1 >> -1]", "-1"),
        ("List[U128]", "[1 << 128]", "128"),
    ] {
        rejects_literal_shift(
            &p,
            &format!(
                "def unused():\n    values {ty} := {value}\n    print(values)\n\ndef main():\n    print(0)\n"
            ),
            2,
            token,
        );
    }
    p.both(
        r#"def main():
    narrow List[U8] := [1 << 7, 128 >> 7]
    wide List[U128] := [1 << 127, 170141183460469231731687303715884105728 >> 127]
    nested List[List[U8]] := [[1 << 7], [128 >> 7]]
    empty List[U8] := []
    print(narrow)
    print(wide)
    print(nested)
    print(len(empty))
"#,
        "[128, 1]\n[170141183460469231731687303715884105728, 1]\n[[128], [1]]\n0\n",
    );
}

#[test]
fn explicit_list_opaque_value_retains_dynamic_shift_guard() {
    let p = Project::new();
    let source = r#"def small_value() -> U8:
    print("left")
    return 1

def main():
    values List[U8] := [small_value() << 128]
    print(values)
"#;
    for prod in [false, true] {
        let out = p.run(source, prod);
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        assert_eq!(String::from_utf8_lossy(&out.stdout), "left\n");
        assert!(String::from_utf8_lossy(&out.stderr).contains("Ungültiger Shift-Abstand"));
    }
}

#[test]
fn literal_shifts_respect_explicit_local_map_literal_keys_and_values() {
    let p = Project::new();
    for (ty, value, token) in [
        ("Map[U8, U128]", "{1 << 8: 1}", "8"),
        ("Map[U128, U8]", "{1: 1 >> 8}", "8"),
        ("Map[U128, U8]", "{1: (1 << 8) | 1}", "8"),
        ("Map[U128, U8]", "{1: 1 >> -1}", "-1"),
        ("Map[U128, U8]", "{1 << 128: 1}", "128"),
        ("Map[Str, List[U8]]", "{\"key\": [1 << 8]}", "8"),
        ("List[Map[U8, U128]]", "[{1 << 8: 1}]", "8"),
        ("Map[Str, Map[U128, U8]]", "{\"key\": {1: 1 << 8}}", "8"),
    ] {
        rejects_literal_shift(
            &p,
            &format!(
                "def unused():\n    values {ty} := {value}\n    print(len(values))\n\ndef main():\n    print(0)\n"
            ),
            2,
            token,
        );
    }
    p.both(
        r#"def main():
    narrow Map[U8, U128] := {1 << 7: 1 << 127}
    wide Map[U128, U8] := {1 << 127: 128 >> 7}
    nested Map[Str, List[U8]] := {"key": [1 << 7]}
    empty Map[U8, U128] := {}
    for key, value in narrow:
        print(key, value)
    for key, value in wide:
        print(key, value)
    for key, value in nested:
        print(key, value)
    print(len(empty))
"#,
        "128 170141183460469231731687303715884105728\n170141183460469231731687303715884105728 1\nkey [128]\n0\n",
    );
}

#[test]
fn explicit_map_opaque_value_retains_dynamic_shift_guard() {
    let p = Project::new();
    for entries in ["small_value() << 128: 1", "1: small_value() << 128"] {
        let source = format!(
            "def small_value() -> U8:\n    print(\"left\")\n    return 1\n\ndef main():\n    values Map[U8, U8] := {{{entries}}}\n    print(len(values))\n"
        );
        for prod in [false, true] {
            let out = p.run(&source, prod);
            assert_eq!(out.status.code(), Some(1), "{out:?}");
            assert_eq!(String::from_utf8_lossy(&out.stdout), "left\n");
            assert!(String::from_utf8_lossy(&out.stderr).contains("Ungültiger Shift-Abstand"));
        }
    }
}

#[test]
fn literal_shifts_respect_direct_owned_collection_literal_returns() {
    let p = Project::new();
    for (ty, value, token) in [
        ("List[U8]", "[1 << 8]", "8"),
        ("List[U8]", "[1 >> 8]", "8"),
        ("List[U8]", "[1 >> -1]", "-1"),
        ("List[List[U8]]", "[[1 << 8]]", "8"),
        ("List[U8]", "[(1 << 8) | 1]", "8"),
        ("List[U128]", "[1 << 128]", "128"),
        ("Map[U8,U128]", "{1 << 8: 1}", "8"),
        ("Map[U128,U8]", "{1: 1 >> 8}", "8"),
        ("Map[U128,U8]", "{1 << 128: 1}", "128"),
        ("Map[Str,List[U8]]", "{\"key\": [1 << 8]}", "8"),
        ("List[Map[U8,U128]]", "[{1 << 8: 1}]", "8"),
        ("Map[Str,Map[U128,U8]]", "{\"key\": {1: 1 << 8}}", "8"),
    ] {
        rejects_literal_shift(
            &p,
            &format!("def unused() -> {ty}:\n    return {value}\n\ndef main():\n    print(0)\n"),
            2,
            token,
        );
    }
    rejects_literal_shift(
        &p,
        "def values() -> List[U8]:\n    return [1 << 8]\n\ndef main():\n    print(0)\n    print(values())\n",
        2,
        "8",
    );
    p.both(r#"def narrow() -> List[U8]:
    return [1 << 7, 128 >> 7]

def wide() -> List[U128]:
    return [1 << 127, 170141183460469231731687303715884105728 >> 127]

def nested() -> List[List[U8]]:
    return [[1 << 7], [128 >> 7]]

def pairs() -> Map[U8,U128]:
    return {1 << 7: 1 << 127}

def wide_pairs() -> Map[U128,U8]:
    return {1 << 127: 128 >> 7}

def nested_pairs() -> Map[Str,List[U8]]:
    return {"key": [1 << 7]}

def empty() -> List[U8]:
    return []

def main():
    print(narrow())
    print(wide())
    print(nested())
    values := pairs()
    for key, value in values:
        print(key, value)
    wide_values := wide_pairs()
    for key, value in wide_values:
        print(key, value)
    nested_values := nested_pairs()
    for key, value in nested_values:
        print(key, value)
    print(len(empty()))
"#,
"[128, 1]\n[170141183460469231731687303715884105728, 1]\n[[128], [1]]\n128 170141183460469231731687303715884105728\n170141183460469231731687303715884105728 1\nkey [128]\n0\n");
}

#[test]
fn opaque_collection_return_operands_keep_runtime_shift_guard() {
    let p = Project::new();
    for (ty, value) in [
        ("List[U8]", "[small_value() << 128]"),
        ("Map[U8,U8]", "{small_value() << 128: 1}"),
        ("Map[U8,U8]", "{1: small_value() << 128}"),
    ] {
        let source = format!(
            "def small_value() -> U8:\n    print(\"left\")\n    return 1\n\ndef values() -> {ty}:\n    return {value}\n\ndef main():\n    values()\n    print(\"after\")\n"
        );
        for prod in [false, true] {
            let out = p.run(&source, prod);
            assert_eq!(out.status.code(), Some(1), "{out:?}");
            assert_eq!(String::from_utf8_lossy(&out.stdout), "left\n");
            assert!(String::from_utf8_lossy(&out.stderr).contains("Ungültiger Shift-Abstand"));
        }
    }
}

#[test]
fn collection_return_context_does_not_leak_into_other_return_shapes() {
    let p = Project::new();
    for source in [
        "def unused() -> List[U8]:\n    if true:\n        return [1 << 8]\n    return [1]\n",
        "def unused() -> Result[List[U8], Str]:\n    return Ok([1 << 8])\n",
        "def unused[Item](value Item) -> List[U8]:\n    return [1 << 8]\n",
    ] {
        let source = format!("{source}\ndef main():\n    print(0)\n");
        let path = p.dir.join("main.phos");
        fs::write(&path, source).unwrap();
        for profile in ["dev", "prod"] {
            p.driver
                .check_with_context(&path, &BuildContext::for_host(profile))
                .unwrap();
        }
    }
}

#[test]
fn literal_shifts_respect_explicit_direct_local_collection_parameters() {
    let p = Project::new();
    for (ty, value, token) in [
        ("List[U8]", "[1 << 8]", "8"),
        ("List[U8]", "[1 >> 8]", "8"),
        ("List[U8]", "[1 >> -1]", "-1"),
        ("List[U8]", "[(1 << 8) | 1]", "8"),
        ("List[List[U8]]", "[[1 << 8]]", "8"),
        ("List[U128]", "[1 << 128]", "128"),
        ("Map[U8,U128]", "{1 << 8: 1}", "8"),
        ("Map[U128,U8]", "{1: 1 >> 8}", "8"),
        ("Map[U128,U8]", "{1 << 128: 1}", "128"),
        ("Map[Str,List[U8]]", "{\"key\": [1 << 8]}", "8"),
        ("List[Map[U8,U128]]", "[{1 << 8: 1}]", "8"),
        ("Map[Str,Map[U128,U8]]", "{\"key\": {1: 1 << 8}}", "8"),
    ] {
        for caller in ["unused", "main"] {
            let suffix = if caller == "main" {
                ""
            } else {
                "\ndef main():\n    print(0)\n"
            };
            rejects_literal_shift(
                &p,
                &format!(
                    "def accept(values {ty}):\n    print(len(values))\n\ndef {caller}():\n    accept({value})\n{suffix}"
                ),
                5,
                token,
            );
        }
    }
    rejects_literal_shift(
        &p,
        "def accept(wide List[U128], narrow Map[U8,U8]):\n    print(len(wide), len(narrow))\n\ndef main():\n    accept([1 << 127], {1 << 8: 1})\n",
        5,
        "8",
    );
    p.both(r#"def narrow(values List[U8]):
    print(values)

def wide(values List[U128]):
    print(values)

def nested(values List[List[U8]]):
    print(values)

def pairs(values Map[U8,U128]):
    for key, value in values:
        print(key, value)

def wide_pairs(values Map[U128,U8]):
    for key, value in values:
        print(key, value)

def mixed(values Map[Str,List[U8]]):
    for key, value in values:
        print(key, value)

def both(first List[U8], second List[U128]):
    print(first, second)

def main():
    narrow([1 << 7, 128 >> 7])
    wide([1 << 127, 170141183460469231731687303715884105728 >> 127])
    nested([[1 << 7], [128 >> 7]])
    pairs({1 << 7: 1 << 127})
    wide_pairs({1 << 127: 128 >> 7})
    mixed({"key":[1 << 7]})
    both([1 << 7], [1 << 127])
    narrow([])
"#,
"[128, 1]\n[170141183460469231731687303715884105728, 1]\n[[128], [1]]\n128 170141183460469231731687303715884105728\n170141183460469231731687303715884105728 1\nkey [128]\n[128] [170141183460469231731687303715884105728]\n[]\n");
}

#[test]
fn collection_parameter_width_does_not_leak_into_indirect_or_generic_calls() {
    let p = Project::new();
    fs::write(
        p.dir.join("helper.phos"),
        "def accept(values List[U128]) -> Int:\n    print(values)\n    return len(values)\n",
    )
    .unwrap();
    p.both(r#"import .helper

def accept(values List[U8]) -> Int:
    return len(values)

def wide(values List[U128]) -> Int:
    print(values)
    return len(values)

def invoke(accept def(List[U128]) -> Int) -> Int:
    return accept([1 << 127])

def len(values List[U8]) -> Int:
    return 17

def generic[Item](values List[Item]) -> Int:
    return len(values)

def main():
    print(invoke(wide))
    print(helper:accept([1 << 127]))
    print(len([1 << 8]), generic([1 << 8]))
"#, "[170141183460469231731687303715884105728]\n1\n[170141183460469231731687303715884105728]\n1\n1 1\n");
}

#[test]
fn opaque_collection_argument_operands_keep_runtime_shift_guard() {
    let p = Project::new();
    for (ty, value) in [
        ("List[U8]", "[small_value() << 128]"),
        ("Map[U8,U8]", "{small_value() << 128: 1}"),
        ("Map[U8,U8]", "{1: small_value() << 128}"),
    ] {
        let source = format!(
            "def small_value() -> U8:\n    print(\"left\")\n    return 1\n\ndef accept(values {ty}):\n    print(len(values))\n\ndef main():\n    accept({value})\n    print(\"after\")\n"
        );
        for prod in [false, true] {
            let out = p.run(&source, prod);
            assert_eq!(out.status.code(), Some(1), "{out:?}");
            assert_eq!(String::from_utf8_lossy(&out.stdout), "left\n");
            assert!(String::from_utf8_lossy(&out.stderr).contains("Ungültiger Shift-Abstand"));
        }
    }
}

#[test]
fn literal_shifts_respect_existing_explicit_owned_lexical_collection_assignment() {
    let p = Project::new();
    for (ty, initial, value, token) in [
        ("List[U8]", "[1]", "[1 << 8]", "8"),
        ("List[U8]", "[1]", "[1 >> 8]", "8"),
        ("List[U8]", "[1]", "[1 >> -1]", "-1"),
        ("List[U8]", "[1]", "[(1 << 8) | 1]", "8"),
        ("List[List[U8]]", "[[1]]", "[[1 << 8]]", "8"),
        ("List[U128]", "[1]", "[1 << 128]", "128"),
        ("Map[U8,U128]", "{1:1}", "{1 << 8: 1}", "8"),
        ("Map[U128,U8]", "{1:1}", "{1: 1 >> 8}", "8"),
        ("Map[U128,U8]", "{1:1}", "{1 << 128: 1}", "128"),
        (
            "Map[Str,List[U8]]",
            "{\"key\":[1]}",
            "{\"key\":[1 << 8]}",
            "8",
        ),
        ("List[Map[U8,U128]]", "[{1:1}]", "[{1 << 8:1}]", "8"),
        (
            "Map[Str,Map[U128,U8]]",
            "{\"key\":{1:1}}",
            "{\"key\":{1:1 << 8}}",
            "8",
        ),
    ] {
        rejects_literal_shift(
            &p,
            &format!(
                "def unused():\n    values {ty} := {initial}\n    values = {value}\n    print(len(values))\n\ndef main():\n    print(0)\n"
            ),
            3,
            token,
        );
    }
    rejects_literal_shift(
        &p,
        "def main():\n    values List[U8] := [1]\n    if true:\n        values = [1 << 8]\n    print(values)\n",
        4,
        "8",
    );
    p.both(r#"def main():
    narrow List[U8] := []
    narrow = [1 << 7, 128 >> 7]
    wide List[U128] := [1]
    wide = [1 << 127, 170141183460469231731687303715884105728 >> 127]
    nested List[List[U8]] := [[1]]
    nested = [[1 << 7], [128 >> 7]]
    pairs Map[U8,U128] := {}
    pairs = {1 << 7: 1 << 127}
    wide_pairs Map[U128,U8] := {1:1}
    wide_pairs = {1 << 127:128 >> 7}
    mixed Map[Str,List[U8]] := {}
    mixed = {"key":[1 << 7]}
    print(narrow)
    print(wide)
    print(nested)
    for key, value in pairs:
        print(key, value)
    for key, value in wide_pairs:
        print(key, value)
    for key, value in mixed:
        print(key, value)
    if true:
        narrow = [1 << 6]
    print(narrow)
    narrow = []
    print(len(narrow))
"#,"[128, 1]\n[170141183460469231731687303715884105728, 1]\n[[128], [1]]\n128 170141183460469231731687303715884105728\n170141183460469231731687303715884105728 1\nkey [128]\n[64]\n0\n");
}

#[test]
fn collection_assignment_proof_follows_scope_and_excludes_inferred_or_callable_initializers() {
    let p = Project::new();
    p.both(
        r#"def create() -> List[U8]:
    return [1]

def unused():
    values List[U8] := create()
    values = [1 << 8]
    print(values)

def choose(flag Bool):
    if flag:
        values List[U8] := [1]
        values = [1 << 7]
        print(values)
    else:
        values List[U128] := [1]
        values = [1 << 127]
        print(values)
    values := [1]
    values = [1 << 8]
    print(values)

def main():
    choose(true)
    choose(false)
"#,
        "[128]\n[256]\n[170141183460469231731687303715884105728]\n[256]\n",
    );
    for (body, diagnostic) in [
        ("values List[U8] = [1]", "Typangabe bei"),
        ("values = [1]", "Unbekannte Variable"),
        (
            "values List[U8] := [1]\n    values List[U8] = [1 << 8]",
            "Typangabe bei",
        ),
    ] {
        p.rejects(&format!("def main():\n    {body}\n"), diagnostic);
    }
}

#[test]
fn opaque_collection_reassignment_operands_keep_runtime_shift_guard() {
    let p = Project::new();
    for (ty, initial, value) in [
        ("List[U8]", "[1]", "[small_value() << 128]"),
        ("Map[U8,U8]", "{1:1}", "{small_value() << 128: 1}"),
        ("Map[U8,U8]", "{1:1}", "{1: small_value() << 128}"),
    ] {
        let source = format!(
            "def small_value() -> U8:\n    print(\"left\")\n    return 1\n\ndef main():\n    values {ty} := {initial}\n    values = {value}\n    print(len(values))\n"
        );
        for prod in [false, true] {
            let out = p.run(&source, prod);
            assert_eq!(out.status.code(), Some(1), "{out:?}");
            assert_eq!(String::from_utf8_lossy(&out.stdout), "left\n");
            assert!(String::from_utf8_lossy(&out.stderr).contains("Ungültiger Shift-Abstand"));
        }
    }
}

#[test]
fn implicit_optional_scalar_bindings_check_literal_shift_payload_width() {
    let p = Project::new();
    for (ty, expr, token) in [
        ("U8?", "1 << 8", "8"),
        ("U8?", "1 >> 8", "8"),
        ("U8?", "1 >> -1", "-1"),
        ("U8?", "(1 << 8) | 1", "8"),
        ("I16?", "1 << 16", "16"),
        ("U128?", "1 << 128", "128"),
        ("U128?", "1 >> 128", "128"),
    ] {
        rejects_literal_shift(
            &p,
            &format!(
                "def unused():\n    value {ty} := {expr}\n    print(value)\n\ndef main():\n    print(0)\n"
            ),
            2,
            token,
        );
    }
    p.both(
        r#"def main():
    narrow U8? := 1 << 7
    right U8? := 128 >> 7
    wide U128? := 1 << 127
    wide_right U128? := 170141183460469231731687303715884105728 >> 127
    signed I16? := (1 << 14) | 1
    absent U8? := None
    print(narrow)
    print(right)
    print(wide)
    print(wide_right)
    print(signed)
    print(absent)
"#,
        "Some(128)\nSome(1)\nSome(170141183460469231731687303715884105728)\nSome(1)\nSome(16385)\nNone\n",
    );
}

#[test]
fn optional_payload_context_does_not_change_opaque_shift_evaluation() {
    let p = Project::new();
    for (expr, expected) in [
        ("small_value() << 128", "left\n"),
        ("1 << distance()", "right\n"),
        ("small_value() << distance()", "left\nright\n"),
    ] {
        let src = format!(
            "def small_value() -> U8:\n    print(\"left\")\n    return 1\n\ndef distance() -> Int:\n    print(\"right\")\n    return 8\n\ndef main():\n    value U8? := {expr}\n    print(value)\n"
        );
        for prod in [false, true] {
            let out = p.run(&src, prod);
            assert_eq!(out.status.code(), Some(1), "{out:?}");
            assert_eq!(String::from_utf8_lossy(&out.stdout), expected);
            assert!(String::from_utf8_lossy(&out.stderr).contains("Ungültiger Shift-Abstand"));
        }
    }
    p.both(
        "def distance() -> Int:\n    print(\"right\")\n    return 7\n\ndef main():\n    value U8? := 1 << distance()\n    print(value)\n",
        "right\nSome(128)\n",
    );
}

#[test]
fn implicit_optional_binding_preserves_other_wrapper_contexts() {
    let p = Project::new();
    let path = p.dir.join("main.phos");
    for source in [
        "def main():\n    value U8? := Some(1 << 8)\n    print(value)\n",
        "def get() -> U8?:\n    return 1 << 8\n\ndef main():\n    print(0)\n",
        "def main():\n    value U8? := None\n    value = 1 << 8\n    print(value)\n",
        "def main():\n    values List[U8]? := [1 << 8]\n    print(values)\n",
    ] {
        fs::write(&path, source).unwrap();
        for profile in ["dev", "prod"] {
            let context = BuildContext::for_host(profile);
            let result = p.driver.check_with_context(&path, &context);
            assert!(result.is_ok(), "{profile}: {source}: {result:?}");
        }
    }
    fs::write(
        &path,
        "def get(value U8?):\n    print(value)\n\ndef main():\n    get(1 << 8)\n",
    )
    .unwrap();
    for profile in ["dev", "prod"] {
        let context = BuildContext::for_host(profile);
        let err = p
            .driver
            .check_with_context(&path, &context)
            .unwrap_err()
            .render();
        assert!(err.contains("Typen passen nicht zusammen"), "{err}");
        assert!(!err.contains("Ungültiger Shift-Abstand"), "{err}");
    }
}
