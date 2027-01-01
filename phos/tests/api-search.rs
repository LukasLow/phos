use phos::json_mini::{JsonValue, parse_json};
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
    sync::atomic::{AtomicUsize, Ordering},
};

struct Tree(PathBuf);
impl Tree {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().canonicalize().unwrap().join(format!(
            "phos-find-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }
    fn write(&self, file: &str, data: &str) {
        let path = self.0.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, data).unwrap();
    }
    fn run(&self, cwd: &str, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_phos"))
            .current_dir(self.0.join(cwd))
            .env_remove("PHOS_STDLIB")
            .env("PHOS_HOME", self.0.join("cache"))
            .args(["api", "search"])
            .args(args)
            .output()
            .unwrap()
    }
    fn ok(&self, cwd: &str, args: &[&str]) -> String {
        let out = self.run(cwd, args);
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    }
}
impl Drop for Tree {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn names(json: &str) -> Vec<String> {
    parse_json(json)
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .map(|hit| hit.get("name").unwrap().as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn included() {
    let tree = Tree::new();
    tree.write("phos.toml", "[deps]\nbroken");
    for (source, kind, word, name) in [
        ("core", "type", "string", "Str"),
        ("core", "def", "len", "len"),
    ] {
        let out = tree.ok(".", &["--source", source, word, "--kind", kind, "--json"]);
        assert_eq!(names(&out), [name]);
    }
    assert_eq!(
        tree.ok(".", &["--source", "core", "nothingmatches123", "--json"]),
        "[]\n"
    );
    assert!(tree.ok(".", &["--help"]).contains("--dep"));
}

#[test]
fn offline() {
    let tree = Tree::new();
    tree.write("app/phos.toml","[package]\nname='app'\n[deps] # lokal\nwire={path='libs/socket'}\nremote={repo='https://example.invalid',version='v1'}");
    tree.write("app/libs/socket/__init__.phos", "struct Socket:");
    tree.write("app/libs/socket/types.phos", "type Str");
    tree.write("extra/other.phos", "templ trace:\n    def generated():");
    tree.write("app/src/work.phos","struct User[T]:\n    def read(self):\n        @broken\nfn paint(\ndef!rs User.write(self):\nenum Mode:\n    def test(self):\nPORT Int := @unknown()\nother := 1");
    for dir in [".hidden", "node_modules", "target"] {
        tree.write(&format!("app/{dir}/skip.phos"), "type Skip");
    }
    let args = ["--dep", "../../extra", "--dep", "../libs/socket", "--json"];
    let output = tree.run("app/src", &args);
    assert!(String::from_utf8_lossy(&output.stderr).contains("phos.toml:5: remote"));
    let json = String::from_utf8(output.stdout).unwrap();
    assert_eq!(json, tree.ok("app/src", &args));
    let parsed = parse_json(&json).unwrap();
    let hits = parsed.as_array().unwrap();
    let sources = hits
        .iter()
        .map(|h| h.get("source").unwrap().as_str().unwrap())
        .collect::<Vec<_>>();
    let mut groups = sources;
    groups.dedup();
    assert_eq!(groups, ["core", "deps", "project"]);
    assert_eq!(hits[0].get("line").unwrap().as_u64(), Some(0));
    let local = names(&json)
        .into_iter()
        .filter(|n| {
            n.starts_with("\"wire\":")
                || n.starts_with("\"extra\":")
                || n.starts_with("\"app\":src:")
        })
        .collect::<Vec<_>>();
    assert_eq!(
        local,
        [
            "\"extra\":other:trace",
            "\"wire\":Socket",
            "\"wire\":types:Str",
            "\"app\":src:work:Mode",
            "\"app\":src:work:Mode.test",
            "\"app\":src:work:PORT",
            "\"app\":src:work:User",
            "\"app\":src:work:User.read",
            "\"app\":src:work:User.write",
            "\"app\":src:work:paint"
        ]
    );
    let text = tree.ok(
        "app/src",
        &[
            "--root",
            "..",
            "--source",
            "project",
            "--kind",
            "def",
            "user.read",
        ],
    );
    assert!(text.contains("src/work.phos:2"));
    assert!(!tree.0.join("cache").exists());
}

#[test]
fn contracts_and_json() {
    // A manifestless fixture must be its own project even when the surrounding
    // temporary directory is itself inside a Git worktree.
    let ancestor = Tree::new();
    fs::create_dir(ancestor.0.join(".git")).unwrap();
    ancestor.write("outside.phos", "def outside():");
    let tree = Tree(ancestor.0.join("fixture"));
    fs::create_dir_all(tree.0.join(".git")).unwrap();
    tree.write(
        "a\"b.phos",
        r#"api def Box.open:
    description "Grüße \"Wert\" # \n\t\\"
    test "nested":
        description "ignored"
        removed "ignored"
def Box.open(self):
    @broken
api templ gone:
    removed "v2"
# HIDDEN := 3
"#,
    );
    let out = tree.ok(".", &["--source", "project", "--json", "GRÜßE"]);
    let parsed = parse_json(&out).unwrap();
    let [JsonValue::Object(hit)] = parsed.as_array().unwrap().as_slice() else {
        panic!("{out}")
    };
    assert_eq!(hit.len(), 6);
    for (key, value) in [
        ("source", "project"),
        ("kind", "def"),
        ("file", "a\"b.phos"),
        ("name", "a\"b:Box.open"),
        ("description", "Grüße \"Wert\" # \n\t\\"),
    ] {
        assert_eq!(hit[key].as_str(), Some(value));
    }
    assert_eq!(hit["line"].as_u64(), Some(1));
    assert_eq!(tree.ok(".", &["--source", "project"]).lines().count(), 1);
}

#[test]
fn errors_and_limits() {
    let tree = Tree::new();
    fs::create_dir(tree.0.join(".git")).unwrap();
    tree.write("main.phos", "def main():");
    for args in [
        &["--bad"][..],
        &["--kind", "bad"],
        &["--source", "bad"],
        &["--root", "main.phos"],
        &["--dep", "missing"],
        &["--dep", "."],
        &["--dep", ".."],
        &["--source"],
        &["--root", "--json"],
        &["one", "two"],
    ] {
        let out = tree.run(".", args);
        assert!(
            !out.status.success() && out.stdout.is_empty() && !out.stderr.is_empty(),
            "{args:?}"
        );
    }
    tree.write("phos.toml", "[deps]\nwire={path='x'}\n'wire'={path='y'}");
    assert!(
        String::from_utf8_lossy(&tree.run(".", &["--source", "deps"]).stderr)
            .contains("phos.toml:3: doppelter Eintrag")
    );
    for (file, limit) in [("phos.toml", 1 << 20), ("main.phos", 4 << 20)] {
        tree.write(file, "#");
        let f = fs::OpenOptions::new()
            .append(true)
            .open(tree.0.join(file))
            .unwrap();
        f.set_len(limit + 1).unwrap();
        assert!(!tree.run(".", &["--source", "project"]).status.success());
        tree.write(file, &"#".repeat(limit as usize));
        tree.ok(".", &["--source", "project"]);
    }
}

#[cfg(unix)]
#[test]
fn safe_paths() {
    use std::os::unix::fs::symlink;
    let t = Tree::new();
    t.write("outside#socket/__init__.phos", "type Socket");
    t.write("app/main.phos", "type Main");
    t.write("manifest","[deps]\nwire={path='../outside#socket'}\nmixed={path='.',repo='bad'}\nparent={path='..'}\nself={path='.'}\nescape={path='linked/..'}\nmissing={path='../missing'}");
    for (target, name) in [
        ("manifest", "phos.toml"),
        ("outside#socket", "linked"),
        ("outside#socket/__init__.phos", "hidden.phos"),
        ("app", "cycle"),
    ] {
        symlink(t.0.join(target), t.0.join("app").join(name)).unwrap();
    }
    assert_eq!(t.ok("app", &["--source", "deps", "--json"]), "[]\n");
    fs::rename(t.0.join("manifest"), t.0.join("app/phos.toml")).unwrap();
    let out = t.run("app", &["--source", "deps", "--json"]);
    let json = String::from_utf8(out.stdout).unwrap();
    assert_eq!(names(&json), ["\"wire\":Socket"]);
    let parsed = parse_json(&json).unwrap();
    assert_eq!(
        parsed.as_array().unwrap()[0].get("file").unwrap().as_str(),
        t.0.join("outside#socket/__init__.phos").to_str()
    );
    assert!(String::from_utf8_lossy(&out.stderr).contains("phos.toml:6: Symbolischer Link"));
    for line in 3..=7 {
        assert!(String::from_utf8_lossy(&out.stderr).contains(&format!("phos.toml:{line}:")));
    }
    assert_eq!(
        names(&t.ok("app", &["--source", "project", "--json"])),
        ["main:Main"]
    );
    assert!(!t.run("app", &["--dep", "linked"]).status.success());
    t.write(
        "app/phos.toml",
        &format!(
            "[deps]\nabsolute={{path='{}'}}",
            t.0.join("outside#socket").display()
        ),
    );
    assert_eq!(
        names(&t.ok("app", &["--source", "deps", "--json"])),
        ["\"absolute\":Socket"]
    );
}

#[test]
fn stdlib_aliases_and_unimported_files() {
    let tree = Tree::new();
    fs::create_dir(tree.0.join(".git")).unwrap();
    tree.write(
        "stdlib/web/net/__init__.phos",
        "from .types include Raw as Socket, State as Status # public",
    );
    tree.write(
        "stdlib/web/net/types.phos",
        "struct Raw:\n    def open(self):\nenum State:",
    );
    tree.write("stdlib/web/__init__.phos", "def forbidden():");
    tree.write("stdlib/web/net/unlisted.phos", "def!rs helper(");
    let out = Command::new(env!("CARGO_BIN_EXE_phos"))
        .current_dir(&tree.0)
        .env("PHOS_STDLIB", "stdlib")
        .args(["api", "search", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let json = String::from_utf8(out.stdout).unwrap();
    // Built-in modules also have qualified names. Check the source instead
    // of assuming every colon belongs to a file-backed package.
    let parsed = parse_json(&json).unwrap();
    let hits = parsed.as_array().unwrap();
    assert!(hits.iter().any(
        |h| h.get("source").and_then(JsonValue::as_str) == Some("core")
            && h.get("name").and_then(JsonValue::as_str) == Some("core:compute:popcount")
    ));
    assert_eq!(
        hits.iter()
            .filter(|h| h.get("source").and_then(JsonValue::as_str) != Some("core"))
            .map(|h| h.get("name").unwrap().as_str().unwrap())
            .collect::<Vec<_>>(),
        ["web:net:Socket", "web:net:Socket.open", "web:net:Status"]
    );
}

#[test]
fn root_and_manifest_boundaries() {
    let tree = Tree::new();
    tree.write("outer.phos", "type Outer");
    tree.write("repo/.git", "gitdir: ../worktree");
    tree.write("repo/main.phos", "type Main");
    tree.write("repo/sub/__init__.phos", "templ trace:");
    tree.write("repo/sub/v.phos", "FOO := @no_such_template\n# BAD := 1");
    assert_eq!(
        names(&tree.ok("repo/sub", &["--source", "project", "--json"])),
        ["main:Main", "sub:trace", "sub:v:FOO"]
    );
    for (kind, name) in [("templ", "trace"), ("const", "v:FOO")] {
        assert_eq!(
            names(&tree.ok(
                "repo/sub",
                &[
                    "--root", ".", "--source", "project", "--kind", kind, "--json"
                ]
            )),
            [name]
        );
    }
    for bad in [
        "[deps]\nwire={path='a',path='b'}",
        "[deps]\n[deps]",
        "[deps]\nwire={path='oops}",
        "[deps]\nwire={path='a'} junk",
        "[deps]\nwire={path='a',}",
    ] {
        tree.write("repo/phos.toml", bad);
        let out = tree.run("repo", &["--source", "deps"]);
        assert!(
            !out.status.success() && String::from_utf8_lossy(&out.stderr).contains("phos.toml:2:"),
            "{bad}"
        );
    }
}

#[test]
fn incomplete_contracts_keep_their_summary_without_indexing_examples() {
    let tree = Tree::new();
    fs::create_dir(tree.0.join(".git")).unwrap();
    tree.write(
        "work.phos",
        r#"api def draft[T]:
    docs:
        summary "Vorschau"
        example:
            summary "falscher Treffer"
    input:
"#,
    );
    let search = |term| tree.ok(".", &["--source", "project", "--json", term]);
    assert_eq!(names(&search("vorschau")), ["work:draft"]);
    assert!(names(&search("falscher")).is_empty());
}
