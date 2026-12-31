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
fn native_literal_shift_lowering_keeps_width_and_evaluation_checks() {
    let p = Project::new();
    let src = r#"def left_value() -> U8:
    print("left")
    return 129

def distance() -> Int:
    print("right")
    return 1

def main():
    literal U8 := left_value() << 1
    dynamic U8 := left_value() << distance()
    signed I128 := -8
    wide U128 := 1
    print(literal, dynamic, signed >> 127, wide << 127)
"#;
    p.both(
        src,
        "left\nleft\nright\n2 2 -1 170141183460469231731687303715884105728\n",
    );
    let path = p.dir.join("main.phos");
    for prod in [false, true] {
        let emitted = p.driver.emit_rust(&path, prod).unwrap();
        let shifts: Vec<_> = emitted
            .lines()
            .filter(|line| line.contains("Integer::shift"))
            .collect();
        // Both literal directions still call the checked runtime helper; only
        // the dynamic expression needs the generated fallible conversion.
        assert!(
            shifts.iter().any(|line| line.contains(",1u32,true)")),
            "{emitted}"
        );
        assert!(
            shifts.iter().any(|line| line.contains(",127u32,false)")),
            "{emitted}"
        );
        assert!(
            shifts.iter().any(|line| line.contains(",127u32,true)")),
            "{emitted}"
        );
        assert_eq!(
            shifts
                .iter()
                .filter(|line| line.contains("u32::try_from("))
                .count(),
            1,
            "{emitted}"
        );
    }

    for distance in ["8", "-1", "4294967296"] {
        let bad = format!(
            r#"def left_value() -> U8:
    print("left")
    return 129

def distance() -> Int:
    print("right")
    return {distance}

def main():
    print(left_value() >> distance())
"#
        );
        for prod in [false, true] {
            let out = p.run(&bad, prod);
            assert_eq!(out.status.code(), Some(1), "{bad}");
            assert_eq!(out.stdout, b"left\nright\n", "{bad}");
            assert!(
                String::from_utf8_lossy(&out.stderr).contains("Ungültiger Shift-Abstand"),
                "{out:?}"
            );
        }
    }
}

#[test]
fn native_large_shift_literals_are_not_truncated_or_defaulted_to_i32() {
    let p = Project::new();
    let path = p.dir.join("main.phos");
    // The width of a call result can be unknown to frontend validation. A
    // distance within u32 but outside every native width must reach the width
    // guard, not a Rust default-integer literal overflow.
    let source = r#"def left_value() -> U8:
    print("left")
    return 129

def main():
    print(left_value() << 4294967295)
"#;
    for prod in [false, true] {
        let out = p.run(source, prod);
        assert_eq!(out.status.code(), Some(1));
        assert_eq!(out.stdout, b"left\n");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("Ungültiger Shift-Abstand"),
            "{out:?}"
        );
        let emitted = p.driver.emit_rust(&path, prod).unwrap();
        assert!(
            emitted.lines().any(
                |line| line.contains("Integer::shift") && line.contains(",4294967295u32,true)")
            ),
            "{emitted}"
        );
    }
    // An impossible u32 conversion must not truncate. The frontend may
    // diagnose it earlier; otherwise the backend fails after the left operand.
    let source = source.replace("4294967295", "4294967296");
    fs::write(&path, &source).unwrap();
    for prod in [false, true] {
        match p.driver.run(&path, prod) {
            Ok((out, _)) => {
                assert_eq!(out.status.code(), Some(1));
                assert_eq!(out.stdout, b"left\n");
                assert!(
                    String::from_utf8_lossy(&out.stderr).contains("Ungültiger Shift-Abstand"),
                    "{out:?}"
                );
            }
            Err(CompileError::Frontend(diagnostic)) => assert!(
                diagnostic.contains("Ungültiger Shift-Abstand"),
                "{diagnostic}"
            ),
            Err(error) => panic!("{}", error.render()),
        }
    }
}

#[test]
fn native_checked_compound_arithmetic_remains_checked() {
    let p = Project::new();
    let src = r#"def step() -> I8:
    print("rhs")
    return 1

def main():
    value I8 := 127
    value += step()
    print(value)
"#;
    for prod in [false, true] {
        let out = p.run(src, prod);
        assert_eq!(out.status.code(), Some(1));
        assert_eq!(out.stdout, b"rhs\n");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("Überlauf"),
            "{out:?}"
        );
    }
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
        ("coord_x U8 := 1", "coord_x << 8", "Shift"),
        ("coord_x I32 := 1", "coord_x >> -1", "Shift"),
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
