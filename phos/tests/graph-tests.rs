use crate::cli_project::Project;
use phos::json_mini::{JsonValue, parse_json};

fn graph(p: &Project, args: &[&str]) -> String {
    let out = p.invoke("mod graph", args);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}
fn count(json: &JsonValue, key: &str) -> usize {
    json.get(key).unwrap().as_array().unwrap().len()
}

#[test]
fn diamond_reverse_and_depth() {
    let p = Project::new("graph-local");
    p.write("main.phos", "import .left \"meinproj\":right\n");
    p.write("left.phos", "from .shared import foo\n");
    p.write("right.phos", "import .shared\n");
    p.write("shared.phos", "import core .math\n");
    p.write("math.phos", "");
    let args = ["meinproj/main", "--json", "--depth", "2"];
    let data = graph(&p, &args);
    assert_eq!(data, graph(&p, &["./main.phos", "--depth", "2", "--json"]));
    let json = parse_json(&data).unwrap();
    assert_eq!((count(&json, "nodes"), count(&json, "edges")), (4, 4));
    let tree = graph(&p, &["main.phos"]);
    assert!(tree.contains("↩") && tree.contains("math") && tree.contains("core"));
    p.write("other/phos.toml", "name=\"other\"");
    p.write("other/bad.phos", "???");
    let back = graph(&p, &["--reverse", "shared.phos"]);
    assert!(back.contains("main.phos") && back.contains("↩"));
    assert!(!graph(&p, &["shared.phos", "--reverse", "--depth", "1"]).contains("main.phos"));
    p.write("shared.phos", "???");
    assert_eq!(data, graph(&p, &args));
    for args in [
        ["main.phos", "--depth", "-1"],
        ["main.phos", "--depth", "x"],
    ] {
        assert!(!p.invoke("mod graph", &args).status.success());
    }
}

#[test]
fn scoped_external_profiles_and_versions() {
    let p = Project::new("graph-deps");
    p.write("phos.toml","name=\"meinproj\"\ndefault_profile=\"prod\"\n[deps]\nhttp={path=\"a\"}\nother={path=\"b\"}\n");
    p.write("main.phos","import build\ncomptime if build:profile == \"prod\":\n    import \"http\" as client\n    from \"other\" import foo\nelse:\n    import core\n");
    for (name, version) in [("a", "v1"), ("b", "v2")] {
        p.write(&format!("{name}/phos.toml"),&format!("name=\"same\"\n[deps]\nhttp={{ repo=\"https://example.invalid/http\", version=\"{version}\" }}\n"));
        p.write(&format!("{name}/__init__.phos"), "import \"same\":api\n");
        p.write(
            &format!("{name}/api.phos"),
            "import:\n    \"http\" as remote\n",
        );
    }
    let data = graph(&p, &["main.phos", "--json"]);
    assert_eq!(count(&parse_json(&data).unwrap(), "nodes"), 7);
    for s in [
        "v1",
        "v2",
        "example.invalid",
        "unresolved",
        "a/api.phos",
        "b/api.phos",
    ] {
        assert!(data.contains(s), "{data}");
    }
    assert!(!graph(&p, &["main.phos", "-p", "dev"]).contains("api.phos"));
    assert!(!p.invoke("check", &["main.phos"]).status.success());
}
#[test]
fn deep_external_cycle() {
    let p = Project::new("graph-deep");
    let n = 512;
    for i in 0..n {
        let dir = if i == 0 {
            String::new()
        } else {
            format!("p{i}/")
        };
        let path = if i == 0 {
            "p1".to_string()
        } else if i + 1 == n {
            "..".to_string()
        } else {
            format!("../p{}", i + 1)
        };
        p.write(
            &format!("{dir}phos.toml"),
            &format!("name=\"pkg\"\n[deps]\nnext={{ path=\"{path}\" }}\n"),
        );
        p.write(&format!("{dir}__init__.phos"), "import \"next\"\n");
    }
    let data = graph(&p, &["pkg", "--json"]);
    let json = parse_json(&data).unwrap();
    assert_eq!((count(&json, "nodes"), count(&json, "edges")), (n, n));
    assert_eq!(graph(&p, &["pkg"]).lines().count(), n + 1);
}

#[test]
fn shared_external_sources_keep_every_edge() {
    let p = Project::new("graph-shared");
    p.write(
        "phos.toml",
        r#"name="app"
[deps]
left = { path = "left" }
right = { path = "right" }
"#,
    );
    p.write("main.phos", "import \"left\" \"right\"\n");
    for name in ["left", "right"] {
        p.write(
            &format!("{name}/phos.toml"),
            &format!(
                r#"name = "pkg_{name}"
[deps]
{name} = {{ repo = "https://example.invalid/shared#origin", version = "1" }}
[deps.util]
path = "../shared"
"#
            ),
        );
        p.write(
            &format!("{name}/__init__.phos"),
            &format!("import \"{name}\" \"util\"\n"),
        );
    }
    p.write("shared/phos.toml", "name=\"common\"\n");
    p.write("shared/__init__.phos", "import .leaf\n");
    p.write("shared/leaf.phos", "def answer() -> Int:\n    return 42\n");
    let data = graph(&p, &["main.phos", "--json"]);
    let json = parse_json(&data).unwrap();
    assert_eq!((count(&json, "nodes"), count(&json, "edges")), (6, 7));
    assert_eq!(graph(&p, &["main.phos"]).matches('↩').count(), 2);
    assert!(!p.0.join("cache").exists());
    p.write("shared/phos.toml", "invalid");
    let limited = graph(&p, &["main.phos", "--depth", "2"]);
    assert!(limited.contains("shared/__init__.phos"));
    assert!(!p.invoke("mod graph", &["main.phos"]).status.success());
}

#[test]
fn layered_diamonds_expand_once_per_module() {
    let p = Project::new("graph-layers");
    p.write("main.phos", "import .a0 .b0\n");
    for i in 0..40 {
        let next = i + 1;
        let source = if i == 39 {
            "import .main\n".into()
        } else {
            format!("import .a{next} .b{next}\n")
        };
        for side in ["a", "b"] {
            p.write(&format!("{side}{i}.phos"), &source);
        }
    }
    for direction in [vec!["main.phos"], vec!["main.phos", "--reverse"]] {
        assert_eq!(graph(&p, &direction).lines().count(), 161);
        let mut args = direction;
        args.push("--json");
        let data = parse_json(&graph(&p, &args)).unwrap();
        assert_eq!((count(&data, "nodes"), count(&data, "edges")), (81, 160));
    }
}

#[test]
fn reverse_uses_active_profile_and_zero_stops_before_parsing() {
    let p = Project::new("graph-profile");
    p.write(
        "main.phos",
        r#"import build
comptime if build:profile == "prod":
    import .live
else:
    import .mock
"#,
    );
    p.write("live.phos", "");
    p.write("mock.phos", "");
    assert!(!graph(&p, &["live.phos", "--reverse"]).contains("main.phos"));
    assert!(graph(&p, &["live.phos", "--reverse", "-p", "prod"]).contains("main.phos"));
    p.write("live.phos", "???");
    assert_eq!(graph(&p, &["live.phos", "--depth", "0"]), "#0 live.phos\n");
    assert!(graph(&p, &["--help"]).contains("--reverse"));
}

#[test]
fn import_origins_are_disjoint_in_graph_and_compiler() {
    let p = Project::new("import-origins");
    p.write("phos.toml", "name=\"math\"\n[deps]\nhttp={path=\"lib\"}\n");
    p.write("lib/phos.toml", "name=\"database\"\n");
    p.write("lib/__init__.phos", "def answer() -> Int:\n    return 17\n");
    p.write("lib/client/__init__.phos", "from ..common include answer\n");
    p.write("lib/common.phos", "def answer() -> Int:\n    return 23\n");
    p.write(
        "lib/math/numbers.phos",
        "def answer() -> Int:\n    return 5\n",
    );
    p.write("math.phos", "def answer() -> Int:\n    return 31\n");
    p.write("api.phos", "def answer() -> Int:\n    return 47\n");
    p.write(
        "main.phos",
        r#"import:
    math:numbers as numbers
    .math as local
    "math":api as project
    "http":client as db
import "http" as package
from "http":client import answer as read
def main():
    print(numbers:answer(), local:answer(), project:answer(), db:answer(), package:answer(), read())
"#,
    );
    let out = p.invoke_with_lib("mod graph", &["main.phos", "--json"]);
    assert!(out.status.success(), "{out:?}");
    let data = String::from_utf8(out.stdout).unwrap();
    for expected in [
        r#""kind":"stdlib","path":"math:numbers""#,
        "math.phos",
        "api.phos",
        "lib/client/__init__.phos",
        "lib/common.phos",
        "lib/__init__.phos",
    ] {
        assert!(data.contains(expected), "{data}");
    }
    let reverse = p.invoke_with_lib("mod graph", &["api.phos", "--reverse"]);
    assert!(reverse.status.success(), "{reverse:?}");
    assert!(String::from_utf8_lossy(&reverse.stdout).contains("main.phos"));
    for profile in ["dev", "prod"] {
        let out = p.invoke_with_lib("run", &["main.phos", "-p", profile]);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(String::from_utf8_lossy(&out.stdout), "5 31 47 23 17 23\n");
    }
}

#[test]
fn import_origins_never_fall_back() {
    let p = Project::new("unknown-import-origins");
    p.write("api.phos", "def answer() -> Int:\n    return 42\n");
    for (source, message) in [
        ("import \"missing\":build", "Unbekannte Abhängigkeit"),
        ("import api", "Stdlib-Paket"),
        ("import meinproj:api", "Stdlib-Paket"),
        ("import \"math\"", "Unbekannte Abhängigkeit"),
        (
            "from \"missing\":api import answer",
            "Unbekannte Abhängigkeit",
        ),
        ("import \"meinproj\":math", "nicht gefunden"),
        ("import .math", "nicht gefunden"),
        ("import std:math", "Präfix"),
        ("from std:math import clamp", "Präfix"),
        ("import:\n    std:math", "Präfix"),
        ("import \"meinproj:api\"", "Anführungszeichen"),
    ] {
        p.write("main.phos", &format!("{source}\n"));
        for command in ["mod graph", "check"] {
            let out = p.invoke(command, &["main.phos"]);
            assert!(
                !out.status.success() && String::from_utf8_lossy(&out.stderr).contains(message),
                "{command} {source}: {out:?}"
            );
        }
    }
}

#[test]
fn import_origins_require_an_unambiguous_manifest_root() {
    let p = Project::new("ambiguous-import-root");
    p.write("phos.toml", "name=\"app\"\n[deps]\napp={path=\"lib\"}\n");
    p.write("lib/phos.toml", "name=\"other\"\n");
    p.write("lib/__init__.phos", "");
    p.write("api.phos", "");
    p.write("main.phos", "import \"app\":api\n");
    for command in ["mod graph", "check"] {
        let out = p.invoke(command, &["main.phos"]);
        assert!(
            !out.status.success()
                && String::from_utf8_lossy(&out.stderr).contains("Mehrdeutiger Name"),
            "{out:?}"
        );
    }
}

#[test]
fn import_origins_dependency_self_entry_matches_compiler() {
    for (entry, target) in [
        ("main.phos", "lib/main.phos"),
        ("__init__.phos", "lib"),
        ("selected.phos", "lib/selected.phos"),
    ] {
        let p = Project::new(&format!("graph-self-{entry}"));
        p.write(
            "phos.toml",
            &format!("name=\"app\"\n[deps]\nother={{path=\"{target}\"}}\n"),
        );
        p.write("lib/phos.toml", "name=\"library\"\n");
        p.write(
            &format!("lib/{entry}"),
            "def answer() -> Int:\n    return 17\n",
        );
        p.write("lib/client.phos", "from \"library\" include answer\n");
        p.write(
            "main.phos",
            "from \"other\":client import answer\ndef main():\n    print(answer())\n",
        );

        if entry == "selected.phos" {
            p.write("lib/__init__.phos", "def answer() -> Int:\n    return 99\n");
        }
        let offline = graph(&p, &["main.phos", "--json"]);
        assert!(!p.0.join("phos.lock").exists());
        assert!(!p.0.join("cache").exists());
        // The compiler must succeed independently of the offline graph.
        let check = p.invoke("check", &["main.phos"]);
        assert!(check.status.success(), "{check:?}");
        for profile in ["dev", "prod"] {
            let run = p.invoke("run", &["main.phos", "-p", profile]);
            assert!(run.status.success(), "{profile}/{entry}: {run:?}");
            assert_eq!(String::from_utf8_lossy(&run.stdout), "17\n");
        }
        let data = graph(&p, &["main.phos", "--json"]);
        assert_eq!(offline, data);
        let json = parse_json(&data).unwrap();
        let nodes = json.get("nodes").unwrap().as_array().unwrap();
        let edges = json.get("edges").unwrap().as_array().unwrap();
        assert_eq!(nodes.len(), 3, "{data}");
        assert_eq!(edges.len(), 2, "{data}");
        let paths: Vec<_> = nodes
            .iter()
            .map(|n| n.get("path").unwrap().as_str().unwrap())
            .collect();
        assert_eq!(
            paths,
            ["main.phos", "lib/client.phos", &format!("lib/{entry}")]
        );
        for (index, edge) in edges.iter().enumerate() {
            assert_eq!(edge.get("from").unwrap().as_u64(), Some(index as u64));
            assert_eq!(edge.get("to").unwrap().as_u64(), Some(index as u64 + 1));
        }
        // A dependency's own manifest name still cannot hide an alias.
        p.write(
            "lib/phos.toml",
            "name=\"library\"\n[deps]\nlibrary={path=\"../shadow\"}\n",
        );
        p.write("shadow/phos.toml", "name=\"shadow\"\n");
        p.write(
            "shadow/__init__.phos",
            "def answer() -> Int:\n    return 99\n",
        );
        for command in ["mod graph", "check"] {
            let out = p.invoke(command, &["main.phos"]);
            assert!(
                !out.status.success()
                    && String::from_utf8_lossy(&out.stderr).contains("Mehrdeutiger Name"),
                "{command}: {out:?}"
            );
        }
    }
}

#[test]
fn import_origins_distinct_selected_entries_keep_their_own_roots() {
    let p = Project::new("graph-distinct-selected-entries");
    p.write(
        "phos.toml",
        "name=\"app\"\n[deps]\nfirst={path=\"lib/first.phos\"}\nsecond={path=\"lib/second.phos\"}\n",
    );
    p.write("lib/phos.toml", "name=\"library\"\n");
    p.write("lib/first.phos", "def answer() -> Int:\n    return 17\n");
    p.write("lib/second.phos", "def answer() -> Int:\n    return 29\n");
    p.write("lib/client.phos", "from \"library\" include answer\n");
    p.write("main.phos", "from \"first\":client import answer as left\nfrom \"second\":client import answer as right\ndef main():\n    print(left(), right())\n");
    let offline = graph(&p, &["main.phos", "--json"]);
    for profile in ["dev", "prod"] {
        let run = p.invoke("run", &["main.phos", "-p", profile]);
        assert!(run.status.success(), "{profile}: {run:?}");
        assert_eq!(String::from_utf8_lossy(&run.stdout), "17 29\n");
    }
    let data = graph(&p, &["main.phos", "--json"]);
    assert_eq!(offline, data);
    let json = parse_json(&data).unwrap();
    let nodes = json.get("nodes").unwrap().as_array().unwrap();
    let edges = json.get("edges").unwrap().as_array().unwrap();
    assert_eq!(nodes.len(), 5);
    assert_eq!(edges.len(), 4);
    let path = |id: usize| nodes[id].get("path").unwrap().as_str().unwrap();
    for (alias, entry) in [
        ("\"first\":client", "lib/first.phos"),
        ("\"second\":client", "lib/second.phos"),
    ] {
        let initial = edges
            .iter()
            .find(|edge| edge.get("import").unwrap().as_str() == Some(alias))
            .unwrap();
        assert_eq!(initial.get("from").unwrap().as_u64(), Some(0));
        let client = initial.get("to").unwrap().as_u64().unwrap() as usize;
        assert_eq!(path(client), "lib/client.phos");
        let own = edges
            .iter()
            .find(|edge| edge.get("from").unwrap().as_u64() == Some(client as u64))
            .unwrap();
        assert_eq!(
            path(own.get("to").unwrap().as_u64().unwrap() as usize),
            entry
        );
    }
}

#[test]
fn import_origins_suggest_only_confirmed_local_paths() {
    let p = Project::new("local-hint");
    p.write("phos.toml", "name=\"phos_motion\"\n");
    p.write("mylib/motion.phos", "def answer() -> Int:\n    return 17\n");
    for (file, name, hint) in [
        ("main.phos", "phos_motion:mylib:motion", ".mylib:motion"),
        (
            "sub/main.phos",
            "phos_motion:mylib:motion",
            "..mylib:motion",
        ),
        ("main.phos", "mylib:motion", ".mylib:motion"),
    ] {
        p.write(file, &format!("import {name}\n"));
        for command in ["check", "mod graph"] {
            let out = p.invoke(command, &[file]);
            let err = String::from_utf8_lossy(&out.stderr);
            assert!(!out.status.success());
            assert!(err.contains(&format!("`import {hint}`")), "{err}");
        }
        p.write(
            file,
            &format!("import {hint}\ndef main():\n    print(motion:answer())\n"),
        );
        let out = p.invoke("check", &[file]);
        assert!(out.status.success(), "{out:?}");
    }
    p.write("mylib/motion/__init__.phos", "");
    for name in ["phos_motion:mylib:motion", "not_found", "main"] {
        p.write("main.phos", &format!("import {name}\n"));
        let out = p.invoke("check", &["main.phos"]);
        assert!(!out.status.success());
        assert!(!String::from_utf8_lossy(&out.stderr).contains("Das lokale Modul existiert"));
    }
}
