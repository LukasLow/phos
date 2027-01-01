use crate::cli_project::Project;
use std::{
    fs,
    process::{Command, Output},
};
const SOURCE: &str = "gitlab.invalid/group/sub/repo";
struct Fixture(Project);
impl Fixture {
    fn new(name: &str) -> Self {
        let f = Self(Project::new(name));
        f.write(
            "phos.repo.toml",
            "database = \"./libs/db\"\nclient = \"./client\"\nmigrate = \"./tools/migrate.phos\"\n",
        );
        f.git(&["init", "-q"]);
        f.git(&["config", "uploadpack.allowFilter", "true"]);
        f.git(&["config", "uploadpack.allowAnySHA1InWant", "true"]);
        f
    }
    fn write(&self, path: &str, data: &str) {
        self.0.write(&format!("repo/{path}"), data)
    }
    fn git(&self, args: &[&str]) -> String {
        let out = Command::new("git")
            .current_dir(self.0.0.join("repo"))
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .args([
                "-c",
                "user.email=test@example.invalid",
                "-c",
                "user.name=Test",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap().trim().into()
    }
    fn tag(&self, tag: &str) -> String {
        self.git(&["add", "."]);
        self.git(&["commit", "--allow-empty", "-qm", tag]);
        self.git(&["tag", tag]);
        self.git(&["rev-parse", "HEAD"])
    }
    fn db(&self, v: &str, value: i32) -> String {
        self.write("libs/db/phos.toml", "name = \"database\"\n");
        self.write(
            "libs/db/__init__.phos",
            &format!("def value() -> Int:\n    return {value}\n"),
        );
        self.tag(&format!("database@v{v}"))
    }
    fn call(&self, args: &[&str]) -> Output {
        self.call_at(&self.0.0, args)
    }
    fn call_at(&self, project: &std::path::Path, args: &[&str]) -> Output {
        let dir = &self.0.0;
        Command::new(env!("CARGO_BIN_EXE_phos"))
            .current_dir(project)
            .env("GIT_TRACE_PACKET", dir.join("git-packets"))
            .env("GIT_ALLOW_PROTOCOL", "file")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_COUNT", "3")
            .env(
                "GIT_CONFIG_KEY_1",
                format!("url.file://{}/repo.insteadOf", dir.display()),
            )
            .env("GIT_CONFIG_VALUE_1", "https://vanity.invalid")
            .env("GIT_CONFIG_KEY_2", "filter.unavailable.required")
            .env("GIT_CONFIG_VALUE_2", "true")
            .env(
                "GIT_CONFIG_KEY_0",
                format!("url.file://{}/repo.insteadOf", dir.display()),
            )
            .env("GIT_CONFIG_VALUE_0", format!("https://{SOURCE}"))
            .env("PHOS_HOME", dir)
            .env("PHOS_BIN", dir.join("bin"))
            .args(args)
            .output()
            .unwrap()
    }
    fn ok(&self, args: &[&str]) -> String {
        let out = self.call(args);
        assert!(out.status.success(), "{args:?}: {out:?}");
        String::from_utf8(out.stdout).unwrap()
    }
    fn read(&self, file: &str) -> String {
        fs::read_to_string(self.0.0.join(file)).unwrap()
    }
}
fn graph_target(graph: &phos::json_mini::JsonValue, from: u64, import: &str) -> u64 {
    graph
        .get("edges")
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .find(|edge| {
            edge.get("from").unwrap().as_u64() == Some(from)
                && edge.get("import").unwrap().as_str() == Some(import)
        })
        .unwrap_or_else(|| panic!("missing graph edge {from} {import}"))
        .get("to")
        .unwrap()
        .as_u64()
        .unwrap()
}

fn package_snapshots(cache: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut pending = vec![cache.with_file_name("external-modules-v0.1")];
    let mut snapshots = Vec::new();
    while let Some(dir) = pending.pop() {
        if !dir.is_dir() {
            continue;
        }
        if dir.file_name().unwrap().to_string_lossy().contains('@') {
            snapshots.extend(
                fs::read_dir(dir)
                    .unwrap()
                    .map(|e| e.unwrap().path())
                    .filter(|p| {
                        p.is_dir() && !p.file_name().unwrap().to_string_lossy().starts_with('.')
                    }),
            );
        } else {
            pending.extend(
                fs::read_dir(dir)
                    .unwrap()
                    .map(|e| e.unwrap().path())
                    .filter(|p| p.is_dir()),
            );
        }
    }
    snapshots
}

#[test]
fn scoped_aliases_versions_and_lock() {
    let f = Fixture::new("pkgs-graph");
    f.db("1.0.0", 10);
    let pin = f.db("1.2.0", 12);
    f.db("1.9.0", 19);
    f.db("2.0.0", 20);
    f.write(
        "client/phos.toml",
        &format!("name='client'\n[deps]\ndatabase='{SOURCE}#database@1.2.0'\n"),
    );
    f.write(
        "client/__init__.phos",
        "import \"database\" as db\n\ndef number() -> Int:\n    return db:value()\n",
    );
    f.tag("client@v1.0.0");
    let original = format!(
        "name='app' # keep\n[deps] # keep\nold='{SOURCE}#database@1.0.0'\ndatabase='{SOURCE}#database@2.0.0'\n"
    );
    f.0.write("phos.toml", &original);
    f.0.write("main.phos","import \"database\" as db\nimport \"client\" as c\nimport \"old\" as old\n\ndef main():\n    print(db:value(), c:number(), old:value())\n");
    f.ok(&["mod", "get", &format!("{SOURCE}#client@1.0.0")]);
    let lock = f.read("phos.lock");
    assert!(
        lock.contains(&pin) && !lock.contains("1.9.0") && !lock.contains("database@1.0.0"),
        "{lock}"
    );
    assert!(f.read("phos.toml").contains("[deps] # keep"));
    let graph = f.ok(&["mod", "graph", "main.phos", "--json"]);
    assert!(!graph.contains("unresolved"), "{graph}");
    let graph = phos::json_mini::parse_json(&graph).unwrap();
    let current = graph_target(&graph, 0, "\"database\"");
    let old = graph_target(&graph, 0, "\"old\"");
    let client = graph_target(&graph, 0, "\"client\"");
    assert_ne!(current, old);
    assert_eq!(graph_target(&graph, client, "\"database\""), old);
    f.ok(&["check", "main.phos"]);
    f.ok(&["build", "main.phos"]);
    assert_eq!(f.ok(&["run", "main.phos"]), "20 12 12\n");
    assert_eq!(f.ok(&["run", "main.phos", "-p", "prod"]), "20 12 12\n");
    f.git(&["tag", "-f", "database@v1.2.0"]);
    fs::remove_dir_all(f.0.0.join("external-modules-v0.1")).unwrap();
    assert_eq!(f.ok(&["run", "main.phos"]), "20 12 12\n");
    assert_eq!(lock, f.read("phos.lock"));
}
#[test]
fn external_tools_and_prereleases() {
    let f = Fixture::new("pkgs-tool");
    f.db("0.5.0", 5);
    f.db("0.6.0-beta12", 6);
    f.db("0.6.0-beta.12", 7);
    f.write("tools/phos.toml",&format!("name='tools'\n[deps]\na='{SOURCE}#database@0.5.0'\nb='{SOURCE}#database@0.6.0-beta12'\nc='{SOURCE}#database@0.6.0-beta.12'\n"));
    f.write("tools/migrate.phos","import \"a\" as a\nimport \"b\" as b\nimport \"c\" as c\n\ndef!rs argument() -> Str:\n    return rs() -> Str { std::env::args().nth(1).unwrap_or_default() }\n\ndef main():\n    print(a:value(), b:value(), c:value(), argument())\n");
    f.tag("migrate@v1.0.0");
    f.0.write("phos.toml", "invalid");
    let tool = format!("{SOURCE}#migrate");
    assert_eq!(f.ok(&["run", &tool, "--", "a b;$"]), "5 6 7 a b;$\n");
    f.ok(&["mod", "install", &tool]);
    let out = Command::new(f.0.0.join("bin/migrate"))
        .arg("ok")
        .output()
        .unwrap();
    assert_eq!(out.stdout, b"5 6 7 ok\n");
    assert!(
        !f.call(&["mod", "install", &format!("{SOURCE}#database")])
            .status
            .success()
    );
    assert_eq!(f.read("phos.toml"), "invalid");
    assert!(!f.0.0.join("phos.lock").exists());
}
#[test]
fn update_uses_the_local_alias_and_preserves_comments_and_local_packages() {
    let f = Fixture::new("pkgs-update");
    f.db("1.0.0", 1);
    f.ok(&["mod", "get", &format!("{SOURCE}#database@1.0.0")]);
    let original = f
        .read("phos.toml")
        .replace("database =", "storage =")
        .replace("@1.0.0\"", "@1.0.0\" # keep");
    f.0.write("phos.toml", &original);
    let sha = f.db("1.1.0", 2);
    f.db("2.0.0-alpha", 3);
    f.ok(&["mod", "update", "storage"]);
    assert_eq!(f.read("phos.toml"), original.replace("@1.0.0", "@1.1.0"));
    let lock = f.read("phos.lock");
    assert!(lock.contains(&sha));
    f.0.write(
        "phos.toml",
        "name='app'\n[deps]\nlocal = {path='../local'}\n",
    );
    for alias in ["invalid", "local"] {
        assert!(!f.call(&["mod", "update", alias]).status.success());
    }
    assert_eq!(lock, f.read("phos.lock"));
}

#[test]
fn latest_updates_existing_dependency_and_binary() {
    let f = Fixture::new("pkgs-latest");
    f.db("1.0.0", 1);
    f.ok(&["mod", "get", &format!("{SOURCE}#database@1.0.0")]);
    let original = f.read("phos.toml").replace("@1.0.0\"", "@1.0.0\" # keep");
    f.0.write("phos.toml", &original);
    let commit = f.db("1.1.0", 2);
    f.db("2.0.0-beta.1", 3);
    let spec = format!("{SOURCE}#database@latest");
    f.ok(&["mod", "get", &spec]);
    assert_eq!(f.read("phos.toml"), original.replace("@1.0.0", "@1.1.0"));
    assert!(f.read("phos.lock").contains(&commit));
    assert!(!f.read("phos.lock").contains("@1.0.0"));
    f.ok(&["mod", "get", &spec]);
    for v in [1, 2] {
        f.write(
            "tools/migrate.phos",
            &format!("def main():\n    print({v})\n"),
        );
        f.tag(&format!("migrate@v1.0.{v}"));
        f.ok(&["mod", "install", &format!("{SOURCE}#migrate@latest")]);
        let out = Command::new(f.0.0.join("bin/migrate")).output().unwrap();
        assert_eq!(out.stdout, format!("{v}\n").as_bytes());
    }
}

#[test]
fn safe_get_and_conflicts() {
    let f = Fixture::new("pkgs-errors");
    f.db("0.5.0", 5);
    f.db("0.6.0-beta12", 6);
    f.ok(&["mod", "get", &format!("{SOURCE}#database")]);
    let manifest = f.read("phos.toml");
    assert!(manifest.contains(&format!("database = \"{SOURCE}#database@0.5.0\"")));
    let lock = f.read("phos.lock");
    f.write("phos.repo.toml", "bad = '../app'");
    f.tag("bad@v1.0.0");
    for spec in [
        "bad@1.0.0",
        "database@0.5.1",
        "missing@1.0.0",
        "database@1.0.0-01",
        "../escape",
    ] {
        assert!(
            !f.call(&["mod", "get", &format!("{SOURCE}#{spec}")])
                .status
                .success()
        );
        assert_eq!(manifest, f.read("phos.toml"));
        assert_eq!(lock, f.read("phos.lock"));
    }
}

#[test]
fn identical_sources_keep_distinct_types() {
    let f = Fixture::new("pkg-types");
    f.write("phos.repo.toml", "database = '.'\n");
    f.write("__init__.phos", "type Record all:\n    number Int\n\ndef make() -> Record:\n    return Record(number=7)\n\ndef read(item_r Record) -> Int:\n    return item_r.number\n");
    f.tag("database@v1.0.0");
    // Even the very same commit tagged with two majors has two type identities.
    f.git(&["tag", "database@v2.0.0"]);
    f.0.write(
        "phos.toml",
        &format!("name='app'\n[deps]\nold='{SOURCE}#database@1.0.0'\n"),
    );
    f.ok(&["mod", "get", &format!("{SOURCE}#database@2.0.0")]);
    let program = "import \"database\" as db\nimport \"old\" as old\n\ndef main():\n    print(db:read(db:make()), old:read(old:make()))\n";
    f.0.write("main.phos", program);
    assert_eq!(f.ok(&["run", "main.phos"]), "7 7\n");
    assert_eq!(f.ok(&["run", "main.phos", "-p", "prod"]), "7 7\n");
    assert_eq!(package_snapshots(&f.0.0.join("cache")).len(), 2);
    let graph =
        phos::json_mini::parse_json(&f.ok(&["mod", "graph", "main.phos", "--json"])).unwrap();
    let db = graph_target(&graph, 0, "\"database\"");
    let old = graph_target(&graph, 0, "\"old\"");
    assert_ne!(db, old);
    let nodes = graph.get("nodes").unwrap().as_array().unwrap();
    assert_ne!(
        nodes[db as usize].get("path").unwrap().as_str(),
        nodes[old as usize].get("path").unwrap().as_str()
    );
    let search = f.ok(&["api", "search", "--source", "deps", "--json"]);
    let hits = phos::json_mini::parse_json(&search).unwrap();
    for alias in ["\"database\":make", "\"old\":make"] {
        assert!(
            hits.as_array()
                .unwrap()
                .iter()
                .any(|hit| hit.get("name").unwrap().as_str() == Some(alias)),
            "{search}"
        );
    }
    f.0.write("main.phos", &program.replace("db:make()", "old:make()"));
    for args in [
        &["check", "main.phos"][..],
        &["build", "main.phos"],
        &["build", "main.phos", "-p", "prod"],
    ] {
        let out = f.call(args);
        assert!(
            !out.status.success() && String::from_utf8_lossy(&out.stderr).contains("Record"),
            "{args:?} {out:?}"
        );
    }
}

#[test]
fn git_local_path_packages_keep_distinct_logical_version_types() {
    let f = Fixture::new("pkg-nested-types");
    f.write("phos.repo.toml", "database = './outer'\n");
    f.write(
        "outer/phos.toml",
        "name='database'\n[deps]\ncommon={path='./shared'}\n",
    );
    f.write(
        "outer/__init__.phos",
        "from \"common\" import Record, make, read\n",
    );
    f.write("outer/shared/phos.toml", "name='shared'\n");
    f.write("outer/shared/__init__.phos", "type Record all:\n    number Int\n\ndef make() -> Record:\n    return Record(number=7)\n\ndef read(item_r Record) -> Int:\n    return item_r.number\n");
    f.tag("database@v1.0.0");
    f.git(&["tag", "database@v2.0.0"]);
    f.0.write(
        "phos.toml",
        &format!("name='app'\n[deps]\nold='{SOURCE}#database@1.0.0'\n"),
    );
    f.ok(&["mod", "get", &format!("{SOURCE}#database@2.0.0")]);
    let program = "import \"database\" as db\nimport \"old\" as old\n\ndef main():\n    print(db:read(db:make()), old:read(old:make()))\n";
    f.0.write("main.phos", program);
    for profile in ["dev", "prod"] {
        assert_eq!(f.ok(&["run", "main.phos", "-p", profile]), "7 7\n");
    }
    assert_eq!(package_snapshots(&f.0.0.join("cache")).len(), 2);
    let graph =
        phos::json_mini::parse_json(&f.ok(&["mod", "graph", "main.phos", "--json"])).unwrap();
    let db = graph_target(&graph, 0, "\"database\"");
    let old = graph_target(&graph, 0, "\"old\"");
    assert_ne!(db, old);
    let db_child = graph_target(&graph, db, "\"common\"");
    let old_child = graph_target(&graph, old, "\"common\"");
    assert_ne!(db_child, old_child);
    let nodes = graph.get("nodes").unwrap().as_array().unwrap();
    assert_ne!(
        nodes[db_child as usize].get("path").unwrap().as_str(),
        nodes[old_child as usize].get("path").unwrap().as_str()
    );
    f.0.write("main.phos", &program.replace("db:make()", "old:make()"));
    for args in [
        &["check", "main.phos"][..],
        &["build", "main.phos", "-p", "dev"],
        &["build", "main.phos", "-p", "prod"],
    ] {
        let out = f.call(args);
        assert!(
            !out.status.success() && String::from_utf8_lossy(&out.stderr).contains("Record"),
            "{args:?} {out:?}"
        );
    }
}

#[test]
fn two_packages_store_only_their_own_sources_and_keep_offline_pins() {
    let f = Fixture::new("pkg-shared-snapshot");
    f.write("client/phos.toml", "name='client'\n");
    f.write(
        "client/__init__.phos",
        "def value() -> Int:\n    return 40\n",
    );
    let first = f.db("1.0.0", 2);
    f.git(&["tag", "client@v1.0.0"]);
    f.ok(&["mod", "get", &format!("{SOURCE}#database@1.0.0")]);
    f.ok(&["mod", "get", &format!("{SOURCE}#client@1.0.0")]);
    f.0.write("main.phos", "import \"database\" as db\nimport \"client\" as client\n\ndef main():\n    print(db:value(), client:value())\n");
    let cache = f.0.0.join("cache");
    let snapshots = package_snapshots(&cache);
    assert_eq!(snapshots.len(), 2, "{snapshots:?}");
    let base = f.0.0.join("external-modules-v0.1").join(SOURCE);
    let db = base.join("database@v1.0.0").join(&first);
    let client = base.join("client@v1.0.0").join(&first);
    assert!(db.join("package/__init__.phos").is_file());
    assert!(!db.join("package/client").exists());
    assert!(client.join("package/__init__.phos").is_file());
    assert!(!client.join("package/libs").exists());
    for path in [db, client] {
        assert!(path.join("lease").is_file());
        let meta = fs::read_to_string(path.join("meta.toml")).unwrap();
        assert!(meta.contains("last_used = ") && meta.contains("size_bytes = "));
    }
    assert!(!cache.join("packages").join(SOURCE).exists());
    assert_eq!(f.read("phos.lock").matches(&first).count(), 2);
    assert_eq!(f.ok(&["run", "main.phos"]), "2 40\n");
    assert_eq!(f.ok(&["run", "main.phos", "-p", "prod"]), "2 40\n");
    f.write(
        "client/__init__.phos",
        "def value() -> Int:\n    return 41\n",
    );
    let second = f.tag("client@v2.0.0");
    f.ok(&["mod", "get", &format!("{SOURCE}#client@2.0.0")]);
    assert_ne!(first, second);
    assert_eq!(package_snapshots(&cache).len(), 3);
    let lock = f.read("phos.lock");
    assert!(lock.contains(&first) && lock.contains(&second));
    fs::remove_dir_all(f.0.0.join("repo")).unwrap();
    f.ok(&["cache", "clean", "--all"]);
    assert_eq!(package_snapshots(&cache).len(), 3);
    assert_eq!(f.ok(&["run", "main.phos"]), "2 41\n");
    assert_eq!(f.ok(&["run", "main.phos", "-p", "prod"]), "2 41\n");
    assert_eq!(f.read("phos.lock"), lock);
}

#[test]
fn package_store_preserves_git_root_relative_entry() {
    let f = Fixture::new("pkg-shared-root-entry");
    f.write(
        "phos.repo.toml",
        "tool='./tool/main.phos'\nhelper='./helper'\nback='./tool'\n",
    );
    f.write(
        "tool/phos.toml",
        &format!("name='tool'\n[deps]\nhelper='{SOURCE}#helper@1.0.0'\n"),
    );
    f.write(
        "tool/main.phos",
        "import \"helper\" as h\n\ndef main():\n    print(h:value())\n",
    );
    f.write("tool/__init__.phos", "def value() -> Int:\n    return 7\n");
    f.write(
        "helper/phos.toml",
        "name='helper'\n[deps]\nback='current'\n",
    );
    f.write("helper/__init__.phos", "from \"back\" import value\n");
    f.tag("tool@v1.0.0");
    f.git(&["tag", "helper@v1.0.0"]);
    let spec = format!("{SOURCE}#tool@1.0.0");
    for profile in ["dev", "prod"] {
        assert_eq!(f.ok(&["run", &spec, "-p", profile]), "7\n");
    }
}

#[test]
fn package_store_search_keeps_nested_dependency_routes() {
    let f = Fixture::new("pkg-shared-search-nested");
    f.write("phos.repo.toml", "umbrella='.'\ndatabase='./libs/db'\n");
    f.write("__init__.phos", "def root() -> Int:\n    return 0\n");
    f.db("1.0.0", 7);
    f.git(&["tag", "umbrella@v1.0.0"]);
    f.ok(&["mod", "get", &format!("{SOURCE}#umbrella@1.0.0")]);
    f.ok(&["mod", "get", &format!("{SOURCE}#database@1.0.0")]);
    let text = f.ok(&["api", "search", "--source", "deps", "--json"]);
    let hits = phos::json_mini::parse_json(&text).unwrap();
    for name in ["\"umbrella\":libs:db:value", "\"database\":value"] {
        assert!(
            hits.as_array()
                .unwrap()
                .iter()
                .any(|hit| hit.get("name").unwrap().as_str() == Some(name)),
            "{text}"
        );
    }
}

#[test]
fn legacy_package_snapshot_remains_a_read_only_offline_fallback() {
    let f = Fixture::new("pkg-legacy-snapshot");
    let sha = f.db("1.0.0", 7);
    f.ok(&["mod", "get", &format!("{SOURCE}#database@1.0.0")]);
    f.0.write(
        "main.phos",
        "import \"database\" as db\n\ndef main():\n    print(db:value())\n",
    );
    let cache = f.0.0.join("cache");
    let snapshots = package_snapshots(&cache);
    assert_eq!(snapshots.len(), 1);
    let old = cache
        .join("packages")
        .join(SOURCE)
        .join("database@v1.0.0")
        .join(&sha);
    fs::create_dir_all(old.parent().unwrap()).unwrap();
    fs::create_dir_all(old.join("libs")).unwrap();
    fs::copy(f.0.0.join("repo/phos.repo.toml"), old.join("phos.mod.toml")).unwrap();
    fs::rename(snapshots[0].join("package"), old.join("libs/db")).unwrap();
    fs::remove_file(old.join("libs/db/phos.repo.toml")).unwrap();
    fs::remove_dir_all(&snapshots[0]).unwrap();
    let lock = f.read("phos.lock");
    let source = fs::read(old.join("libs/db/__init__.phos")).unwrap();
    fs::remove_dir_all(f.0.0.join("repo")).unwrap();
    assert_eq!(f.ok(&["run", "main.phos"]), "7\n");
    assert_eq!(f.ok(&["run", "main.phos", "-p", "prod"]), "7\n");
    assert!(
        !f.ok(&["mod", "graph", "main.phos", "--json"])
            .contains("unresolved")
    );
    assert!(
        f.ok(&["api", "search", "--source", "deps", "--json"])
            .contains("value")
    );
    assert_eq!(fs::read(old.join("libs/db/__init__.phos")).unwrap(), source);
    assert_eq!(f.read("phos.lock"), lock);
    assert!(package_snapshots(&cache).is_empty());
}

#[test]
fn independent_projects_publish_separate_packages() {
    let f = Fixture::new("pkg-shared-concurrent");
    f.write("client/phos.toml", "name='client'\n");
    f.write(
        "client/__init__.phos",
        "def value() -> Int:\n    return 40\n",
    );
    let sha = f.db("1.0.0", 2);
    f.git(&["tag", "client@v1.0.0"]);
    for (name, spec) in [("a", "database"), ("b", "client")] {
        f.0.write(&format!("{name}/phos.toml"), &format!("name='{name}'\n"));
        f.0.write(
            &format!("{name}/main.phos"),
            &format!("import \"{spec}\" as dep\n\ndef main():\n    print(dep:value())\n"),
        );
    }
    let a = f.0.0.join("a");
    let b = f.0.0.join("b");
    std::thread::scope(|scope| {
        let first =
            scope.spawn(|| f.call_at(&a, &["mod", "get", &format!("{SOURCE}#database@1.0.0")]));
        let second =
            scope.spawn(|| f.call_at(&b, &["mod", "get", &format!("{SOURCE}#client@1.0.0")]));
        for out in [first.join().unwrap(), second.join().unwrap()] {
            assert!(out.status.success(), "{out:?}");
        }
    });
    let snapshots = package_snapshots(&f.0.0.join("cache"));
    assert_eq!(snapshots.len(), 2);
    assert_eq!(
        fs::read_dir(snapshots[0].parent().unwrap())
            .unwrap()
            .filter(|entry| entry.as_ref().unwrap().file_type().unwrap().is_dir())
            .count(),
        1
    );
    fs::remove_dir_all(f.0.0.join("repo")).unwrap();
    for (path, expected) in [(a, b"2\n".as_slice()), (b, b"40\n".as_slice())] {
        let out = f.call_at(&path, &["run", "main.phos"]);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(out.stdout, expected);
        assert!(
            fs::read_to_string(path.join("phos.lock"))
                .unwrap()
                .contains(&sha)
        );
    }
}

#[test]
fn path_dependency_and_transitive_pin_conflict() {
    let f = Fixture::new("pkg-path");
    f.db("0.3.0", 3);
    f.db("0.3.1", 4);
    f.0.write(
        "phos.toml",
        "name='app'\n[deps]\nlocal = {path='./local'}\n",
    );
    f.0.write(
        "local/phos.toml",
        &format!("name='local'\n[deps]\ndb='{SOURCE}#database@0.3.0'\n"),
    );
    f.0.write("local/__init__.phos", "from \"db\" import value\n");
    f.0.write(
        "main.phos",
        "import \"local\" as lib\n\ndef main():\n    print(lib:value())\n",
    );
    f.ok(&["mod", "get", &format!("{SOURCE}#database@0.3.0")]);
    assert_eq!(f.ok(&["run", "main.phos"]), "3\n");
    let manifest = f.read("phos.toml");
    let lock = format!("# behalten\n{}", f.read("phos.lock"));
    f.0.write("phos.lock", &lock);
    f.write(
        "client/phos.toml",
        &format!("name='client'\n[deps]\ndb='{SOURCE}#database@0.3.1'\n"),
    );
    f.write("client/__init__.phos", "import \"db\" as db\n");
    f.tag("client@v1.0.0");
    let out = f.call(&["mod", "get", &format!("{SOURCE}#client@1.0.0")]);
    assert!(
        !out.status.success() && String::from_utf8_lossy(&out.stderr).contains("Pin"),
        "{out:?}"
    );
    assert_eq!(f.read("phos.toml"), manifest);
    assert_eq!(f.read("phos.lock"), lock);
}

#[test]
fn reject_missing_index_and_symlink_without_writes() {
    let f = Fixture::new("pkg-index");
    fs::remove_file(f.0.0.join("repo/phos.repo.toml")).unwrap();
    f.db("1.0.0", 1);
    f.write("phos.repo.toml", "database = 'link'\n");
    #[cfg(unix)]
    std::os::unix::fs::symlink("libs/db", f.0.0.join("repo/link")).unwrap();
    f.tag("database@v2.0.0");
    for version in ["1.0.0", "2.0.0"] {
        assert!(
            !f.call(&["mod", "get", &format!("{SOURCE}#database@{version}")])
                .status
                .success()
        );
        assert_eq!(f.read("phos.toml"), "name = \"meinproj\"\n");
        assert!(!f.0.0.join("phos.lock").exists());
    }
}

#[test]
fn logical_source_survives_transport_rewrite_without_checkout_filters() {
    let f = Fixture::new("pkg-domain");
    // A Git checkout with the fixture's required, undefined smudge filter fails.
    f.write(".gitattributes", "*.phos filter=unavailable\n");
    let sha = f.db("0.0.1", 1);
    f.db("0.0.2", 2);
    f.0.write("phos.toml",&format!("name='app'\n[deps]\nfirst='{SOURCE}#database@0.0.1'\nother='vanity.invalid#database@0.0.2'\n"));
    f.ok(&["mod", "get", "vanity.invalid#database@0.0.1"]);
    let lock = f.read("phos.lock");
    assert_eq!(lock.matches(&sha).count(), 2, "{lock}");
    assert!(lock.contains("vanity.invalid#database@0.0.1") && lock.contains(SOURCE));
    let snapshots = package_snapshots(&f.0.0.join("cache"));
    assert_eq!(snapshots.len(), 3);
    assert_eq!(
        snapshots
            .iter()
            .filter(|path| path.file_name().unwrap() == sha.as_str())
            .count(),
        2
    );
    f.0.write("main.phos","import \"database\" as db\nimport \"first\" as first\nimport \"other\" as other\n\ndef main():\n    print(db:value(), first:value(), other:value())\n");
    assert_eq!(f.ok(&["run", "main.phos"]), "1 1 2\n");
    assert!(f.ok(&["build", "main.phos"]).contains("4 gecacht"));
}

#[test]
fn vendor_offline_transitive_clean_ci_and_tamper_detection() {
    let f = Fixture::new("vendor-ci");
    let sha = f.db("1.0.0", 42);
    f.write(
        "client/phos.toml",
        &format!("name='client'\n[deps]\ndatabase='{SOURCE}#database@1.0.0'\n"),
    );
    f.write(
        "client/__init__.phos",
        "import \"database\" as db\ndef answer() -> Int:\n    return db:value()\n",
    );
    f.tag("client@v1.0.0");
    f.ok(&["mod", "get", &format!("{SOURCE}#client@1.0.0")]);
    f.0.write(
        "main.phos",
        "import \"client\" as client\ndef main():\n    print(client:answer())\n",
    );
    f.0.write("vendor/other", "keep");
    let lock = f.read("phos.lock");
    let dir = &f.0.0;
    fs::remove_dir_all(dir.join("external-modules-v0.1")).unwrap();
    f.ok(&["mod", "vendor"]);
    fs::remove_dir_all(dir.join("repo")).unwrap();
    f.ok(&["mod", "vendor"]);
    fs::remove_dir_all(dir.join("external-modules-v0.1")).unwrap();
    assert!(
        !f.ok(&["mod", "graph", "main.phos", "--json"])
            .contains("unresolved")
    );
    f.ok(&["check", "main.phos"]);
    f.ok(&["build", "main.phos", "-p", "prod"]);
    assert_eq!(f.ok(&["run", "main.phos"]), "42\n");
    assert_eq!(lock, f.read("phos.lock"));
    assert_eq!(f.read("vendor/other"), "keep");
    let path = format!("vendor/phos/{SOURCE}/database@v1.0.0/{sha}/source/__init__.phos");
    f.0.write(&path, "def value() -> Int:\n    return 17\n");
    let err = f.call(&["check", "main.phos"]);
    assert!(
        !err.status.success()
            && String::from_utf8_lossy(&err.stderr).contains("Veränderte Quellen"),
        "{err:?}"
    );
}

#[test]
fn ranked_or_timed_test_resolves_locked_git_package_from_cold_cache() {
    let f = Fixture::new("pkg-cold-test-observer");
    f.db("1.0.0", 10);
    f.ok(&["mod", "get", &format!("{SOURCE}#database@1.0.0")]);
    f.0.write(
        "main.phos",
        "import \"database\" as db\ntest \"works\":\n    assert db:value() == 10\n",
    );
    let lock = f.read("phos.lock");
    for extra in [&[][..], &["--slowest", "3"], &["--timeout", "5000"]] {
        if f.0.0.join("cache").exists() {
            fs::remove_dir_all(f.0.0.join("cache")).unwrap();
        }
        fs::remove_dir_all(f.0.0.join("external-modules-v0.1")).unwrap();
        let mut args = vec!["test", "main.phos"];
        args.extend_from_slice(extra);
        let out = f.call(&args);
        assert!(out.status.success(), "{args:?}: {out:?}");
        assert!(
            String::from_utf8_lossy(&out.stdout).contains("1 Tests, 0 fehlgeschlagen"),
            "{out:?}"
        );
        assert_eq!(lock, f.read("phos.lock"));
    }
    fs::remove_dir_all(f.0.0.join("cache")).unwrap();
    fs::remove_dir_all(f.0.0.join("external-modules-v0.1")).unwrap();
    let out = f.call(&["test", "--list", "main.phos"]);
    assert!(!out.status.success(), "{out:?}");
    assert!(out.stdout.is_empty(), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("Paket nicht im Cache"),
        "{out:?}"
    );
    assert!(!f.0.0.join("cache").exists());
    assert_eq!(lock, f.read("phos.lock"));
}

#[test]
fn local_get_uses_manifest_name_and_relative_path_without_a_lock() {
    let p = Project::new("pkgs-local-get");
    p.write("modules/number lib/phos.toml", "name='numbers'\n");
    p.write(
        "modules/number lib/__init__.phos",
        "from .helpers import value\n",
    );
    p.write(
        "modules/number lib/helpers.phos",
        "def value() -> Int:\n    return 17\n",
    );
    p.write(
        "main.phos",
        "import \"numbers\"\ndef main():\n    print(numbers:value())\n",
    );
    for _ in 0..2 {
        let out = p.invoke("mod get", &["./modules/number lib"]);
        assert!(out.status.success(), "{out:?}");
    }
    let manifest = fs::read_to_string(p.0.join("phos.toml")).unwrap();
    assert_eq!(
        manifest
            .matches("numbers = { path = \"modules/number lib\" }")
            .count(),
        1
    );
    assert!(!p.0.join("phos.lock").exists());
    assert_eq!(p.invoke("run", &["main.phos"]).stdout, b"17\n");
    let out = p.invoke("api docs", &[r#""numbers":value"#]);
    assert!(
        out.status.success() && String::from_utf8_lossy(&out.stdout).contains("def value"),
        "{out:?}"
    );
    let out = p.invoke("check", &["modules/number lib/__init__.phos"]);
    assert!(out.status.success(), "{out:?}");
    assert!(!p.invoke("mod get", &["./does-not-exist"]).status.success());
    assert_eq!(fs::read_to_string(p.0.join("phos.toml")).unwrap(), manifest);
}

#[test]
fn concurrent_gets_publish_one_complete_package_and_refresh_usage() {
    let f = Fixture::new("pkg-publish");
    let sha = f.db("1.0.0", 7);
    let spec = format!("{SOURCE}#database@1.0.0");
    let args = ["mod", "get", &spec];
    f.0.write("second/phos.toml", "name='second'\n");
    std::thread::scope(|scope| {
        let first = scope.spawn(|| f.call(&args));
        let second = f.call_at(&f.0.0.join("second"), &args);
        for output in [first.join().unwrap(), second] {
            assert!(output.status.success(), "{output:?}");
        }
    });
    let cache = f.0.0.join("cache");
    let entries = package_snapshots(&cache);
    assert_eq!(entries.len(), 1);
    let dir = &entries[0];
    assert!(dir.ends_with(&sha));
    assert!(dir.join("package/phos.toml").is_file());
    assert!(dir.join("package/__init__.phos").is_file());
    let meta = dir.join("meta.toml");
    let old = format!("source = \"{spec}\"\ncreated_at = 1\nlast_used = 1\nsize_bytes = 100\n");
    fs::write(&meta, &old).unwrap();
    fs::remove_dir_all(f.0.0.join("repo")).unwrap();
    f.0.write(
        "main.phos",
        "import \"database\" as db\n\ndef main():\n    print(db:value())\n",
    );
    f.ok(&["mod", "get", &spec]);
    assert_ne!(fs::read_to_string(meta).unwrap(), old);
    assert_eq!(f.ok(&["run", "main.phos"]), "7\n");
}

#[test]
fn automatic_gc_removes_only_expired_unprotected_sources() {
    let f = Fixture::new("pkg-automatic-gc");
    let mut entries = Vec::new();
    for major in 1..=3 {
        let version = format!("{major}.0.0");
        let sha = f.db(&version, major);
        let spec = format!("{SOURCE}#database@{version}");
        f.ok(&["mod", "get", &spec]);
        let dir = f.0.0.join(format!(
            "external-modules-v0.1/{SOURCE}/database@v{version}/{sha}"
        ));
        if major < 3 {
            fs::write(
                dir.join("meta.toml"),
                format!("source = \"{spec}\"\ncreated_at = 1\nlast_used = 1\nsize_bytes = 100\n"),
            )
            .unwrap();
        }
        if major == 2 {
            fs::write(dir.join("keep"), "").unwrap();
        }
        entries.push(dir);
    }
    f.0.write(
        "main.phos",
        "import \"database\" as db\n\ndef main():\n    print(db:value())\n",
    );
    f.ok(&["check", "main.phos"]);
    assert!(!entries[0].exists());
    assert!(entries[1].join("package/__init__.phos").exists());
    assert!(entries[2].join("package/__init__.phos").exists());
}

#[test]
fn current_uses_only_registered_local_members_and_working_tree() {
    let f = Fixture::new("pkg-current-local");
    f.write(
        "phos.repo.toml",
        "client='./client'\ndatabase='./libs/db'\n",
    );
    f.write(
        "client/phos.toml",
        "name='client'\n[deps]\ndatabase='current'\n",
    );
    f.write(
        "client/main.phos",
        "import \"database\" as db\n\ndef main():\n    print(db:value())\n",
    );
    f.db("1.0.0", 1);
    let root = f.0.0.join("repo/client");
    f.write(
        "libs/db/__init__.phos",
        "def value() -> Int:\n    return 17\n",
    );
    let run = f.call_at(&root, &["run", "main.phos"]);
    assert!(run.status.success(), "{run:?}");
    assert_eq!(run.stdout, b"17\n");
    for args in [
        &["mod", "graph", "main.phos", "--json"][..],
        &["api", "search", "--source", "deps", "--json"],
    ] {
        let out = f.call_at(&root, args);
        assert!(out.status.success(), "{out:?}");
        let text = String::from_utf8(out.stdout).unwrap();
        assert!(
            !text.contains("unresolved") && text.contains("database"),
            "{text}"
        );
    }
    assert!(!root.join("phos.lock").exists());
    f.write("phos.repo.toml", "database='./libs/db'\n");
    assert!(!f.call_at(&root, &["check", "main.phos"]).status.success());
    f.write(
        "phos.repo.toml",
        "client='./client'\ndatabase='./libs/db'\n",
    );
    fs::create_dir(f.0.0.join("repo/libs/db/.git")).unwrap();
    assert!(!f.call_at(&root, &["check", "main.phos"]).status.success());
}

#[test]
fn current_fetches_each_package_at_parent_commit_and_vendors_offline() {
    let f = Fixture::new("pkg-current-remote");
    f.write(
        "phos.repo.toml",
        "client='./client'\ndatabase='./libs/db'\nunused='./other'\n",
    );
    f.write(
        "client/phos.toml",
        "name='client'\n[deps]\ndatabase='current'\n",
    );
    f.write("client/__init__.phos", "from \"database\" import value\n");
    f.write(
        "other/__init__.phos",
        "def unused() -> Int:\n    return 123456\n",
    );
    let sha = f.db("1.0.0", 8);
    f.git(&["tag", "client@v1.0.0"]);
    let unused = f.git(&["rev-parse", "HEAD:other/__init__.phos"]);
    let selected = f.git(&["rev-parse", "HEAD:client/__init__.phos"]);
    f.db("2.0.0", 42);
    f.ok(&["mod", "get", &format!("https://{SOURCE}#client@latest")]);
    let trace = f.read("git-packets");
    assert!(
        trace.contains("filter blob:none")
            && trace.contains(&format!("want {selected}"))
            && !trace.contains(&format!("want {unused}"))
    );
    let lock = f.read("phos.lock");
    assert!(
        lock.contains(&format!("\"{SOURCE}#database@current\" = \"{sha}\"")),
        "{lock}"
    );
    assert!(f.read("phos.toml").contains("#client@1.0.0"));
    let store = f.0.0.join("external-modules-v0.1").join(SOURCE);
    assert!(
        store
            .join("database@current")
            .join(&sha)
            .join("package/__init__.phos")
            .is_file()
    );
    assert!(
        !store
            .join("client@v1.0.0")
            .join(&sha)
            .join("package/libs")
            .exists()
    );
    f.0.write(
        "main.phos",
        "import \"client\" as c\n\ndef main():\n    print(c:value())\n",
    );
    f.0.write(
        "phos.lock",
        &lock.replace(
            &format!("@current\" = \"{sha}"),
            &format!("@current\" = \"{}", "a".repeat(40)),
        ),
    );
    assert!(!f.call(&["check", "main.phos"]).status.success());
    f.0.write("phos.lock", &lock);
    fs::remove_dir_all(f.0.0.join("repo")).unwrap();
    f.ok(&["mod", "vendor"]);
    fs::remove_dir_all(store).unwrap();
    assert_eq!(f.ok(&["run", "main.phos"]), "8\n");
}

#[test]
fn only_cli_resolves_latest_and_explicit_commits_are_exact() {
    let f = Fixture::new("pkg-explicit-commit");
    let sha = f.db("1.0.0", 11);
    f.db("2.0.0", 22);
    let spec = format!("{SOURCE}#database@{sha}");
    f.ok(&["mod", "get", &spec]);
    assert!(
        f.read("phos.lock")
            .contains(&format!("\"{spec}\" = \"{sha}\""))
    );
    f.0.write(
        "main.phos",
        "import \"database\" as db\n\ndef main():\n    print(db:value())\n",
    );
    assert_eq!(f.ok(&["run", "main.phos"]), "11\n");
    for suffix in ["@current", "@latest", "", "@1234567"] {
        f.0.write(
            "phos.toml",
            &format!("name='app'\n[deps]\ndatabase='{SOURCE}#database{suffix}'\n"),
        );
        assert!(
            !f.call(&["check", "main.phos"]).status.success(),
            "{suffix}"
        );
    }
}

#[test]
fn current_keeps_two_parent_commits_separate() {
    let f = Fixture::new("pkg-current-two-pins");
    f.write(
        "client/phos.toml",
        "name='client'\n[deps]\ndatabase='current'\n",
    );
    f.write("client/__init__.phos", "from \"database\" import value\n");
    let one = f.db("1.0.0", 1);
    f.git(&["tag", "client@v1.0.0"]);
    let two = f.db("2.0.0", 2);
    f.git(&["tag", "client@v2.0.0"]);
    f.0.write(
        "phos.toml",
        &format!("name='app'\n[deps]\nold='{SOURCE}#client@1.0.0'\n"),
    );
    f.ok(&["mod", "get", &format!("{SOURCE}#client@2.0.0")]);
    let lock = f.read("phos.lock");
    let pins = lock
        .lines()
        .find(|line| line.contains("#database@current"))
        .unwrap();
    assert!(pins.contains(&one) && pins.contains(&two));
    f.0.write("main.phos","import \"client\" as new\nimport \"old\" as old\n\ndef main():\n    print(old:value(), new:value())\n");
    fs::remove_dir_all(f.0.0.join("repo")).unwrap();
    assert_eq!(f.ok(&["run", "main.phos"]), "1 2\n");
}

#[test]
fn cli_current_resolves_default_branch_once_and_pins_grandchildren() {
    let f = Fixture::new("pkg-cli-current");
    f.write(
        "phos.repo.toml",
        "tool='./tool/main.phos'\nclient='./client'\ndatabase='./libs/db'\n",
    );
    f.write("tool/phos.toml", "name='tool'\n[deps]\nclient='current'\n");
    f.write(
        "tool/main.phos",
        "import \"client\" as c\n\ndef main():\n    print(c:value())\n",
    );
    f.write(
        "client/phos.toml",
        "name='client'\n[deps]\ndatabase='current'\n",
    );
    f.write("client/__init__.phos", "from \"database\" import value\n");
    f.db("1.0.0", 7);
    f.git(&["tag", "tool@v1.0.0"]);
    f.git(&["checkout", "-qb", "custom-default"]);
    f.write(
        "libs/db/__init__.phos",
        "def value() -> Int:\n    return 17\n",
    );
    let sha = f.tag("unrelated");
    let spec = format!("https://{SOURCE}#tool@current");
    assert_eq!(
        f.ok(&["mod", "get", &spec]),
        format!("{SOURCE}#tool@{sha}\n")
    );
    assert!(f.read("phos.toml").contains(&format!("#tool@{sha}")));
    let lock = f.read("phos.lock");
    for name in ["client", "database"] {
        assert!(
            lock.contains(&format!("\"{SOURCE}#{name}@current\" = \"{sha}\"")),
            "{lock}"
        );
        assert!(
            f.0.0
                .join(format!(
                    "external-modules-v0.1/{SOURCE}/{name}@current/{sha}/package/__init__.phos"
                ))
                .is_file()
        );
    }
    assert_eq!(f.ok(&["run", &spec]), "17\n");
    f.write(
        "libs/db/__init__.phos",
        "def value() -> Int:\n    return 23\n",
    );
    let next = f.tag("next");
    f.ok(&["mod", "install", &spec]);
    let installed = Command::new(f.0.0.join("bin/tool")).output().unwrap();
    assert_eq!(installed.stdout, b"23\n");
    assert_eq!(f.read("phos.lock"), lock);
    fs::remove_dir_all(f.0.0.join("external-modules-v0.1")).unwrap();
    f.ok(&["mod", "vendor"]);
    assert_eq!(f.read("phos.lock"), lock);
    assert_eq!(
        fs::read_to_string(f.0.0.join(format!(
            "vendor/phos/{SOURCE}/database@current/{sha}/source/__init__.phos"
        )))
        .unwrap(),
        "def value() -> Int:\n    return 17\n"
    );
    f.ok(&["mod", "get", &spec]);
    let updated = f.read("phos.lock");
    assert!(!updated.contains(&sha), "{updated}");
    assert!(updated.contains(&format!("#database@current\" = \"{next}\"")));
}

#[test]
fn local_current_cli_uses_working_tree_without_git_or_lockfile() {
    let f = Fixture::new("pkg-cli-workspace");
    f.write(
        "phos.repo.toml",
        "client='./client'\ndatabase='./libs/db'\n",
    );
    f.write("client/phos.toml", "name='client'\n");
    f.write(
        "client/main.phos",
        "import \"database\" as db\n\ndef main():\n    print(db:value())\n",
    );
    f.db("1.0.0", 1);
    let root = f.0.0.join("repo");
    let client = root.join("client");
    for _ in 0..2 {
        let out = f.call_at(&client, &["mod", "get", "database@current"]);
        assert!(out.status.success(), "{out:?}");
    }
    assert_eq!(
        f.read("repo/client/phos.toml")
            .matches("database = \"current\"")
            .count(),
        1
    );
    f.write(
        "libs/db/__init__.phos",
        "def value() -> Int:\n    return 35\n",
    );
    let out = f.call_at(&root, &["run", "client@current"]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, b"35\n");
    let out = f.call_at(&root, &["mod", "install", "client@current"]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        Command::new(f.0.0.join("bin/client"))
            .output()
            .unwrap()
            .stdout,
        b"35\n"
    );
    assert!(!client.join("phos.lock").exists());
    assert!(!f.0.0.join("external-modules-v0.1").exists());
    f.write("client/phos.repo.toml", "client='.'\n");
    assert!(
        !f.call_at(&client, &["run", "client@current"])
            .status
            .success()
    );
}

#[test]
fn pinned_legacy_index_is_readable_from_cold_store() {
    let f = Fixture::new("pkg-cold-legacy");
    let root = f.0.0.join("repo");
    fs::rename(root.join("phos.repo.toml"), root.join("phos.mod.toml")).unwrap();
    let sha = f.db("1.0.0", 9);
    f.0.write(
        "phos.toml",
        &format!("name='app'\n[deps]\ndatabase='{SOURCE}#database@1.0.0'\n"),
    );
    f.0.write(
        "phos.lock",
        &format!("\"{SOURCE}#database@1.0.0\" = \"{sha}\"\n"),
    );
    f.0.write(
        "main.phos",
        "import \"database\" as db\n\ndef main():\n    print(db:value())\n",
    );
    assert_eq!(f.ok(&["run", "main.phos"]), "9\n");
}

#[test]
fn repository_directory_program_uses_main_without_exporting_it_as_a_library() {
    let f = Fixture::new("pkg-dir-program");
    f.write("phos.repo.toml", "tool='./tool'\n");
    f.write("tool/phos.toml", "name='tool'\n");
    f.write("tool/main.phos", "def main():\n    print(37)\n");
    f.tag("tool@v1.0.0");
    let spec = format!("{SOURCE}#tool@current");
    assert_eq!(f.ok(&["run", &spec]), "37\n");
    f.ok(&["mod", "install", &spec]);
    assert_eq!(
        Command::new(f.0.0.join("bin/tool"))
            .output()
            .unwrap()
            .stdout,
        b"37\n"
    );
    assert!(!f.call(&["mod", "get", &spec]).status.success());
    f.write("tool/__init__.phos", "def value() -> Int:\n    return 42\n");
    f.tag("tool@v1.1.0");
    f.ok(&["mod", "get", &spec]);
    f.0.write(
        "main.phos",
        "import \"tool\" as tool\n\ndef main():\n    print(tool:value())\n",
    );
    assert_eq!(f.ok(&["run", "main.phos"]), "42\n");
    assert_eq!(f.ok(&["run", &spec]), "37\n");
}

#[test]
fn existing_workspace_snapshot_is_still_available_offline() {
    let f = Fixture::new("pkg-previous-index");
    let sha = f.db("1.0.0", 23);
    f.ok(&["mod", "get", &format!("{SOURCE}#database@1.0.0")]);
    let dir = f.0.0.join(format!(
        "external-modules-v0.1/{SOURCE}/database@v1.0.0/{sha}/package"
    ));
    fs::rename(dir.join("phos.repo.toml"), dir.join("phos.workspace.toml")).unwrap();
    fs::remove_dir_all(f.0.0.join("repo")).unwrap();
    f.0.write(
        "main.phos",
        "import \"database\" as db\n\ndef main():\n    print(db:value())\n",
    );
    assert_eq!(f.ok(&["run", "main.phos"]), "23\n");
}

#[test]
fn legacy_sibling_paths_use_the_pinned_commit_in_a_cold_store() {
    let f = Fixture::new("pkg-legacy-siblings");
    fs::remove_file(f.0.0.join("repo/phos.repo.toml")).unwrap();
    f.write("phos.mod.toml", "a='./a'\nb='./b'\nc='./c'\n");
    for (name, child) in [("a", "b"), ("b", "c")] {
        f.write(
            &format!("{name}/phos.toml"),
            &format!("name='{name}'\n[deps]\nchild={{path='../{child}'}}\n"),
        );
        f.write(
            &format!("{name}/__init__.phos"),
            "from \"child\" import value\n",
        );
    }
    f.write("c/phos.toml", "name='c'\n");
    f.write("c/__init__.phos", "def value() -> Int:\n    return 32\n");
    let sha = f.tag("a@v1.0.0");
    f.0.write(
        "phos.toml",
        &format!("name='app'\n[deps]\na='{SOURCE}#a@1.0.0'\n"),
    );
    let lock = format!("\"{SOURCE}#a@1.0.0\" = \"{sha}\"\n");
    f.0.write("phos.lock", &lock);
    f.0.write(
        "main.phos",
        "import \"a\" as lib\n\ndef main():\n    print(lib:value())\n",
    );
    assert_eq!(f.ok(&["run", "main.phos"]), "32\n");
    assert_eq!(f.read("phos.lock"), lock);
    assert_eq!(package_snapshots(&f.0.0.join("cache")).len(), 3);
    f.ok(&["mod", "vendor"]);
    fs::remove_dir_all(f.0.0.join("repo")).unwrap();
    fs::remove_dir_all(f.0.0.join("external-modules-v0.1")).unwrap();
    assert_eq!(f.ok(&["run", "main.phos"]), "32\n");
}

#[test]
fn offline_graph_preserves_current_members_when_another_pin_is_missing() {
    let f = Fixture::new("pkg-graph-current-partial");
    f.write("phos.repo.toml", "app='./app'\none='./one'\ntwo='./two'\n");
    for name in ["one", "two"] {
        f.write(&format!("{name}/phos.toml"), &format!("name='{name}'\n"));
        f.write(
            &format!("{name}/__init__.phos"),
            "def value() -> Int:\n    return 1\n",
        );
    }
    f.write(
        "app/phos.toml",
        &format!(
            "name='app'\n[deps]\none='current'\ntwo='current'\nmissing='{SOURCE}#missing@1.0.0'\n"
        ),
    );
    f.write(
        "app/main.phos",
        "import \"one\"\nimport \"two\"\n\ndef main():\n    print(1)\n",
    );
    let out = f.call_at(
        &f.0.0.join("repo/app"),
        &["mod", "graph", "main.phos", "--json"],
    );
    assert!(out.status.success(), "{out:?}");
    let graph = phos::json_mini::parse_json(std::str::from_utf8(&out.stdout).unwrap()).unwrap();
    assert_ne!(
        graph_target(&graph, 0, "\"one\""),
        graph_target(&graph, 0, "\"two\"")
    );
}
