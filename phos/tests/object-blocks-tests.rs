use phos::driver::Driver;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

struct Project(PathBuf);

impl Project {
    fn new(source: &str) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("obj-{}-{id}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("phos.toml"), r#"namespace = "objects""#).unwrap();
        fs::write(dir.join("main.phos"), source).unwrap();
        Self(dir)
    }

    fn driver(&self) -> Driver {
        Driver::with_cache_dir(self.0.join("cache")).unwrap()
    }

    fn run(&self, prod: bool) -> String {
        let (output, _) = self
            .driver()
            .run(&self.0.join("main.phos"), prod)
            .unwrap_or_else(|e| panic!("{}", e.render()));
        assert!(output.status.success());
        String::from_utf8(output.stdout).unwrap()
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn constructors_and_methods() {
    let p = Project::new(
        r#"
type Button all:
    label Str
    width Int = 120
    disabled Bool = false
    icon Str?

def Button.disable(self!mut):
    self.disabled = true

def main():
    width := 240
    first_arg := Button(label="A")
    second_arg := Button("B", 80, false, None)
    counter := Button("C"):
        width = width
        disable()
    print(first_arg.label, first_arg.width, first_arg.disabled, first_arg.icon, second_arg.width, counter.width, counter.disabled)
"#,
    );
    for prod in [false, true] {
        assert_eq!(p.run(prod).trim(), "A 120 false None 80 240 true");
    }
}

#[test]
fn nested_fields_partial_updates_and_conditions() {
    let p = Project::new(
        r#"
type Retry all:
    attempts Int
    delay Int
    scale Int = 2

type Address all:
    city Str
    retry Retry

type User all:
    name Str
    address Address

def update(user User!mut):
    user!with:
        address:
            retry:
                attempts = 3

def main():
    active := true
    user := User:
        if active:
            name = "Lukas"
        else:
            name = "Anna"
        address:
            match:
                false: city = "Hamburg"
                active:
                    city = "Berlin"
                _: city = "Bonn"
            retry:
                delay = 500
                attempts = 1
    update(user!mut)
    user!with:
        if active:
            address:
                match:
                    false: city = "Frankfurt"
                    _: city = "Kiel"
    print(user.name, user.address.city, user.address.retry.attempts, user.address.retry.delay, user.address.retry.scale)
"#,
    );
    assert_eq!(p.run(false).trim(), "Lukas Kiel 3 500 2");
}

#[test]
fn recursive_method_arguments_and_chains() {
    let p = Project::new(
        r#"
type Accessibility all:
    description Str
    shortcut Str?

type Router all:
    count Int = 0

def Router.a11y(self!mut, settings Accessibility):
    print(settings.description, settings.shortcut)

def Router.get(self!mut, path Str):
    self.count += 1
    print(path)

def Router.group(self!mut, path Str, routes Router):
    self.count += routes.count
    print(path, routes.count)

def Router.more(self) -> Router:
    return Router(self.count + 1)

def main():
    router := Router:
        a11y:
            description = "Save"
            shortcut = "Ctrl+S"
        group("/api"):
            group("/users"):
                get("/a")
                get("/b")
            get("/")
        group("/v2"):
            get("/c")
    bigger := router
        .more()
        .more()
    .more()
    print(router.count, bigger.count)
"#,
    );
    assert_eq!(
        p.run(false).trim(),
        "Save Some(\"Ctrl+S\")\n/a\n/b\n/users 2\n/\n/api 3\n/c\n/v2 1\n4 7"
    );
}

#[test]
fn typed_callbacks() {
    let p = Project::new(
        r#"
type Handler def(Request) -> Response
type Response all:
    code Int

type Request all:
    id Int

type Button all:
    label Str
    handler Handler
    on_click def()?

def save_document():
    print("saved")

def handle(request Request) -> Response:
    return Response(request.id)

def invoke(callback Handler, request Request) -> Response:
    return callback(request)

def main():
    second_arg := Button:
        label = "Save"
        handler = handle
        on_click = save_document
    match second_arg.on_click:
        Some(item_f): item_f()
        None: print("missing")
    print(invoke(handle, Request(21)).code, second_arg.handler(Request(42)).code)
"#,
    );
    let code = p.driver().emit_rust(&p.0.join("main.phos"), false).unwrap();
    assert!(
        code.contains("Option<fn()>") && code.contains("type Handler = fn(&Request) -> Response")
    );
    assert_eq!(p.run(false).trim(), "saved\n21 42");
}

#[test]
fn rejects_invalid_initialization_paths_and_updates() {
    let prefix = r#"
type Button all:
    label Str
    width Int = 120

def Button.disable(self!mut):
    self.width = 0

def main():
"#;
    for (body, expected) in [
        ("second_arg := Button()", "Pflichtfeld `label`"),
        (
            "second_arg := Button(label=\"a\", label=\"second_arg\")",
            "doppelt",
        ),
        (
            "second_arg := Button(\"a\"):\n        label = \"second_arg\"",
            "doppelt",
        ),
        (
            "second_arg := Button:\n        disable()\n        label = \"second_arg\"",
            "Pflichtfeld",
        ),
        (
            "second_arg := Button:\n        if true:\n            label = \"a\"",
            "Pflichtfeld",
        ),
        (
            "second_arg := Button:\n        if true:\n            label = \"a\"\n        label = \"second_arg\"",
            "doppelt",
        ),
        (
            "second_arg := Button:\n        match:\n            true: label = \"a\"\n            _: width = 90",
            "Pflichtfeld",
        ),
        (
            "second_arg := Button:\n        match:\n            true: label = \"a\"",
            "Pflichtfeld",
        ),
        (
            "second_arg := Button:\n        if true:\n            label = \"a\"\n        else if false:\n            label = \"second_arg\"",
            "match:",
        ),
        (
            "second_arg := Button:\n        if true:\n            label = \"a\"\n        elif false:\n            label = \"second_arg\"",
            "match:",
        ),
        (
            "FIX := Button(\"a\")\n    FIX!with:\n        width = 1",
            "veränderbare",
        ),
        (
            "return\n\ndef edit(second_arg Button!read):\n    second_arg!with:\n        width = 1",
            "!read",
        ),
        (
            "second_arg := Button(\"a\"):\n        width:\n            coord_x = 1\n\ndef Button.width(self!mut, second_arg Button):\n    return",
            "Mehrdeutig",
        ),
    ] {
        let p = Project::new(&format!("{prefix}    {body}\n"));
        let err = p
            .driver()
            .emit_rust(&p.0.join("main.phos"), false)
            .unwrap_err()
            .render();
        assert!(err.contains(expected), "{body}: {err}");
    }
}

#[test]
fn scoped_extensions_in_both_build_modes() {
    let p = Project::new(
        r#"
from .ui import Button
import .actions

type Settings all:
    width Int

def Button.a11y(self!mut, settings Settings):
    self.width = settings.width

def main():
    save := Button:
        label = "Save"
        a11y:
            width = 270
        expand()
    save.expand()
    print(save.label, save.width)
"#,
    );
    fs::write(
        p.0.join("ui.phos"),
        "type Button all:\n    label Str\n    width Int = 120\n",
    )
    .unwrap();
    let extension = "from .ui import Button\n\ndef Button.expand(self!mut):\n    self.width += 5\n";
    fs::write(p.0.join("actions.phos"), extension).unwrap();
    for prod in [false, true] {
        assert_eq!(p.run(prod).trim(), "Save 280");
    }
    fs::write(p.0.join("other.phos"), extension).unwrap();
    fs::write(
        p.0.join("main.phos"),
        "import .ui\nimport .actions\nimport .other\n\ndef main():\n    print(1)\n",
    )
    .unwrap();
    let err = p
        .driver()
        .emit_rust(&p.0.join("main.phos"), false)
        .unwrap_err();
    assert!(
        err.render().contains("Methoden-Kollision"),
        "{}",
        err.render()
    );
}

#[test]
fn method_error_propagation_preserves_updates() {
    let p = Project::new(
        r#"
type Config all:
    number Int

def Config.load(self!mut, path Str) -> Result[Int, Str]:
    self.number = 2
    return Err("failed")

def create() -> Result[Config, Str]:
    return Config:
        number = 1
        load("file")?

def edit(counter Config!mut) -> Result[Int, Str]:
    counter!with:
        load("file")?
    return 0

def main():
    counter := Config(1)
    print(create())
    print(edit(counter!mut))
    print(counter.number)
"#,
    );
    assert_eq!(p.run(false).trim(), "Err(\"failed\")\nErr(\"failed\")\n2");
}

#[test]
fn branch_local_methods_and_outer_names() {
    let p = Project::new(
        r#"
type Counter all:
    name Str
    width Int = 1

def Counter.step(self!mut):
    self.width += 1

def build(active Bool) -> Counter:
    __hl_field_name := "outer"
    return Counter:
        if active:
            name = __hl_field_name
            step()
        else:
            name = "other"
        step()

def main():
    first_arg := build(true)
    second_arg := build(false)
    print(first_arg.name, first_arg.width, second_arg.name, second_arg.width)
"#,
    );
    assert_eq!(p.run(false).trim(), "outer 3 other 2");
}

#[test]
fn rejects_bad_defaults_callbacks_and_read_only_mutation() {
    for (definition, code) in [
        ("type Bad all:\n    width Int = \"wide\"", "E0308"),
        (
            "type Bad all:\n    cb def()?\n\ndef wrong(coord_x Int):\n    return\n\ndef build() -> Bad:\n    return Bad:\n        cb = wrong",
            "E0308",
        ),
        (
            "type Bad all:\n    width Int\n\ndef Bad.change(self):\n    self.width = 3",
            "self!mut",
        ),
    ] {
        let p = Project::new(&format!("{definition}\n\ndef main():\n    return\n"));
        let error = p
            .driver()
            .check(&p.0.join("main.phos"))
            .unwrap_err()
            .render();
        assert!(error.contains(code), "{error}");
    }
}

#[test]
fn fingerprints_distinguish_public_defaults_and_private_updates() {
    use phos::{fingerprint::compute_module_fingerprint, lexer::lex, parser::parse};
    let fingerprint = |default: i32, update: i32| {
        let source = format!(
            "type Config all:\n    number Int = {default}\n\ndef main():\n    counter := Config()\n    counter!with:\n        number = {update}\n"
        );
        let p = parse(lex(&source, "test.phos").unwrap(), "test.phos").unwrap();
        compute_module_fingerprint(&p)
    };
    let base = fingerprint(1, 2);
    assert_ne!(base.module_head_hash, fingerprint(2, 2).module_head_hash);
    assert_eq!(base.module_head_hash, fingerprint(1, 3).module_head_hash);
    assert_ne!(base.module_body_hash, fingerprint(1, 3).module_body_hash);
}
