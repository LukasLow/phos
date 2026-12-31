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
            "phos.mod.toml",
            "database = \"./libs/db\"\nclient = \"./client\"\nmigrate = \"./tools/migrate.phos\"\n",
        );
        f.git(&["init", "-q"]);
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
        let dir = &self.0.0;
        Command::new(env!("CARGO_BIN_EXE_phos"))
            .current_dir(dir)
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
    assert!(
        graph.contains("database@v1.2.0") && !graph.contains("unresolved"),
        "{graph}"
    );
    f.ok(&["check", "main.phos"]);
    f.ok(&["build", "main.phos"]);
    assert_eq!(f.ok(&["run", "main.phos"]), "20 12 12\n");
    assert_eq!(f.ok(&["run", "main.phos", "-p", "prod"]), "20 12 12\n");
    f.git(&["tag", "-f", "database@v1.2.0"]);
    fs::remove_dir_all(f.0.0.join("cache/packages")).unwrap();
    assert_eq!(f.ok(&["run", "main.phos"]), "20 12 12\n");
    assert_eq!(lock, f.read("phos.lock"));
}
#[test]
fn external_tools_and_prereleases() {
    let f = Fixture::new("pkgs-tool");
    f.db("0.5.0", 5);
    f.db("0.6.0-beta12", 6);
    f.db("0.6.0-beta.12", 7);
    f.write("tools/phos.toml",&format!("name='tools'\n[deps]\na='{SOURCE}#database'\nb='{SOURCE}#database@0.6.0-beta12'\nc='{SOURCE}#database@0.6.0-beta.12'\n"));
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
    f.write("phos.mod.toml", "bad = '../app'");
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
    f.write("phos.mod.toml", "database = '.'\n");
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
    fs::remove_file(f.0.0.join("repo/phos.mod.toml")).unwrap();
    f.db("1.0.0", 1);
    f.write("phos.mod.toml", "database = 'link'\n");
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
    fs::remove_dir_all(dir.join("cache")).unwrap();
    f.ok(&["mod", "vendor"]);
    fs::remove_dir_all(dir.join("repo")).unwrap();
    f.ok(&["mod", "vendor"]);
    fs::remove_dir_all(dir.join("cache")).unwrap();
    assert!(
        !f.ok(&["mod", "graph", "main.phos", "--json"])
            .contains("unresolved")
    );
    f.ok(&["check", "main.phos"]);
    f.ok(&["build", "main.phos", "-p", "prod"]);
    assert_eq!(f.ok(&["run", "main.phos"]), "42\n");
    assert_eq!(lock, f.read("phos.lock"));
    assert_eq!(f.read("vendor/other"), "keep");
    let path = format!("vendor/phos/{SOURCE}/database@v1.0.0/{sha}/source/libs/db/__init__.phos");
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
