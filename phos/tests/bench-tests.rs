use super::cli_project::Project;
use phos::json_mini::{JsonValue, parse_json};
use std::fs;

fn number(value: &JsonValue, key: &str) -> f64 {
    match value.get(key).unwrap() {
        JsonValue::Number(n) => *n,
        other => panic!("missing numeric field {key}: {other:?}"),
    }
}

const COUNTER: &str = r#"
def!rs bump() -> Int:
    return rs() -> Int {
        let path = std::path::Path::new("bench-counter");
        let n = std::fs::read_to_string(path).ok().and_then(|s| s.parse::<i64>().ok()).unwrap_or(0) + 1;
        std::fs::write(path, n.to_string()).unwrap();
        n
    }
"#;

#[test]
fn application_bench_detects_stdout_change_and_nonzero_reference() {
    let p = Project::new("bench-failures");
    p.write(
        "main.phos",
        &format!("{COUNTER}\ndef main():\n    print(bump())\n"),
    );
    let out = p.invoke(
        "bench",
        &["main.phos", "--samples", "3", "--warmup-ms", "0", "--json"],
    );
    assert!(!out.status.success() && out.stdout.is_empty(), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("Messlauf 1: stdout"),
        "{out:?}"
    );
    assert_eq!(fs::read_to_string(p.0.join("bench-counter")).unwrap(), "2");
    p.write(
        "main.phos",
        r#"
def!rs exit_with_error() -> Int:
    return rs() -> Int { std::process::exit(7) }
def main():
    print(exit_with_error())
"#,
    );
    let out = p.invoke(
        "bench",
        &["main.phos", "--samples", "2", "--warmup-ms", "0"],
    );
    assert!(!out.status.success() && out.stdout.is_empty(), "{out:?}");
    let diagnostic = String::from_utf8_lossy(&out.stderr);
    assert!(
        diagnostic.contains("Referenzlauf") && diagnostic.contains("7"),
        "{diagnostic}"
    );
}

#[test]
fn application_bench_rejects_excess_output() {
    let p = Project::new("bench-output");
    p.write(
        "main.phos",
        r#"
def!rs large() -> Int:
    return rs() -> Int {
        let _ = std::io::Write::write_all(&mut std::io::stdout(), &vec![b'x'; 1_048_577]);
        0
    }
def main():
    print(large())
"#,
    );
    let out = p.invoke(
        "bench",
        &["main.phos", "--samples", "1", "--warmup-ms", "0"],
    );
    assert!(!out.status.success() && out.stdout.is_empty(), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("Ausgabe zu groß"),
        "{out:?}"
    );
}

#[test]
fn invalid_options_and_help_do_not_prepare_project() {
    let p = Project::new("bench-options");
    p.write("main.phos", "def main():\n    print(1)\n");
    for args in [
        vec!["main.phos", "--samples", "0"],
        vec!["main.phos", "--samples", "1001"],
        vec!["main.phos", "--samples", "+1"],
        vec!["main.phos", "--samples", "99999999999999999999999"],
        vec!["main.phos", "--samples", "1", "--samples", "2"],
        vec!["main.phos", "--warmup-ms", "60001"],
        vec!["main.phos", "--warmup-ms", "-1"],
        vec!["main.phos", "--warmup-ms", "2", "--warmup-ms", "3"],
        vec!["main.phos", "--timings"],
        vec!["https://fixture.invalid/repo#pkg"],
        vec!["main.phos", "--json", "--json"],
    ] {
        let out = p.invoke("bench", &args);
        assert!(
            !out.status.success() && out.stdout.is_empty(),
            "{args:?}: {out:?}"
        );
    }
    let help = p.invoke("bench", &["--help"]);
    assert!(help.status.success() && String::from_utf8_lossy(&help.stdout).contains("--warmup-ms"));
    assert!(!p.0.join("cache").exists());
    let docs = p.invoke("skill", &["bench"]);
    assert!(docs.status.success());
    assert!(String::from_utf8_lossy(&docs.stdout).contains("phos-bench-v1"));
}

#[test]
fn application_bench_accepts_local_run_module_syntax() {
    let p = Project::new("bench-module");
    p.write("tools/__init__.phos", "def main():\n    print(7)\n");
    let out = p.invoke(
        "bench",
        &[
            "meinproj/tools",
            "--samples",
            "1",
            "--warmup-ms",
            "0",
            "--json",
        ],
    );
    assert!(out.status.success(), "{out:?}");
    let result = parse_json(&String::from_utf8_lossy(&out.stdout)).unwrap();
    assert_eq!(number(&result, "stdout_bytes"), 2.0);
    let invalid = p.invoke(
        "bench",
        &["meinproj:tools", "--samples", "1", "--warmup-ms", "0"],
    );
    assert!(
        !invalid.status.success() && invalid.stdout.is_empty(),
        "{invalid:?}"
    );
    let help = p.invoke("bench", &["--help"]);
    assert!(String::from_utf8_lossy(&help.stdout).contains("projekt[/modul]"));
}

fn comparison_report(cases: &str) -> String {
    format!(
        r#"{{"schema":"phos-bench-report-v1","phos_version":"fixture","rustc_version":"rustc fixture","os":"linux","arch":"x86_64","profile":"dev","metric":"median_wall_time","unit":"ns","direction":"lower","cases":[{cases}]}}"#
    )
}

#[test]
fn bench_compare_fixed_cases_zero_missing_and_incompatible() {
    let p = Project::new("bench-compare");
    p.write("old.json", &comparison_report(r#"{"name":"zero","value":0},{"name":"alpha","value":100},{"name":"missing","value":50}"#));
    p.write(
        "new.json",
        &comparison_report(
            r#"{"name":"new","value":9},{"name":"alpha","value":80},{"name":"zero","value":5}"#,
        ),
    );
    let out = p.invoke("bench", &["--compare", "old.json", "new.json"]);
    assert!(!out.status.success(), "{out:?}");
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        text.contains("median_wall_time") && text.contains("ns") && text.contains("lower"),
        "{text}"
    );
    assert!(
        text.contains("\"alpha\"\t100\t80\t-20\t-20.00%\tverbessert"),
        "{text}"
    );
    assert!(
        text.contains("\"zero\"\t0\t5\t5\tn/a\tverschlechtert"),
        "{text}"
    );
    assert!(
        text.contains("\"missing\"\tfehlt im neuen Bericht"),
        "{text}"
    );
    assert!(text.contains("\"new\"\tfehlt im Basisbericht"), "{text}");
    assert!(text.find("\"alpha\"").unwrap() < text.find("\"zero\"").unwrap());
    assert!(String::from_utf8_lossy(&out.stderr).contains("unvollständig"));
    p.write(
        "old.json",
        &comparison_report(r#"{"name":"alpha","value":100},{"name":"zero","value":0}"#),
    );
    p.write(
        "new.json",
        &comparison_report(r#"{"name":"alpha","value":80},{"name":"zero","value":0}"#),
    );
    let ok = p.invoke("bench", &["--compare", "old.json", "new.json"]);
    assert!(ok.status.success(), "{ok:?}");
    assert!(String::from_utf8_lossy(&ok.stdout).contains("\"zero\"\t0\t0\t0\tn/a\tunverändert"));
    for (field, replacement) in [
        ("linux", "windows"),
        ("x86_64", "arm64"),
        ("dev", "prod"),
        ("ns", "ms"),
        ("lower", "higher"),
        ("median_wall_time", "throughput"),
    ] {
        p.write(
            "new.json",
            &comparison_report(r#"{"name":"alpha","value":80}"#)
                .replace(&format!("\"{field}\""), &format!("\"{replacement}\"")),
        );
        let bad = p.invoke("bench", &["--compare", "old.json", "new.json"]);
        assert!(!bad.status.success() && bad.stdout.is_empty(), "{bad:?}");
        assert!(
            String::from_utf8_lossy(&bad.stderr).contains("inkompatibel"),
            "{bad:?}"
        );
    }
    p.write(
        "new.json",
        &comparison_report(r#"{"name":"alpha","value":80},{"name":"zero","value":0}"#)
            .replace("fixture", "other"),
    );
    let changed = p.invoke("bench", &["--compare", "old.json", "new.json"]);
    assert!(changed.status.success(), "{changed:?}");
    assert!(String::from_utf8_lossy(&changed.stdout).contains("unterschiedliche Toolchains"));
    p.write(
        "old.json",
        &comparison_report(r#"{"name":"\ud83d\ude80","value":2}"#)
            .replace("\"lower\"", "\"higher\""),
    );
    p.write(
        "new.json",
        &comparison_report(r#"{"name":"🚀","value":3}"#).replace("\"lower\"", "\"higher\""),
    );
    let offline = std::process::Command::new(env!("CARGO_BIN_EXE_phos"))
        .current_dir(&p.0)
        .env("PATH", p.0.join("no-tools"))
        .env("PHOS_HOME", &p.0)
        .args(["bench", "--compare", "old.json", "new.json"])
        .output()
        .unwrap();
    assert!(
        offline.status.success() && offline.stderr.is_empty(),
        "{offline:?}"
    );
    assert!(
        String::from_utf8_lossy(&offline.stdout).contains("\"🚀\"\t2\t3\t1\t50.00%\tverbessert")
    );
    assert!(!p.0.join("cache").exists());
}

#[test]
fn bench_compare_rejects_malformed_and_saved_report_roundtrips() {
    let p = Project::new("bench-compare-save");
    let good = comparison_report(r#"{"name":"alpha","value":1}"#);
    p.write("old.json", &good);
    for malformed in [
        format!("{good} garbage"),
        good.replace("\"value\":1", "\"value\":1,\"value\":2"),
        good.replace("\"value\":1", "\"value\":1e999"),
        good.replace("\"value\":1", "\"value\":-1"),
        good.replace("\"value\":1", "\"value\":01"),
        good.replace("\"value\":1", "\"value\":1e-999"),
        good.replace("alpha", r#"\ud800"#),
        good.replace("alpha", r#"\q"#),
        format!("{good}{}", " ".repeat(1024 * 1024)),
        comparison_report(r#"{"name":"alpha","value":1},{"name":"alpha","value":2}"#),
        good.replace("phos-bench-report-v1", "phos-bench-v1"),
        format!("{}{}", "[".repeat(100), "]".repeat(100)),
    ] {
        p.write("bad.json", &malformed);
        let bad = p.invoke("bench", &["--compare", "old.json", "bad.json"]);
        assert!(!bad.status.success() && bad.stdout.is_empty(), "{bad:?}");
    }
    p.write("main.phos", "def main():\n    print(42)\n");
    let saved = p.invoke(
        "bench",
        &[
            "main.phos",
            "--samples",
            "1",
            "--warmup-ms",
            "0",
            "--case",
            "local fixture",
            "--save",
            "saved.json",
        ],
    );
    assert!(saved.status.success(), "{saved:?}");
    let body = fs::read_to_string(p.0.join("saved.json")).unwrap();
    let value = parse_json(&body).unwrap();
    assert_eq!(
        value.get("schema").unwrap().as_str(),
        Some("phos-bench-report-v1")
    );
    assert!(
        value
            .get("rustc_version")
            .unwrap()
            .as_str()
            .unwrap()
            .starts_with("rustc ")
    );
    assert_eq!(
        value.get("cases").unwrap().as_array().unwrap()[0]
            .get("name")
            .unwrap()
            .as_str(),
        Some("local fixture")
    );
    let compared = p.invoke("bench", &["--compare", "saved.json", "saved.json"]);
    assert!(compared.status.success(), "{compared:?}");
    assert!(String::from_utf8_lossy(&compared.stdout).contains("unverändert"));
    let overwrite = p.invoke(
        "bench",
        &[
            "main.phos",
            "--samples",
            "1",
            "--warmup-ms",
            "0",
            "--save",
            "saved.json",
        ],
    );
    assert!(!overwrite.status.success());
    assert_eq!(fs::read_to_string(p.0.join("saved.json")).unwrap(), body);
    p.write(
        "main.phos",
        &format!("{COUNTER}\ndef main():\n    print(bump())\n"),
    );
    let fail = p.invoke(
        "bench",
        &[
            "main.phos",
            "--samples",
            "1",
            "--warmup-ms",
            "0",
            "--save",
            "failed.json",
        ],
    );
    assert!(
        !fail.status.success() && !p.0.join("failed.json").exists(),
        "{fail:?}"
    );
}

#[test]
fn bench_history_is_project_scoped_atomic_and_offline() {
    use std::process::Command;
    fn command(p: &Project, cache: &std::path::Path) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_phos"));
        cmd.current_dir(&p.0)
            .env("PHOS_HOME", cache.parent().unwrap())
            .arg("bench");
        cmd
    }
    fn id(out: &std::process::Output) -> String {
        String::from_utf8_lossy(&out.stderr)
            .lines()
            .find_map(|s| s.strip_prefix("Run-ID: ").map(str::to_owned))
            .expect("run ID")
    }
    let p = Project::new("bench-history");
    let other = Project::new("bench-history-other");
    let cache = p.0.join("cache");
    p.write("main.phos", "def main():\n    print(\"SECRET_STDOUT\")\n");
    other.write("main.phos", "def main():\n    print(42)\n");
    let base = ["main.phos", "--samples", "1", "--warmup-ms", "0", "--json"];
    let mut args = base.to_vec();
    args.extend(["--out", "export.json", "--", "SECRET_ARG"]);
    let initial = command(&p, &cache).args(args).output().unwrap();
    assert!(initial.status.success(), "{initial:?}");
    let first = id(&initial);
    let raw = fs::read_to_string(p.0.join("export.json")).unwrap();
    assert!(!raw.contains("SECRET_"));
    assert_eq!(
        parse_json(&String::from_utf8_lossy(&initial.stdout))
            .unwrap()
            .get("schema")
            .unwrap()
            .as_str(),
        Some("phos-bench-v1")
    );
    let archive_root = cache.join("runs").join("v1");
    let dirs: Vec<_> = fs::read_dir(&archive_root)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(dirs.len(), 1);
    let archived = dirs[0].join("bench").join(format!("{first}.json"));
    assert_eq!(fs::read_to_string(&archived).unwrap(), raw);
    let a = command(&p, &cache)
        .args(base)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let b = command(&p, &cache)
        .args(base)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let a = a.wait_with_output().unwrap();
    let b = b.wait_with_output().unwrap();
    assert!(a.status.success() && b.status.success(), "{a:?} {b:?}");
    let second = id(&a);
    let third = id(&b);
    assert_ne!(second, third);
    assert_ne!(first, second);
    assert_ne!(first, third);
    let other_run = command(&other, &cache).args(base).output().unwrap();
    assert!(other_run.status.success(), "{other_run:?}");
    let other_id = id(&other_run);
    let offline = |args: &[&str]| {
        command(&p, &cache)
            .env("PATH", p.0.join("no-tools"))
            .args(args)
            .output()
            .unwrap()
    };
    let list = offline(&["--history"]);
    assert!(list.status.success(), "{list:?}");
    let list = String::from_utf8_lossy(&list.stdout);
    for id in [&first, &second, &third] {
        assert!(list.contains(id));
    }
    assert!(!list.contains(&other_id));
    for bad in [&other_id, "../escape", "../../outside"] {
        let r = offline(&["--before", &first, "--after", bad]);
        assert!(!r.status.success(), "{r:?}");
    }
    let compare = offline(&["--before", &first, "--after", &second]);
    assert!(compare.status.success(), "{compare:?}");
    assert!(String::from_utf8_lossy(&compare.stdout).contains("median_wall_time"));
    let fail = command(&p, &cache)
        .args(base)
        .args(["--out", "export.json"])
        .output()
        .unwrap();
    assert!(!fail.status.success(), "{fail:?}");
    let retained = id(&fail);
    assert!(
        dirs[0]
            .join("bench")
            .join(format!("{retained}.json"))
            .is_file()
    );
    assert_eq!(fs::read_to_string(p.0.join("export.json")).unwrap(), raw);
    // The archive is generated internally; unlike externally-authored reports,
    // its complete #97 measurement must agree with the summary.
    let raw_samples = raw
        .split_once("\"samples_ns\":[")
        .unwrap()
        .1
        .split_once(']')
        .unwrap()
        .0;
    let stat = raw
        .split_once("\"min_ns\":")
        .unwrap()
        .1
        .split_once(',')
        .unwrap()
        .0;
    let bad_samples = raw.replace(
        &format!("\"samples_ns\":[{raw_samples}]"),
        "\"samples_ns\":[0]",
    );
    let missing_min = raw.replace(&format!("\"min_ns\":{stat},"), "");
    for corrupted in [
        bad_samples,
        missing_min,
        raw.replace("median_wall_time", "throughput"),
        raw.replace("\"unit\":\"ns\"", "\"unit\":\"ms\""),
        raw.replace("\"direction\":\"lower\"", "\"direction\":\"higher\""),
        raw.replace("\"reference_runs\":1", "\"reference_runs\":2"),
        raw.replace("\"warmup_runs\":0", "\"warmup_runs\":1"),
    ] {
        fs::write(&archived, &corrupted).unwrap();
        let history = offline(&["--history"]);
        assert!(
            !history.status.success() && history.stdout.is_empty(),
            "accepted corrupt report: {corrupted}"
        );
        let comparison = offline(&["--before", &first, "--after", &second]);
        assert!(
            !comparison.status.success() && comparison.stdout.is_empty(),
            "accepted corrupt report: {corrupted}"
        );
    }
    fs::write(&archived, "malformed").unwrap();
    assert!(!offline(&["--history"]).status.success());
    assert!(
        !offline(&["--before", &first, "--after", &second])
            .status
            .success()
    );
}

#[test]
fn bench_history_failed_and_interrupted_runs_leave_no_records() {
    use std::{
        process::{Command, Stdio},
        time::{Duration, Instant},
    };
    let p = Project::new("bench-history-aborted");
    let history = || p.invoke("bench", &["--history"]);
    assert!(history().status.success() && history().stdout.is_empty());
    assert!(!p.0.join("cache").exists());
    p.write("main.phos", "def main():\n    print(42)\n");
    let args = ["main.phos", "--samples", "1", "--warmup-ms", "0"];
    assert!(p.invoke("bench", &args).status.success());
    let before = history().stdout;
    p.write(
        "main.phos",
        &format!("{COUNTER}\ndef main():\n    print(bump())\n"),
    );
    assert!(!p.invoke("bench", &args).status.success());
    assert_eq!(history().stdout, before);
    p.write(
        "main.phos",
        r#"
def!rs pause_fixture() -> Int:
    return rs() -> Int {
        std::fs::write("reference-started", "1").unwrap();
        std::thread::sleep(std::time::Duration::from_secs(2));
        1
    }
def main():
    print(pause_fixture())
"#,
    );
    let mut child = Command::new(env!("CARGO_BIN_EXE_phos"))
        .current_dir(&p.0)
        .env("PHOS_HOME", &p.0)
        .arg("bench")
        .args(args)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let start = Instant::now();
    while !p.0.join("reference-started").exists() && start.elapsed() < Duration::from_secs(30) {
        if let Some(status) = child.try_wait().unwrap() {
            panic!("interrupted fixture exited early: {status}");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let started = p.0.join("reference-started").exists();
    let _ = child.kill();
    let _ = child.wait();
    assert!(started, "reference did not start");
    assert_eq!(history().stdout, before);
}

#[cfg(unix)]
#[test]
fn bench_history_refuses_symlink_and_wrong_project_marker() {
    use std::os::unix::fs::symlink;
    let p = Project::new("bench-history-symlink");
    p.write("main.phos", "def main():\n    print(42)\n");
    let args = ["main.phos", "--samples", "1", "--warmup-ms", "0"];
    assert!(p.invoke("bench", &args).status.success());
    let project = fs::read_dir(p.0.join("cache/runs/v1"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let bench = project.join("bench");
    let entry = fs::read_dir(&bench)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let body = fs::read(&entry).unwrap();
    p.write("outside.json", "untouched");
    fs::remove_file(&entry).unwrap();
    symlink(p.0.join("outside.json"), &entry).unwrap();
    assert!(!p.invoke("bench", &["--history"]).status.success());
    assert_eq!(
        fs::read_to_string(p.0.join("outside.json")).unwrap(),
        "untouched"
    );
    fs::remove_file(&entry).unwrap();
    fs::write(&entry, body).unwrap();
    fs::write(project.join("project-root"), b"wrong-project").unwrap();
    assert!(!p.invoke("bench", &["--history"]).status.success());
    assert!(!p.invoke("bench", &args).status.success());
    assert_eq!(fs::read_dir(&bench).unwrap().count(), 1);
}

#[test]
fn bench_history_refuses_existing_markerless_restoration_without_claiming_data() {
    use std::{path::Path, process::Command};
    let a = Project::new("bench-restore-a");
    let b = Project::new("bench-restore-b");
    let cache = a.0.join("cache");
    for p in [&a, &b] {
        p.write("main.phos", "def main():\n    print(42)\n");
    }
    let command = |p: &Project| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_phos"));
        cmd.current_dir(&p.0).env("PHOS_HOME", &a.0).arg("bench");
        cmd
    };
    let args = ["main.phos", "--samples", "1", "--warmup-ms", "0"];
    let first = command(&a).args(args).output().unwrap();
    assert!(first.status.success(), "{first:?}");
    let second = command(&b).args(args).output().unwrap();
    assert!(second.status.success(), "{second:?}");
    let root = cache.join("runs/v1");
    let locate = |p: &Project| {
        let expected = fs::canonicalize(&p.0).unwrap();
        fs::read_dir(&root)
            .unwrap()
            .map(|e| e.unwrap().path())
            .find(|dir| {
                fs::read(dir.join("project-root")).unwrap()
                    == expected.as_os_str().as_encoded_bytes()
            })
            .unwrap()
    };
    let a_dir = locate(&a);
    let b_dir = locate(&b);
    let a_record = fs::read_dir(a_dir.join("bench"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let id = a_record.file_stem().unwrap().to_str().unwrap();
    let b_copy = b_dir.join("bench").join(a_record.file_name().unwrap());
    fs::copy(&a_record, &b_copy).unwrap();
    let snapshot = |dir: &Path| {
        let mut paths: Vec<_> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        paths.sort_unstable();
        paths
            .into_iter()
            .map(|p| (p.file_name().unwrap().to_owned(), fs::read(&p).unwrap()))
            .collect::<Vec<_>>()
    };
    fs::remove_file(b_dir.join("project-root")).unwrap();
    let before = snapshot(&b_dir.join("bench"));
    let offline = |args: &[&str]| {
        command(&b)
            .env("PATH", b.0.join("no-tools"))
            .args(args)
            .output()
            .unwrap()
    };
    let assert_refused = |out: std::process::Output| {
        assert!(!out.status.success() && out.stdout.is_empty(), "{out:?}");
        let message = String::from_utf8_lossy(&out.stderr);
        assert!(
            message.contains("project-root") && message.contains("wiederherstellen"),
            "{message}"
        );
    };
    // The old read already failed, but the write silently reclaimed the marker.
    assert!(!offline(&["--history"]).status.success());
    assert!(!offline(&["--before", id, "--after", id]).status.success());
    assert_refused(command(&b).args(args).output().unwrap());
    assert!(!b_dir.join("project-root").exists());
    assert_eq!(snapshot(&b_dir.join("bench")), before);
    assert_refused(offline(&["--history"]));
    assert_refused(offline(&["--before", id, "--after", id]));
    assert!(
        command(&a)
            .args(["--history"])
            .output()
            .unwrap()
            .status
            .success()
    );
}

#[test]
fn bench_history_distinguishes_cases_and_parallel_initialization() {
    use std::process::{Command, Stdio};
    let p = Project::new("bench-history-initial-race");
    p.write("main.phos", "def main():\n    print(42)\n");
    let command = || {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_phos"));
        cmd.current_dir(&p.0).env("PHOS_HOME", &p.0).arg("bench");
        cmd
    };
    let history = || {
        command()
            .env("PATH", p.0.join("no-tools"))
            .arg("--history")
            .output()
            .unwrap()
    };
    let empty = history();
    assert!(empty.status.success() && empty.stdout.is_empty());
    assert!(!p.0.join("cache").exists());
    // Warm compiler artifacts, but do not initialize benchmark history.
    let build = p.invoke("build", &["main.phos"]);
    assert!(build.status.success(), "{build:?}");
    assert!(!p.0.join("cache/runs").exists());
    let cases = [
        "parse",
        "format",
        "parse overnight",
        "format quoted \"case\"",
    ];
    let mut processes = Vec::new();
    for case in cases {
        processes.push(
            command()
                .args([
                    "main.phos",
                    "--samples",
                    "1",
                    "--warmup-ms",
                    "0",
                    "--case",
                    case,
                    "--json",
                ])
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap(),
        );
    }
    let mut rows = Vec::new();
    for (case, child) in cases.into_iter().zip(processes) {
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "{out:?}");
        let id = String::from_utf8_lossy(&out.stderr)
            .lines()
            .find_map(|s| s.strip_prefix("Run-ID: ").map(str::to_owned))
            .unwrap();
        assert_eq!(id.len(), 56);
        let measurement = parse_json(&String::from_utf8_lossy(&out.stdout)).unwrap();
        let median = number(&measurement, "median_ns");
        let escaped = case.replace('"', "\\\"");
        rows.push((
            id.clone(),
            format!("{id}\tFall: \"{escaped}\"\tProfil: \"dev\"\tMedian: {median} ns"),
        ));
    }
    rows.sort_unstable();
    let list = history();
    assert!(list.status.success() && list.stderr.is_empty(), "{list:?}");
    assert_eq!(
        String::from_utf8_lossy(&list.stdout)
            .lines()
            .collect::<Vec<_>>(),
        rows.iter().map(|(_, row)| row.as_str()).collect::<Vec<_>>()
    );
    let root = p.0.join("cache/runs/v1");
    let projects: Vec<_> = fs::read_dir(root)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(projects.len(), 1);
    assert_eq!(
        fs::read(projects[0].join("project-root")).unwrap(),
        fs::canonicalize(&p.0)
            .unwrap()
            .as_os_str()
            .as_encoded_bytes()
    );
    let archive = projects[0].join("bench");
    assert_eq!(fs::read_dir(&archive).unwrap().count(), 4);
    fs::write(archive.join(format!("{}.json", rows[0].0)), "corrupted").unwrap();
    let failed = history();
    assert!(
        !failed.status.success() && failed.stdout.is_empty(),
        "{failed:?}"
    );
    let help = command().arg("--help").output().unwrap();
    let help = String::from_utf8_lossy(&help.stdout);
    assert!(help.contains("Fall") && help.contains("Profil") && help.contains("Median"));
}

#[test]
fn benchmark_binary_is_protected_between_samples_without_blocking_gc() {
    let p = Project::new("bench-gc");
    // Run GC from the benchmark itself to guarantee overlap, even on a fast CI host.
    p.write(
        "main.phos",
        r#"def!rs collect() -> Bool:
    return rs() -> Bool {
        std::process::Command::new(std::env::var_os("TEST_PHOS").unwrap())
            .args(["cache", "clean", "--all"]).output().unwrap().status.success()
    }

def main():
    print(collect())
"#,
    );
    let cli = env!("CARGO_BIN_EXE_phos");
    for profile in ["dev", "prod"] {
        let out = std::process::Command::new(cli)
            .current_dir(&p.0)
            .env("PHOS_HOME", &p.0)
            .env("TEST_PHOS", cli)
            .args([
                "bench",
                "main.phos",
                "-p",
                profile,
                "--samples",
                "2",
                "--warmup-ms",
                "0",
                "--json",
            ])
            .output()
            .unwrap();
        assert!(out.status.success(), "{profile}: {out:?}");
        let report = parse_json(&String::from_utf8_lossy(&out.stdout)).unwrap();
        assert_eq!(number(&report, "stdout_bytes"), 5.0, "{out:?}");
        let wipe = p.invoke("cache clean", &["--all"]);
        assert!(wipe.status.success(), "{wipe:?}");
        assert_eq!(
            String::from_utf8_lossy(&wipe.stdout),
            "Phos-GC: 1 Datei entfernt\n"
        );
    }
}

#[test]
fn application_bench_profiles_forward_args_and_count_actual_runs() {
    let p = Project::new("bench-count");
    let source = format!(
        r#"def!rs arguments() -> List[Str]:
    return rs() -> List[Str] {{ std::env::args().skip(1).collect() }}
{COUNTER}
def main():
    args := arguments()
    print(bump() > 0 and args == ["--timings", "--samples", "x"])
"#
    );
    p.write("main.phos", &source);
    let mut previous = 0;
    for profile in ["dev", "prod"] {
        let out = p.invoke(
            "bench",
            &[
                "main.phos",
                "-p",
                profile,
                "--samples",
                "3",
                "--warmup-ms",
                "1",
                "--json",
                "--",
                "--timings",
                "--samples",
                "x",
            ],
        );
        assert!(out.status.success(), "{profile}: {out:?}");
        let raw = String::from_utf8_lossy(&out.stdout);
        let value = parse_json(&raw).unwrap();
        assert_eq!(value.get("schema").unwrap().as_str(), Some("phos-bench-v1"));
        assert_eq!(value.get("profile").unwrap().as_str(), Some(profile));
        assert_eq!(value.get("verified").unwrap().as_bool(), Some(true));
        assert_eq!(number(&value, "samples"), 3.0);
        assert_eq!(number(&value, "reference_runs"), 1.0);
        assert_eq!(number(&value, "warmup_ms"), 1.0);
        assert!(number(&value, "warmup_runs") >= 1.0);
        assert!(number(&value, "warmup_ns") >= 1_000_000.0);
        // Program prints true only when forwarded literal flags are preserved.
        assert_eq!(number(&value, "stdout_bytes"), 5.0);
        assert_eq!(number(&value, "stderr_bytes"), 0.0);
        let runs = value.get("samples_ns").unwrap().as_array().unwrap();
        let mut durations: Vec<f64> = runs
            .iter()
            .map(|n| match n {
                JsonValue::Number(v) => *v,
                _ => panic!("invalid sample"),
            })
            .collect();
        assert_eq!(durations.len(), 3);
        durations.sort_by(f64::total_cmp);
        assert_eq!(number(&value, "median_ns"), durations[1]);
        assert_eq!(number(&value, "min_ns"), durations[0]);
        assert_eq!(number(&value, "max_ns"), durations[2]);
        assert!(number(&value, "stddev_ns") >= 0.0);
        let current: usize = fs::read_to_string(p.0.join("bench-counter"))
            .unwrap()
            .parse()
            .unwrap();
        assert_eq!(
            current - previous,
            1 + number(&value, "warmup_runs") as usize + 3
        );
        previous = current;
    }
    let out = p.invoke(
        "bench",
        &[
            "main.phos",
            "--samples",
            "1",
            "--warmup-ms",
            "0",
            "--",
            "--timings",
            "--samples",
            "x",
        ],
    );
    assert!(out.status.success(), "{out:?}");
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        text.contains("Median:")
            && text.contains("Stdabw:")
            && text.contains("0 Aufwärmläufe")
            && text.contains("Ergebnis geprüft")
    );
}
