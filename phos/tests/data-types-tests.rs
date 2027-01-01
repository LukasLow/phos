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
            for (ty, canonical) in &returns {
                assert!(
                    generated.contains(&format!(
                        "return phos_runtime::prelude::{ty}::from_decimal(\"{canonical}\");"
                    )),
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
            for (suffix, ty, literal, upper) in &literals {
                assert!(generated.contains(&format!(
                    "fn show_{suffix}(value: &phos_runtime::prelude::{ty})"
                )));
                assert!(
                    generated.contains(&format!(
                        "show_{suffix}(&phos_runtime::prelude::{ty}::from_decimal(\"{literal}\"))"
                    )),
                    "{generated}"
                );
                assert!(
                    generated.contains(&format!(
                        "identify_{suffix}(&phos_runtime::prelude::{ty}::from_decimal(\"{upper}\"))"
                    )),
                    "{generated}"
                );
                assert!(
                    generated.contains(&format!(
                        "&phos_runtime::prelude::{ty}::from_decimal(\"0\")"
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

#[test]
fn fixed_wide_add_sub_overflow_is_checked_at_runtime_in_both_profiles() {
    let p = Project::new();
    let mut count = 0;
    for [kind, op, left, right, expected] in wide_add_sub_vectors() {
        if expected != "overflow" {
            continue;
        }
        count += 1;
        let source = format!(
            "def main():\n    first {kind} := {left}\n    second {kind} := {right}\n    view := second!read\n    result {kind} := first {op} view\n    print(result, first, second)\n"
        );
        for prod in [false, true] {
            let out = p.run(&source, prod);
            assert_eq!(out.status.code(), Some(1), "{kind} {op} {left} {right}");
            assert!(out.stdout.is_empty());
            assert_eq!(
                String::from_utf8_lossy(&out.stderr),
                "Phos: Ganzzahl-Überlauf (overflow)\n"
            );
        }
    }
    assert_eq!(count, 50);
}

#[test]
fn fixed_wide_add_sub_rejects_unproven_contexts_before_lowering() {
    use phos::comptime::BuildContext;
    let p = Project::new();
    let path = p.dir.join("main.phos");
    let reject = |source: &str| {
        fs::write(&path, source).unwrap();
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
                    text.contains("I256/U256") && text.contains("main.phos:"),
                    "{profile}: {source}\n{text}"
                );
            }
        }
    };
    for stmt in [
        "result := first + second",
        "result Int := first - second",
        "result U512 := first + second",
        "result I256 := first - second",
        "result U256 := first + 1",
        "result U256 := 1 + second",
        "result U256 := 1 + 2",
        "result U256 := first + larger",
        "result U256 := first - signed",
        "result U256 := first + scalar",
        "result U256 := first + unknown",
        "result U256 := first + second + first",
        "result U256 := first!read - second",
        "result U256 := first - second.value",
        "result U256 := first + second[0]",
        "first = first + second",
        "first += second",
        "print(first + second)",
        "if true:\n        result U256 := first + second",
        "first U256 := first - second",
    ] {
        reject(&format!(
            "def main():\n    first U256 := 1\n    second U256 := 2\n    scalar Int := 1\n    signed I256 := 1\n    larger U512 := 1\n    {stmt}\n"
        ));
    }
    for body in [
        "return first + second",
        "result U256 := first + 1\n    return result",
    ] {
        reject(&format!(
            "def main():\n    print(0)\n\ndef rejected(first U256, second U256!read) -> U256:\n    {body}\n"
        ));
    }
    p.both("def main():\n    first Int := 4\n    second Int := 2\n    print(first + second, first - second)\n", "6 2\n");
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
    let mut count = 0;
    for [kind, op, left, right, expected] in wide_mul_neg_vectors() {
        if expected != "overflow" {
            continue;
        }
        count += 1;
        let source = if op == "*" {
            format!(
                "def main():\n    first {kind} := {left}\n    second {kind} := {right}\n    view := second!read\n    result {kind} := first * view\n    print(result)\n"
            )
        } else {
            format!(
                "def main():\n    first {kind} := {left}\n    view := first!read\n    result {kind} := -view\n    print(result)\n"
            )
        };
        for prod in [false, true] {
            let out = p.run(&source, prod);
            assert_eq!(out.status.code(), Some(1), "{source}");
            assert!(out.stdout.is_empty());
            assert_eq!(
                String::from_utf8_lossy(&out.stderr),
                "Phos: Ganzzahl-Überlauf (overflow)\n"
            );
        }
    }
    assert_eq!(count, 45);
}

#[test]
fn fixed_wide_multiplication_and_signed_negation_reject_unproven_contexts() {
    use phos::comptime::BuildContext;
    let p = Project::new();
    let path = p.dir.join("main.phos");
    let reject = |source: &str| {
        fs::write(&path, source).unwrap();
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
                    text.contains("I256/U256") && text.contains("main.phos:"),
                    "{profile}: {source}\n{text}"
                );
            }
        }
    };
    for stmt in [
        "result := first * second",
        "result U512 := first * second",
        "result U256 := first * 1",
        "result U256 := 1 * second",
        "result U256 := first * signed",
        "result U256 := first * larger",
        "result U256 := first * first * second",
        "result U256 := first!read * second",
        "result U256 := first * unknown",
        "result U256 := -first",
        "result U256 := -zero",
        "result I256 := -first",
        "result I512 := -signed",
        "result := -signed",
        "result I256 := -unknown",
        "result I256 := -signed.value",
        "result I256 := -signed[0]",
        "result I256 := -missing()",
        "result I256 := -signed!read",
        "result I256 := -signed + signed",
        "result I256 := --signed",
        "print(-signed)",
        "print(first * second)",
        "first *= second",
    ] {
        reject(&format!(
            "def main():\n    first U256 := 1\n    second U256 := 2\n    zero U256 := 0\n    larger U512 := 1\n    signed I256 := -1\n    {stmt}\n"
        ));
    }
    p.both(
        "def main():\n    first Int := 4\n    second Int := 2\n    print(first * second, -first)\n",
        "8 -4\n",
    );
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
    let mut count = 0;
    for [kind, a, b, q, r] in wide_quot_rem_vectors() {
        for (op, expected) in [("//", q), ("%", r)] {
            let message = match expected {
                "zero" => "Phos: Division durch 0\n",
                "overflow" => "Phos: Ganzzahl-Überlauf (overflow)\n",
                _ => continue,
            };
            count += 1;
            let source = format!(
                "def main():\n    first {kind} := {a}\n    second {kind} := {b}\n    view := second!read\n    result {kind} := first {op} view\n    print(result)\n"
            );
            for prod in [false, true] {
                let out = p.run(&source, prod);
                assert_eq!(out.status.code(), Some(1), "{source}");
                assert!(out.stdout.is_empty());
                assert_eq!(String::from_utf8_lossy(&out.stderr), message, "{source}");
            }
        }
    }
    assert_eq!(count, 40);
}

#[test]
fn fixed_wide_quotient_remainder_reject_unproven_contexts() {
    use phos::comptime::BuildContext;
    let p = Project::new();
    let path = p.dir.join("main.phos");
    let reject = |source: &str| {
        fs::write(&path, source).unwrap();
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
                    text.contains("I256/U256") && text.contains("main.phos:"),
                    "{profile}: {source}\n{text}"
                );
            }
        }
    };
    for stmt in [
        "result := first // second",
        "result U512 := first % second",
        "result U256 := first / second",
        "result U256 := first // 1",
        "result U256 := 1 % second",
        "result U256 := 1 // 2",
        "result U256 := first % signed",
        "result U256 := first // larger",
        "result U256 := first % unknown",
        "result U256 := first // second % first",
        "result U256 := first!read // second",
        "result U256 := first % second.value",
        "result U256 := first // second[0]",
        "result I256 := first // second",
        "print(first // second)",
        "print(first % second)",
        "first = first // second",
    ] {
        reject(&format!(
            "def main():\n    first U256 := 1\n    second U256 := 2\n    signed I256 := -1\n    larger U512 := 1\n    {stmt}\n"
        ));
    }
    p.both(
        "def main():\n    print(-7 // 3, -7 % 3, 7 // -3, 7 % -3)\n",
        "-2 -1 -2 1\n",
    );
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
                    for prod in [false, true] {
                        let out = p.run(&source, prod);
                        assert_eq!(out.status.code(), Some(1), "{source}\n{out:?}");
                        assert!(out.stdout.is_empty(), "{source}\n{out:?}");
                        assert_eq!(
                            String::from_utf8_lossy(&out.stderr),
                            "Phos: Ungültiger Shift-Abstand\n"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn fixed_wide_shifts_require_proven_native_count_and_direct_typed_scope() {
    use phos::comptime::BuildContext;
    let p = Project::new();
    let mut source =
        "def main():\n    input U256 := 1\n    zero U256 := input << -0\n    print(zero)\n"
            .to_owned();
    for (idx, ty) in [
        "Int", "I8", "I16", "I32", "I64", "I128", "U8", "U16", "U32", "U64", "U128", "Usize",
    ]
    .iter()
    .enumerate()
    {
        source.push_str(&format!("    count_{idx} {ty} := 7\n    result_{idx} U256 := input << count_{idx}\n    print(result_{idx}, count_{idx})\n"));
    }
    p.both(&source, &format!("1\n{}", "128 7\n".repeat(12)));
    let path = p.dir.join("main.phos");
    for statement in [
        "result := first << 1",
        "result Bool := first >> 1",
        "result U512 := first << 1",
        "result I256 := first << 1",
        "result U256 := first << second",
        "result U256 := first >> inferred",
        "result U256 := first >> float_count",
        "result U256 := first >> bool_count",
        "result U256 := first >> signed_size",
        "result U256 := scalar << 1",
        "result U256 := first << (scalar + 1)",
        "result U256 := first << unknown",
        "result U256 := first << scalar!read",
        "result U256 := first!read << scalar",
        "result U256 := 1 << scalar",
        "print(first >> 1)",
        "first = first << scalar",
    ] {
        let source = format!(
            "def main():\n    first U256 := 1\n    second U256 := 2\n    inferred := 1\n    scalar U8 := 1\n    computed U8 := scalar + 1\n    float_count F64 := 1.0\n    bool_count Bool := true\n    signed_size Isize := 1\n    {statement}\n"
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
                    "{source}\n{}",
                    err.render()
                );
            }
        }
    }
    p.both("def main():\n    signed I8 := -3\n    minimum I8 := -128\n    print(signed >> 1, minimum << 1)\n", "-2 0\n");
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

#[test]
fn fixed_wide_computed_count_rejects_unproven_native_bindings() {
    use phos::comptime::BuildContext;
    let p = Project::new();
    let path = p.dir.join("main.phos");
    for setup in [
        "inferred := 1\n    count Int := inferred + 1",
        "base U8 := 1 << 2\n    count U8 := base + 1",
        "base U8 := 1\n    count Int := base + 1",
        "base U8 := 1\n    count U8 := base | 1",
        "base U8 := 2\n    count U8 := base // 2",
        "base U8 := 1\n    count := base + 1",
    ] {
        let source = format!(
            "def main():\n    input U256 := 1\n    {setup}\n    result U256 := input << count\n    print(result)\n"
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
            }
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

#[test]
fn fixed_wide_bitwise_declines_unproven_contexts_and_leaves_scalar_operations_unchanged() {
    use phos::comptime::BuildContext;
    let p = Project::new();
    let path = p.dir.join("main.phos");
    let reject = |source: &str| {
        fs::write(&path, source).unwrap();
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
                    text.contains("I256/U256") && text.contains("main.phos:"),
                    "{profile}: {source}\n{text}"
                );
            }
        }
    };
    for stmt in [
        "result := first & second",
        "result Bool := first | second",
        "result U512 := first ^ second",
        "result U256 := first & 1",
        "result U256 := 1 | second",
        "result U256 := first & signed",
        "result U256 := first | larger",
        "result U256 := first ^ unknown",
        "result U256 := first & second | first",
        "result U256 := first!read ^ second",
        "result U256 := first | second.value",
        "result U256 := first & second[0]",
        "result U256 := first << second",
        "print(first ^ second)",
        "first = first | second",
    ] {
        reject(&format!(
            "def main():\n    first U256 := 1\n    second U256 := 2\n    signed I256 := -1\n    larger U512 := 1\n    {stmt}\n"
        ));
    }
    p.both(
        "def main():\n    print(7 & 3, 5 | 2, 3 ^ 1, 1 << 4, 16 >> 2)\n",
        "3 7 2 16 4\n",
    );
}

// Fixed reference values were independently generated using Python integers.
// Column order: kind, input literals, six expected flags, canonical values.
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
fn fixed_wide_comparisons_reject_unproven_contexts_before_lowering() {
    use phos::comptime::BuildContext;
    let p = Project::new();
    let path = p.dir.join("main.phos");
    let reject = |source: &str| {
        fs::write(&path, source).unwrap();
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
                    text.contains("I256/U256") && text.contains("main.phos:"),
                    "{profile}: {source}\n{text}"
                );
            }
        }
    };
    for stmt in [
        "result := first < second",
        "result Int := first < second",
        "result Bool := first < 1",
        "result Bool := first!read < second",
        "result Bool := first < second!read",
        "result Bool := first + second",
        "result Bool := first & second",
        "result Bool := first == scalar",
        "result Bool := first == signed",
        "result Bool := first == larger",
        "result Bool := first < second.value",
        "result Bool := first < second[0]",
        "result Bool := first < missing()",
        "result Bool := (first < second) and true",
        "print(first < second)",
        "if first < second:\n        print(1)",
        "first < second",
        "result Bool := first == unknown",
        "first Bool := first == second",
    ] {
        reject(&format!(
            "def main():\n    first U256 := 1\n    second U256 := 2\n    scalar Int := 1\n    signed I256 := 1\n    larger U512 := 1\n    {stmt}\n"
        ));
    }
    for body in [
        "print(first == second)",
        "result := first < second",
        "result Bool := first + second",
        "if first < second:\n        print(1)",
    ] {
        reject(&format!(
            "def main():\n    print(0)\n\ndef unused(first U256, second U256!read):\n    {body}\n"
        ));
    }
    p.both("def main():\n    first Int := 1\n    second Int := 2\n    print(first < second, first == second, \"a\" == \"a\")\n", "true false true\n");
}

#[test]
fn standalone_wide_signatures_reject_unproven_callers_and_unsupported_contexts() {
    use phos::comptime::BuildContext;
    let p = Project::new();
    let path = p.dir.join("main.phos");
    let reject = |source: &str| {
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
                    text.contains("I256/U256") && text.contains("main.phos:"),
                    "{profile}: {source}\n{text}"
                );
            }
        }
    };
    let signature = "def show(value U256):\n    print(value)\n\ndef identify(value U256!read) -> U256:\n    return value\n\n";
    for body in [
        "show()",
        "show(1, 2)",
        "show(value=1)",
        "show(1 + 2)",
        "show((1))",
        "(show)(1)",
        "show(1!read)",
        "show(1!take)",
        "show := 1\n    show(1)",
        "show(1)\n    show := 2",
        "print(115792089237316195423570985008687907853269984665640564039457584007913129639935)",
        "result U256 := missing(1)",
        "result := identify(1)",
        "result U512 := identify(1)",
        "print(identify(1))",
        "identify(1)",
        "callback := show",
        "show := 1\n    print(show)",
        "print(show)",
        "value U512 := 1\n    show(value)",
        "value I256 := 1\n    show(value)",
        "value U256 := 1\n    show(value!read)",
        "value U256 := 1\n    show(value!mut)",
        "value U256 := 1\n    show(value!take)",
        "value U256 := 1\n    show(value!copy)",
        "value U256 := 1\n    result := identify(value)",
        "value U256 := 1\n    result U512 := identify(value)",
        "value U256 := 1\n    identify(value)",
        "value U256 := 1\n    print(identify(value))",
        "value U256 := 1\n    result U256 := missing(value)",
        "value U256 := 1\n    if true:\n        show(value)",
        "value U256 := 1\n    value = 2",
    ] {
        reject(&format!("{signature}def main():\n    {body}\n"));
    }
    for declaration in [
        "def show(value U256!take):\n    print(value)",
        "def show(value U256!mut):\n    print(value)",
        "def show(value U256!copy):\n    print(value)",
        "def show(value U256, second U512):\n    print(value, second)",
        "def show(value U256, second U8):\n    print(value, second)",
        "def show(value U256) -> U512:\n    return value",
        "def show(value U256) -> U256!read:\n    return value",
        "def show(value U256) -> U256:\n    return 1 + 2",
        "def show(value U256) -> U256:\n    return (1)",
        "def show(value U256) -> U256:\n    if true:\n        return 1",
        "def show() -> U256:\n    return 1",
        "def show(value U256) -> U256:\n    other U512 := 1\n    return other",
        "def show(value U256) -> U256:\n    print(value)",
        "def show(value U256):\n    value = 1",
        "def show[Item](value U256):\n    print(value)",
        "def show(value List[U256]):\n    print(value)",
        "def!rs show(value U256):\n    print(value)",
        "type Holder all:\n    data U8\n\ndef Holder.show(self, value U256):\n    print(value)",
        "def show(value u256):\n    print(value)",
        "def show(value U256):\n    show := value!read\n    print(show)",
        "def show(value U256):\n    print(value)\n\ndef unused():\n    callback := show",
        "def show(value U256):\n    print(value)\n\ndef unused():\n    show(1 + 2)",
        "def show(value U256):\n    print(value)\n\ndef show(value I256):\n    print(value)",
        "def show(value U256):\n    print(value)\n\ndef unused(show U256):\n    show(1)",
        "comptime if true:\n    def show(value U256):\n        print(value)",
        "type Holder all:\n    data U8\n\ndef show(value U256):\n    print(value)",
        "def show(value U256):\n    print(value)\n\ntest \"unsupported\":\n    show(1)",
        "api module:\n    docs:\n        summary \"Unsupported\"\n\ndef show(value U256):\n    print(value)",
    ] {
        reject(&format!("{declaration}\n\ndef main():\n    print(0)\n"));
    }
    reject("def main():\n    value U256 := missing()\n    print(value)\n");
    fs::write(
        p.dir.join("provider.phos"),
        "def show(value U256):\n    print(value)\n",
    )
    .unwrap();
    for source in [
        "import .provider\n\ndef main():\n    provider:show(1)\n",
        "from .provider import show as renamed\n\ndef main():\n    renamed(1)\n",
        "import .provider\n\ndef main():\n    print(0)\n",
        "import .provider\n\ndef consume(value U256):\n    print(value)\n\ndef main():\n    print(0)\n",
    ] {
        reject(source);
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
            assert!(generated.contains(&format!(
                "phos_runtime::prelude::I{bits}::from_decimal(\"{min}\")"
            )));
            assert!(generated.contains(&format!(
                "phos_runtime::prelude::U{bits}::from_decimal(\"{unsigned_max}\")"
            )));
            assert!(
                generated.contains(&format!(
                    "phos_runtime::prelude::U{bits}::from_decimal(\"{high}\")"
                )),
                "leading zero canonicalization ({bits})"
            );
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
            assert!(emitted.contains(&format!(
                "phos_runtime::prelude::U{bits}::from_decimal(\"1\")"
            )));
        }
    }
    p.both(
        "def main():\n    value U256 := 1\n    print(value)\n",
        "1\n",
    );
    p.both("def main():\n    value U128 := 340282366920938463463374607431768211455\n    small U8 := 7\n    print(value, small + 1)\n", "340282366920938463463374607431768211455 8\n");
}

#[test]
fn wider_fixed_decimal_adjacent_invalid_and_unsupported_contexts_reject_before_lowering() {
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
        for source in [
            format!(
                "def unused(value I{bits}!mut):\n    print(value)\n\ndef main():\n    print(0)\n"
            ),
            format!("def unused() -> U{bits}:\n    return 1\n\ndef main():\n    print(0)\n"),
            format!("def main():\n    value u{bits} := 1\n    print(value)\n"),
            format!("def main():\n    value U{bits} := 1 + 1\n    print(value)\n"),
            format!("def main():\n    value I{bits} := 1\n    print(value + 1)\n"),
            format!(
                "def main():\n    value U{bits} := 1\n    view := value!read\n    print(view!mut)\n"
            ),
            format!(
                "def main():\n    value U{bits} := 1\n    view := value!read\n    print([view])\n"
            ),
        ] {
            reject(&source, "I256/U256");
        }
    }
    reject(
        &format!(
            "def main():\n    value U4096 := {}\n    print(value)\n",
            "9".repeat(1235)
        ),
        "4096-Bit",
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
        assert!(generated.contains("phos_runtime::prelude::I256::from_decimal(\"-57896044618658097711785492504343953926634992332820282019728792003956564819968\")"));
        assert!(generated.contains("phos_runtime::prelude::U256::from_decimal(\"115792089237316195423570985008687907853269984665640564039457584007913129639935\")"));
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
fn wide256_rejects_out_of_range_and_unsupported_contexts_in_frontend() {
    use phos::comptime::BuildContext;
    let p = Project::new();
    let path = p.dir.join("main.phos");
    let mut cases = vec![
        ("def main():\n    value I256 := 57896044618658097711785492504343953926634992332820282019728792003956564819968\n    print(value)\n".to_owned(), "I256-Bereich"),
        ("def main():\n    value I256 := -57896044618658097711785492504343953926634992332820282019728792003956564819969\n    print(value)\n".to_owned(), "I256-Bereich"),
        ("def main():\n    value U256 := 115792089237316195423570985008687907853269984665640564039457584007913129639936\n    print(value)\n".to_owned(), "U256-Bereich"),
        ("def main():\n    value U256 := -0\n    print(value)\n".to_owned(), "U256-Bereich"),
        ("def main():\n    value U256 := -1\n    print(value)\n".to_owned(), "U256-Bereich"),
        ("def main():\n    value := 340282366920938463463374607431768211456\n    print(value)\n".to_owned(), "I256"),
        ("def main():\n    value U256 := 1 + 1\n    print(value)\n".to_owned(), "I256/U256"),
        ("def main():\n    value i256 := 1\n    print(value)\n".to_owned(), "I256"),
        ("def unused(value I256!mut):\n    print(value)\n\ndef main():\n    print(0)\n".to_owned(), "I256"),
        ("def unused() -> U256:\n    return 1\n\ndef main():\n    print(0)\n".to_owned(), "U256"),
        ("def main():\n    if true:\n        value I256 := 1\n        print(value)\n".to_owned(), "I256/U256"),
        ("def main():\n    value U8 := 256\n    print(value)\n".to_owned(), "U8"),
    ];
    for body in [
        "print(value + 1)",
        "value = 2",
        "value += 1",
        "other := value",
        "print(value << 1)",
        "print(f\"{value}\")",
        "print(len(value))",
        "return value",
        "print([value])",
        "print(value!take)",
        "view := value!read\n    view = 1",
        "view := value!read\n    view += 1",
        "view := value!read\n    print(view!mut)",
        "view := value!read\n    print(view!take)",
        "view := value!read\n    print(view!copy)",
        "view := value!read\n    copy := view",
        "view := value!read\n    print([view])",
        "view := value!read\n    print(view + 1)",
        "view := value!read\n    print(len(view))",
        "view U256 := value!read",
        "view := value!read\n    view := value!read",
        "view := value!read\n    value = 2",
    ] {
        cases.push((
            format!("def main():\n    value U256 := 1\n    {body}\n"),
            "I256/U256",
        ));
    }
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
