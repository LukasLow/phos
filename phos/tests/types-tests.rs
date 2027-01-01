use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use phos::driver::Driver;

fn repo_root() -> PathBuf {
    crate::fixture_root()
}

fn unique_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    repo_root()
        .join("phos/target/test-work")
        .join(format!("test-types-{tag}-{nanos}"))
}

fn write_project(root: &std::path::Path, ns: &str, files: &[(&str, &str)]) {
    std::fs::create_dir_all(root).unwrap();
    std::fs::write(
        root.join("phos.toml"),
        format!("[package]\nname = \"demo\"\nnamespace = \"{ns}\"\n"),
    )
    .unwrap();
    for (name, content) in files {
        std::fs::write(root.join(name), content).unwrap();
    }
}

fn run_dev_and_prod(tag: &str, files: &[(&str, &str)]) -> String {
    let base = unique_dir(tag);
    let cache = base.join("cache");
    let pkg = base.join("pkg");
    write_project(&pkg, &format!("test/{tag}"), files);

    let driver = Driver::with_cache_dir(cache).expect("driver");
    let (dev_out, _) = driver
        .run(&pkg.join("main.phos"), false)
        .unwrap_or_else(|e| panic!("dev build failed for {tag}:\n{}", e.render()));
    assert!(
        dev_out.status.success(),
        "dev runtime failed for {tag}:\n{}",
        String::from_utf8_lossy(&dev_out.stderr)
    );
    let dev_stdout = String::from_utf8_lossy(&dev_out.stdout).to_string();

    let (prod_out, _) = driver
        .run(&pkg.join("main.phos"), true)
        .unwrap_or_else(|e| panic!("prod build failed for {tag}:\n{}", e.render()));
    assert!(
        prod_out.status.success(),
        "prod runtime failed for {tag}:\n{}",
        String::from_utf8_lossy(&prod_out.stderr)
    );
    let prod_stdout = String::from_utf8_lossy(&prod_out.stdout).to_string();
    assert_eq!(
        dev_stdout, prod_stdout,
        "dev and prod stdout diverged for {tag}"
    );

    let _ = std::fs::remove_dir_all(&base);
    dev_stdout
}

fn expect_compile_error(tag: &str, files: &[(&str, &str)], entry: &str) -> String {
    let base = unique_dir(tag);
    let cache = base.join("cache");
    let pkg = base.join("pkg");
    write_project(&pkg, &format!("test/{tag}"), files);

    let driver = Driver::with_cache_dir(cache).expect("driver");
    let err = driver
        .check(&pkg.join(entry))
        .expect_err(&format!("expected compile error for {tag}"));
    let rendered = err.render();
    let _ = std::fs::remove_dir_all(&base);
    rendered
}

#[test]
fn type_all_empty_signal_type_one_prefix_free_and_type_fn_dev_and_prod() {
    let main = r##"
type Shutdown all

type File all:
    path Str
    size Int

def File.open(path Str) -> Result[File, Str]:
    if path == "":
        return Err("Leerer Pfad")
    return File(path=path!copy, size=len(path))

def File.describe(self) -> Str!read:
    return self.path

type Color one:
    Rgb(red Int, green Int, blue Int)
    Hex(code Str)
    Black

def Color.is_dark(self) -> Bool:
    return match self:
        Rgb(red, green, blue): (red + green + blue) < 380
        Hex(color): color == "#000000"
        Black: true

def paint(color Color) -> Str:
    return match color:
        Rgb(red, green, blue): "rgb"
        Hex(_): "hex"
        Black: "black"

def default_color() -> Color:
    return Rgb(10, 20, 30)

def on_signal(sig Shutdown) -> Str:
    if sig == Shutdown:
        return "stopping"
    return "running"

def main():
    sig := Shutdown
    print("sig:", on_signal(sig))

    c1 Color := Rgb(255, 128, 0)
    c2 Color := Black
    c3 := default_color()
    print("c1_dark:", c1.is_dark(), "c2_dark:", c2.is_dark(), "c3_dark:", c3.is_dark())
    print("paint1:", paint(Rgb(1, 2, 3)), "paint2:", paint(Black))

    file := File.open("notes.txt") || File(path="fallback", size=0)
    print("file:", file.describe(), file.size)
"##;

    let out = run_dev_and_prod("all_one_signal_fn", &[("main.phos", main)]);
    assert!(out.contains("sig: stopping"), "out:\n{out}");
    assert!(
        out.contains("c1_dark: false c2_dark: true c3_dark: true"),
        "out:\n{out}"
    );
    assert!(out.contains("paint1: rgb paint2: black"), "out:\n{out}");
    assert!(out.contains("file: notes.txt 9"), "out:\n{out}");
}

#[test]
fn type_any_bitmask_presets_and_operators_dev_and_prod() {
    let main = r#"
type Permissions any:
    Read
    Write
    Delete
    Admin

    Editor := Read + Write
    Owner := Read + Write + Delete + Admin

def has_write(profile Permissions) -> Bool:
    return Permissions.Write in profile

def main():
    rights := Permissions.Read + Permissions.Write
    print("is_editor:", rights == Permissions.Editor)
    print("has_write:", Permissions.Write in rights)
    print("has_delete:", Permissions.Delete in rights)

    rights += Permissions.Delete
    print("after_add_delete:", Permissions.Delete in rights)

    rights -= Permissions.Write
    print("after_remove_write:", has_write(rights))
    print("still_read:", Permissions.Read in rights)

    missing := Permissions.Owner - rights
    print("missing_write:", Permissions.Write in missing)
    print("missing_admin:", Permissions.Admin in missing)
    print("missing_read:", Permissions.Read in missing)
"#;

    let out = run_dev_and_prod("any_bitmask", &[("main.phos", main)]);
    assert!(out.contains("is_editor: true"), "out:\n{out}");
    assert!(out.contains("has_write: true"), "out:\n{out}");
    assert!(out.contains("has_delete: false"), "out:\n{out}");
    assert!(out.contains("after_add_delete: true"), "out:\n{out}");
    assert!(out.contains("after_remove_write: false"), "out:\n{out}");
    assert!(out.contains("still_read: true"), "out:\n{out}");
    assert!(out.contains("missing_write: true"), "out:\n{out}");
    assert!(out.contains("missing_admin: true"), "out:\n{out}");
    assert!(out.contains("missing_read: false"), "out:\n{out}");
}

#[test]
fn newtype_value_access_and_type_safety() {
    let ok_main = r#"
type UserId Str
type OrgId Str

def UserId.tag(self) -> Str:
    return "user:" + self.value

def remove_member(org OrgId, user UserId) -> Str:
    return org.value + "/" + user.value

def main():
    person := UserId("u-1")
    item_o := OrgId("o-9")
    print("val:", person.value, "tag:", person.tag(), "rm:", remove_member(item_o, person))
"#;
    let out = run_dev_and_prod("newtype_ok", &[("main.phos", ok_main)]);
    assert!(
        out.contains("val: u-1 tag: user:u-1 rm: o-9/u-1"),
        "out:\n{out}"
    );

    // Mixing up UserId and OrgId must be a compile error!
    let swap_main = r#"
type UserId Str
type OrgId Str

def remove_member(org OrgId, user UserId):
    print(org.value, user.value)

def main():
    person := UserId("u-1")
    item_o := OrgId("o-9")
    remove_member(person, item_o)
"#;
    let err = expect_compile_error("newtype_swap", &[("main.phos", swap_main)], "main.phos");
    assert!(
        err.contains("OrgId") && err.contains("UserId"),
        "expected OrgId/UserId mismatch, got:\n{err}"
    );

    // Newtype must NOT inherit methods from its base type!
    let inherit_main = r#"
type Base all:
    coord_x Int

def Base.hello(self) -> Int:
    return self.coord_x

type Wrapped Base

def main():
    item_w := Wrapped(Base(coord_x=7))
    print(item_w.hello())
"#;
    let err2 = expect_compile_error(
        "newtype_no_inherit",
        &[("main.phos", inherit_main)],
        "main.phos",
    );
    assert!(
        err2.contains("erbt keine Methoden") || err2.contains("Unbekannte Methode"),
        "expected non-inheritance error, got:\n{err2}"
    );
}

#[test]
fn where_refinements_compile_time_and_guards_dev_and_prod() {
    let ok_main = r##"
type Permissions any:
    Read
    Write
    Admin
    Editor := Read + Write

type Channel Int where self in 0..=255
type Percent5 Int where self in 0..=100 and self % 5 == 0
type Opacity Float where self in 0.0..=1.0
type CanEdit Permissions where Permissions.Write in self

def is_hex(code Str) -> Bool:
    return len(code) == 7

type HexCode Str where is_hex(self)

type DateRange all:
    begin Int
    end Int
    where begin <= end

def parse_channel(raw Int) -> Result[Channel, Str]:
    if raw >= 0 and raw <= 255:
        return Channel(raw)
    return Err("out of range")

def parse_channel_early(raw Int) -> Result[Channel, Str]:
    if raw < 0 or raw > 255:
        return Err("out of range")
    return Channel(raw)

def make_range(start_value Int, blue Int) -> Result[DateRange, Str]:
    if start_value <= blue:
        return DateRange(begin=start_value, end=blue)
    return Err("invalid range")

def grant_edit(rights Permissions) -> Result[CanEdit, Str]:
    if Permissions.Write in rights:
        return CanEdit(rights)
    return Err("no write")

def make_hex(raw Str) -> Result[HexCode, Str]:
    if is_hex(raw):
        return HexCode(raw!copy)
    return Err("bad hex")

def main():
    channel := Channel(255)
    percent := Percent5(25)
    opacity := Opacity(0.5)
    ed := CanEdit(Permissions.Editor)
    hx := HexCode("#ff00aa")
    dr := DateRange(begin=1, end=10)

    c_dyn := parse_channel(128) || Channel(0)
    c_early := parse_channel_early(64) || Channel(0)
    r_dyn := make_range(3, 9) || DateRange(begin=0, end=0)
    e_dyn := grant_edit(Permissions.Read + Permissions.Write) || CanEdit(Permissions.Editor)
    h_dyn := make_hex("#123456") || HexCode("#000000")

    print("ok:", channel.value, percent.value, opacity.value, Permissions.Write in ed.value, hx.value)
    print("range:", dr.begin, dr.end, r_dyn.begin, r_dyn.end)
    print("dyn:", c_dyn.value, c_early.value, Permissions.Write in e_dyn.value, h_dyn.value)
"##;

    let out = run_dev_and_prod("where_ok", &[("main.phos", ok_main)]);
    assert!(out.contains("ok: 255 25 0.5 true #ff00aa"), "out:\n{out}");
    assert!(out.contains("range: 1 10 3 9"), "out:\n{out}");
    assert!(out.contains("dyn: 128 64 true #123456"), "out:\n{out}");
}

#[test]
fn where_refinements_reject_invalid_literals_and_unguarded_or_mutated_vars() {
    // 1. Channel(300) -> compile-time violation
    let err = expect_compile_error(
        "where_channel_300",
        &[(
            "main.phos",
            "type Channel Int where self in 0..=255\ndef main():\n    counter := Channel(300)\n    print(counter.value)\n",
        )],
        "main.phos",
    );
    assert!(
        err.contains("Regel-Verletzung") && err.contains("Channel"),
        "got:\n{err}"
    );

    // 2. Percent5(23) -> compile-time violation
    let err = expect_compile_error(
        "where_percent5_23",
        &[(
            "main.phos",
            "type Percent5 Int where self in 0..=100 and self % 5 == 0\ndef main():\n    profile := Percent5(23)\n    print(profile.value)\n",
        )],
        "main.phos",
    );
    assert!(
        err.contains("Regel-Verletzung") && err.contains("Percent5"),
        "got:\n{err}"
    );

    // 3. Opacity(1.5) -> compile-time violation
    let err = expect_compile_error(
        "where_opacity_15",
        &[(
            "main.phos",
            "type Opacity Float where self in 0.0..=1.0\ndef main():\n    item_o := Opacity(1.5)\n    print(item_o.value)\n",
        )],
        "main.phos",
    );
    assert!(
        err.contains("Regel-Verletzung") && err.contains("Opacity"),
        "got:\n{err}"
    );

    // 4. DateRange(begin=10, end=5) -> compile-time violation
    let err = expect_compile_error(
        "where_daterange_bad",
        &[(
            "main.phos",
            "type DateRange all:\n    begin Int\n    end Int\n    where begin <= end\ndef main():\n    item_r := DateRange(begin=10, end=5)\n    print(item_r.begin)\n",
        )],
        "main.phos",
    );
    assert!(
        err.contains("Regel-Verletzung") && err.contains("DateRange"),
        "got:\n{err}"
    );

    // 5. CanEdit(Permissions.Read) -> compile-time violation
    let err = expect_compile_error(
        "where_canedit_bad",
        &[(
            "main.phos",
            "type Permissions any:\n    Read\n    Write\ntype CanEdit Permissions where Permissions.Write in self\ndef main():\n    item_e := CanEdit(Permissions.Read)\n    print(item_e.value)\n",
        )],
        "main.phos",
    );
    assert!(
        err.contains("Regel-Verletzung") && err.contains("CanEdit"),
        "got:\n{err}"
    );

    // 6. HexCode("nope") -> compile-time violation via pure predicate evaluation
    let err = expect_compile_error(
        "where_hex_bad",
        &[(
            "main.phos",
            "def is_hex(code Str) -> Bool:\n    return len(code) == 7\ntype HexCode Str where is_hex(self)\ndef main():\n    item_h := HexCode(\"nope\")\n    print(item_h.value)\n",
        )],
        "main.phos",
    );
    assert!(
        err.contains("Regel-Verletzung") && err.contains("HexCode"),
        "got:\n{err}"
    );

    // 7. Unguarded runtime variable -> rejected!
    let err = expect_compile_error(
        "where_unguarded",
        &[(
            "main.phos",
            "type Channel Int where self in 0..=255\ndef build(raw Int) -> Channel:\n    return Channel(raw)\ndef main():\n    print(build(5).value)\n",
        )],
        "main.phos",
    );
    assert!(
        err.contains("Ungesicherte Konstruktion") && err.contains("Channel"),
        "got:\n{err}"
    );

    // 8. Guard invalidated by mutation before construction -> rejected!
    let err = expect_compile_error(
        "where_mutated_after_guard",
        &[(
            "main.phos",
            "type Channel Int where self in 0..=255\ndef build(raw Int) -> Result[Channel, Str]:\n    coord_x := raw\n    if coord_x >= 0 and coord_x <= 255:\n        coord_x += 10\n        return Channel(coord_x)\n    return Err(\"bad\")\ndef main():\n    print(build(5))\n",
        )],
        "main.phos",
    );
    assert!(
        err.contains("Ungesicherte Konstruktion") && err.contains("Channel"),
        "got:\n{err}"
    );
}

#[test]
fn import_scoped_extension_chain_and_isolation_and_collisions_dev_and_prod() {
    // Lukas' exact chain: lib2 -> lib1 -> main (`Button.aaa`, `Button.bbb`, `Button.a11y`)
    let lib2 = r#"
type Button all:
    label Str

def Button.aaa(self) -> Str:
    return "aaa:" + self.label
"#;

    let lib1 = r#"
from .lib2 include Button

def Button.bbb(self) -> Str:
    return "bbb:" + self.label
"#;

    let main = r#"
from .lib1 import Button

def Button.a11y(self) -> Str:
    return "a11y:" + self.label

def main():
    btn := Button(label="Submit")
    print(btn.aaa(), btn.bbb(), btn.a11y())
"#;

    let out = run_dev_and_prod(
        "ext_chain_from",
        &[
            ("lib2.phos", lib2),
            ("lib1.phos", lib1),
            ("main.phos", main),
        ],
    );
    assert!(
        out.contains("aaa:Submit bbb:Submit a11y:Submit"),
        "expected full chain output, got:\n{out}"
    );

    // Also test module-qualified extension syntax `import .lib2` + `def lib2:Button.bbb(self)`!
    let lib1_mod = r#"
import .lib2

def lib2:Button.bbb(self) -> Str:
    return "bbb:" + self.label

def make_button(label Str) -> lib2:Button:
    return lib2:Button(label=label!copy)
"#;
    let main_mod = r#"
import .lib1
import .lib2

def lib2:Button.a11y(self) -> Str:
    return "a11y:" + self.label

def main():
    btn := lib1:make_button("Save")
    print(btn.aaa(), btn.bbb(), btn.a11y())
"#;
    let out_mod = run_dev_and_prod(
        "ext_chain_mod",
        &[
            ("lib2.phos", lib2),
            ("lib1.phos", lib1_mod),
            ("main.phos", main_mod),
        ],
    );
    assert!(
        out_mod.contains("aaa:Save bbb:Save a11y:Save"),
        "expected qualified chain output, got:\n{out_mod}"
    );

    // Direct `lib2` import (WITHOUT `lib1`): has ONLY `.aaa`, NOT `.bbb`!
    let direct_ok = r#"
from .lib2 import Button

def main():
    btn := Button(label="Direct")
    print(btn.aaa())
"#;
    let out_direct = run_dev_and_prod(
        "ext_direct_ok",
        &[
            ("lib2.phos", lib2),
            ("lib1.phos", lib1),
            ("main.phos", direct_ok),
        ],
    );
    assert!(out_direct.contains("aaa:Direct"), "got:\n{out_direct}");

    let direct_no_bbb = r#"
from .lib2 import Button

def main():
    btn := Button(label="Direct")
    print(btn.bbb())
"#;
    let err_no_bbb = expect_compile_error(
        "ext_direct_no_bbb",
        &[
            ("lib2.phos", lib2),
            ("lib1.phos", lib1),
            ("main.phos", direct_no_bbb),
        ],
        "main.phos",
    );
    assert!(
        err_no_bbb.contains("bbb") && err_no_bbb.contains("Button"),
        "expected missing method `bbb` error, got:\n{err_no_bbb}"
    );

    // Collision 1: trying to override inherent `.aaa` -> Compile-Error!
    let collide_inherent = r#"
from .lib2 import Button

def Button.aaa(self) -> Str:
    return "override"

def main():
    btn := Button(label="X")
    print(btn.aaa())
"#;
    let err_c1 = expect_compile_error(
        "ext_collide_inherent",
        &[("lib2.phos", lib2), ("main.phos", collide_inherent)],
        "main.phos",
    );
    assert!(
        err_c1.contains("Methoden-Kollision") && err_c1.contains("aaa"),
        "got:\n{err_c1}"
    );

    // Collision 2: trying to override imported extension `.bbb` -> Compile-Error!
    let collide_ext = r#"
from .lib1 import Button

def Button.bbb(self) -> Str:
    return "override"

def main():
    btn := Button(label="X")
    print(btn.bbb())
"#;
    let err_c2 = expect_compile_error(
        "ext_collide_ext",
        &[
            ("lib2.phos", lib2),
            ("lib1.phos", lib1),
            ("main.phos", collide_ext),
        ],
        "main.phos",
    );
    assert!(
        err_c2.contains("Methoden-Kollision") && err_c2.contains("bbb"),
        "got:\n{err_c2}"
    );

    // Collision 3: two imported modules defining the SAME extension method name on Button -> Compile-Error!
    let ext_a = r#"
from .lib2 import Button

def Button.dup(self) -> Str:
    return "from_a"
"#;
    let ext_b = r#"
from .lib2 import Button

def Button.dup(self) -> Str:
    return "from_b"
"#;
    let collide_diamond = r#"
import .ext_a
import .ext_b
from .lib2 import Button

def main():
    btn := Button(label="X")
    print(btn.dup())
"#;
    let err_c3 = expect_compile_error(
        "ext_collide_diamond",
        &[
            ("lib2.phos", lib2),
            ("ext_a.phos", ext_a),
            ("ext_b.phos", ext_b),
            ("main.phos", collide_diamond),
        ],
        "main.phos",
    );
    assert!(
        err_c3.contains("Methoden-Kollision") && err_c3.contains("dup"),
        "got:\n{err_c3}"
    );
}

#[test]
fn rejects_lowercase_builtin_types_and_float_for_ranges_and_methods_in_type_block() {
    let err_int = expect_compile_error(
        "lower_int",
        &[(
            "main.phos",
            "def item_f(coord_x int) -> int:\n    return coord_x\ndef main():\n    print(item_f(1))\n",
        )],
        "main.phos",
    );
    assert!(
        err_int.contains("`Int`") && err_int.contains("`int`"),
        "got:\n{err_int}"
    );

    let err_str = expect_compile_error(
        "lower_str",
        &[(
            "main.phos",
            "def main():\n    name str := \"hi\"\n    print(name)\n",
        )],
        "main.phos",
    );
    assert!(
        err_str.contains("`Str`") && err_str.contains("`str`"),
        "got:\n{err_str}"
    );

    let err_float_for = expect_compile_error(
        "float_for",
        &[(
            "main.phos",
            "def main():\n    for coord_x in 0.0..=1.0:\n        print(coord_x)\n",
        )],
        "main.phos",
    );
    assert!(err_float_for.contains("Float"), "got:\n{err_float_for}");

    let err_method_in_type = expect_compile_error(
        "method_in_type",
        &[(
            "main.phos",
            "type User all:\n    name Str\n    def greet(self):\n        print(self.name)\ndef main():\n    return\n",
        )],
        "main.phos",
    );
    assert!(
        err_method_in_type.contains("Methoden gehören nicht"),
        "got:\n{err_method_in_type}"
    );
}

#[test]
fn pascal_case_builtin_types_work_in_dev_and_prod() {
    let main = r#"
type Metrics all:
    first_arg I8
    second_arg I16
    counter I32
    item_d I64
    item_e I128
    item_f U8
    item_g U16
    item_h U32
    index_i U64
    index_j U128
    key F32
    item_l F64
    item_m Float
    number Int
    item_o Bool
    profile Str
    items List[Int]

def noop() -> None:
    return

def main():
    noop()
    item_m := Metrics(
        first_arg=1, second_arg=2, counter=3, item_d=4, item_e=5,
        item_f=6, item_g=7, item_h=8, index_i=9, index_j=10,
        key=1.5, item_l=2.5, item_m=3.5, number=42, item_o=true, profile="ok",
        items=[10, 20, 30]
    )
    print("metrics:", item_m.number, item_m.item_o, item_m.profile, len(item_m.items))
"#;
    let out = run_dev_and_prod("pascal_builtins", &[("main.phos", main)]);
    assert!(
        out.contains("metrics: 42 true ok 3"),
        "out:
{out}"
    );
}

#[test]
fn where_refinements_allow_reads_replacement_and_plain_mutation() {
    let model = r#"
type Refined Int where self in 0..=10
type Label Str where len(self) > 0

def Refined.replace(self!mut):
    self = Refined(7)
"#;
    let main = r#"
import .model
from .model import Refined

type Plain Int

def Plain.bump(self!mut):
    self.value += 1

def main():
    refined := Refined(2)
    refined.replace()
    plain := Plain(3)
    plain.bump()
    label := model:Label("ok")
    text := label.value
    print(refined.value, plain.value, text, label.value!copy)
"#;
    let out = run_dev_and_prod(
        "where_readonly_ok",
        &[("main.phos", main), ("model.phos", model)],
    );
    assert_eq!(out.trim(), "7 4 ok ok");
}

#[test]
fn where_refinements_reject_mutable_projections_in_dev_and_prod() {
    let declarations = r#"
type Payload all:
    count Int
    items List[Int]

def Payload.update(self!mut):
    self.count = 0

def valid(payload Payload) -> Bool:
    return payload.count > 0

type Refined Payload where valid(self)

def write(payload Payload!mut):
    payload.count = 0

"#;
    let cases = [
        ("direct", "    item.value = Payload(count=0, items=[])\n"),
        ("index", "    item.value.items[0] = 0\n"),
        ("nested", "    item.value.count += 1\n"),
        ("attach", "    write(item.value!mut)\n"),
        ("method", "    item.value.update()\n"),
        ("self", "    item.break_rule()\n"),
    ];
    for (tag, body) in cases {
        let mut main = declarations.to_string();
        if tag == "self" {
            main.push_str("\ndef Refined.break_rule(self!mut):\n    self.value.count = 0\n");
        }
        main.push_str("\ndef touch(item Refined!mut):\n");
        main.push_str(body);
        main.push_str("\ndef main():\n    print(0)\n");

        let base = unique_dir(tag);
        let pkg = base.join("pkg");
        write_project(&pkg, &format!("test/{tag}"), &[("main.phos", &main)]);
        let driver = Driver::with_cache_dir(base.join("cache")).expect("driver");
        for prod in [false, true] {
            let err = driver
                .build(&pkg.join("main.phos"), prod, Some(&base.join("demo")))
                .expect_err(&format!("{tag} must fail with prod={prod}"))
                .render();
            assert!(
                err.contains("schreibgeschützt") || err.contains("DerefMut"),
                "{tag}, prod={prod}:\n{err}"
            );
        }
        std::fs::remove_dir_all(&base).unwrap();
    }
}

#[test]
fn where_proof_mutation_in_direct_calls_and_match_arms() {
    for (tag, mutation) in [
        ("direct", "change(number!mut)"),
        (
            "if_condition",
            "choice := if changed(number!mut):\n            1\n        else:\n            2\n        print(choice)",
        ),
        ("inline", "match:\n            _: change(number!mut)"),
        (
            "block",
            "match:\n            _:\n                change(number!mut)",
        ),
        ("assign", "number = raw + 300"),
        ("compound_assign", "number += 300"),
    ] {
        let main = format!(
            r#"type Channel Int where self in 0..=255
def change(number Int!mut):
    number += 300
def changed(number Int!mut) -> Bool:
    number += 300
    return true
def check(raw Int):
    number := raw
    if number in 0..=255:
        {mutation}
        print(Channel(number).value)
def main():
    check(12)
"#,
        );
        let base = unique_dir(tag);
        let pkg = base.join("pkg");
        write_project(&pkg, &format!("test/{tag}"), &[("main.phos", &main)]);
        let driver = Driver::with_cache_dir(base.join("cache")).unwrap();
        for prod in [false, true] {
            let err = driver
                .run(&pkg.join("main.phos"), prod)
                .unwrap_err()
                .render();
            assert!(
                err.contains("Ungesicherte Konstruktion") && err.contains("Channel"),
                "{tag}, prod={prod}: {err}"
            );
        }
        std::fs::remove_dir_all(base).unwrap();
    }
}

#[test]
fn where_proof_mutation_preserves_reads_and_accepts_fresh_proofs() {
    let output = run_dev_and_prod(
        "where_preserved",
        &[(
            "main.phos",
            r#"
type Channel Int where self in 0..=255
def change(number Int!mut):
    number += 300
def read(number Int!read):
    print(number)
def check(raw Int, other Int):
    number := raw
    if number in 0..=255 and other in 0..=255:
        match:
            _: read(number!read)
        print(Channel(number).value)
        match:
            _: change(number!mut)
        print(Channel(other).value)
        if number in 0..=255:
            print(Channel(number).value)
        number = 42
        print(Channel(number).value)
def main():
    check(12, 24)
"#,
        )],
    );
    assert_eq!(output, "12\n12\n24\n42\n");
}

#[test]
fn where_proof_mutation_tracks_method_receivers() {
    for prod in [false, true] {
        let base = unique_dir("where_method");
        let pkg = base.join("pkg");
        write_project(
            &pkg,
            "test/where_method",
            &[(
                "main.phos",
                r#"
type Number all:
    value Int
def Number.change(self!mut):
    self.value += 300
def valid(number Number) -> Bool:
    return number.value in 0..=255
type Channel Number where valid(self)
def main():
    number := Number(value=12)
    if valid(number):
        match:
            _: number.change()
        channel := Channel(number)
        print(channel.value.value)
"#,
            )],
        );
        let driver = Driver::with_cache_dir(base.join("cache")).unwrap();
        let err = driver
            .run(&pkg.join("main.phos"), prod)
            .unwrap_err()
            .render();
        assert!(
            err.contains("Ungesicherte Konstruktion") && err.contains("Channel"),
            "prod={prod}: {err}"
        );
        std::fs::remove_dir_all(base).unwrap();
    }
}
