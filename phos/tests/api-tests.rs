use super::cli_project::Project;

const SOURCE: &str = r#"api def double:
    version "0.0.1"
    description "Verdoppelt"
    input:
        value Int
    output Int
    errors None
    test "drei":
        assert double(3) == 6

def double(value Int) -> Int:
    return value * 2
"#;

#[test]
fn contracts_and_diff() {
    let p = Project::new("api-diff");
    p.write("first.phos", SOURCE);
    let shown = p.invoke("api docs", &["double", "--file", "first.phos"]);
    assert!(shown.status.success(), "{shown:?}");
    assert!(String::from_utf8_lossy(&shown.stdout).contains("assert double"));
    p.write(
        "next.phos",
        &SOURCE
            .replace("Verdoppelt", "Neu")
            .replace("0.0.1", "0.1.0"),
    );
    let diff = || {
        p.invoke("api diff", &["first.phos", "next.phos"])
            .status
            .code()
    };
    assert_eq!(diff(), Some(0));
    p.write("next.phos", &SOURCE.replace("value Int", "value Str"));
    assert_eq!(diff(), Some(1));
    for bad in [
        SOURCE.replace("output Int", "output Str"),
        SOURCE.replace("value Int\n", "value Int!mut\n"),
        SOURCE.replace("errors None", "errors Str"),
        SOURCE.replace("def double(", "def other("),
        SOURCE.replace("output Int", "output Int\n    output Int"),
    ] {
        p.write("next.phos", &bad);
        let result = p.invoke("check", &["next.phos"]);
        assert!(!result.status.success(), "{bad}");
        assert!(
            String::from_utf8_lossy(&result.stderr).contains("API"),
            "{result:?}"
        );
    }
    assert_eq!(diff(), Some(2));
}

#[test]
fn native_tests() {
    let p = Project::new("api-native");
    p.write(
        "main.phos",
        &format!(
            r#"{SOURCE}
def main():
    print("normal")

test "Ausgabe":
    print(double(4))
    assert stdout() == "8\n"
test "falsch":
    assert double(2) == 5
"#
        ),
    );
    let result = p.invoke("test", &["main.phos"]);
    assert_eq!(result.status.code(), Some(1), "{result:?}");
    let out = String::from_utf8_lossy(&result.stdout);
    assert!(
        out.contains("ok drei") && out.contains("ok Ausgabe"),
        "{result:?}"
    );
    let err = String::from_utf8_lossy(&result.stderr);
    assert!(
        err.contains("falsch") && err.contains("assert") && err.contains("main.phos:"),
        "{result:?}"
    );
    assert_eq!(p.invoke("run", &["main.phos"]).stdout, b"normal\n");
    p.write("main.phos", SOURCE);
    let result = p.invoke("test", &["."]);
    assert!(result.status.success(), "{result:?}");
    assert!(String::from_utf8_lossy(&result.stdout).contains("ok drei"));
}

#[test]
fn diff_history_permissions_and_paths() {
    let p = Project::new("api-history");
    let diff = || p.invoke("api diff", &["old", "new"]);
    p.write("old/util/double.phos", SOURCE);
    p.write(
        "new/util/double.phos",
        &SOURCE.replace(
            "errors None",
            "errors None\n    permission:\n        stdout",
        ),
    );
    let out = diff();
    assert_eq!(out.status.code(), Some(1));
    let out = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.contains("util:double:double") && out.contains("+ permission stdout"),
        "{out}"
    );
    let removed = SOURCE.split("\ndef double(").next().unwrap().replace(
        "errors None",
        "errors None\n    removed \"0.0.2\"\n    migration \"Nutze twice\"",
    );
    p.write("new/util/double.phos", &removed);
    let out = diff();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stdout).contains("Nutze twice"));
    assert!(!p.0.join("cache").exists());
    let out = p.invoke("test", &["new/util/double.phos"]);
    assert!(out.status.success(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stdout).contains("0 Tests"));
    for args in [
        vec!["old"],
        vec!["old", "missing"],
        vec!["--invalid", "new"],
    ] {
        assert_eq!(p.invoke("api diff", &args).status.code(), Some(2));
    }
}

#[test]
fn standalone_and_invalid_assertion() {
    let p = Project::new("api-solo");
    std::fs::remove_file(p.0.join("phos.toml")).unwrap();
    p.write("solo.phos", SOURCE);
    let out = p.invoke("test", &["solo.phos"]);
    assert!(out.status.success(), "{out:?}");
    p.write("solo.phos", "test \"kein Bool\":\n    assert 2\n");
    let out = p.invoke("test", &["solo.phos"]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("kein Bool"));
}

#[test]
fn template_contract_and_offline_inspection() {
    let p = Project::new("api-templ");
    let source = r#"api templ double:
    version "0.0.1"
    input:
        __body__ Str
    output Int
    errors None
    permission:
        build:templ
    test "Expansion":
        result := @double: 3
        assert result == 6

templ double:
    __output__(__body__.eval() * 2)
"#;
    p.write("demo.phos", source);
    let out = p.invoke("test", &["demo.phos"]);
    assert!(out.status.success(), "{out:?}");
    p.write(
        "broken.phos",
        &source
            .replace("@double", "@unknown")
            .replace("\ntempl double:", "\ntempl other:"),
    );
    let out = p.invoke("api diff", &["broken.phos", "demo.phos"]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let out = p.invoke("api docs", &["double", "--file", "broken.phos"]);
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("@unknown"),
        "{out:?}"
    );
    p.write(
        "missing.phos",
        &source
            .replace("\ntempl double:", "\ntempl other:")
            .replace("@double", "@other"),
    );
    let out = p.invoke("check", &["missing.phos"]);
    assert!(
        !out.status.success() && String::from_utf8_lossy(&out.stderr).contains("API"),
        "{out:?}"
    );
}

#[test]
fn methods_and_result() {
    let p = Project::new("api-method");
    let source = r#"type User all:
    age Int

api def User.adult:
    version "1.0.0"
    input:
        self
    output Bool
    errors None

def User.adult(self) -> Bool:
    return self.age >= 18

api def answer:
    version "1.0.0"
    input None
    output Int
    errors Str

def answer() -> Result[Int, Str]:
    return 42

test "Methode":
    user := User(age=20)
    assert user.adult()
    value := answer() || 0
    assert value == 42
"#;
    p.write("user.phos", source);
    let out = p.invoke("test", &["user.phos"]);
    assert!(out.status.success(), "{out:?}");
    p.write(
        "user.phos",
        &source.replace("        self\n", "        self!mut\n"),
    );
    let out = p.invoke("check", &["user.phos"]);
    assert!(
        !out.status.success() && String::from_utf8_lossy(&out.stderr).contains("API"),
        "{out:?}"
    );
}

#[test]
fn documented_project() {
    let p = Project::new("api-example");
    let path = super::fixture_root().join("examples/api");
    let out = p.invoke("test", &[path.to_str().unwrap()]);
    assert!(out.status.success(), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("3 Tests, 0 fehlgeschlagen"),
        "{out:?}"
    );
    let out = p.invoke("run", &[path.join("main.phos").to_str().unwrap()]);
    assert_eq!(out.stdout, b"6\n", "{out:?}");
}

#[test]
fn test_templates_are_isolated() {
    let p = Project::new("api-expansion");
    p.write("main.phos","def main():\n    print(1)\n\ntest \"nur Test\":\n    foo := @missing: 3\n    assert foo == 3\n");
    let out = p.invoke("run", &["main.phos"]);
    assert_eq!(out.stdout, b"1\n", "{out:?}");
    let out = p.invoke("test", &["main.phos"]);
    assert!(
        !out.status.success() && String::from_utf8_lossy(&out.stderr).contains("@missing"),
        "{out:?}"
    );
}

#[test]
fn unannotated_local_import_and_stdout_isolation() {
    let p = Project::new("api-local");
    p.write("helpers.phos", "def _say():\n    print(42)\n");
    p.write(
        "local.phos",
        r#"from .helpers import _say

test "erste Ausgabe":
    _say()
    assert stdout() == "42\n"
    assert stdout() == "42\n"

test "leere Ausgabe":
    assert stdout() == ""
"#,
    );
    let out = p.invoke("test", &[]);
    assert!(out.status.success(), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("2 Tests, 0 fehlgeschlagen"),
        "{out:?}"
    );
    assert!(
        !p.invoke("api docs", &["_say", "--file", "helpers.phos"])
            .status
            .success()
    );
}

#[test]
fn malformed_contracts_fail_before_codegen() {
    let p = Project::new("api-invalid");
    for bad in [
        SOURCE.replace("    version \"0.0.1\"\n", ""),
        SOURCE.replace(
            "errors None",
            "errors None\n    permission:\n        unknown",
        ),
        SOURCE.replace("errors None", "errors None\n    removed \"0.0.2\""),
        SOURCE.replace("value Int\n", "value Int\n        value Int\n"),
        format!("{SOURCE}\n{SOURCE}"),
        format!("{SOURCE}\ndef double(value Int) -> Int:\n    return value\n"),
    ] {
        p.write("invalid.phos", &bad);
        let out = p.invoke("build", &["invalid.phos"]);
        assert!(
            !out.status.success() && String::from_utf8_lossy(&out.stderr).contains("API"),
            "{bad}\n{out:?}"
        );
    }
}

#[test]
fn offline_project_and_dependency_paths_are_distinct() {
    let p = Project::new("api-offline-imports");
    p.write(
        "phos.toml",
        "name='myproj'\n[deps]\ncalc={path='./vendor/math'}\n",
    );
    p.write("main.phos", SOURCE);
    p.write("vendor/math/phos.toml", "name='numbers'\n");
    p.write(
        "vendor/math/__init__.phos",
        &format!(
            "api module:\n    docs:\n        summary \"Rechenhilfe\"\n\n{}",
            SOURCE.replace("Verdoppelt", "Rechnet")
        ),
    );
    let deps = p.invoke("mod list", &[]);
    assert!(
        deps.status.success() && String::from_utf8_lossy(&deps.stdout).contains("calc"),
        "{deps:?}"
    );
    for (query, expected) in [
        (r#""myproj":main"#, "Verdoppelt"),
        (".main:double", "Verdoppelt"),
        (r#""calc""#, "Rechenhilfe"),
        (r#""calc":double"#, "Rechnet"),
    ] {
        let doc = p.invoke("api docs", &[query]);
        assert!(
            doc.status.success() && String::from_utf8_lossy(&doc.stdout).contains(expected),
            "{query}: {doc:?}"
        );
    }
    for query in ["myproj:main", "calc:double", r#""numbers":double"#] {
        assert!(!p.invoke("api docs", &[query]).status.success(), "{query}");
    }
    assert!(!p.0.join("cache").exists());
    assert!(!p.0.join("phos.lock").exists());
}

#[test]
fn docs_are_searchable_offline_and_do_not_change_the_contract() {
    let p = Project::new("api-docs-block");
    let source = SOURCE.replace(
        r#"description "Verdoppelt""#,
        r#"docs:
        summary "Doppelter Wert"
        description """
Mehrzeilige Erläuterung.
import .nicht_laden
def kein_treffer():
    @embed("unbekannt")
        """
        example:
            print(double(9))
        example:
            if double(1) == 2:
                print("nur im Beispiel")
        see:
            .main:show
            "other":math:Box.open
            prim:bit:count_ones"#,
    );
    p.write("main.phos", &source);
    let shown = p.invoke("api docs", &[r#""meinproj":main:double"#]);
    assert!(shown.status.success(), "{shown:?}");
    assert_eq!(
        String::from_utf8(shown.stdout).unwrap(),
        source.split("\n\ndef double").next().unwrap().to_owned() + "\n"
    );
    assert_eq!(
        p.invoke("api docs", &[".main:double", "--errors"]).stdout,
        b"errors None\n"
    );
    for term in ["doppelter", "ERLÄUTERUNG"] {
        let out = p.invoke("api search", &[term, "--source", "project", "--json"]);
        let text = String::from_utf8(out.stdout).unwrap();
        assert!(
            out.status.success()
                && text.contains("main:double")
                && !text.contains("main:kein_treffer"),
            "{text}"
        );
    }
    p.write("old.phos", SOURCE);
    let diff = p.invoke("api diff", &["old.phos", "main.phos"]);
    assert!(diff.status.success(), "{diff:?}");
    assert!(!p.0.join("cache").exists());
    let tests = p.invoke("test", &["main.phos"]);
    assert!(tests.status.success(), "{tests:?}");
    let out = String::from_utf8(tests.stdout).unwrap();
    assert!(
        out.contains("1 Test") && !out.contains("nur im Beispiel"),
        "{out}"
    );
}

#[test]
fn docs_reject_ambiguous_fields_invalid_paths_and_malformed_examples() {
    let p = Project::new("api-docs-invalid");
    for body in [
        "summary \"\"",
        "summary \"a\"\n        summary \"b\"",
        "summary \"a\\nb\"",
        "unknown \"x\"",
        "description \"b\"\n    description \"a\"",
        "see:\n            .x as y",
        "see:\n            .x.method",
        "see:\n            .x\n            .x",
        "example:\n            value :=",
    ] {
        p.write(
            "bad.phos",
            &SOURCE.replace(
                r#"description "Verdoppelt""#,
                &format!("docs:\n        {body}"),
            ),
        );
        let result = p.invoke("api docs", &[".bad:double"]);
        assert!(!result.status.success(), "{body} {result:?}");
    }
}

#[test]
fn template_docs_after_tests_preserve_the_multiline_end() {
    let p = Project::new("api-templ-docs");
    p.write(
        "__init__.phos",
        r#"api templ demo:
    version "1"
    input None
    output Int
    errors None
    test "unexpanded":
        value := @unknown: 1
    docs:
        summary "Ein Template"
        description """
        Ohne Ausführung
        """
"#,
    );
    let result = p.invoke("api docs", &[".__init__:demo"]);
    assert!(result.status.success(), "{result:?}");
    assert!(
        String::from_utf8(result.stdout)
            .unwrap()
            .ends_with("Ohne Ausführung\n        \"\"\"\n")
    );
}

#[test]
fn migrated_namespaced_api_is_visible_to_docs_tests_and_imports() {
    let p = Project::new("api-stdlib-selection");
    p.write(
        "lib/demo/numbers/__init__.phos",
        "from .double include double\n",
    );
    p.write("lib/demo/numbers/double.phos", SOURCE);
    p.write(
        "lib/demo/numbers/other.phos",
        "test \"andere\":\n    assert false\n",
    );
    let docs = p.invoke_with_lib("api docs", &["demo:numbers:double", "--errors"]);
    assert!(docs.status.success(), "{docs:?}");
    assert!(String::from_utf8_lossy(&docs.stdout).contains("None"));
    let selected = p.invoke_with_lib(
        "test",
        &["lib/demo/numbers/double.phos", "--filter", "drei"],
    );
    assert!(selected.status.success(), "{selected:?}");
    assert!(String::from_utf8_lossy(&selected.stdout).contains("ok drei"));
    p.write(
        "read.phos",
        "from demo:numbers import double\ntest \"import\":\n    assert double(9) == 18\n",
    );
    for profile in ["dev", "prod"] {
        let out = p.invoke_with_lib("test", &["read.phos", "-p", profile]);
        assert!(out.status.success(), "{out:?}");
        assert!(String::from_utf8_lossy(&out.stdout).contains("ok import"));
    }
}

#[test]
fn module_docs_follow_the_import_and_stay_out_of_contracts() {
    let p = Project::new("module-docs");
    let overview = r#"api module:
    docs:
        summary "Punktrechnung"
        description """
            Rechnet mit ganzen Zahlen.
            Eine zweite Zeile.
        """
        example:
            print(double(21))
        see:
            .math:double
"#;
    p.write(
        "main.phos",
        "import .math\ndef main():\n    print(math:double(2))\n",
    );
    p.write("before.phos", SOURCE);
    for file in ["math.phos", "math/__init__.phos"] {
        p.write(file, &format!("{overview}\n{SOURCE}"));
        let check = p.invoke("check", &["main.phos"]);
        assert!(check.status.success(), "{check:?}");
        let doc = p.invoke("api docs", &[".math"]);
        assert!(doc.status.success(), "{doc:?}");
        let text = String::from_utf8(doc.stdout).unwrap();
        assert!(text.starts_with(overview), "{text}");
        assert_eq!(text.matches("api module:").count(), 1);
        assert!(text.contains("api def double:"), "{text}");
        let detail = p.invoke("api docs", &[".math:double"]);
        assert!(detail.status.success(), "{detail:?}");
        assert!(!String::from_utf8_lossy(&detail.stdout).contains("Punktrechnung"));
        let result = p.invoke(
            "api search",
            &["zweite Zeile", "--kind", "module", "--json"],
        );
        assert!(result.status.success(), "{result:?}");
        let hit = String::from_utf8(result.stdout).unwrap();
        assert!(!hit.contains("zweite Zeile"));
        assert!(
            hit.contains("math") && hit.contains("Punktrechnung"),
            "{hit}"
        );
        assert!(
            p.invoke("api diff", &["before.phos", file])
                .status
                .success()
        );
        std::fs::remove_file(p.0.join(file)).unwrap();
    }
}

#[test]
fn module_docs_require_one_docs_block_per_module() {
    let p = Project::new("module-docs-errors");
    let valid = "api module:\n    docs:\n        summary \"Einmal\"\n";
    for bad in [
        format!("{valid}{valid}"),
        format!("{valid}    docs:\n        summary \"Doppelt\"\n"),
        format!("{valid}    input None\n"),
        format!("{valid}    test \"illegal\":\n        assert true\n"),
        "api module:\n    version \"1\"\n".to_string(),
        "api module:\n    docs:\n        example:\n            print(\n".to_string(),
    ] {
        p.write("bad.phos", &format!("{bad}\ndef main():\n    print(1)\n"));
        assert!(!p.invoke("check", &["bad.phos"]).status.success(), "{bad}");
        assert!(!p.invoke("api docs", &[".bad"]).status.success(), "{bad}");
    }
}

#[test]
fn nested_includes_keep_public_names_in_search_and_docs() {
    let p = Project::new("api-nested-includes");
    p.write(
        "__init__.phos",
        "include .api as endpoints\nfrom .api include twice as scale\n",
    );
    p.write(
        "api/__init__.phos",
        "include .handlers:math as calc
from .handlers:math include double as twice
from .calc include double as times_two
from .handlers:math import double as private_name
",
    );
    p.write("api/handlers/math/__init__.phos", SOURCE);
    let search = p.invoke("api search", &["--source", "project", "--json"]);
    assert!(search.status.success(), "{search:?}");
    let out = String::from_utf8_lossy(&search.stdout);
    for query in [
        r#""meinproj":endpoints:calc:double"#,
        r#""meinproj":endpoints:twice"#,
        r#""meinproj":endpoints:times_two"#,
        r#""meinproj":scale"#,
    ] {
        assert!(out.contains(&query.replace('"', "\\\"")), "{query}: {out}");
        let doc = p.invoke("api docs", &[query]);
        assert!(doc.status.success(), "{query}: {doc:?}");
        assert!(String::from_utf8_lossy(&doc.stdout).contains("Verdoppelt"));
        assert_eq!(
            p.invoke("api docs", &[query, "--errors"]).stdout,
            b"errors None\n"
        );
    }
    assert!(!out.contains("private_name"));
    assert!(!out.contains("handlers:math"));
    assert!(
        !p.invoke("api docs", &[r#""meinproj":endpoints:private_name"#])
            .status
            .success()
    );
}
