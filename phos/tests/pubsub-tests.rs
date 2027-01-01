use super::codegen_tests::unique_cache;
use phos::driver::Driver;
use std::fs;

fn exercise(source: &str, expected: Result<&str, &str>) {
    let dir = unique_cache("pubsub");
    let driver = Driver::with_cache_dir(dir.join("cache")).unwrap();
    let path = dir.join("main.phos");
    fs::write(&path, source).unwrap();
    for prod in [false, true] {
        let result = driver.run(&path, prod);
        match expected {
            Ok(stdout) => {
                let (output, _) = result.unwrap_or_else(|e| panic!("prod={prod}: {}", e.render()));
                assert!(
                    output.status.success(),
                    "{}",
                    String::from_utf8_lossy(&output.stderr)
                );
                assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), stdout);
            }
            Err(hint) => {
                let failure = result.expect_err("expected compile failure");
                assert!(
                    matches!(&failure, phos::driver::CompileError::Frontend(_)),
                    "expected frontend rejection, got {failure:?}"
                );
                let error = failure.render();
                assert!(error.contains(hint), "prod={prod}: {error}");
            }
        }
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn typed_publication_is_synchronous_and_dispatches_in_source_order() {
    exercise(
        r#"
type Article all:
    title Str

type Other all:
    title Str

def first(article Article!sub):
    print("first", article.title)

def unrelated(article Other!sub):
    print("other", article.title)

def second(article Article!sub):
    print("second", article.title)

def main():
    event := Article(title="hello")
    event!pub
    print("done")
"#,
        Ok("first hello\nsecond hello\ndone"),
    );
}

#[test]
fn a_borrowed_event_cannot_be_consumed() {
    exercise(
        r#"
type Article all:
    title Str

def sink(article Article!sub):
    article!pub

def main():
    event := Article(title="hello")
    event!pub
"#,
        Err("eigene Variable"),
    );
}

#[test]
fn a_publication_is_not_an_expression() {
    exercise(
        r#"
type Article all:
    title Str

def main():
    event := Article(title="hello")
    result := event!pub
    print(result)
"#,
        Err("eigene Anweisung"),
    );
}

#[test]
fn wrong_subscriber_signature_is_rejected() {
    exercise(
        r#"
type Article all:
    title Str

def sink(article Article!sub) -> Int:
    return 1

def main():
    print("unused")
"#,
        Err("genau einen Parameter"),
    );
}

#[test]
fn no_subscribers_still_consume_and_release_the_message() {
    exercise(
        r#"
type Event all:
    title Str

def Event.__before_free__(self!mut):
    print("released", self.title)

def main():
    event := Event(title="hello")
    event!pub
    print("done")
"#,
        Ok("released hello\ndone"),
    );
}

#[test]
fn active_comptime_handlers_keep_original_source_order() {
    exercise(
        r#"
import build

type Event all:
    title Str

comptime if build:PROFILE == "dev":
    def active(event Event!sub):
        print("active", event.title)
else:
    def active(event Event!sub):
        print("active", event.title)

def later(event Event!sub):
    print("later", event.title)

def main():
    event := Event(title="hello")
    event!pub
"#,
        Ok("active hello\nlater hello"),
    );
}

#[test]
fn copy_events_and_nominal_newtypes_keep_original_bindings() {
    exercise(
        r#"
type Signal all
type First Int
type Second Int

def on_signal(_ Signal!sub):
    print("signal")

def on_first(event First!sub):
    print("first", event.value)

def on_second(event Second!sub):
    print("second", event.value)

def main():
    signal := Signal
    signal!pub
    signal!pub
    original := First(7)
    original!pub
    print(original.value)
"#,
        Ok("signal\nsignal\nfirst 7\n7"),
    );
}

#[test]
fn nested_publication_is_depth_first_and_outer_payload_is_released_once() {
    exercise(
        r#"
type Outer all:
    title Str

type Inner all:
    title Str

def Outer.__before_free__(self!mut):
    print("released", self.title)

def Inner.__before_free__(self!mut):
    print("released", self.title)

def outer_first(event Outer!sub):
    print("first", event.title)
    child := Inner(title="nested")
    child!pub
    print("first again", event.title)

def inner_handler(event Inner!sub):
    print("inner", event.title)

def outer_second(event Outer!sub):
    print("second", event.title)

def main():
    event := Outer(title="original")
    event!pub
    print("resumed")
"#,
        Ok(
            "first original\ninner nested\nreleased nested\nfirst again original\nsecond original\nreleased original\nresumed",
        ),
    );
}

#[test]
fn a_moved_event_has_a_same_block_frontend_diagnostic() {
    exercise(
        r#"
type Event all:
    title Str

def main():
    event := Event(title="hello")
    event!pub
    print(event.title)
"#,
        Err("bereits mit `!pub` veröffentlicht"),
    );
}

#[test]
fn reinitializing_an_owned_event_after_publication_is_valid() {
    exercise(
        r#"
type Event all:
    title Str

def sink(event Event!sub):
    print(event.title)

def main():
    event := Event(title="first")
    event!pub
    event = Event(title="second")
    event!pub
"#,
        Ok("first\nsecond"),
    );
}

#[test]
fn reordered_comptime_subscribers_invalidate_warm_artifacts() {
    let dir = unique_cache("pubsub-reorder");
    let driver = Driver::with_cache_dir(dir.join("cache")).unwrap();
    let path = dir.join("main.phos");
    let prefix = "import build\n\ntype Event all:\n    title Str\n\n";
    let active = "comptime if build:PROFILE == \"dev\":\n    def active(event Event!sub):\n        print(\"active\", event.title)\nelse:\n    def active(event Event!sub):\n        print(\"active\", event.title)\n\n";
    let later = "def later(event Event!sub):\n    print(\"later\", event.title)\n\n";
    let main = "def main():\n    event := Event(title=\"hello\")\n    event!pub\n";
    for prod in [false, true] {
        for (source, expected) in [
            (
                format!("{prefix}{active}{later}{main}"),
                "active hello\nlater hello",
            ),
            (
                format!("{prefix}{later}{active}{main}"),
                "later hello\nactive hello",
            ),
        ] {
            fs::write(&path, source).unwrap();
            let (output, _) = driver.run(&path, prod).unwrap();
            assert!(output.status.success());
            assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), expected);
        }
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn subscriber_is_an_ordinary_callable() {
    exercise(
        r#"
type Event all:
    title Str

def sink(event Event!sub):
    print("sink", event.title)

def main():
    event := Event(title="hello")
    sink(event)
    event!pub
    print("done")
"#,
        Ok("sink hello\nsink hello\ndone"),
    );
}

#[test]
fn same_nominal_spelling_does_not_cross_modules() {
    let dir = unique_cache("pubsub-modules");
    let driver = Driver::with_cache_dir(dir.join("cache")).unwrap();
    let path = dir.join("main.phos");
    for module in ["left", "right"] {
        fs::write(
            dir.join(format!("{module}.phos")),
            format!(
                "type Event all:\n    title Str\n\ndef subscriber(event Event!sub):\n    print(\"{module}\", event.title)\n\ndef publish():\n    event := Event(title=\"hello\")\n    event!pub\n"
            ),
        ).unwrap();
    }
    fs::write(
        &path,
        "import .left\nimport .right\n\ndef main():\n    left:publish()\n    right:publish()\n",
    )
    .unwrap();
    for prod in [false, true] {
        let (output, _) = driver.run(&path, prod).unwrap();
        assert!(output.status.success());
        assert_eq!(
            String::from_utf8_lossy(&output.stdout).trim(),
            "left hello\nright hello"
        );
    }
    fs::remove_dir_all(dir).unwrap();
}
