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

// Golden vectors generated independently with Python integer arithmetic,
// never with Phos's decimal implementation. Keep the fixture reproducible
// with seed 138256 and each width's exact powers-of-two bounds.
const WIDE_FIXED_VECTORS: &str = include_str!("wide-fixed-decimal-vectors.tsv");

#[test]
fn standalone_wide_signatures_borrow_and_materialize_owned_results_for_all_widths() {
    let p = Project::new();
    let mut cases = vec![(
        "256",
        "-57896044618658097711785492504343953926634992332820282019728792003956564819968",
        "57896044618658097711785492504343953926634992332820282019728792003956564819967",
        "115792089237316195423570985008687907853269984665640564039457584007913129639935",
    )];
    for line in WIDE_FIXED_VECTORS
        .lines()
        .filter(|line| !line.starts_with('#'))
    {
        let fields = line.split('\t').collect::<Vec<_>>();
        let [bits, min, max, unsigned_max, ..] = fields.as_slice() else {
            panic!("Invalid golden fixture")
        };
        cases.push((bits, min, max, unsigned_max));
    }
    for (bits, minimum, maximum, unsigned_max) in cases {
        let mut source = String::new();
        let mut body = String::from("def main():\n");
        let mut expected = String::new();
        for (suffix, ty, literal) in [
            ("signed", format!("I{bits}"), minimum),
            ("unsigned", format!("U{bits}"), unsigned_max),
        ] {
            source.push_str(&format!(
                r#"def read_{suffix}(value {ty}!read) -> {ty}:
    return value

def plain_{suffix}(value {ty}) -> {ty}:
    view := value!read
    return view

def forward_{suffix}(value {ty}!read) -> {ty}:
    result {ty} := plain_{suffix}(value)
    return result

def show_{suffix}(value {ty}):
    print(value)

"#
            ));
            body.push_str(&format!(
                r#"    original_{suffix} {ty} := {literal}
    alias_{suffix} := original_{suffix}!read
    saved_{suffix} {ty} := read_{suffix}(alias_{suffix})
    twin_{suffix} {ty} := forward_{suffix}(saved_{suffix})
    show_{suffix}(twin_{suffix})
    print(original_{suffix}, saved_{suffix}, twin_{suffix})
"#
            ));
            expected.push_str(&format!("{literal}\n{literal} {literal} {literal}\n"));
        }
        body.push_str(&format!("    upper_signed I{bits} := {maximum}\n    upper_saved I{bits} := plain_signed(upper_signed)\n    print(upper_signed, upper_saved)\n"));
        expected.push_str(&format!("{maximum} {maximum}\n"));
        source.push_str(&body);
        p.both(&source, &expected);
        for prod in [false, true] {
            let generated = p.driver.emit_rust(&p.dir.join("main.phos"), prod).unwrap();
            for (suffix, ty) in [
                ("signed", format!("I{bits}")),
                ("unsigned", format!("U{bits}")),
            ] {
                for name in ["read", "plain", "forward"] {
                    assert!(generated.contains(&format!("fn {name}_{suffix}(value: &phos_runtime::prelude::{ty}) -> phos_runtime::prelude::{ty}")), "wrong signature: {generated}");
                }
            }
            assert!(
                generated.contains("return (*value).clone();")
                    && generated.contains("return (*view).clone();")
                    && generated.contains("return result;"),
                "wrong owned materialization: {generated}"
            );
        }
    }
}

#[test]
fn standalone_wide_signatures_return_canonical_owned_literals_for_all_widths() {
    let p = Project::new();
    let mut cases = vec![(
        "256",
        "-57896044618658097711785492504343953926634992332820282019728792003956564819968",
        "57896044618658097711785492504343953926634992332820282019728792003956564819967",
        "115792089237316195423570985008687907853269984665640564039457584007913129639935",
    )];
    for line in WIDE_FIXED_VECTORS
        .lines()
        .filter(|line| !line.starts_with('#'))
    {
        let fields = line.split('\t').collect::<Vec<_>>();
        let [bits, min, max, unsigned_max, ..] = fields.as_slice() else {
            panic!("Invalid golden fixture")
        };
        cases.push((bits, min, max, unsigned_max));
    }
    for (bits, minimum, maximum, unsigned_max) in cases {
        let mut source = String::new();
        let mut body = String::from("def main():\n");
        let mut expected = String::new();
        let mut returns = Vec::new();
        for (name, ty, literal, canonical, attach) in [
            ("minimum", format!("I{bits}"), minimum, minimum, "!read"),
            ("maximum", format!("I{bits}"), maximum, maximum, ""),
            (
                "unsigned_max",
                format!("U{bits}"),
                unsigned_max,
                unsigned_max,
                "!read",
            ),
            ("signed_zero", format!("I{bits}"), "-0", "0", ""),
            ("signed_one", format!("I{bits}"), "-1", "-1", "!read"),
            ("unsigned_zero", format!("U{bits}"), "0", "0", ""),
            ("leading_zeros", format!("U{bits}"), "00001", "1", "!read"),
        ] {
            source.push_str(&format!(
                "def return_{name}(value {ty}{attach}) -> {ty}:\n    print(value)\n    return {literal}\n\n"
            ));
            body.push_str(&format!(
                "    original_{name} {ty} := 7\n    saved_{name} {ty} := return_{name}(original_{name})\n    print(original_{name}, saved_{name})\n"
            ));
            expected.push_str(&format!("7\n7 {canonical}\n"));
            returns.push((ty, canonical));
        }
        source.push_str(&body);
        p.both(&source, &expected);
        for prod in [false, true] {
            let generated = p.driver.emit_rust(&p.dir.join("main.phos"), prod).unwrap();
            for (ty, _) in &returns {
                assert!(
                    generated.contains(&format!("return phos_runtime::prelude::{ty}::from_words(")),
                    "{ty} {generated}"
                );
            }
            assert!(!generated.contains("return (*value).clone();"));
        }
    }
}

#[test]
fn standalone_wide_literal_returns_reject_adjacent_bounds_before_lowering() {
    use phos::comptime::BuildContext;
    let p = Project::new();
    let path = p.dir.join("main.phos");
    let mut cases = vec![(
        "256",
        "-57896044618658097711785492504343953926634992332820282019728792003956564819969",
        "57896044618658097711785492504343953926634992332820282019728792003956564819968",
        "115792089237316195423570985008687907853269984665640564039457584007913129639936",
    )];
    for line in WIDE_FIXED_VECTORS
        .lines()
        .filter(|line| !line.starts_with('#'))
    {
        let fields = line.split('\t').collect::<Vec<_>>();
        let [bits, _, _, _, below, above, above_unsigned, ..] = fields.as_slice() else {
            panic!("Invalid golden fixture")
        };
        cases.push((bits, below, above, above_unsigned));
    }
    for (bits, below, above, above_unsigned) in cases {
        for (ty, literal) in [
            (format!("I{bits}"), below),
            (format!("I{bits}"), above),
            (format!("U{bits}"), above_unsigned),
            (format!("U{bits}"), "-0"),
            (format!("U{bits}"), "-1"),
        ] {
            let source = format!(
                "def unused(value {ty}) -> {ty}:\n    return {literal}\n\ndef main():\n    print(0)\n"
            );
            fs::write(&path, &source).unwrap();
            for profile in ["dev", "prod"] {
                let ctx = BuildContext::for_host(profile);
                for error in [
                    p.driver.check_with_context(&path, &ctx).unwrap_err(),
                    p.driver.build_with_context(&path, None, &ctx).unwrap_err(),
                ] {
                    let CompileError::Frontend(text) = error else {
                        panic!("expected frontend error: {profile} {source}")
                    };
                    assert!(
                        text.contains(&format!("Ganzzahl außerhalb des {ty}-Bereichs."))
                            && text.contains("main.phos:2:"),
                        "{profile}: {text}"
                    );
                }
            }
        }
    }
    p.both(
        "def small() -> I8:\n    return -1\n\ndef main():\n    print(small())\n",
        "-1\n",
    );
}

#[test]
fn standalone_wide_signatures_borrow_direct_literal_arguments_for_all_widths() {
    let p = Project::new();
    let mut cases = vec![(
        "256",
        "-57896044618658097711785492504343953926634992332820282019728792003956564819968",
        "57896044618658097711785492504343953926634992332820282019728792003956564819967",
        "115792089237316195423570985008687907853269984665640564039457584007913129639935",
    )];
    for line in WIDE_FIXED_VECTORS
        .lines()
        .filter(|line| !line.starts_with('#'))
    {
        let fields = line.split('\t').collect::<Vec<_>>();
        let [bits, min, max, unsigned_max, ..] = fields.as_slice() else {
            panic!("Invalid golden fixture")
        };
        cases.push((bits, min, max, unsigned_max));
    }
    for (bits, minimum, maximum, unsigned_max) in cases {
        let mut source = String::from("def main():\n");
        let mut providers = String::new();
        let mut expected = String::new();
        let mut literals = Vec::new();
        for (suffix, ty, literal, upper) in [
            ("signed", format!("I{bits}"), minimum, maximum),
            ("unsigned", format!("U{bits}"), unsigned_max, "0"),
        ] {
            let zero = if suffix == "signed" { "-0" } else { "0" };
            source.push_str(&format!(
                "    show_{suffix}({literal})\n    saved_{suffix} {ty} := identify_{suffix}({upper})\n    pair_{suffix}(saved_{suffix}, {literal})\n    pair_{suffix}({zero}, saved_{suffix})\n    print(saved_{suffix})\n"
            ));
            // Header order deliberately follows main, with both ordinary
            // and !read annotations and a multiline parameter list.
            providers.push_str(&format!(
                "\n# provider for {suffix}\ndef show_{suffix}(value {ty}):\n    print(value)\n\ndef identify_{suffix}(value {ty}!read) -> {ty}:\n    return value\n\ndef pair_{suffix}(\n    first {ty},\n    second {ty}!read\n):\n    print(first, second)\n"
            ));
            expected.push_str(&format!(
                "{literal}\n{upper} {literal}\n0 {upper}\n{upper}\n"
            ));
            literals.push((suffix, ty, literal, upper));
        }
        let leading_zeros = "0_".repeat(1300);
        source.push_str(&format!(
            "    show_unsigned({leading_zeros}1)\n    show_signed(1)\n"
        ));
        expected.push_str("1\n1\n");
        // Even an unused parameterless helper must be checked, and can call
        // a provider that appears later in source order.
        source.push_str("\ndef unused():\n    show_unsigned(1)\n");
        source.push_str(&providers);
        p.both(&source, &expected);
        for prod in [false, true] {
            let generated = p.driver.emit_rust(&p.dir.join("main.phos"), prod).unwrap();
            for (suffix, ty, _, _) in &literals {
                assert!(generated.contains(&format!(
                    "fn show_{suffix}(value: &phos_runtime::prelude::{ty})"
                )));
                assert!(
                    generated.contains(&format!(
                        "show_{suffix}(&phos_runtime::prelude::{ty}::from_words("
                    )),
                    "{generated}"
                );
                assert!(
                    generated.contains(&format!(
                        "identify_{suffix}(&phos_runtime::prelude::{ty}::from_words("
                    )),
                    "{generated}"
                );
            }
            assert!(generated.contains("return (*value).clone();"));
        }
    }
}

#[test]
fn standalone_wide_literal_arguments_reject_adjacent_bounds_before_lowering() {
    use phos::comptime::BuildContext;
    let p = Project::new();
    let path = p.dir.join("main.phos");
    let mut cases = vec![(
        "256",
        "-57896044618658097711785492504343953926634992332820282019728792003956564819969",
        "57896044618658097711785492504343953926634992332820282019728792003956564819968",
        "115792089237316195423570985008687907853269984665640564039457584007913129639936",
    )];
    for line in WIDE_FIXED_VECTORS
        .lines()
        .filter(|line| !line.starts_with('#'))
    {
        let fields = line.split('\t').collect::<Vec<_>>();
        let [bits, _, _, _, below, above, above_unsigned, ..] = fields.as_slice() else {
            panic!("Invalid golden fixture")
        };
        cases.push((bits, below, above, above_unsigned));
    }
    for (bits, below, above, above_unsigned) in cases {
        for (ty, literal) in [
            (format!("I{bits}"), below),
            (format!("I{bits}"), above),
            (format!("U{bits}"), above_unsigned),
            (format!("U{bits}"), "-0"),
            (format!("U{bits}"), "-1"),
        ] {
            let source = format!(
                "def main():\n    show({literal})\n\ndef show(value {ty}!read):\n    print(value)\n"
            );
            fs::write(&path, &source).unwrap();
            for profile in ["dev", "prod"] {
                let ctx = BuildContext::for_host(profile);
                for error in [
                    p.driver.check_with_context(&path, &ctx).unwrap_err(),
                    p.driver.build_with_context(&path, None, &ctx).unwrap_err(),
                ] {
                    let CompileError::Frontend(text) = error else {
                        panic!("expected frontend error: {profile} {source}")
                    };
                    assert!(
                        text.contains(&format!("Ganzzahl außerhalb des {ty}-Bereichs."))
                            && text.contains("main.phos:2:"),
                        "{profile}: {text}"
                    );
                }
            }
        }
    }
    p.both(
        "def small(value I8) -> I8:\n    return value\n\ndef main():\n    print(small(-1))\n",
        "-1\n",
    );
}

const WIDE_ADD_SUB_VECTORS: &str = include_str!("wide-fixed-add-sub-vectors.tsv");

fn wide_add_sub_vectors() -> impl Iterator<Item = [&'static str; 5]> {
    WIDE_ADD_SUB_VECTORS
        .lines()
        .filter(|line| !line.starts_with('#'))
        .map(|line| {
            line.split('\t')
                .collect::<Vec<_>>()
                .try_into()
                .expect("five independent vector fields")
        })
}

#[test]
fn fixed_wide_add_sub_returns_owned_results_without_moving_all_ten_types() {
    let mut groups = std::collections::BTreeMap::<&str, Vec<[&str; 5]>>::new();
    for row in wide_add_sub_vectors().filter(|row| row[4] != "overflow") {
        groups.entry(row[0]).or_default().push(row);
    }
    assert_eq!(groups.len(), 10);
    assert_eq!(groups.values().map(Vec::len).sum::<usize>(), 130);
    let p = Project::new();
    for (kind, rows) in groups {
        let mut local = "def main():\n".to_owned();
        let mut signature = local.clone();
        let mut expected = String::new();
        let mut signature_expected = String::new();
        for (index, [_, op, left, right, result]) in rows.iter().enumerate() {
            let start = format!(
                "    first_{index} {kind} := {left}\n    second_{index} {kind} := {right}\n    left_view_{index} := first_{index}!read\n    right_view_{index} := second_{index}!read\n"
            );
            local.push_str(&start);
            signature.push_str(&start);
            let operation = if *op == "+" {
                format!("    result_{index} {kind} := first_{index} + right_view_{index}\n")
            } else {
                format!("    result_{index} {kind} := left_view_{index} - second_{index}\n")
            };
            let output = format!("    print(result_{index}, first_{index}, second_{index})\n");
            for source in [&mut local, &mut signature] {
                source.push_str(&operation);
                source.push_str(&output);
            }
            let function = if *op == "+" { "add_pair" } else { "sub_pair" };
            signature.push_str(&format!(
                "    saved_{index} {kind} := {function}(left_view_{index}, second_{index})\n    print(saved_{index}, first_{index}, second_{index})\n"
            ));
            let value = format!("{result} {left} {right}\n");
            expected.push_str(&value);
            signature_expected.push_str(&value);
            signature_expected.push_str(&value);
        }
        local.push_str(&format!(
            "    zero {kind} := left_view_0 - left_view_0\n    print(zero)\n"
        ));
        signature.push_str(&format!(
            "    zero {kind} := saved_0 - left_view_0\n    print(zero)\n"
        ));
        for (function, op) in [("add_pair", "+"), ("sub_pair", "-")] {
            signature.push_str(&format!(
                "\ndef {function}(first {kind}, second {kind}!read) -> {kind}:\n    result {kind} := first {op} second\n    return result\n"
            ));
        }
        expected.push_str("0\n");
        signature_expected.push_str("0\n");
        for (source, output) in [(&local, &expected), (&signature, &signature_expected)] {
            p.both(source, output);
            for prod in [false, true] {
                let generated = p.driver.emit_rust(&p.dir.join("main.phos"), prod).unwrap();
                assert!(
                    generated.contains(&format!("{kind}::add_checked(&first_0, &*right_view_0)"))
                );
                assert!(generated.contains(&format!("{kind}::sub_checked(")));
                if source == &signature {
                    assert!(generated.contains(&format!("{kind}::add_checked(&*first, &*second)")));
                    assert!(generated.contains(&format!("{kind}::sub_checked(&*first, &*second)")));
                    assert!(
                        generated
                            .contains(&format!("{kind}::sub_checked(&saved_0, &*left_view_0)"))
                    );
                }
                assert!(!generated.contains("Arithmetic::"));
            }
        }
    }
}

// Each failing operation terminates its process. Compile one dispatcher per
// profile so testing all failure paths doesn't require hundreds of builds.
fn check_wide_failures(p: &Project, cases: &[(String, &str)]) {
    let path = p.dir.join("main.phos");
    let mut source = String::from(
        r#"def!rs case_number() -> Int:
    return rs() -> Int { std::env::args().nth(1).unwrap().parse::<i64>().unwrap() }

def main():
    selected := case_number()
"#,
    );
    for index in 0..cases.len() {
        source.push_str(&format!(
            "    if selected == {index}:\n        case_{index}()\n"
        ));
    }
    for (index, (case, _)) in cases.iter().enumerate() {
        source.push_str(&case.replacen("def main()", &format!("def case_{index}()"), 1));
    }
    fs::write(&path, source).unwrap();
    for prod in [false, true] {
        let (binary, _) = p
            .driver
            .build(&path, prod, None)
            .unwrap_or_else(|e| panic!("{}", e.render()));
        for (index, (case, message)) in cases.iter().enumerate() {
            let out = std::process::Command::new(&binary)
                .arg(index.to_string())
                .output()
                .unwrap();
            assert_eq!(out.status.code(), Some(1), "{case} {out:?}");
            assert!(out.stdout.is_empty(), "{case}");
            assert_eq!(String::from_utf8_lossy(&out.stderr), *message, "{case}");
        }
    }
}

#[test]
fn fixed_wide_add_sub_overflow_is_checked_at_runtime_in_both_profiles() {
    let p = Project::new();
    let mut cases = Vec::new();
    for [kind, op, left, right, expected] in wide_add_sub_vectors() {
        if expected != "overflow" {
            continue;
        }
        let source = format!(
            "def main():\n    first {kind} := {left}\n    second {kind} := {right}\n    view := second!read\n    result {kind} := first {op} view\n    print(result, first, second)\n"
        );
        cases.push((source, "Phos: Ganzzahl-Überlauf (overflow)\n"));
    }
    assert_eq!(cases.len(), 50);
    check_wide_failures(&p, &cases);
}

const WIDE_MUL_NEG_VECTORS: &str = include_str!("wide-fixed-mul-neg-vectors.tsv");

fn wide_mul_neg_vectors() -> impl Iterator<Item = [&'static str; 5]> {
    WIDE_MUL_NEG_VECTORS
        .lines()
        .filter(|line| !line.starts_with('#'))
        .map(|line| {
            line.split('\t')
                .collect::<Vec<_>>()
                .try_into()
                .expect("five independent vector fields")
        })
}

#[test]
fn fixed_wide_multiplication_and_signed_negation_borrow_and_preserve_operands() {
    let mut groups = std::collections::BTreeMap::<&str, Vec<[&str; 5]>>::new();
    for row in wide_mul_neg_vectors().filter(|row| row[4] != "overflow") {
        groups.entry(row[0]).or_default().push(row);
    }
    assert_eq!(groups.len(), 10);
    assert_eq!(groups.values().map(Vec::len).sum::<usize>(), 130);
    let p = Project::new();
    for (kind, rows) in groups {
        let mut local = "def main():\n".to_owned();
        let mut signature = local.clone();
        let mut expected = String::new();
        let mut signature_expected = String::new();
        for (index, [_, op, left, right, result]) in rows.iter().enumerate() {
            if *op == "*" {
                let src = format!(
                    "    first_{index} {kind} := {left}\n    second_{index} {kind} := {right}\n    view_{index} := second_{index}!read\n    result_{index} {kind} := first_{index} * view_{index}\n    print(result_{index}, first_{index}, second_{index})\n"
                );
                local.push_str(&src);
                signature.push_str(&src);
                signature.push_str(&format!("    saved_{index} {kind} := multiply(first_{index}, view_{index})\n    print(saved_{index}, first_{index}, second_{index})\n"));
                let row = format!("{result} {left} {right}\n");
                expected.push_str(&row);
                signature_expected.push_str(&row);
                signature_expected.push_str(&row);
            } else {
                let src = format!(
                    "    first_{index} {kind} := {left}\n    view_{index} := first_{index}!read\n    result_{index} {kind} := -view_{index}\n    print(result_{index}, first_{index})\n"
                );
                local.push_str(&src);
                signature.push_str(&src);
                signature.push_str(&format!("    saved_{index} {kind} := negate(view_{index})\n    print(saved_{index}, first_{index})\n"));
                let row = format!("{result} {left}\n");
                expected.push_str(&row);
                signature_expected.push_str(&row);
                signature_expected.push_str(&row);
            }
        }
        local.push_str(&format!("    one {kind} := 1\n    self_product {kind} := one * one\n    print(self_product, one)\n"));
        signature.push_str(&format!("    one {kind} := 1\n    self_product {kind} := one * one\n    print(self_product, one)\n\ndef multiply(first {kind}, second {kind}!read) -> {kind}:\n    result {kind} := first * second\n    return result\n"));
        if kind.starts_with('I') {
            signature.push_str(&format!("\ndef negate(value {kind}!read) -> {kind}:\n    result {kind} := -value\n    return result\n"));
        }
        expected.push_str("1 1\n");
        signature_expected.push_str("1 1\n");
        for (source, output) in [(&local, &expected), (&signature, &signature_expected)] {
            p.both(source, output);
            for prod in [false, true] {
                let generated = p.driver.emit_rust(&p.dir.join("main.phos"), prod).unwrap();
                assert!(generated.contains(&format!("{kind}::mul_checked(&first_0, &*view_0)")));
                assert!(generated.contains(&format!("{kind}::mul_checked(&one, &one)")));
                if source == &signature {
                    assert!(generated.contains(&format!("{kind}::mul_checked(&*first, &*second)")));
                    if kind.starts_with('I') {
                        assert!(generated.contains(&format!("{kind}::neg_checked(&*value)")));
                    }
                }
                if kind.starts_with('I') {
                    assert!(generated.contains(&format!("{kind}::neg_checked(&*view_")));
                }
                assert!(!generated.contains("Arithmetic::"));
            }
        }
    }
}

#[test]
fn fixed_wide_multiplication_and_negation_overflow_are_runtime_errors() {
    let p = Project::new();
    let mut cases = Vec::new();
    for [kind, op, left, right, expected] in wide_mul_neg_vectors() {
        if expected != "overflow" {
            continue;
        }
        let source = if op == "*" {
            format!(
                "def main():\n    first {kind} := {left}\n    second {kind} := {right}\n    view := second!read\n    result {kind} := first * view\n    print(result)\n"
            )
        } else {
            format!(
                "def main():\n    first {kind} := {left}\n    view := first!read\n    result {kind} := -view\n    print(result)\n"
            )
        };
        cases.push((source, "Phos: Ganzzahl-Überlauf (overflow)\n"));
    }
    assert_eq!(cases.len(), 45);
    check_wide_failures(&p, &cases);
}

const WIDE_QUOT_REM_VECTORS: &str = include_str!("wide-fixed-quot-rem-vectors.tsv");

fn wide_quot_rem_vectors() -> impl Iterator<Item = [&'static str; 5]> {
    WIDE_QUOT_REM_VECTORS
        .lines()
        .filter(|line| !line.starts_with('#'))
        .map(|line| {
            line.split('\t')
                .collect::<Vec<_>>()
                .try_into()
                .expect("five independent vector fields")
        })
}

#[test]
fn fixed_wide_quotient_and_remainder_are_truncating_owned_results() {
    let mut groups = std::collections::BTreeMap::<&str, Vec<[&str; 5]>>::new();
    for row in wide_quot_rem_vectors().filter(|row| !matches!(row[4], "zero" | "overflow")) {
        groups.entry(row[0]).or_default().push(row);
    }
    assert_eq!(groups.len(), 10);
    assert_eq!(groups.values().map(Vec::len).sum::<usize>(), 140);
    let p = Project::new();
    for (kind, rows) in groups {
        let mut local = "def main():\n".to_owned();
        let mut signature = local.clone();
        let mut expected = String::new();
        let mut signature_expected = String::new();
        for (index, [_, a, b, q, r]) in rows.iter().enumerate() {
            let code = format!(
                "    first_{index} {kind} := {a}\n    second_{index} {kind} := {b}\n    left_view_{index} := first_{index}!read\n    right_view_{index} := second_{index}!read\n    quotient_{index} {kind} := first_{index} // right_view_{index}\n    remainder_{index} {kind} := left_view_{index} % second_{index}\n    product_{index} {kind} := quotient_{index} * second_{index}\n    reconstructed_{index} {kind} := product_{index} + remainder_{index}\n    same_{index} Bool := reconstructed_{index} == left_view_{index}\n    print(quotient_{index}, remainder_{index}, same_{index}, first_{index}, second_{index})\n"
            );
            local.push_str(&code);
            signature.push_str(&code);
            signature.push_str(&format!("    saved_q_{index} {kind} := divide_pair(left_view_{index}, second_{index})\n    saved_r_{index} {kind} := residue_pair(first_{index}, right_view_{index})\n    print(saved_q_{index}, saved_r_{index}, first_{index}, second_{index})\n"));
            let row = format!("{q} {r} true {a} {b}\n");
            expected.push_str(&row);
            signature_expected.push_str(&row);
            signature_expected.push_str(&format!("{q} {r} {a} {b}\n"));
        }
        local.push_str(&format!("    one {kind} := 1\n    self_q {kind} := one // one\n    self_r {kind} := one % one\n    print(self_q,self_r,one)\n"));
        signature.push_str(&format!("    one {kind} := 1\n    self_q {kind} := one // one\n    self_r {kind} := one % one\n    print(self_q,self_r,one)\n\ndef divide_pair(first {kind}, second {kind}!read) -> {kind}:\n    result {kind} := first // second\n    return result\n\ndef residue_pair(first {kind}, second {kind}!read) -> {kind}:\n    result {kind} := first % second\n    return result\n"));
        expected.push_str("1 0 1\n");
        signature_expected.push_str("1 0 1\n");
        for (source, output) in [(&local, &expected), (&signature, &signature_expected)] {
            p.both(source, output);
            for prod in [false, true] {
                let generated = p.driver.emit_rust(&p.dir.join("main.phos"), prod).unwrap();
                assert!(generated.contains(&format!(
                    "{kind}::quotient_checked(&first_0, &*right_view_0)"
                )));
                assert!(generated.contains(&format!(
                    "{kind}::remainder_checked(&*left_view_0, &second_0)"
                )));
                if source == &signature {
                    assert!(
                        generated.contains(&format!("{kind}::quotient_checked(&*first, &*second)"))
                    );
                    assert!(
                        generated
                            .contains(&format!("{kind}::remainder_checked(&*first, &*second)"))
                    );
                }
                assert!(!generated.contains("Integer::"));
                assert!(!generated.contains("Arithmetic::"));
            }
        }
    }
}

#[test]
fn fixed_wide_quotient_and_remainder_check_zero_and_signed_min_overflow() {
    let p = Project::new();
    let mut cases = Vec::new();
    for [kind, a, b, q, r] in wide_quot_rem_vectors() {
        for (op, expected) in [("//", q), ("%", r)] {
            let message = match expected {
                "zero" => "Phos: Division durch 0\n",
                "overflow" => "Phos: Ganzzahl-Überlauf (overflow)\n",
                _ => continue,
            };
            let source = format!(
                "def main():\n    first {kind} := {a}\n    second {kind} := {b}\n    view := second!read\n    result {kind} := first {op} view\n    print(result)\n"
            );
            cases.push((source, message));
        }
    }
    assert_eq!(cases.len(), 40);
    check_wide_failures(&p, &cases);
}

const WIDE_SHIFT_VECTORS: &str = include_str!("wide-fixed-shift-vectors.tsv");

#[test]
fn fixed_wide_shifts_use_signed_bit_patterns_and_preserve_operands() {
    let mut groups = std::collections::BTreeMap::<&str, Vec<[&str; 5]>>::new();
    for line in WIDE_SHIFT_VECTORS
        .lines()
        .filter(|line| !line.starts_with('#'))
    {
        let row: [&str; 5] = line.split('\t').collect::<Vec<_>>().try_into().unwrap();
        groups.entry(row[0]).or_default().push(row);
    }
    assert_eq!(groups.len(), 10);
    assert_eq!(groups.values().map(Vec::len).sum::<usize>(), 150);
    let p = Project::new();
    for (kind, rows) in groups {
        let mut local = "def main():\n".to_owned();
        let mut signature = local.clone();
        let mut expected = String::new();
        let mut signature_expected = String::new();
        for (index, [_, value, count, left, right]) in rows.iter().enumerate() {
            let code = format!(
                "    input_{index} {kind} := {value}\n    view_{index} := input_{index}!read\n    count_{index} U16 := {count}\n    left_{index} {kind} := view_{index} << {count}\n    right_{index} {kind} := input_{index} >> count_{index}\n    other_left_{index} {kind} := input_{index} << count_{index}\n    other_right_{index} {kind} := view_{index} >> {count}\n    equal_left_{index} Bool := left_{index} == other_left_{index}\n    equal_right_{index} Bool := right_{index} == other_right_{index}\n    print(left_{index}, right_{index}, equal_left_{index}, equal_right_{index}, input_{index}, count_{index})\n"
            );
            local.push_str(&code);
            signature.push_str(&code);
            let row = format!("{left} {right} true true {value} {count}\n");
            expected.push_str(&row);
            signature_expected.push_str(&row);
            if *count == "64" {
                signature.push_str(&format!("    result_{index} {kind} := shift_left(view_{index})\n    saved_{index} {kind} := shift_right(input_{index})\n    print(result_{index}, saved_{index}, input_{index})\n"));
                signature_expected.push_str(&format!("{left} {right} {value}\n"));
            }
        }
        signature.push_str(&format!(
            "\ndef shift_left(input {kind}!read) -> {kind}:\n    count U128 := 64\n    result {kind} := input << count\n    return result\n\ndef shift_right(input {kind}) -> {kind}:\n    result {kind} := input >> 64\n    return result\n"
        ));
        for (source, output) in [(&local, &expected), (&signature, &signature_expected)] {
            p.both(source, output);
            for prod in [false, true] {
                let generated = p.driver.emit_rust(&p.dir.join("main.phos"), prod).unwrap();
                assert!(
                    generated.contains(&format!("{kind}::shift_checked(&*view_0, 0u128, true)"))
                );
                assert!(
                    generated.contains(&format!("{kind}::shift_checked(&input_0, count_0, false)"))
                );
                if source == &signature {
                    assert!(
                        generated.contains(&format!("{kind}::shift_checked(&*input, count, true)"))
                    );
                    assert!(
                        generated
                            .contains(&format!("{kind}::shift_checked(&*input, 64u128, false)"))
                    );
                }
                assert!(!generated.contains("Integer::shift"));
            }
        }
    }
}

#[test]
fn fixed_wide_shifts_check_literal_and_runtime_distances_without_narrowing() {
    use phos::comptime::BuildContext;
    let p = Project::new();
    let mut cases = Vec::new();
    let path = p.dir.join("main.phos");
    for width in [256, 512, 1024, 2048, 4096] {
        for prefix in ["I", "U"] {
            let kind = format!("{prefix}{width}");
            for count in [
                "-1".to_string(),
                width.to_string(),
                (width + 1).to_string(),
                u128::MAX.to_string(),
                "9".repeat(80),
            ] {
                for op in ["<<", ">>"] {
                    let source = format!(
                        "def main():\n    input {kind} := 0\n    result {kind} := input {op} {count}\n    print(result)\n"
                    );
                    fs::write(&path, &source).unwrap();
                    let column = source.lines().nth(2).unwrap().rfind(&count).unwrap() + 1;
                    for profile in ["dev", "prod"] {
                        let ctx = BuildContext::for_host(profile);
                        for err in [
                            p.driver.check_with_context(&path, &ctx).unwrap_err(),
                            p.driver.build_with_context(&path, None, &ctx).unwrap_err(),
                        ] {
                            let CompileError::Frontend(text) = err else {
                                panic!("frontend expected {source}")
                            };
                            assert!(
                                text.contains("Ungültiger Shift-Abstand")
                                    && text.contains(&kind)
                                    && text.contains(&format!("main.phos:3:{column}")),
                                "{source}\n{text}"
                            );
                        }
                    }
                }
            }
            for (count_ty, count) in [
                ("Int", "-1".to_owned()),
                ("I128", i128::MIN.to_string()),
                ("U128", u128::MAX.to_string()),
                ("U64", (1_u64 << 32).to_string()),
                ("U16", width.to_string()),
            ] {
                for op in ["<<", ">>"] {
                    let source = format!(
                        "def main():\n    input {kind} := 0\n    count {count_ty} := {count}\n    result {kind} := input {op} count\n    print(result)\n"
                    );
                    cases.push((source, "Phos: Ungültiger Shift-Abstand\n"));
                }
            }
        }
    }
    assert_eq!(cases.len(), 100);
    check_wide_failures(&p, &cases);
}

#[test]
fn fixed_wide_shifts_accept_proven_computed_native_count_bindings() {
    let p = Project::new();
    for kind in [
        "I256", "U256", "I512", "U512", "I1024", "U1024", "I2048", "U2048", "I4096", "U4096",
    ] {
        let local = format!(
            r#"def main():
    input {kind} := 1
    base U16 := 63
    count U16 := base + 1
    saved U16 := count
    next U16 := saved * 2 - 1
    literal U16 := (32 + 32) * 2
    signed Int := 1
    alias_count I64 := signed - 1
    left {kind} := input << count
    next_left {kind} := input << next
    other_left {kind} := input << literal
    zero {kind} := input << alias_count
    right {kind} := other_left >> saved
    print(left, next_left, other_left, zero, right, input)
    print(base, count, saved, next, literal, signed, alias_count)
"#
        );
        let expected = "18446744073709551616 170141183460469231731687303715884105728 340282366920938463463374607431768211456 1 18446744073709551616 1\n63 64 64 127 128 1 0\n";
        p.both(&local, expected);
        let signature = format!(
            "{local}    returned {kind} := helper(input)\n    print(returned, input)\n\ndef helper(input {kind}!read) -> {kind}:\n    base U128 := 63\n    count U128 := base + 1\n    result {kind} := input << count\n    return result\n"
        );
        p.both(&signature, &format!("{expected}18446744073709551616 1\n"));
        for prod in [false, true] {
            let code = p.driver.emit_rust(&p.dir.join("main.phos"), prod).unwrap();
            assert!(code.contains(&format!("{kind}::shift_checked(&*input, count, true)")));
            assert!(code.contains("Arithmetic::add") && code.contains("Arithmetic::mul"));
        }
    }
}

#[test]
fn fixed_wide_computed_count_distinguishes_scalar_overflow_from_shift_distance() {
    use phos::comptime::BuildContext;
    let p = Project::new();
    let path = p.dir.join("main.phos");
    for setup in [
        "base Int := 1\n    count Int := 0 - base",
        "base U16 := 255\n    count U16 := base + 1",
        "base U128 := 4294967296\n    count U128 := base + 1",
    ] {
        let source = format!(
            "def main():\n    input U256 := 0\n    {setup}\n    result U256 := input << count\n    print(result)\n"
        );
        for prod in [false, true] {
            let out = p.run(&source, prod);
            assert_eq!(out.status.code(), Some(1), "{source} {out:?}");
            assert!(out.stdout.is_empty());
            assert_eq!(
                String::from_utf8_lossy(&out.stderr),
                "Phos: Ungültiger Shift-Abstand\n"
            );
        }
    }
    for setup in [
        "count U8 := 255 + 1",
        "count I8 := 127 + 1",
        "count U8 := 0 - 1",
        "count U8 := (255 + 1) - 1",
    ] {
        let source = format!(
            "def main():\n    input U256 := 0\n    {setup}\n    result U256 := input << count\n    print(result)\n"
        );
        fs::write(&path, &source).unwrap();
        for profile in ["dev", "prod"] {
            let ctx = BuildContext::for_host(profile);
            for err in [
                p.driver.check_with_context(&path, &ctx).unwrap_err(),
                p.driver.build_with_context(&path, None, &ctx).unwrap_err(),
            ] {
                assert!(
                    matches!(err, CompileError::Frontend(_)),
                    "{source}: {}",
                    err.render()
                );
                let message = err.render();
                assert!(
                    message.contains("Überlauf") && !message.contains("Shift-Abstand"),
                    "{source}: {message}"
                );
            }
        }
    }
    for setup in [
        "base U8 := 255\n    count U8 := base + 1",
        "base I8 := -128\n    count I8 := base - 1",
        "base U8 := 128\n    count U8 := base * 2",
    ] {
        let source = format!(
            "def main():\n    input U256 := 0\n    {setup}\n    result U256 := input << count\n    print(result)\n"
        );
        for prod in [false, true] {
            let out = p.run(&source, prod);
            assert_eq!(out.status.code(), Some(1), "{source} {out:?}");
            assert!(out.stdout.is_empty());
            assert!(
                String::from_utf8_lossy(&out.stderr).contains("Überlauf")
                    && !String::from_utf8_lossy(&out.stderr).contains("Shift-Abstand")
            );
        }
    }
}

const WIDE_BITWISE_VECTORS: &str = include_str!("wide-fixed-bitwise-vectors.tsv");

#[test]
fn fixed_wide_bitwise_uses_declared_width_signed_patterns_and_owned_results() {
    let mut groups = std::collections::BTreeMap::<&str, Vec<[&str; 6]>>::new();
    for line in WIDE_BITWISE_VECTORS
        .lines()
        .filter(|line| !line.starts_with('#'))
    {
        let row: [&str; 6] = line
            .split('\t')
            .collect::<Vec<_>>()
            .try_into()
            .expect("six independent vector fields");
        groups.entry(row[0]).or_default().push(row);
    }
    assert_eq!(groups.len(), 10);
    assert_eq!(groups.values().map(Vec::len).sum::<usize>(), 130);
    let p = Project::new();
    for (kind, rows) in groups {
        let mut local = "def main():\n".to_owned();
        let mut signature = local.clone();
        let mut expected = String::new();
        let mut signature_expected = String::new();
        for (index, [_, a, b, and, or, xor]) in rows.iter().enumerate() {
            let code = format!(
                "    first_{index} {kind} := {a}\n    second_{index} {kind} := {b}\n    left_view_{index} := first_{index}!read\n    right_view_{index} := second_{index}!read\n    combined_and_{index} {kind} := first_{index} & right_view_{index}\n    combined_or_{index} {kind} := left_view_{index} | second_{index}\n    combined_xor_{index} {kind} := left_view_{index} ^ right_view_{index}\n    self_zero_{index} {kind} := left_view_{index} ^ left_view_{index}\n    reconstructed_{index} {kind} := combined_xor_{index} ^ second_{index}\n    same_{index} Bool := reconstructed_{index} == left_view_{index}\n    print(combined_and_{index}, combined_or_{index}, combined_xor_{index}, self_zero_{index}, same_{index}, first_{index}, second_{index})\n"
            );
            local.push_str(&code);
            signature.push_str(&code);
            signature.push_str(&format!("    saved_and_{index} {kind} := and_pair(left_view_{index}, second_{index})\n    saved_or_{index} {kind} := or_pair(first_{index}, right_view_{index})\n    saved_xor_{index} {kind} := xor_pair(left_view_{index}, right_view_{index})\n    print(saved_and_{index}, saved_or_{index}, saved_xor_{index}, first_{index}, second_{index})\n"));
            let row = format!("{and} {or} {xor} 0 true {a} {b}\n");
            expected.push_str(&row);
            signature_expected.push_str(&row);
            signature_expected.push_str(&format!("{and} {or} {xor} {a} {b}\n"));
        }
        for (name, op) in [("and_pair", "&"), ("or_pair", "|"), ("xor_pair", "^")] {
            signature.push_str(&format!("\ndef {name}(first {kind}, second {kind}!read) -> {kind}:\n    result {kind} := first {op} second\n    return result\n"));
        }
        for (source, output) in [(&local, &expected), (&signature, &signature_expected)] {
            p.both(source, output);
            for prod in [false, true] {
                let generated = p.driver.emit_rust(&p.dir.join("main.phos"), prod).unwrap();
                for (method, left, right) in [
                    ("bit_and", "&first_0", "&*right_view_0"),
                    ("bit_or", "&*left_view_0", "&second_0"),
                    ("bit_xor", "&*left_view_0", "&*right_view_0"),
                ] {
                    assert!(generated.contains(&format!("{kind}::{method}({left}, {right})")));
                    if source == &signature {
                        assert!(
                            generated.contains(&format!("{kind}::{method}(&*first, &*second)"))
                        );
                    }
                }
                assert!(
                    generated.contains(&format!("{kind}::bit_xor(&*left_view_0, &*left_view_0)"))
                );
                assert!(!generated.contains("Arithmetic::") && !generated.contains("Integer::"));
            }
        }
    }
}

const WIDE_COMPARISON_VECTORS: &str = include_str!("wide-fixed-comparison-vectors.tsv");

#[test]
fn same_kind_fixed_wide_comparisons_borrow_without_moving_all_ten_types() {
    let p = Project::new();
    let mut groups = std::collections::BTreeMap::<&str, Vec<(&str, &str, &str, &str, &str)>>::new();
    for line in WIDE_COMPARISON_VECTORS
        .lines()
        .filter(|line| !line.starts_with('#'))
    {
        let fields = line.split('\t').collect::<Vec<_>>();
        let [kind, left, right, flags, canonical_left, canonical_right] = fields.as_slice() else {
            panic!("Invalid independent comparison fixture")
        };
        groups
            .entry(kind)
            .or_default()
            .push((left, right, flags, canonical_left, canonical_right));
    }
    assert_eq!(groups.len(), 10);
    assert_eq!(groups.values().map(Vec::len).sum::<usize>(), 95);
    for (kind, pairs) in groups {
        let mut local = "def main():\n".to_owned();
        let mut signature = "def main():\n".to_owned();
        let mut expected = String::new();
        let mut signature_expected = String::new();
        for (index, (left, right, flags, canonical_left, canonical_right)) in
            pairs.iter().enumerate()
        {
            let binds = format!(
                "    first_{index} {kind} := {left}\n    second_{index} {kind} := {right}\n    left_view_{index} := first_{index}!read\n    right_view_{index} := second_{index}!read\n"
            );
            local.push_str(&binds);
            signature.push_str(&binds);
            for (name, op, lhs, rhs) in [
                (
                    "eq",
                    "==",
                    format!("first_{index}"),
                    format!("right_view_{index}"),
                ),
                (
                    "ne",
                    "!=",
                    format!("left_view_{index}"),
                    format!("second_{index}"),
                ),
                (
                    "lt",
                    "<",
                    format!("left_view_{index}"),
                    format!("right_view_{index}"),
                ),
                (
                    "le",
                    "<=",
                    format!("first_{index}"),
                    format!("second_{index}"),
                ),
                (
                    "gt",
                    ">",
                    format!("first_{index}"),
                    format!("right_view_{index}"),
                ),
                (
                    "ge",
                    ">=",
                    format!("left_view_{index}"),
                    format!("second_{index}"),
                ),
            ] {
                let operation = format!("    {name}_{index} Bool := {lhs} {op} {rhs}\n");
                local.push_str(&operation);
                signature.push_str(&operation);
            }
            let print = format!(
                "    print(eq_{index}, ne_{index}, lt_{index}, le_{index}, gt_{index}, ge_{index})\n    print(first_{index}, second_{index})\n"
            );
            local.push_str(&print);
            signature.push_str(&print);
            signature.push_str(&format!(
                "    compare_pair(first_{index}, right_view_{index})\n"
            ));
            let row = format!("{flags}\n{canonical_left} {canonical_right}\n");
            expected.push_str(&row);
            signature_expected.push_str(&row);
            signature_expected.push_str(&row);
        }
        local.push_str("    same Bool := left_view_0 == left_view_0\n    print(same)\n");
        signature.push_str(&format!("    saved {kind} := identity(first_0)\n    same Bool := saved == left_view_0\n    print(same)\n\ndef compare_pair(first {kind}, second {kind}!read):\n"));
        signature.push_str("    eq Bool := first == second\n    ne Bool := first != second\n    lt Bool := first < second\n    le Bool := first <= second\n    gt Bool := first > second\n    ge Bool := first >= second\n    print(eq, ne, lt, le, gt, ge)\n    print(first, second)\n");
        signature.push_str(&format!(
            "\ndef identity(value {kind}!read) -> {kind}:\n    return value\n"
        ));
        expected.push_str("true\n");
        signature_expected.push_str("true\n");
        for (source, output) in [(&local, &expected), (&signature, &signature_expected)] {
            p.both(source, output);
            for prod in [false, true] {
                let generated = p.driver.emit_rust(&p.dir.join("main.phos"), prod).unwrap();
                for (left, right, method) in [
                    ("&first_0", "&*right_view_0", "is_eq"),
                    ("&*left_view_0", "&second_0", "is_ne"),
                    ("&*left_view_0", "&*right_view_0", "is_lt"),
                    ("&first_0", "&second_0", "is_le"),
                    ("&first_0", "&*right_view_0", "is_gt"),
                    ("&*left_view_0", "&second_0", "is_ge"),
                ] {
                    assert!(
                        generated.contains(&format!(
                            "phos_runtime::prelude::{kind}::compare({left}, {right}).{method}()"
                        )),
                        "{kind} {left} {right} {method}\n{generated}"
                    );
                }
                if source == &signature {
                    assert!(
                        generated.contains(&format!("{kind}::compare(&*first, &*second).is_lt()"))
                    );
                    assert!(
                        generated
                            .contains(&format!("{kind}::compare(&saved, &*left_view_0).is_eq()"))
                    );
                } else {
                    assert!(generated.contains(&format!(
                        "{kind}::compare(&*left_view_0, &*left_view_0).is_eq()"
                    )));
                }
                assert!(!generated.contains("Arithmetic::"));
            }
        }
    }
}

#[test]
fn wider_fixed_decimal_bounds_and_immutable_aliases_roundtrip() {
    let p = Project::new();
    for line in WIDE_FIXED_VECTORS
        .lines()
        .filter(|line| !line.starts_with('#'))
    {
        let fields = line.split('\t').collect::<Vec<_>>();
        let [
            bits,
            min,
            max,
            unsigned_max,
            _,
            _,
            _,
            high,
            random_signed,
            random_unsigned,
        ] = fields.as_slice()
        else {
            panic!("Invalid golden fixture")
        };
        let leading_zeros = "0_".repeat(1300);
        let source = format!(
            r#"def main():
    minimum I{bits} := {min}
    maximum I{bits} := {max}
    unsigned_max U{bits} := {unsigned_max}
    high U{bits} := {leading_zeros}{high}
    random_signed I{bits} := {random_signed}
    random_unsigned U{bits} := {random_unsigned}
    signed_zero I{bits} := -0
    unsigned_zero U{bits} := 0
    signed_one I{bits} := -1
    unsigned_one U{bits} := 1
    source_view := minimum!read
    unsigned_view := unsigned_max!read
    nested := unsigned_view!read
    scalar U8 := 7
    print(minimum, maximum, unsigned_max)
    print(high, random_signed, random_unsigned)
    print(signed_zero, unsigned_zero, signed_one, unsigned_one, scalar + 1)
    print(source_view, nested, unsigned_view!read)
    print(minimum, unsigned_max)
"#
        );
        let expected = format!(
            "{min} {max} {unsigned_max}\n{high} {random_signed} {random_unsigned}\n0 0 -1 1 8\n{min} {unsigned_max} {unsigned_max}\n{min} {unsigned_max}\n"
        );
        p.both(&source, &expected);
        // Both compiler profiles lower exactly to the chosen concrete type.
        for prod in [false, true] {
            let generated = p.driver.emit_rust(&p.dir.join("main.phos"), prod).unwrap();
            assert!(generated.contains(&format!("phos_runtime::prelude::I{bits}::from_words(")));
            assert!(generated.contains(&format!("phos_runtime::prelude::U{bits}::from_words(")));
            assert!(
                generated.contains("let mut source_view = &minimum;")
                    && generated.contains("let mut nested = &*unsigned_view;")
            );
        }
        // Same project/cache and literal value, distinct concrete wide kind.
        p.both(
            &format!("def main():\n    value U{bits} := 1\n    print(value)\n"),
            "1\n",
        );
        for prod in [false, true] {
            let emitted = p.driver.emit_rust(&p.dir.join("main.phos"), prod).unwrap();
            assert!(emitted.contains(&format!("phos_runtime::prelude::U{bits}::from_words(")));
        }
    }
    p.both(
        "def main():\n    value U256 := 1\n    print(value)\n",
        "1\n",
    );
    p.both("def main():\n    value U128 := 340282366920938463463374607431768211455\n    small U8 := 7\n    print(value, small + 1)\n", "340282366920938463463374607431768211455 8\n");
}

#[test]
fn wider_fixed_decimal_invalid_bounds_and_missing_type_reject_before_lowering() {
    use phos::comptime::BuildContext;
    let p = Project::new();
    let path = p.dir.join("main.phos");
    let reject = |source: &str, diagnostic: &str| {
        fs::write(&path, source).unwrap();
        for profile in ["dev", "prod"] {
            let ctx = BuildContext::for_host(profile);
            let check = p.driver.check_with_context(&path, &ctx).unwrap_err();
            let build = p.driver.build_with_context(&path, None, &ctx).unwrap_err();
            for error in [check, build] {
                let CompileError::Frontend(text) = error else {
                    panic!("expected frontend failure: {profile} {source}")
                };
                assert!(
                    text.contains(diagnostic) && text.contains("main.phos:"),
                    "{profile}: {source}\n{text}"
                );
            }
        }
    };
    for line in WIDE_FIXED_VECTORS
        .lines()
        .filter(|line| !line.starts_with('#'))
    {
        let fields = line.split('\t').collect::<Vec<_>>();
        let [bits, _, _, _, below, above, above_unsigned, _, _, _] = fields.as_slice() else {
            panic!("Invalid golden fixture")
        };
        for (sign, literal) in [
            ("I", *below),
            ("I", *above),
            ("U", *above_unsigned),
            ("U", "-1"),
            ("U", "-0"),
        ] {
            reject(
                &format!("def main():\n    value {sign}{bits} := {literal}\n    print(value)\n"),
                &format!("{sign}{bits}-Bereich"),
            );
        }
        reject(
            &format!("def main():\n    value u{bits} := 1\n    print(value)\n"),
            &format!("Schreibe `U{bits}` statt `u{bits}`"),
        );
    }
    reject(
        &format!(
            "def main():\n    value U4096 := {}\n    print(value)\n",
            "9".repeat(1235)
        ),
        "U4096-Bereich",
    );
    reject(
        &format!(
            "def main():\n    value := {}\n    print(value)\n",
            "9".repeat(1234)
        ),
        "I256/U256",
    );
}

#[test]
fn wider_fixed_type_spellings_preserve_scalar_constants_and_qualified_aliases() {
    let p = Project::new();
    fs::write(
        p.dir.join("signed_packet.phos"),
        "type Packet all:\n    payload U8\n",
    )
    .unwrap();
    fs::write(
        p.dir.join("unsigned_packet.phos"),
        "type Packet all:\n    payload U8\n",
    )
    .unwrap();
    for bits in [512, 1024, 2048, 4096] {
        p.both(
            &format!(
                r#"import .signed_packet as i{bits}
import .unsigned_packet as u{bits}
I{bits} := 17
U{bits} := 23

def main():
    first i{bits}:Packet := i{bits}:Packet(payload=7)
    second u{bits}:Packet := u{bits}:Packet(payload=9)
    print(I{bits}, U{bits}, first.payload, second.payload)
"#
            ),
            "17 23 7 9\n",
        );
    }
}

#[test]
fn wide256_explicit_literals_roundtrip_without_scalar_narrowing() {
    let p = Project::new();
    let source = r#"def scalar_control():
    value U8 := 7
    print(value + 1, 16 >> 2)

def main():
    minimum I256 := -57896044618658097711785492504343953926634992332820282019728792003956564819968
    maximum I256 := 57896044618658097711785492504343953926634992332820282019728792003956564819967
    unsigned_max U256 := 115792089237316195423570985008687907853269984665640564039457584007913129639935
    signed_zero I256 := -0
    unsigned_zero U256 := 0
    signed_one I256 := -1
    unsigned_one U256 := 1
    beyond_scalar U256 := 340282366920938463463374607431768211456
    signed_beyond I256 := -340282366920938463463374607431768211456
    high_limb U256 := 6277101735386680763835789423207666416102355444464034512896
    separated I256 := 000_000_123
    scalar U8 := 7
    scalar_two := scalar + 1
    print(minimum, maximum, unsigned_max)
    print(signed_zero, unsigned_zero, signed_one, unsigned_one, separated, scalar_two)
    print(beyond_scalar, signed_beyond, high_limb)
    print(unsigned_max, minimum)
"#;
    p.both(source, concat!(
        "-57896044618658097711785492504343953926634992332820282019728792003956564819968 57896044618658097711785492504343953926634992332820282019728792003956564819967 115792089237316195423570985008687907853269984665640564039457584007913129639935\n",
        "0 0 -1 1 123 8\n",
        "340282366920938463463374607431768211456 -340282366920938463463374607431768211456 6277101735386680763835789423207666416102355444464034512896\n",
        "115792089237316195423570985008687907853269984665640564039457584007913129639935 -57896044618658097711785492504343953926634992332820282019728792003956564819968\n",
    ));
    let path = p.dir.join("main.phos");
    for prod in [false, true] {
        let generated = p.driver.emit_rust(&path, prod).unwrap();
        assert!(generated.contains(
            "phos_runtime::prelude::I256::from_words(true, [0, 0, 0, 9223372036854775808])"
        ));
        assert!(generated.contains("phos_runtime::prelude::U256::from_words([18446744073709551615, 18446744073709551615, 18446744073709551615, 18446744073709551615])"));
    }
    // Same project/cache, different wide literal must never reuse the old value.
    p.both("def main():\n    value U256 := 340282366920938463463374607431768211457\n    print(value)\n", "340282366920938463463374607431768211457\n");
    p.both("def main():\n    value U256 := 340282366920938463463374607431768211456\n    print(value)\n", "340282366920938463463374607431768211456\n");
    p.both("def main():\n    value U128 := 340282366920938463463374607431768211455\n    small U8 := 7\n    print(value, small + 1, 16 >> 2)\n", "340282366920938463463374607431768211455 8 4\n");
}

#[test]
fn wide256_local_read_aliases_use_ordinary_immutable_borrows() {
    let p = Project::new();
    p.both(
        r#"def main():
    signed I256 := -57896044618658097711785492504343953926634992332820282019728792003956564819968
    unsigned U256 := 115792089237316195423570985008687907853269984665640564039457584007913129639935
    signed_view := signed!read
    unsigned_view := unsigned!read
    nested := unsigned_view!read
    print(signed_view, unsigned_view, nested)
    print(signed!read, unsigned_view!read)
    print(signed, unsigned)
"#,
        concat!(
            "-57896044618658097711785492504343953926634992332820282019728792003956564819968 115792089237316195423570985008687907853269984665640564039457584007913129639935 115792089237316195423570985008687907853269984665640564039457584007913129639935\n",
            "-57896044618658097711785492504343953926634992332820282019728792003956564819968 115792089237316195423570985008687907853269984665640564039457584007913129639935\n",
            "-57896044618658097711785492504343953926634992332820282019728792003956564819968 115792089237316195423570985008687907853269984665640564039457584007913129639935\n",
        ),
    );
    for prod in [false, true] {
        let generated = p.driver.emit_rust(&p.dir.join("main.phos"), prod).unwrap();
        assert!(
            generated.contains("let mut signed_view = &signed;"),
            "{generated}"
        );
        assert!(
            generated.contains("let mut nested = &*unsigned_view;"),
            "{generated}"
        );
    }
}

#[test]
fn wide256_rejects_out_of_range_and_untyped_literals() {
    use phos::comptime::BuildContext;
    let p = Project::new();
    let path = p.dir.join("main.phos");
    let cases = vec![
        ("def main():\n    value I256 := 57896044618658097711785492504343953926634992332820282019728792003956564819968\n    print(value)\n".to_owned(), "I256-Bereich"),
        ("def main():\n    value I256 := -57896044618658097711785492504343953926634992332820282019728792003956564819969\n    print(value)\n".to_owned(), "I256-Bereich"),
        ("def main():\n    value U256 := 115792089237316195423570985008687907853269984665640564039457584007913129639936\n    print(value)\n".to_owned(), "U256-Bereich"),
        ("def main():\n    value U256 := -0\n    print(value)\n".to_owned(), "U256-Bereich"),
        ("def main():\n    value U256 := -1\n    print(value)\n".to_owned(), "U256-Bereich"),
        ("def main():\n    value := 340282366920938463463374607431768211456\n    print(value)\n".to_owned(), "I256"),
        ("def main():\n    value U8 := 256\n    print(value)\n".to_owned(), "U8"),
    ];
    for (source, diagnostic) in cases {
        fs::write(&path, &source).unwrap();
        for profile in ["dev", "prod"] {
            let context = BuildContext::for_host(profile);
            let check = p.driver.check_with_context(&path, &context);
            let build = p.driver.build_with_context(&path, None, &context);
            for err in [check.unwrap_err(), build.unwrap_err()] {
                let CompileError::Frontend(text) = err else {
                    panic!("expected frontend error ({profile}): {source}");
                };
                assert!(
                    text.contains(diagnostic) && text.contains("main.phos:"),
                    "{profile}: {source}\n{text}"
                );
            }
        }
    }
}

#[test]
fn wide256_type_spelling_does_not_reserve_scalar_constants_or_module_aliases() {
    let p = Project::new();
    fs::write(
        p.dir.join("signed_packet.phos"),
        "type Packet all:\n    payload U8\n",
    )
    .unwrap();
    fs::write(
        p.dir.join("unsigned_packet.phos"),
        "type Packet all:\n    payload U8\n",
    )
    .unwrap();
    p.both(
        r#"import .signed_packet as i256
import .unsigned_packet as u256
I256 := 17
U256 := 23

def main():
    first i256:Packet := i256:Packet(payload=7)
    second u256:Packet := u256:Packet(payload=9)
    print(I256, U256, first.payload, second.payload)
"#,
        "17 23 7 9\n",
    );
}

#[test]
fn slices_borrow_from_contract_receiver() {
    Project::new().both(
        r#"type Views contract:
    has:
        view(self) -> Slice[Int]!read
        edit(self!mut) -> Slice[Int]!mut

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

#[test]
fn wide_imports_nested_operations_and_control_flow() {
    let p = Project::new();
    fs::write(
        p.dir.join("helpers.phos"),
        r#"def high() -> U4096:
    return 1 << 4095

def combine(value U4096, amount Int) -> U4096:
    return (value + 1) << amount
"#,
    )
    .unwrap();
    p.both(
        r#"import .helpers as math
from .helpers import combine as add
def main():
    word U4096 := 340282366920938463463374607431768211456
    result := add(word, 2)
    if result > word:
        print(result - word, math:high() >> 4095)
    for count in 0..3:
        word += 1
        print(word, count)
    items List[U4096] := [2, 4]
    print(items[0] + items[1])
"#,
        "1020847100762815390390123822295304634372 1
340282366920938463463374607431768211457 0
340282366920938463463374607431768211458 1
340282366920938463463374607431768211459 2
6
",
    );
}

#[test]
fn wide_fields_mutable_borrows_and_ordered_keys() {
    Project::new().both(
        r#"type Packet all:
    value I512

def twice(value I512!mut):
    value += value

def main():
    packet := Packet(value=12)
    twice(packet.value!mut)
    packet.value = packet.value + 1
    values Map[I512, U256] := {-2: 3, 0: 4}
    print(packet.value, len(values))
"#,
        "25 2\n",
    );
}

#[test]
fn wide_rejects_mixed_operands_and_invalid_shift_counts() {
    let p = Project::new();
    p.rejects(
        "def main():\n    value U256 := 3\n    value /= 2\n    print(value)\n",
        "Ganzzahldivision",
    );
    p.rejects(
        "VALUE := -340282366920938463463374607431768211456\ndef main():\n    print(VALUE)\n",
        "Modulkonstanten",
    );
    for (expression, diagnostic) in [
        ("word + other", "Erwartet: U512"),
        ("word + signed", "Erwartet: I256"),
        ("word + native", "Erwartet: U256"),
        ("-word", "kein Vorzeichen"),
        ("word / word", "Ganzzahldivision"),
        ("word << other", "Shift-Abstand"),
        ("1 << word", "Shift-Abstand"),
        ("word >> 1.5", "Shift-Abstand"),
        ("(word + 1) << 256", "Shift-Abstand"),
        ("word + (2 * -1)", "U256-Bereich"),
    ] {
        p.rejects(&format!("def main():\n    word U256 := 1\n    other U512 := 2\n    signed I256 := 3\n    native Int := 4\n    print(word, signed, other, native)\n    print({expression})\n"),diagnostic);
    }
}

#[test]
fn wide_constants_and_branch_results_keep_the_declared_width() {
    Project::new().both(
        r#"LIMIT U256 := 340282366920938463463374607431768211456
def choose(flag Bool) -> U256:
    return if flag:
        LIMIT + 1
    else:
        2

def main():
    print(choose(true), choose(false))
"#,
        "340282366920938463463374607431768211457 2\n",
    );
}

#[test]
fn wide_values_follow_ownership_rules() {
    Project::new().rejects("def consume(word U256!take):\n    print(word)\n\ndef main():\n    value U256 := 1\n    consume(value)\n", "!take");
}

#[test]
fn wide_review_shift_requires_an_integer_even_without_a_local_type() {
    let p = Project::new();
    fs::write(p.dir.join("flags.phos"), "ON Bool := true\n").unwrap();
    let invalid = [
        "FLAG Bool := true\ndef main():\n    word U256 := 1\n    print(word << FLAG)\n",
        "import .flags\ndef main():\n    word U256 := 1\n    print(word >> flags:ON)\n",
        "from .flags import ON as ACTIVE\ndef main():\n    word U256 := 1\n    print(word << ACTIVE)\n",
        "def main():\n    word U256 := 1\n    count := match 1:\n        1: true\n        _: false\n    print(word << count)\n",
    ];
    let path = p.dir.join("main.phos");
    for source in invalid {
        fs::write(&path, source).unwrap();
        for profile in ["dev", "prod"] {
            let context = phos::comptime::BuildContext::for_host(profile);
            let error = p.driver.check_with_context(&path, &context).unwrap_err();
            assert!(
                matches!(&error,CompileError::Frontend(message) if message.contains("Shift-Abstand")),
                "{source}\n{}",
                error.render()
            );
        }
    }
    p.both("def main():\n    word U256 := 3\n    count := match 1:\n        1: 2\n        _: 4\n    print(word << count)\n","12\n");
}

#[test]
fn wide_review_nested_operands_are_contextual() {
    Project::new().both(
        r#"def main():
    word U256 := 3
    print((1 + 2) + word, 1 + (2 + word), 1 + (2 * (3 + word)))
    print(6 == (3 + word), 1 + ((1 + word) << 2))
"#,
        "6 6 13\ntrue 17\n",
    );
}

#[test]
fn wide_review_imported_constants_retain_their_width() {
    let p = Project::new();
    fs::write(
        p.dir.join("helper.phos"),
        "LIMIT U256 := 340282366920938463463374607431768211456\n",
    )
    .unwrap();
    fs::write(
        p.dir.join("facade.phos"),
        "from .helper include LIMIT as BOUND\n",
    )
    .unwrap();
    for (header, name) in [
        ("import .facade", "facade:BOUND"),
        ("import .helper", "helper:LIMIT"),
        ("from .helper import LIMIT", "LIMIT"),
        ("from .helper import LIMIT as BOUND", "BOUND"),
    ] {
        p.both(
            &format!("{header}\ndef main():\n    print({name} + 1, 2 + {name})\n"),
            "340282366920938463463374607431768211457 340282366920938463463374607431768211458\n",
        );
    }
}

#[test]
fn wide_review_loop_bindings_keep_their_types() {
    Project::new().both(
        r#"def main():
    items List[U256] := [1, 2]
    total U256 := 0
    for item in items:
        print(item + item)
        total += item
    for item in items!take:
        total += item + 1
    print(total)
    pairs Map[I512, U256] := {-1: 2}
    for key, amount in pairs:
        print(key - 2, amount + 1)
"#,
        "2\n4\n8\n-3 3\n",
    );
}

#[test]
fn wide_review_borrowed_return_branches_become_owned() {
    Project::new().both(
        r#"def choose(word U256, flag Bool) -> U256:
    return if flag:
        word
    else:
        word + 1

def by_number(word U256, number Int) -> U256:
    return match number:
        1: word
        _: word + 1

def main():
    word U256 := 7
    print(choose(word, true), choose(word, false), word)
    print(by_number(word, 1), by_number(word, 2), word)
"#,
        "7 8 7\n7 8 7\n",
    );
}

#[test]
fn wide_review_explicit_copy_and_clone_bounds() {
    Project::new().both(
        r#"def duplicate[Item Clone](value Item) -> Item:
    return value!copy

def main():
    word U256 := 7
    second := word!copy
    second += 1
    print(word, second, duplicate(word), duplicate(word) + 1, 2 + duplicate(word))
    print(1 + duplicate(1 + word), duplicate(1 + word) + 1)
"#,
        "7 8 7 8 9\n9 9\n",
    );
}

#[test]
fn wide_review_branch_can_return_a_borrowed_field() {
    Project::new().both(
        r#"type Packet all:
    word U256

def choose(packet Packet, flag Bool) -> U256:
    return if flag:
        packet.word
    else:
        packet.word + 1

def main():
    packet := Packet(word=5)
    print(choose(packet, true), choose(packet, false), packet.word)
"#,
        "5 6 5\n",
    );
}

#[test]
fn wide_review_match_types_all_arms_and_materializes_reads() {
    Project::new().both(
        r#"def select(word U256, num Int) -> U256:
    return match num:
        1: 3
        _: word!read

def forward(word U256) -> U256:
    return word!read

def choose(word U256, flag Bool) -> U256:
    return if flag:
        word!read
    else:
        word + 1

def main():
    word U256 := 7
    print(select(word, 1), select(word, 2), forward(word))
    print(choose(word, true), choose(word, false), word)
"#,
        "3 7 7\n7 8 7\n",
    );
}

#[test]
fn wide_review_untyped_integer_constants_keep_literal_context() {
    let p = Project::new();
    fs::write(p.dir.join("numbers.phos"), "AMOUNT := 5\n").unwrap();
    p.both(
        r#"import .numbers
from .numbers import AMOUNT as EXTRA
LIMIT := 3

def main():
    OFFSET := -2
    word U256 := LIMIT
    signed I512 := OFFSET
    print(word + numbers:AMOUNT, EXTRA + word, signed + LIMIT)
    small U8 := LIMIT
    print(small, word)
"#,
        "8 8 1\n3 3\n",
    );
    p.rejects(
        "def main():\n    LIMIT := -1\n    word U256 := LIMIT\n    print(word)\n",
        "U256-Bereich",
    );
    p.rejects(
        "LIMIT U8 := 1\ndef main():\n    word U256 := LIMIT\n    print(word)\n",
        "erhalten: U8",
    );
}

#[test]
fn wide_review_inferred_maps_keep_value_type() {
    Project::new().both("def main():\n    word U256 := 3\n    pairs := {1: word!copy}\n    for key, amount in pairs:\n        print(key, amount + 1)\n", "1 4\n");
}

#[test]
fn wide_review_known_zero_divisor_is_a_frontend_error() {
    let p = Project::new();
    for op in ["//", "%"] {
        for divisor in [
            "0",
            "-0",
            "(3 - 3)",
            "(340282366920938463463374607431768211456 - 340282366920938463463374607431768211456)",
            "(340282366920938463463374607431768211456 + -340282366920938463463374607431768211456)",
        ] {
            p.rejects(
                &format!("def main():\n    word I4096 := 9\n    print(word {op} {divisor})\n"),
                "Division durch 0",
            );
        }
    }
}

#[test]
fn wide_review_imported_zero_constant_is_rejected() {
    let p = Project::new();
    fs::write(p.dir.join("numbers.phos"), "ZERO U256 := 0\n").unwrap();
    for op in ["//", "%"] {
        p.rejects(&format!("import .numbers\ndef main():\n    word U256 := 3\n    print(word {op} numbers:ZERO)\n"),"Division durch 0");
    }
}

#[test]
fn bigint_exceeds_fixed_width_and_retains_literal_digits() {
    let n = "9".repeat(1500);
    Project::new().both(
        &format!("LIMIT BigInt := {n}\ndef main():\n    value BigInt := LIMIT + 1\n    print(value, value - 1 == LIMIT)\n    print((value * value) // value == value, (value * value) % value)\n"),
        &format!("1{} true\ntrue 0\n", "0".repeat(1500)),
    );
}

#[test]
fn bigint_arithmetic_keeps_sign_and_ownership() {
    Project::new().both(
        r#"def double(value BigInt) -> BigInt:
    return value + value

def main():
    left BigInt := -18446744073709551617
    right BigInt := 18446744073709551616
    other := right!copy
    other += 1
    print(left + right, left - right, left * right, left // right, left % right)
    print(double(other), right, -left == other, left < right, left - left, left * 0)
    print(right // left, right % left, left // -1)
    print((left & 255), left | 1, left ^ -1, left >> 64)
    print(((right << 5000) >> 5000) == right)
    other -= other
    other += left
    other += other
    other -= -1
    print(other, right)
"#,
        "-1 -36893488147419103233 -340282366920938463481821351505477763072 -1 -1\n36893488147419103234 18446744073709551616 true true 0 0\n0 18446744073709551616 18446744073709551617\n255 -18446744073709551617 18446744073709551616 -2\ntrue\n-36893488147419103233 18446744073709551616\n",
    );
}

#[test]
fn bigint_import_and_errors() {
    let p = Project::new();
    fs::write(
        p.dir.join("numbers.phos"),
        "LIMIT BigInt := 340282366920938463463374607431768211456\n",
    )
    .unwrap();
    p.both(
        "from .numbers import LIMIT\ndef main():\n    print(LIMIT + 1, LIMIT >> 128)\n",
        "340282366920938463463374607431768211457 1\n",
    );
    for (expr, error) in [
        ("value // 0", "Division durch 0"),
        ("value % (5 - 5)", "Division durch 0"),
        ("value / 2", "Ganzzahldivision"),
        ("value << -1", "Shift-Abstand"),
        ("value + small", "Erwartet: U256, erhalten: BigInt"),
    ] {
        p.rejects(&format!("def main():\n    value BigInt := 10\n    small U256 := 3\n    print(small, {expr})\n"), error);
    }
    for prod in [false, true] {
        let out = p.run("def divide(numerator BigInt, denominator BigInt) -> BigInt:\n    return numerator // denominator\ndef main():\n    print(divide(10, 0))\n", prod);
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains("Division durch 0"));
    }
}

#[test]
fn fixed_float_all_widths() {
    let mut source = String::from("VALUE F128 := 1.25\ndef main():\n    print(VALUE)\n");
    for width in [128, 256, 512, 1024, 2048, 4096] {
        source.push_str(&format!("    x{width} F{width} := 9007199254740993.25\n    y{width} := x{width} - 9007199254740992.0\n    print(y{width}, -y{width}, y{width} * 2, 5 / y{width}, y{width} > 1)\n"));
    }
    Project::new().both(
        &source,
        &format!("1.25\n{}", "1.25 -1.25 2.5 4 true\n".repeat(6)),
    );
}

#[test]
fn fixed_float_rounding_and_context() {
    let p = Project::new();
    fs::write(
        p.dir.join("prices.phos"),
        "VALUE F256 := 1.00000000000000000000000000000000000000001\n",
    )
    .unwrap();
    p.both(
        r#"import .prices
def half(value F128) -> F128:
    return value / 2

def main():
    low F128 := 10384593717069655257060992658440193
    high F128 := 10384593717069655257060992658440195
    print(high - low, half(3.5), prices:VALUE > 1)
    amount F512 := 0.125
    amount += 1
    amount *= 8
    amount /= 3
    amount -= 1
    print(amount, amount / 2 == 1, -amount < 0)
    tiny F128 := 0.5
    for _index in 0..14:
        tiny *= tiny
    print(tiny > 0, tiny * 4 > tiny, tiny * tiny == 0)
"#,
        "4 1.75 true\n2 true true\ntrue true true\n",
    );
    fs::write(
        p.dir.join("prices.phos"),
        "VALUE F256 := 1.00000000000000000000000000000000000000000\n",
    )
    .unwrap();
    p.both(
        "import .prices\ndef main():\n    print(prices:VALUE > 1)\n",
        "false\n",
    );
}

#[test]
fn fixed_float_constant_zero_divisors() {
    let p = Project::new();
    for width in [128, 256, 512, 1024, 2048, 4096] {
        for divisor in ["0.0 + 0.0", "1.0 + 2.0 - 3.0", "-(2.5 * 2) + 10 / 2"] {
            p.rejects(
                &format!("def main():\n    value F{width} := 1\n    print(value / ({divisor}))\n"),
                "Division durch 0",
            );
        }
    }
    fs::write(p.dir.join("scale.phos"), "BASE F128 := 1.25\n").unwrap();
    p.rejects("from .scale import BASE\ndef main():\n    DOUBLE F128 := BASE * 2\n    value F128 := 1\n    value /= DOUBLE - 2.5\n    print(value)\n","Division durch 0");
    // 2^113 + 1 rounds back to 2^113 only for F128.
    p.rejects("def main():\n    value F128 := 1\n    print(value / (10384593717069655257060992658440192 + 1 - 10384593717069655257060992658440192))\n","Division durch 0");
    p.both("def main():\n    value F256 := 1\n    print(value / (10384593717069655257060992658440192 + 1 - 10384593717069655257060992658440192))\n    divisor F256 := 0\n    divisor = 4\n    print(value / (divisor + 0))\n","1\n0.25\n");
}

#[test]
fn fixed_float_invalid_operations() {
    let p = Project::new();
    for expr in ["value // 2", "value % 2", "value & 2", "value << 1"] {
        p.rejects(
            &format!("def main():\n    value F256 := 1.0\n    print({expr})\n"),
            "für F256 nicht definiert",
        );
    }
    p.rejects(
        "def main():\n    left F128 := 1\n    right F256 := 2\n    print(left + right)\n",
        "Erwartet: F128",
    );
    p.rejects(
        "def main():\n    value F256 := 1.0\n    print(value / 0.0)\n",
        "Division durch 0",
    );
    for prod in [false, true] {
        for (src, hint) in [
            (
                "def divide(value F128) -> F128:\n    return 3 / value\ndef main():\n    print(divide(0))\n",
                "Division durch 0",
            ),
            (
                "def main():\n    value F128 := 2\n    for _index in 0..14:\n        value *= value\n    print(value)\n",
                "Gleitkommaüberlauf",
            ),
        ] {
            let out = p.run(src, prod);
            assert!(!out.status.success());
            assert!(String::from_utf8_lossy(&out.stderr).contains(hint));
        }
    }
}

#[test]
fn rational_exact_literals_division_and_signs() {
    Project::new().both(
        r#"PRICE Rational := 19.99

def third(value Rational) -> Rational:
    return value / 3

def main():
    part Rational := 1 / 3
    mixed Rational := 24 + 1 / 3
    exact Rational := 0.1 + 0.2
    print(mixed, part * 3, 1 / part, third(2))
    print(exact, exact == 0.3, PRICE * 100)
    print(-part, part / -2, part - part, part < 0.5)
    print(1 / 2)
"#,
        "73/3 1 3 2/3\n3/10 true 1999\n-1/3 -1/6 0 true\n0.5\n",
    );
}

#[test]
fn rational_preserves_imported_digits_and_exact_large_results() {
    let p = Project::new();
    for (digits, expected) in [
        ("9007199254740992.25", "1/4\n"),
        ("9007199254740992.75", "3/4\n"),
    ] {
        fs::write(
            p.dir.join("amounts.phos"),
            format!("START Rational := {digits}\n"),
        )
        .unwrap();
        p.both(
            "from .amounts import START\ndef main():\n    print(START - 9007199254740992)\n",
            expected,
        );
    }
    let huge = "9".repeat(1300);
    p.both(&format!("def main():\n    num Rational := {huge}\n    result Rational := num / 17\n    print(result * 17 == num, num / num)\n"), "true 1\n");
}

#[test]
fn rational_ownership_and_arithmetic_errors() {
    let p = Project::new();
    p.rejects(
        "def main():\n    approx Float := 0.1\n    value Rational := approx\n    print(value)\n",
        "Erwartet: Rational, erhalten: Float",
    );
    p.both("def main():\n    value Rational := 2 / 6\n    other := value!copy\n    other += value\n    other /= -2\n    print(other, value, other == -value)\n", "-1/3 1/3 true\n");
    for (expr, diagnostic) in [
        ("value / 0.0", "Division durch 0"),
        ("value / (0.25 - 0.25)", "Division durch 0"),
        ("value // 2", "Rational"),
        ("value << 1", "Rational"),
        ("value % 2", "Rational"),
        ("value & 2", "Rational"),
    ] {
        p.rejects(
            &format!("def main():\n    value Rational := 1.25\n    print({expr})\n"),
            diagnostic,
        );
    }
    for prod in [false, true] {
        let out = p.run(
            "def divide(value Rational) -> Rational:\n    return 1 / value\ndef main():\n    print(divide(0.0))\n",
            prod,
        );
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains("Division durch 0"));
    }
}

#[test]
fn rational_constants_and_unreduced_map_keys() {
    let p = Project::new();
    p.both(
        r#"THIRD Rational := 1 / 3
PART Rational := -1 / -6

def main():
    amount Rational := 2 / 6
    print(THIRD, PART, amount == THIRD, amount + PART)
    print(THIRD / PART, amount <= THIRD, THIRD < amount)
    items Map[Rational, Int] := {THIRD: 1, amount: 2}
    print(len(items))
"#,
        "1/3 1/6 true 1/2\n2 true false\n1\n",
    );
    p.rejects(
        "BAD Rational := 1 / 0\ndef main():\n    print(BAD)\n",
        "Division durch 0",
    );
}

#[test]
fn rational_reduces_across_word_boundaries() {
    Project::new().both(
        r#"def main():
    small Rational := 1 / 18446744073709551615
    wide Rational := -1 / 340282366920938463463374607431768211457
    print(small / 2 * 2 == small, wide * 3 / 3 == wide)
    print((small + wide) - small == wide, wide / small * small == wide)
    print((wide + wide) / wide, small * wide < 0)
"#,
        "true true\ntrue true\n2 true\n",
    );
}

#[test]
fn rational_optional_literals_keep_exact_context() {
    Project::new().both(
        r#"def price() -> Rational?:
    return 1 / 3

def main():
    amount Rational? := 0.1
    other Rational? := 0.1 + 0.2
    missing Rational? := None
    explicit Rational? := Some(2 / 3)
    print(amount, price(), other, missing, explicit)
"#,
        "Some(1/10) Some(1/3) Some(3/10) None Some(2/3)\n",
    );
}

#[test]
fn rational_constant_zero_divisors_use_values_and_scope() {
    let p = Project::new();
    fs::write(p.dir.join("prices.phos"), "ZERO Rational := 0 / 3\n").unwrap();
    for divisor in [
        "(1 / 2 - 0.5)",
        "(1 / 2 - 2 / 4)",
        "(1 / 2 + -2 / 4)",
        "(-(1 / 2) + 0.5)",
        "(0.25 + 0.25 - 0.5)",
        "(0.1 * 10 - (1 / 3) / (2 / 6))",
        "(340282366920938463463374607431768211457 / 3 - 680564733841876926926749214863536422914 / 6)",
    ] {
        p.rejects(
            &format!("def main():\n    amount Rational := 3\n    print(amount / {divisor})\n"),
            "Division durch 0",
        );
    }
    for scope in [
        "from .prices import ZERO\ndef main():\n",
        "def main():\n    ZERO Rational := 0 / 3\n",
    ] {
        for operation in [
            "print(amount / ZERO)",
            "amount /= ZERO",
            "print(amount / -ZERO)",
        ] {
            p.rejects(
                &format!("{scope}    amount Rational := 3\n    {operation}\n"),
                "Division durch 0",
            );
        }
    }
    p.both("def main():\n    amount Rational := 3\n    print(amount / (1 / 2 - 2 / 5))\n    divisor Rational := 0\n    divisor = 2\n    amount /= divisor\n    print(amount)\n", "30\n3/2\n");
}

#[test]
fn rational_untyped_decimal_bindings_keep_source_digits() {
    let p = Project::new();
    fs::write(p.dir.join("prices.phos"), "BASE := 9007199254740992.25\n").unwrap();
    p.both(
        r#"from .prices import BASE
PRICE := 0.1

def main():
    REDUCTION := -0.02
    amount Rational := PRICE
    discount Rational := REDUCTION
    large Rational := BASE
    print(amount, amount + discount, large - 9007199254740992)
"#,
        "1/10 2/25 1/4\n",
    );
}

#[test]
fn rational_named_constants_cancel_in_divisors() {
    let p = Project::new();
    fs::write(p.dir.join("prices.phos"), "HALF Rational := 1 / 2\n").unwrap();
    for scope in [
        "from .prices import HALF\ndef main():\n",
        "def main():\n    HALF Rational := 1 / 2\n",
        "def main():\n    HALF Rational := 0.1 + 0.4\n",
    ] {
        for operation in ["print(amount / (HALF - 0.5))", "amount /= HALF - 0.5"] {
            p.rejects(
                &format!("{scope}    amount Rational := 3\n    {operation}\n"),
                "Division durch 0",
            );
        }
    }
}

#[test]
fn rational_borrowed_values_and_fallbacks() {
    Project::new().both(
        r#"def maybe(value Rational) -> Rational?:
    return value

def explicit(value Rational) -> Rational?:
    return Some(value)

def price() -> Result[Rational, Str]:
    return Err("unavailable")

def success(value Rational) -> Result[Rational, Str]:
    return Ok(value)

def main():
    empty Rational? := None
    part := empty || 1 / 3
    amount Rational := price() || 0.1
    other := price() || 1 / 4
    kept := success(0.7) || 0.1
    print(maybe(0.1), explicit(0.2), part, amount, other, kept)
"#,
        "Some(1/10) Some(1/5) 1/3 1/10 1/4 7/10\n",
    );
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

#[test]
fn native_shift_validation_preserves_contextual_wide_literals() {
    let p = Project::new();
    p.both(
        "def main():\n    word U256 := 1 << 200\n    print(word)\n",
        "1606938044258990275541962092341162602522202993782792835301376\n",
    );
    rejects_literal_shift(
        &p,
        "def main():\n    word U128 := 1 << 128\n    print(word)\n",
        2,
        "128",
    );
}
