use super::codegen_tests::unique_cache;
use phos::{concurrency_check, driver::Driver, lexer::lex, parser::parse};
use std::fs;

fn run_both(source: &str, expected: &str) {
    let dir = unique_cache("concurrency");
    let driver = Driver::with_cache_dir(dir.join("cache")).unwrap();
    fs::write(
        dir.join("phos.toml"),
        "[package]\nname = \"tasks\"\nnamespace = \"test/tasks\"\n",
    )
    .unwrap();
    let path = dir.join("main.phos");
    fs::write(&path, source).unwrap();
    for prod in [false, true] {
        let (output, _) = driver
            .run(&path, prod)
            .unwrap_or_else(|e| panic!("prod={prod}: {}", e.render()));
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            String::from_utf8(output.stdout).unwrap().trim(),
            expected,
            "prod={prod}"
        );
    }
    fs::remove_dir_all(dir).unwrap();
}

// A bounded rendezvous. Serial execution fails without hanging the suite.
// Each generated program has its own static counter.
const MEET: &str = r#"
def!rs meet(label Str) -> Int:
    return rs(label) -> Int {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        COUNT.fetch_add(1, Ordering::SeqCst);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while COUNT.load(Ordering::SeqCst) < 2 {
            assert!(std::time::Instant::now() < deadline, "serial execution");
            std::thread::yield_now();
        }
        label.len() as i64
    }
"#;

#[test]
fn wait_joins_and_exports_borrowed_inputs_in_dev_and_prod() {
    run_both(
        &format!(
            "{MEET}{}",
            r#"
def main():
    label := "hello"
    wait:
        left Int := meet(label)
        right := meet(label) + 1
    print(label, left, right)
"#
        ),
        "hello 5 6",
    );
}

#[test]
fn start_overlaps_continuation_and_joins_before_return() {
    run_both(
        &format!(
            "{MEET}{}",
            r#"
def worker(label Str):
    meet(label)
    print("finished")

def launch() -> Int:
    label := "hello"
    start:
        worker(label)
    print("running")
    return meet(label)

def main():
    print(launch())
"#
        ),
        "running\nfinished\n5",
    );
}

#[test]
fn starts_in_branches_and_loops_join_at_function_exit() {
    run_both(
        r#"
def launch():
    if true:
        local := "joined"
        start:
            print(local)
    for number in 0..2:
        start:
            len([number])

def main():
    launch()
    print("returned")
"#,
        "joined\nreturned",
    );
}

fn reject(source: &str, expected: &str) {
    let result = lex(source, "test.phos")
        .and_then(|tokens| parse(tokens, "test.phos"))
        .and_then(|program| concurrency_check::check(&program, "test.phos"));
    let error = result.expect_err(source).render(source);
    assert!(error.contains(expected), "{error}");
}

#[test]
fn tasks_are_independent_and_read_only() {
    reject(
        "def f():\n    wait:\n        print(1) print(2)\n",
        "pro Zeile",
    );
    reject(
        "def f():\n    wait:\n        print(\n            1)\n",
        "lagere mehrzeilige Aufgaben",
    );
    for keyword in ["start", "wait"] {
        for task in [
            "x = 1",
            "x += 1",
            "x -= 1",
            "x *= 2",
            "x /= 2",
            "x.field = 2",
            "use_it(x!mut)",
            "use_it(x!take)",
            "x!drop",
            "print(f(x[0]!mut))",
        ] {
            reject(
                &format!("def main():\n    x = 0\n    {keyword}:\n        {task}\n"),
                "nur lesbar",
            );
        }
        for block in ["if true:", "for number in 0..2:", "wait:"] {
            reject(
                &format!("def main():\n    {keyword}:\n        {block}\n            print(1)\n"),
                "lagere mehrzeilige Aufgaben",
            );
        }
    }
    for body in [
        "a := 1\n        b := fetch(a)",
        "print(a)\n        a := 1",
        "a := 1\n        b := [a + 1]",
    ] {
        reject(
            &format!("def main():\n    wait:\n        {body}\n"),
            "Abhängigkeit",
        );
    }
    reject("def f(x Int):\n    wait:\n        x := 1\n", "verdecken");
    reject(
        "def f():\n    wait:\n        x := 1\n    wait:\n        x := 2\n",
        "verdecken",
    );
    reject("def f():\n    start:\n        x := 1\n", "keine Bindungen");
}

#[test]
fn reserved_names_and_obsolete_blocks_are_rejected() {
    for name in ["start", "wait"] {
        reject(&format!("def f():\n    {name} := 1\n"), "Schlüsselwort");
        reject(
            &format!("def f({name} Int):\n    print(1)\n"),
            "Schlüsselwörter",
        );
        reject(&format!("type X all:\n    {name} Int\n"), "Schlüsselwörter");
    }
    reject(
        "def f():\n    parallel:\n        task:\n            print(1)\n",
        "Fehler",
    );
}

#[test]
fn first_error_cancels_siblings_and_preserves_cleanup_in_both_backends() {
    run_both(
        r#"
def!rs cancelled() -> Bool:
    return rs() -> Bool { phos_runtime::prelude::CancelToken::cancelled() }

def failed_task() -> Result[Int, Str]:
    return Err("failed")

type Guard all:
    label Str

def Guard.__before_free__(self!mut):
    print(self.label)

def!rs observe():
    guard := Guard(label="cleanup")
    rs() {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !phos_runtime::prelude::CancelToken::cancelled() {
            assert!(std::time::Instant::now() < deadline);
            std::thread::yield_now();
        }
    }

def waiting() -> Result[Int, Str]:
    wait:
        observe()
        value := failed_task()?
    return value

def starting() -> Result[Int, Str]:
    start:
        observe()
        failed_task()?
    return 7

def early() -> Result[Int, Str]:
    start:
        observe()
    label := [1]
    start:
        len(label)
    return failed_task()?

def bare() -> Result[None, Str]:
    start:
        failed_task()
    return None

def direct() -> Result[Int, Str]:
    wait:
        Err("direct")
    return 0

def main():
    print(waiting())
    print(starting())
    print(early())
    print(bare())
    print(direct())
    print(cancelled())
"#,
        "cleanup\nErr(\"failed\")\ncleanup\nErr(\"failed\")\ncleanup\nErr(\"failed\")\nErr(\"failed\")\nErr(\"direct\")\nfalse",
    );
}
