use crate::cli_project::Project;
use std::fs;

fn run_both(p: &Project, expected: &str) {
    for profile in ["dev", "prod"] {
        let out = p.invoke("run", &["app.phos", "-p", profile, "--", "demo"]);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(String::from_utf8_lossy(&out.stdout), expected, "{profile}");
    }
}

#[test]
fn lint_keeps_variant_dots_and_fixes_only_the_module_separator() {
    let p = Project::new("module-pattern");
    p.write("paint.phos", "type Color one:\n    Red\n    Blue\n");
    let input = r#"import .paint as palette

def inspect(color palette.Color) -> Int:
    return match color:
        palette.Color.Red: 1
        palette:Color.Blue: 2

def main():
    print(inspect(palette.Color.Red))
"#;
    p.write("app.phos", input);
    let result = p.invoke("lint", &["--fix", "app.phos"]);
    assert!(result.status.success(), "{result:?}");
    let expected = input.replace("palette.Color", "palette:Color");
    assert_eq!(fs::read_to_string(p.0.join("app.phos")).unwrap(), expected);
    run_both(&p, "1\n");
    let again = p.invoke("lint", &["--fix", "app.phos"]);
    assert!(
        again.status.success() && again.stdout.is_empty(),
        "{again:?}"
    );
    p.write(
        "app.phos",
        &expected.replace("palette:Color.Blue", "palette:Color:Blue"),
    );
    let bad = p.invoke("check", &["app.phos"]);
    assert!(
        !bad.status.success() && String::from_utf8_lossy(&bad.stderr).contains("Typ.Variante"),
        "{bad:?}"
    );
}

#[test]
fn fallback_binds_its_error_before_resolving_dots() {
    let p = Project::new("module-error-arm");
    p.write("helper.phos", "def answer() -> Int:\n    return 42\n");
    let source = r#"import .helper as err

type Failure one:
    Missing

def Failure.answer(self) -> Int:
    return 17

def load() -> Result[Int, Failure]:
    return Err(Failure.Missing)

def main():
    number := load() || match err:
        _: err.answer()
    print(number)
    print(err:answer())
"#;
    p.write("app.phos", source);
    let preview = p.invoke("lint", &["--fix", "--dry-run", "app.phos"]);
    assert!(
        preview.status.success() && preview.stdout.is_empty(),
        "{preview:?}"
    );
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        let fix = p.invoke("lint", &["--fix", "app.phos"]);
        assert!(fix.status.success() && fix.stdout.is_empty(), "{fix:?}");
        assert_eq!(fs::read_to_string(p.0.join("app.phos")).unwrap(), source);
    }
    run_both(&p, "17\n42\n");
}

#[test]
fn match_constants_are_module_members() {
    let p = Project::new("module-pattern-constant");
    p.write("helper.phos", "ANSWER := 42\n");
    let source = "import .helper\n\ndef main():\n    number := 42\n    match number:\n        helper:ANSWER: print(17)\n        _: print(0)\n";
    p.write(
        "app.phos",
        &source.replace("helper:ANSWER", "helper.ANSWER"),
    );
    let bad = p.invoke("check", &["app.phos"]);
    assert!(
        !bad.status.success() && String::from_utf8_lossy(&bad.stderr).contains("helper:ANSWER"),
        "{bad:?}"
    );
    let preview = p.invoke("lint", &["app.phos"]);
    assert!(
        preview.status.success()
            && String::from_utf8_lossy(&preview.stdout).contains("helper.ANSWER -> helper:ANSWER"),
        "{preview:?}"
    );
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        let fix = p.invoke("lint", &["--fix", "app.phos"]);
        assert!(fix.status.success(), "{fix:?}");
        assert_eq!(fs::read_to_string(p.0.join("app.phos")).unwrap(), source);
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    p.write("app.phos", source);
    run_both(&p, "17\n");
}

#[test]
fn require_an_actual_module_binding_in_both_profiles() {
    let p = Project::new("module-missing");
    p.write(
        "helper.phos",
        "ANSWER := 42\n\ndef answer() -> Int:\n    return ANSWER\n",
    );
    for (decl, expr, hint) in [
        ("type Color one:\n    Red", "Color:Red", "Color.Red"),
        (
            "type Report all\n\ndef Report.answer() -> Int:\n    return 42",
            "Report:answer()",
            "Report.answer",
        ),
        (
            "import .helper as other",
            "helper:answer()",
            "Modul `helper`",
        ),
        (
            "from .helper import ANSWER",
            "helper:answer()",
            "Modul `helper`",
        ),
        (
            "import .helper as other\nLIMIT := helper:ANSWER",
            "LIMIT",
            "Modul `helper`",
        ),
        (
            "import .helper\n\ntype Config all:\n    width Int = helper.ANSWER",
            "1",
            "helper:ANSWER",
        ),
        (
            "import .helper as other\n\ndef read(value List[helper:Value]):\n    print(value)",
            "1",
            "Modul `helper`",
        ),
        ("import build", "build.PROFILE", "build:PROFILE"),
        ("import build as info", "build:PROFILE", "import build"),
    ] {
        p.write(
            "app.phos",
            &format!("{decl}\n\ndef main():\n    print({expr})\n"),
        );
        for profile in ["dev", "prod"] {
            let bad = p.invoke("run", &["app.phos", "-p", profile]);
            assert!(
                !bad.status.success() && String::from_utf8_lossy(&bad.stderr).contains(hint),
                "{expr} {profile}: {bad:?}"
            );
        }
    }
}

#[test]
fn build_alias_is_valid_after_migration() {
    let p = Project::new("module-build");
    p.write(
        "app.phos",
        "import build as info\n\ndef main():\n    print(info:PROFILE)\n",
    );
    for profile in ["dev", "prod"] {
        let out = p.invoke("run", &["app.phos", "-p", profile]);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), profile);
    }
}

fn reject_both(p: &Project, source: &str, hint: &str) {
    p.write("app.phos", source);
    for profile in ["dev", "prod"] {
        let out = p.invoke("run", &["app.phos", "-p", profile]);
        assert!(
            !out.status.success() && String::from_utf8_lossy(&out.stderr).contains(hint),
            "{profile} {source}: {out:?}"
        );
    }
}

#[test]
fn patterns_distinguish_exported_signals_from_uppercase_type_members() {
    let p = Project::new("module-signal");
    p.write("state.phos", "type State all\n");
    let source = r#"import .state

type Permissions any:
    READ
    WRITE

def main():
    match state:State():
        state:State: print(17)
    match Permissions.READ:
        Permissions.READ: print(42)
        _: print(0)
"#;
    reject_both(
        &p,
        &source.replace("state:State: print", "state.State: print"),
        "state:State",
    );
    let lint = p.invoke("lint", &["app.phos"]);
    assert!(
        lint.status.success()
            && String::from_utf8_lossy(&lint.stdout).contains("state.State -> state:State"),
        "{lint:?}"
    );
    p.write("app.phos", source);
    run_both(&p, "17\n42\n");
}

#[test]
fn contract_uses_the_imported_type_name() {
    let p = Project::new("module-contract");
    p.write("state.phos", "type State all\n");
    let source = "import .state as other\n\ntype Reader contract:\n    has:\n        read(self) -> other:State\n\ndef main():\n    print(42)\n";
    let bad = source.replace("other:State", "state:State");
    reject_both(&p, &bad, "Modul `state`");
    reject_both(
        &p,
        &bad.replace("import .state as other", "from .state import State"),
        "Modul `state`",
    );
    p.write("app.phos", source);
    run_both(&p, "42\n");
}

#[test]
fn where_checks_modules_in_structs_and_newtypes() {
    let p = Project::new("module-where");
    p.write("helper.phos", "ANSWER := 42\n");
    for decl in [
        "type Size all:\n    width Int\n    where true or width <= helper.ANSWER",
        "type Size Int where true or self <= helper.ANSWER",
    ] {
        let source = format!("import .helper\n\n{decl}\n\ndef main():\n    print(42)\n");
        reject_both(&p, &source, "helper:ANSWER");
        let preview = p.invoke("lint", &["app.phos"]);
        assert!(
            preview.status.success()
                && String::from_utf8_lossy(&preview.stdout)
                    .contains("helper.ANSWER -> helper:ANSWER"),
            "{preview:?}"
        );
        reject_both(
            &p,
            &source
                .replace("import .helper", "import .helper as other")
                .replace("helper.ANSWER", "helper:ANSWER"),
            "Modul `helper`",
        );
    }
    p.write("app.phos","import .helper\n\ntype Inner all:\n    width Int\n\ntype Size all:\n    helper Inner\n    where true or helper.width == 42\n\ndef main():\n    print(42)\n");
    let preview = p.invoke("lint", &["app.phos"]);
    assert!(
        preview.status.success() && preview.stdout.is_empty(),
        "{preview:?}"
    );
}

#[test]
fn build_aliases_are_unambiguous_and_available_in_patterns() {
    let p = Project::new("module-build-pattern");
    p.write("config.phos", "PROFILE := \"custom\"\n");
    reject_both(
        &p,
        "import .config as info\nimport build as info\n\ndef main():\n    print(info:PROFILE)\n",
        "mehrfach",
    );
    p.write(
        "app.phos",
        "import .config as build\n\ndef main():\n    print(build:PROFILE)\n",
    );
    run_both(&p, "custom\n");
    let source = "import build as info\n\ndef main():\n    match info:PROFILE:\n        info:PROFILE: print(17)\n        _: print(0)\n";
    reject_both(
        &p,
        &source.replace("info:PROFILE: print", "info.PROFILE: print"),
        "info:PROFILE",
    );
    p.write("app.phos", source);
    run_both(&p, "17\n");
}

#[test]
fn patterns_follow_import_bindings_even_for_unusual_names() {
    let p = Project::new("module-names");
    for name in ["h", "Palette"] {
        p.write(&format!("{name}.phos"), "ANSWER := 42\n");
        for imp in [
            format!("import .{name} as other"),
            format!("from .{name} import ANSWER"),
        ] {
            let code = format!(
                "{imp}\n\ndef main():\n    match 42:\n        {name}.ANSWER: print(17)\n        _: print(0)\n"
            );
            reject_both(&p, &code, &format!("Modul `{name}`"));
        }
    }
    p.write("paint.phos", "type Color one:\n    Red\n");
    p.write(
        "app.phos",
        r#"from .paint import Color as shade
import .h as other

def main():
    match 42:
        other:ANSWER: print(42)
        _: print(0)
    match shade.Red:
        shade.Red: print(17)
"#,
    );
    run_both(&p, "42\n17\n");
    p.write("middle.phos", "from .paint include Color as shade\n");
    p.write("app.phos", "from .middle import shade\n\ndef main():\n    match shade.Red:\n        shade.Red: print(42)\n");
    run_both(&p, "42\n");
}

#[test]
fn lint_preserves_type_members_alongside_a_build_alias() {
    let p = Project::new("module-type-collision");
    let source = r#"import build as Config

type Config any:
    PROFILE
    OTHER

def main():
    print(Config:PROFILE)
    print(Config.PROFILE)
    match Config.PROFILE:
        Config.PROFILE: print(17)
        _: print(0)
"#;
    p.write("app.phos", source);
    let lint = p.invoke("lint", &["app.phos"]);
    assert!(lint.status.success() && lint.stdout.is_empty(), "{lint:?}");
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        let fix = p.invoke("lint", &["--fix", "app.phos"]);
        assert!(fix.status.success() && fix.stdout.is_empty(), "{fix:?}");
        assert_eq!(fs::read_to_string(p.0.join("app.phos")).unwrap(), source);
    }
    for profile in ["dev", "prod"] {
        let out = p.invoke("run", &["app.phos", "-p", profile]);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(
            String::from_utf8_lossy(&out.stdout),
            format!("{profile}\nConfig(1)\n17\n")
        );
    }
}

#[test]
fn conflicting_module_and_type_do_not_trigger_a_fix() {
    let p = Project::new("module-ambiguous");
    p.write("config.phos", "PROFILE := 42\n");
    let source = "import .config as Config\n\ntype Config any:\n    PROFILE\n    OTHER\n\ndef main():\n    print(Config.PROFILE)\n";
    reject_both(&p, source, "sowohl ein Modul als auch einen Typ");
    let preview = p.invoke("lint", &["app.phos"]);
    assert!(
        preview.status.success() && preview.stdout.is_empty(),
        "{preview:?}"
    );
}

#[test]
fn value_receiver_shadows_a_direct_type_alias() {
    let p = Project::new("module-alias-value");
    p.write(
        "paint.phos",
        "type Color one:\n    Red\n\ndef Color.answer() -> Int:\n    return 42\n",
    );
    p.write(
        "app.phos",
        r#"from .paint import Color as shade

type Report all:
    errors Int

def Report.answer(self) -> Int:
    return self.errors

def inspect(shade Report):
    print(shade.answer())

def main():
    print(shade.answer())
    inspect(Report(17))
    print(shade.answer())
"#,
    );
    run_both(&p, "42\n17\n42\n");
}

#[test]
fn qualified_quantity_requires_a_bound_module() {
    let p = Project::new("module-quantity");
    p.write(
        "wallet.phos",
        "type Money unit I64:\n    base Cent \"ct\"\nANSWER := 42\n",
    );
    for imp in ["from .wallet import ANSWER", "import .wallet as other"] {
        reject_both(
            &p,
            &format!("{imp}\n\ndef main():\n    print(1 wallet:Money.Cent)\n"),
            "Kein Modul `wallet`",
        );
    }
    p.write(
        "app.phos",
        "import .wallet as other\n\ndef main():\n    print(1 other:Money.Cent)\n",
    );
    run_both(&p, "1\n");
}

#[test]
fn qualified_string_constant_matches_like_a_literal() {
    let p = Project::new("module-string-pattern");
    p.write("helper.phos", "LABEL := \"hi\"\n");
    p.write(
        "app.phos",
        r#"import .helper as msg

def inspect(label Str):
    match label:
        msg:LABEL: print(42)
        _: print(0)

def main():
    inspect("hi")
    inspect("no")
    match "hi":
        msg:LABEL: print(17)
        _: print(0)
"#,
    );
    run_both(&p, "42\n0\n17\n");
}

#[test]
fn parameter_ownership_wins_over_static_alias_signature() {
    let p = Project::new("alias-ownership");
    let source = r#"from .paint import Color as shade

type Report all:
    errors Int

def Report.answer(self, label Str!take) -> Int:
    return self.errors

def inspect(shade Report):
    label := "input"
    print(shade.answer(label))

def main():
    inspect(Report(17))
    print(shade.answer("static"))
"#;
    let paint = "type Color one:\n    Red\n\ndef Color.answer(label Str) -> Int:\n    return 42\n";
    p.write("paint.phos", paint);
    reject_both(&p, source, "!take");
    p.write(
        "app.phos",
        &source.replace("answer(label)", "answer(label!take)"),
    );
    run_both(&p, "17\n42\n");
    p.write("paint.phos", &paint.replace("label Str", "label Str!take"));
    p.write("app.phos", &source.replace("label Str!take", "label Str"));
    run_both(&p, "17\n42\n");
}

#[test]
fn build_alias_cannot_qualify_an_unrelated_type_pattern_or_unit() {
    let p = Project::new("build-alias-types");
    p.write(
        "paint.phos",
        r#"type Color one:
    Red

def Color.answer(label Str!take) -> Int:
    return 42

type Report one:
    Done

def Report.answer(self, label Str) -> Int:
    return 17
"#,
    );
    p.write(
        "wallet.phos",
        r#"type Money unit I64:
    base Cent "ct"
ANSWER := 42
"#,
    );
    for source in [
        r#"import build as paint
from .paint import Color

def main():
    print(paint:PROFILE)
    match Color.Red:
        paint:Color.Red: print(42)
        _: print(0)
"#,
        r#"import build as paint
from .paint import Color

def inspect(value paint:Color):
    print(value)

def main():
    print(paint:PROFILE)
    inspect(Color.Red)
"#,
        r#"from .wallet import ANSWER
import build as wallet

def main():
    print(wallet:PROFILE)
    print(1 wallet:Money.Cent)
"#,
        r#"import build as Packet

type Packet one:
    Data(value Int)
    Empty

def main():
    print(Packet:PROFILE)
    match Packet.Data(42):
        Packet:Data(value): print(value)
        Packet.Empty: print(0)
"#,
    ] {
        reject_both(&p, source, "eingebaute Modul");
    }
}

#[test]
fn enum_receiver_passes_override_static_alias_in_either_import_order() {
    let p = Project::new("enum-passes");
    p.write(
        "paint.phos",
        r#"type Color one:
    Red

def Color.answer(label Str!take) -> Int:
    return 42

type Report one:
    Done

def Report.answer(self, label Str) -> Int:
    return 17
"#,
    );
    let source = r#"from .paint import Color as shade, Report

def inspect(shade Report):
    label := "input"
    print(shade.answer(label))

def main():
    inspect(Report.Done)
    print(shade.answer("static"))
"#;
    for code in [
        source.to_owned(),
        source.replace("Color as shade, Report", "Report, Color as shade"),
    ] {
        p.write("app.phos", &code);
        run_both(&p, "17\n42\n");
    }
}

#[test]
fn builtin_result_patterns_stay_dotted_even_with_a_build_alias() {
    let p = Project::new("builtin-result");
    let source = r#"def get() -> Result[Int, Str]:
    return Ok(17)

def main():
    match get():
        Result.Ok(value): print(value)
        Result.Err(_): print(0)
"#;
    for prefix in ["", "import build as Result\n"] {
        p.write("app.phos", &format!("{prefix}{source}"));
        let lint = p.invoke("lint", &["app.phos"]);
        assert!(lint.status.success() && lint.stdout.is_empty(), "{lint:?}");
        run_both(&p, "17\n");
    }
}

#[test]
fn builtin_pattern_names_do_not_mask_imported_module_paths() {
    let p = Project::new("builtin-module");
    for (alias, name) in [
        ("Result", "Ok"),
        ("Result", "Err"),
        ("Option", "Some"),
        ("Option", "None"),
    ] {
        p.write("helper.phos", &format!("type {name} all\n"));
        let source = format!(
            "import .helper as {alias}\n\ndef main():\n    match {alias}:{name}():\n        {alias}.{name}: print(42)\n"
        );
        reject_both(&p, &source, &format!("{alias}:{name}"));
        p.write(
            "app.phos",
            &source.replace(&format!("{alias}.{name}"), &format!("{alias}:{name}")),
        );
        run_both(&p, "42\n");
    }
    p.write("Result.phos", "type Ok all\n");
    reject_both(
        &p,
        "from .Result import Ok\n\ndef main():\n    match Ok():\n        Result.Ok: print(42)\n",
        "Modul `Result`",
    );
}

#[test]
fn inferred_variants_keep_their_type_when_a_local_shadows_its_alias() {
    let p = Project::new("implicit-variant");
    p.write(
        "paint.phos",
        "type Color one:\n    Red\n    Rgb(value Int)\n",
    );
    p.write(
        "app.phos",
        r#"from .paint import Color as SHADE

def paint() -> SHADE:
    SHADE := 23
    return Rgb(SHADE)

def main():
    SHADE := 17
    color SHADE := Red
    print(color)
    print(SHADE)
    item SHADE := Rgb(SHADE)
    print(item)
    print(paint())
"#,
    );
    run_both(&p, "Red\n17\nRgb(17)\nRgb(23)\n");
}

#[test]
fn builtin_option_patterns_cannot_resolve_to_a_hidden_dependency() {
    let p = Project::new("builtin-option");
    p.write("Option.phos", "type None all\n");
    reject_both(
        &p,
        "from .Option import None as Gone\ndef main():\n    match Gone():\n        Option.None: print(42)\n",
        "Typfehler",
    );
    p.write(
        "app.phos",
        r#"import build as Option
def get() -> Int?:
    return 17

def main():
    match get():
        Option.Some(value): print(value)
        Option.None: print(0)
"#,
    );
    let lint = p.invoke("lint", &["app.phos"]);
    assert!(lint.status.success() && lint.stdout.is_empty(), "{lint:?}");
    run_both(&p, "17\n");
}

#[test]
fn lowercase_reexport_is_a_value_beside_a_build_alias() {
    let p = Project::new("reexport-constant");
    p.write("letters.phos", "ALPHABET := \"abc\"\n");
    p.write(
        "middle.phos",
        "from .letters include ALPHABET as alphabet\n",
    );
    p.write(
        "lib/demo/letters/__init__.phos",
        "from .value include ALPHABET as alphabet\n",
    );
    p.write("lib/demo/letters/value.phos", "ALPHABET := \"abcdef\"\n");
    for (module, length) in [("demo:letters", 6), (".middle", 3)] {
        let code = format!(
            "import build\nfrom {module} import alphabet as build\n\ndef main():\n    print(build.len())\n    print(build:PROFILE)\n"
        );
        p.write("app.phos", &code);
        let lint = p.invoke_with_lib("lint", &["app.phos"]);
        assert!(lint.status.success() && lint.stdout.is_empty(), "{lint:?}");
        for profile in ["dev", "prod"] {
            let out = p.invoke_with_lib("run", &["app.phos", "-p", profile]);
            assert!(out.status.success(), "{out:?}");
            assert_eq!(
                String::from_utf8_lossy(&out.stdout),
                format!("{length}\n{profile}\n")
            );
        }
    }
}

#[test]
fn method_result_type_follows_value_over_type_alias() {
    let p = Project::new("method-result-shadow");
    p.write(
        "paint.phos",
        r#"type Color one:
    Red
    Blue

type Palette one:
    Plain

def Palette.answer() -> Color:
    return Color.Red
"#,
    );
    p.write(
        "app.phos",
        r#"from .paint import Palette as shade, Color

type Flag one:
    Red
    Blue

type Report all

def Report.answer(self) -> Flag:
    return Flag.Blue

def inspect(shade Report):
    match shade.answer():
        Red: print(1)
        Blue: print(17)

def main():
    inspect(Report())
    print(shade.answer())
"#,
    );
    let lint = p.invoke("lint", &["app.phos"]);
    assert!(lint.status.success() && lint.stdout.is_empty(), "{lint:?}");
    run_both(&p, "17\nRed\n");
}

fn argument_module(p: &Project) {
    p.write(
        "cli.phos",
        r#"def!rs args() -> Result[List[Str], Str]:
    values := rs() -> List[Str] { std::env::args().skip(1).collect() }
    return values
"#,
    );
}

#[test]
fn module_and_value_with_identical_member_never_change_dispatch() {
    let p = Project::new("module-value");
    argument_module(&p);
    p.write(
        "app.phos",
        r#"import .cli

type Report all:
    errors Int

def Report.args(self) -> Int:
    return self.errors

def inspect(cli Report):
    print(cli.args())
    args := cli:args() || []
    print(args.len())

def main():
    cli := Report(42)
    inspect(cli)
    cli.errors += 1
    print(cli.args())
    print(cli.errors)
"#,
    );
    run_both(&p, "42\n1\n43\n43\n");
    let fix = p.invoke("lint", &["app.phos"]);
    assert!(fix.status.success() && fix.stdout.is_empty(), "{fix:?}");
}

#[test]
fn dotted_imports_fail_with_a_specific_replacement() {
    let p = Project::new("module-dot");
    p.write(
        "io/buffered.phos",
        "type LineBuffer all\n\ndef line_buffer() -> LineBuffer:\n    return LineBuffer()\n",
    );
    argument_module(&p);
    p.write(
        "helper.phos",
        "ANSWER := 42\n\ndef answer() -> Int:\n    return ANSWER\n",
    );
    for (imports, body, hint) in [
        ("import .cli", "print(cli.args())", "cli:args"),
        (
            "import .cli as command",
            "print(command.args())",
            "command:args",
        ),
        (
            "import .io:buffered",
            "print(buffered.line_buffer())",
            "buffered:line_buffer",
        ),
        ("import .helper", "print(helper.answer())", "helper:answer"),
        ("import .helper", "print(helper.ANSWER)", "helper:ANSWER"),
        (
            "import .helper",
            "callback := helper.answer",
            "helper:answer",
        ),
        (
            "import \"meinproj\":helper as local",
            "print(local.answer())",
            "local:answer",
        ),
        (
            "import .helper\nLIMIT := helper.ANSWER",
            "print(LIMIT)",
            "helper:ANSWER",
        ),
        (
            "import .io:buffered",
            "buf buffered.LineBuffer := buffered:line_buffer()",
            "buffered:LineBuffer",
        ),
        (
            "",
            "values := [1, 2]\n    print(values:len())",
            "values.len",
        ),
    ] {
        p.write(
            "app.phos",
            &format!("{imports}\n\ndef main():\n    {body}\n"),
        );
        let out = p.invoke("check", &["app.phos"]);
        assert!(
            !out.status.success() && String::from_utf8_lossy(&out.stderr).contains(hint),
            "{body}: {out:?}"
        );
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn lint_respects_local_scopes_and_direct_imports() {
    let p = Project::new("module-fix");
    argument_module(&p);
    p.write(
        "words.phos",
        r#"def!rs contains(text Str, word Str) -> Bool:
    return rs(text, word) -> Bool { text.contains(word) }
"#,
    );
    let input = r#"import .cli as command
from .words import contains

def main():
    # command.args()
    print(contains("command.args()", "args"))
    args := command.args() || []
    print(args.len())
    if true:
        command := [1, 2]
        print(command.len())
    print(command.args())
"#;
    p.write("app.phos", input);
    let path = p.0.join("app.phos");
    let dry = p.invoke("lint", &["--fix", "--dry-run", "app.phos"]);
    assert!(dry.status.success(), "{dry:?}");
    assert_eq!(fs::read_to_string(&path).unwrap(), input);
    let fix = p.invoke("lint", &["--fix", "app.phos"]);
    assert!(fix.status.success(), "{fix:?}");
    assert_eq!(dry.stdout, fix.stdout);
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        input
            .replace(":= command.", ":= command:")
            .replace("print(command.args", "print(command:args")
    );
    run_both(&p, "true\n1\n2\nOk([\"demo\"])\n");
}

#[test]
fn lint_avoids_guessing_unknown_types_and_conditional_bindings() {
    let p = Project::new("module-conditional");
    argument_module(&p);
    for input in [
        "def inspect(arg unknown.Type):\n    print(arg)\n",
        "import .cli\nimport build\n\ndef main():\n    comptime if build:PROFILE == \"dev\":\n        cli := [1]\n    print(cli.len())\n",
        "import .cli\n\ndef main():\n    print(f\"{cli.args()}\")\n",
    ] {
        p.write("app.phos", input);
        let fix = p.invoke("lint", &["app.phos"]);
        assert!(fix.status.success() && fix.stdout.is_empty(), "{fix:?}");
        assert_eq!(fs::read_to_string(p.0.join("app.phos")).unwrap(), input);
    }
}

#[test]
fn interpolation_reports_the_original_source_column() {
    let p = Project::new("module-interpolation");
    argument_module(&p);
    let line = r#"    print(f"one\n{42} two {  cli.args() }")"#;
    p.write("app.phos", &format!("import .cli\n\ndef main():\n{line}\n"));
    let out = p.invoke("check", &["app.phos"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success()
            && stderr.contains("cli:args")
            && stderr.contains(&format!(
                "app.phos:4:{}",
                line.find("cli.args").unwrap() + 1
            )),
        "{out:?}"
    );
}

#[test]
fn offline_module_and_skill_examples_run_as_documented() {
    let p = Project::new("module-offline");
    let docs = p.invoke("skill", &["modules"]);
    assert!(docs.status.success(), "{docs:?}");
    let page = String::from_utf8(docs.stdout).unwrap();
    let sample = |prefix| {
        page.split("```phos\n")
            .find(|s| s.starts_with(prefix))
            .unwrap_or_else(|| panic!("missing example starting with {prefix}"))
            .split_once("```")
            .unwrap()
            .0
    };
    p.write("gruss.phos", sample("def hallo()"));
    p.write("app.phos", sample("from .gruss import hallo"));
    run_both(&p, "Guten Morgen\n");
    p.write("app.phos", sample("import .gruss as greeting"));
    run_both(&p, "Guten Morgen\n2\n");
}
#[test]
fn direct_unit_import_and_implicit_scales_are_not_modules() {
    let p = Project::new("direct-unit");
    p.write("units.phos", "type Length unit F64:\n    base M \"m\"\n");
    p.write(
        "wallet.phos",
        "type Money unit F64:\n    base Cent \"ct\"\n",
    );
    for (import, ty, scale) in [
        ("from .units import Length", "Length", "M"),
        ("from .wallet import Money as Coin", "Coin", "Cent"),
    ] {
        let source = format!(
            "{import}\nimport build as {ty}\n\ndef main():\n    dist := 1 {ty}.{scale}\n    print(dist.to({ty}.{scale}))\n    print({ty}:PROFILE)\n"
        );
        p.write("app.phos", &source);
        let lint = p.invoke("lint", &["app.phos"]);
        assert!(lint.status.success() && lint.stdout.is_empty(), "{lint:?}");
        for profile in ["dev", "prod"] {
            let out = p.invoke("run", &["app.phos", "-p", profile]);
            assert!(out.status.success(), "{out:?}");
            assert_eq!(
                String::from_utf8_lossy(&out.stdout),
                format!("1.0\n{profile}\n")
            );
        }
    }
    p.write("helper.phos", "ANSWER := 42\n");
    let conflict = "from .units import Length\nimport .helper as Length\n\ndef main():\n    dist := 1 Length.M\n    print(dist.to(Length.M))\n";
    reject_both(&p, conflict, "sowohl ein Modul als auch einen Typ");
    let lint = p.invoke("lint", &["app.phos"]);
    assert!(lint.status.success() && lint.stdout.is_empty(), "{lint:?}");
}

#[test]
fn implicit_unit_scale_and_build_alias_keep_separate_meanings() {
    let p = Project::new("module-scale");
    p.write(
        "lib/demo/units/__init__.phos",
        "type Length unit F64:\n    base M \"m\"\n",
    );
    let source = r#"import demo:units
import build as Length

def main():
    dist := 1 Length.M
    print(dist.to(Length.M))
    print(Length:PROFILE)
"#;
    p.write("app.phos", source);
    let lint = p.invoke_with_lib("lint", &["app.phos"]);
    assert!(lint.status.success() && lint.stdout.is_empty(), "{lint:?}");
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        let fix = p.invoke_with_lib("lint", &["--fix", "app.phos"]);
        assert!(fix.status.success() && fix.stdout.is_empty(), "{fix:?}");
        assert_eq!(fs::read_to_string(p.0.join("app.phos")).unwrap(), source);
    }
    for profile in ["dev", "prod"] {
        let out = p.invoke_with_lib("run", &["app.phos", "-p", profile]);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(
            String::from_utf8_lossy(&out.stdout),
            format!("1.0\n{profile}\n")
        );
    }
}
