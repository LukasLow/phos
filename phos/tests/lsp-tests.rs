use crate::cli_project::Project;
use phos::json_mini::{JsonValue, parse_json_strict};
use std::io::Write;
use std::process::{Command, Stdio};

fn frames(bytes: &[u8]) -> Vec<JsonValue> {
    let mut rest = bytes;
    let mut result = Vec::new();
    while !rest.is_empty() {
        let split = rest.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let header = std::str::from_utf8(&rest[..split]).unwrap();
        let length: usize = header
            .strip_prefix("Content-Length: ")
            .unwrap()
            .parse()
            .unwrap();
        let start = split + 4;
        result.push(
            parse_json_strict(std::str::from_utf8(&rest[start..start + length]).unwrap()).unwrap(),
        );
        rest = &rest[start + length..];
    }
    result
}

fn file_uri(path: &std::path::Path) -> String {
    use std::fmt::Write as _;
    let path = path.to_string_lossy();
    #[cfg(windows)]
    let path = path.replace('\\', "/");
    let path: &str = path.as_ref();
    let mut result = if path.starts_with("//") {
        String::from("file:")
    } else {
        String::from("file:///")
    };
    let path = if path.starts_with("//") {
        path
    } else {
        path.trim_start_matches('/')
    };
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b':' | b'-' | b'_' | b'.' | b'~') {
            result.push(char::from(byte));
        } else {
            let _ = write!(result, "%{byte:02X}");
        }
    }
    result
}

#[test]
fn lsp_stdio_buffer_lifecycle_and_diagnostics_without_project_reads() {
    let project = Project::new("lsp-buffers");
    project.write("main.phos", "not valid source on disk\n");
    let mut child = Command::new(env!("CARGO_BIN_EXE_phos"))
        .current_dir(&project.0)
        .env("PATH", project.0.join("no-tools"))
        .env("PHOS_HOME", project.0.join("no-cache"))
        .args(["lsp", "--stdio"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let uri = file_uri(&project.0.join("main.phos"));
    let messages = [
        r#"{"jsonrpc":"2.0","id":0,"method":"shutdown"}"#,
        "{",
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#,
        r#"{"jsonrpc":"2.0","method":"initialized","params":{}}"#,
        r#"{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":"file:///virtual/main.phos","version":1,"text":"def main():\n    print(1)\n"}}}"#,
        r#"{"jsonrpc":"2.0","method":"textDocument/didChange","params":{"textDocument":{"uri":"file:///virtual/main.phos","version":2},"contentChanges":[{"text":"def main(\n"}]}}"#,
        r#"{"jsonrpc":"2.0","method":"textDocument/didChange","params":{"textDocument":{"uri":"file:///virtual/main.phos","version":1},"contentChanges":[{"text":"def main():\n    print(1)\n"}]}}"#,
        r#"{"jsonrpc":"2.0","method":"textDocument/didChange","params":{"textDocument":{"uri":"file:///virtual/main.phos","version":3},"contentChanges":[{"text":"def main():\n    print(1)\n"}]}}"#,
        r#"{"jsonrpc":"2.0","method":"textDocument/didClose","params":{"textDocument":{"uri":"file:///virtual/main.phos"}}}"#,
        r#"{"jsonrpc":"2.0","id":2,"method":"textDocument/definition","params":{}}"#,
        r#"{"jsonrpc":"2.0","id":"shutdown","method":"shutdown"}"#,
        r#"{"jsonrpc":"2.0","method":"exit"}"#,
    ];
    let mut input = child.stdin.take().unwrap();
    for message in messages {
        let message = message.replace("file:///virtual/main.phos", &uri);
        write!(input, "Content-Length: {}\r\n\r\n", message.len()).unwrap();
        // Exercise fragmented body writes, including empty/small chunks.
        for chunk in message.as_bytes().chunks(7) {
            input.write_all(chunk).unwrap();
        }
    }
    drop(input);
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success() && output.stderr.is_empty(),
        "{output:?}"
    );
    let received = frames(&output.stdout);
    assert_eq!(received.len(), 9, "{received:?}");
    assert!(
        matches!(received[0].get("error").unwrap().get("code"), Some(JsonValue::Number(n)) if *n == -32002.0)
    );
    assert!(
        matches!(received[1].get("error").unwrap().get("code"), Some(JsonValue::Number(n)) if *n == -32700.0)
    );
    let capabilities = received[2]
        .get("result")
        .unwrap()
        .get("capabilities")
        .unwrap();
    assert_eq!(
        capabilities.get("positionEncoding").unwrap().as_str(),
        Some("utf-16")
    );
    assert!(capabilities.get("definitionProvider").is_none());
    assert_eq!(
        capabilities
            .get("hoverProvider")
            .and_then(JsonValue::as_bool),
        Some(false)
    );
    assert_eq!(
        capabilities
            .get("documentSymbolProvider")
            .and_then(JsonValue::as_bool),
        Some(true)
    );
    for (index, version, has_errors) in [
        (3, Some(1), false),
        (4, Some(2), true),
        (5, Some(3), false),
        (6, None, false),
    ] {
        let params = received[index].get("params").unwrap();
        assert_eq!(params.get("uri").unwrap().as_str(), Some(uri.as_str()));
        assert_eq!(params.get("version").and_then(JsonValue::as_u64), version);
        assert_eq!(
            !params
                .get("diagnostics")
                .unwrap()
                .as_array()
                .unwrap()
                .is_empty(),
            has_errors
        );
    }
    assert!(
        matches!(received[7].get("error").unwrap().get("code"), Some(JsonValue::Number(n)) if *n == -32601.0)
    );
    assert!(matches!(received[8].get("result"), Some(JsonValue::Null)));
    assert!(!project.0.join("no-cache").exists());
    assert_eq!(
        std::fs::read_to_string(project.0.join("main.phos")).unwrap(),
        "not valid source on disk\n"
    );
}

fn quoted(text: &str) -> String {
    format!(
        "\"{}\"",
        text.replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('\n', "\\n")
            .replace('\r', "\\r")
    )
}

fn opened(uri: &str, version: u32, text: &str) -> String {
    format!(
        r#"{{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{{"textDocument":{{"uri":{},"version":{version},"text":{}}}}}}}"#,
        quoted(uri),
        quoted(text)
    )
}

fn changed(uri: &str, version_json: &str, edits_json: &str) -> String {
    format!(
        r#"{{"jsonrpc":"2.0","method":"textDocument/didChange","params":{{"textDocument":{{"uri":{},"version":{version_json}}},"contentChanges":{edits_json}}}}}"#,
        quoted(uri)
    )
}

fn replaced(uri: &str, version: u32, text: &str) -> String {
    changed(
        uri,
        &version.to_string(),
        &format!(r#"[{{"text":{}}}]"#, quoted(text)),
    )
}

fn closed(uri: &str) -> String {
    format!(
        r#"{{"jsonrpc":"2.0","method":"textDocument/didClose","params":{{"textDocument":{{"uri":{}}}}}}}"#,
        quoted(uri)
    )
}

fn graph_session_frames(
    project: &Project,
    roots: &[&str],
    messages: Vec<String>,
) -> Vec<JsonValue> {
    graph_session_frames_with_caps(project, roots, messages, "{}")
}

fn graph_session_frames_with_caps(
    project: &Project,
    roots: &[&str],
    messages: Vec<String>,
    capabilities: &str,
) -> Vec<JsonValue> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_phos"))
        .current_dir(&project.0)
        .env("PATH", project.0.join("no-tools"))
        .env("PHOS_HOME", project.0.join("no-cache"))
        .args(["lsp", "--stdio"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let folders = roots
        .iter()
        .map(|root| format!(r#"{{"uri":{}}}"#, quoted(root)))
        .collect::<Vec<_>>()
        .join(",");
    let initialize = format!(
        r#"{{"jsonrpc":"2.0","id":1,"method":"initialize","params":{{"workspaceFolders":[{folders}],"capabilities":{capabilities}}}}}"#
    );
    let mut input = child.stdin.take().unwrap();
    let writer = std::thread::spawn(move || {
        for message in std::iter::once(initialize).chain(messages).chain([
            r#"{"jsonrpc":"2.0","id":2,"method":"shutdown"}"#.to_owned(),
            r#"{"jsonrpc":"2.0","method":"exit"}"#.to_owned(),
        ]) {
            write!(input, "Content-Length: {}\r\n\r\n", message.len()).unwrap();
            input.write_all(message.as_bytes()).unwrap();
        }
    });
    let output = child.wait_with_output().unwrap();
    writer.join().unwrap();
    assert!(
        output.status.success() && output.stderr.is_empty(),
        "{output:?}"
    );
    assert!(!project.0.join("no-cache").exists());
    let received = frames(&output.stdout);
    let caps = received[0]
        .get("result")
        .unwrap()
        .get("capabilities")
        .unwrap();
    assert_eq!(
        caps.get("positionEncoding").unwrap().as_str(),
        Some("utf-16")
    );
    // The test roots are either virtual POSIX paths or real project
    // paths. Windows drive-letter paths are intentionally unsupported.
    let has_root = roots
        .iter()
        .any(|root| root.starts_with("file:///virtual/") || cfg!(unix));
    assert_eq!(
        caps.get("definitionProvider").and_then(JsonValue::as_bool),
        has_root.then_some(true)
    );
    assert!(matches!(
        received.last().unwrap().get("result"),
        Some(JsonValue::Null)
    ));
    assert_eq!(
        caps.get("documentSymbolProvider")
            .and_then(JsonValue::as_bool),
        Some(true)
    );
    received
}

fn graph_session(project: &Project, roots: &[&str], messages: Vec<String>) -> Vec<JsonValue> {
    graph_session_frames(project, roots, messages)
        .into_iter()
        .filter(|message| {
            message.get("method").and_then(JsonValue::as_str)
                == Some("textDocument/publishDiagnostics")
        })
        .collect()
}

fn report(message: &JsonValue, uri: &str, version: Option<u64>, severities: &[u64]) {
    let params = message.get("params").unwrap();
    assert_eq!(
        params.get("uri").unwrap().as_str(),
        Some(uri),
        "{message:?}"
    );
    assert_eq!(
        params.get("version").and_then(JsonValue::as_u64),
        version,
        "{message:?}"
    );
    let diagnostics = params.get("diagnostics").unwrap().as_array().unwrap();
    let actual: Vec<_> = diagnostics
        .iter()
        .map(|d| d.get("severity").unwrap().as_u64().unwrap())
        .collect();
    assert_eq!(actual, severities, "{message:?}");
}

fn reports(messages: &[JsonValue], expected: &[(&str, Option<u64>, &[u64])]) {
    assert_eq!(messages.len(), expected.len(), "{messages:?}");
    for (message, (uri, version, severity)) in messages.iter().zip(expected) {
        report(message, uri, *version, severity);
    }
}

const LEAF: &str = "def value() -> Int:\n    return 7\n";
const CONSUMER: &str = "import .leaf\ndef main():\n    print(1)\n";

#[cfg(unix)]
#[test]
fn lsp_rooted_buffers_recheck_importers_and_never_read_disk() {
    let project = Project::new("lsp-rooted");
    project.write("leaf.phos", "def broken(\n");
    let root = file_uri(&project.0);
    let main = format!("{root}/main.phos");
    let leaf = format!("{root}/leaf.phos");
    let directory_uri = format!("{root}/");
    let result = graph_session(
        &project,
        &[&directory_uri],
        vec![
            opened(&main, 10, CONSUMER),
            opened(&leaf, 1, LEAF),
            replaced(&leaf, 2, "def broken(\n"),
            replaced(
                &leaf,
                3,
                "def value() -> Int:\n    count := 1\n    count := 2\n    return count\n",
            ),
            replaced(&leaf, 4, LEAF),
            closed(&leaf),
            opened(&leaf, 5, LEAF),
        ],
    );
    reports(
        &result,
        &[
            (&main, Some(10), &[3]),
            (&leaf, Some(1), &[]),
            (&main, Some(10), &[]),
            (&leaf, Some(2), &[1]),
            (&main, Some(10), &[1]),
            (&leaf, Some(3), &[1]),
            (&main, Some(10), &[1]),
            (&leaf, Some(4), &[]),
            (&main, Some(10), &[]),
            (&leaf, None, &[]),
            (&main, Some(10), &[3]),
            (&leaf, Some(5), &[]),
            (&main, Some(10), &[]),
        ],
    );
    let range = result[0]
        .get("params")
        .unwrap()
        .get("diagnostics")
        .unwrap()
        .as_array()
        .unwrap()[0]
        .get("range")
        .unwrap();
    assert_eq!(
        range.get("start").unwrap().get("line").unwrap().as_u64(),
        Some(0)
    );
    assert_eq!(
        range
            .get("start")
            .unwrap()
            .get("character")
            .unwrap()
            .as_u64(),
        Some(7)
    );
    assert_eq!(
        range.get("end").unwrap().get("character").unwrap().as_u64(),
        Some(12)
    );
    assert_eq!(
        std::fs::read_to_string(project.0.join("leaf.phos")).unwrap(),
        "def broken(\n"
    );
}

#[test]
fn lsp_transitive_buffers_keep_own_versions_and_isolate_roots() {
    let project = Project::new("lsp-transitive");
    let a = "file:///virtual/work/a.phos";
    let middle = "file:///virtual/work/middle.phos";
    let leaf = "file:///virtual/work/leaf.phos";
    let other = "file:///virtual/work2/a.phos";
    let nested = "file:///virtual/work/nested/a.phos";
    let result = graph_session(
        &project,
        &[
            "file:///virtual/work",
            "file:///virtual/work2",
            "file:///virtual/work/nested",
        ],
        vec![
            opened(other, 50, CONSUMER),
            opened(nested, 100, "import ..leaf\n"),
            opened(a, 10, "import .middle\n"),
            opened(middle, 20, "from .leaf import value\n"),
            opened(leaf, 1, LEAF),
            changed(
                leaf,
                "2",
                r#"[{"range":{"start":{"line":99,"character":0},"end":{"line":99,"character":0}},"text":"x"}]"#,
            ),
            replaced(leaf, 1, LEAF),
            changed(
                leaf,
                "3",
                r#"[{"range":{"start":{"line":0,"character":0},"end":{"line":0,"character":0}},"text":"x"}]"#,
            ),
            replaced(leaf, 4, LEAF),
            changed(
                leaf,
                "\"bad\"",
                r#"[{"text":"def bad():\n    print(1)\n"}]"#,
            ),
            replaced(leaf, 5, LEAF),
            closed(leaf),
        ],
    );
    reports(
        &result,
        &[
            (other, Some(50), &[3]),
            (nested, Some(100), &[1]),
            (a, Some(10), &[3]),
            (a, Some(10), &[3]),
            (middle, Some(20), &[3]),
            (a, Some(10), &[]),
            (leaf, Some(1), &[]),
            (middle, Some(20), &[]),
            (a, Some(10), &[3]),
            (leaf, Some(2), &[]),
            (middle, Some(20), &[3]),
            (a, Some(10), &[3]),
            (leaf, Some(3), &[]),
            (middle, Some(20), &[3]),
            (a, Some(10), &[]),
            (leaf, Some(4), &[]),
            (middle, Some(20), &[]),
            (a, Some(10), &[3]),
            (leaf, None, &[]),
            (middle, Some(20), &[3]),
            (a, Some(10), &[]),
            (leaf, Some(5), &[]),
            (middle, Some(20), &[]),
            (leaf, None, &[]),
            (a, Some(10), &[3]),
            (middle, Some(20), &[3]),
        ],
    );
}

#[test]
fn lsp_open_buffer_ambiguity_cycles_and_unsupported_paths() {
    let project = Project::new("lsp-ambiguous");
    let a = "file:///virtual/work/a.phos";
    let leaf = "file:///virtual/work/leaf.phos";
    let init = "file:///virtual/work/leaf/__init__.phos";
    let alias = "file:///virtual/work/%6ceaf.phos";
    let b = "file:///virtual/work/b.phos";
    let c = "file:///virtual/work/c.phos";
    let foreign = "file://host/virtual/work/leaf.phos";
    let result = graph_session(
        &project,
        &["file:///virtual/work"],
        vec![
            opened(a, 10, CONSUMER),
            opened(leaf, 1, LEAF),
            opened(init, 2, LEAF),
            closed(init),
            opened(alias, 3, LEAF),
            closed(alias),
            opened(foreign, 30, "def broken(\n"),
            opened(b, 5, "import .b\n"),
            replaced(b, 6, "import .c\n"),
            opened(c, 9, "import .b\n"),
            replaced(b, 7, "import web:http\n"),
        ],
    );
    reports(
        &result,
        &[
            (a, Some(10), &[3]),
            (a, Some(10), &[]),
            (leaf, Some(1), &[]),
            (a, Some(10), &[1]),
            (leaf, Some(1), &[]),
            (init, Some(2), &[]),
            (init, None, &[]),
            (a, Some(10), &[]),
            (leaf, Some(1), &[]),
            (alias, Some(3), &[]),
            (a, Some(10), &[1]),
            (leaf, Some(1), &[]),
            (alias, None, &[]),
            (a, Some(10), &[]),
            (leaf, Some(1), &[]),
            (foreign, Some(30), &[1]),
            (a, Some(10), &[]),
            (b, Some(5), &[1]),
            (leaf, Some(1), &[]),
            (a, Some(10), &[]),
            (b, Some(6), &[3]),
            (leaf, Some(1), &[]),
            (a, Some(10), &[]),
            (b, Some(6), &[1]),
            (c, Some(9), &[1]),
            (leaf, Some(1), &[]),
            (a, Some(10), &[]),
            (b, Some(7), &[]),
            (c, Some(9), &[3]),
            (leaf, Some(1), &[]),
        ],
    );
}

#[test]
fn lsp_open_buffer_graph_reports_edge_limit() {
    let project = Project::new("lsp-graph-limit");
    let imports = "import .missing\n".repeat(120);
    let paths: Vec<_> = (0..9)
        .map(|i| format!("file:///virtual/work/module{i}.phos"))
        .collect();
    let messages = paths.iter().map(|path| opened(path, 1, &imports)).collect();
    let result = graph_session(&project, &["file:///virtual/work"], messages);
    assert_eq!(result.len(), 45);
    for (message, uri) in result[36..].iter().zip(&paths) {
        report(message, uri, Some(1), &[3]);
        let diagnostics = message
            .get("params")
            .unwrap()
            .get("diagnostics")
            .unwrap()
            .as_array()
            .unwrap();
        assert!(
            diagnostics[0]
                .get("message")
                .unwrap()
                .as_str()
                .unwrap()
                .contains("Graphumfang")
        );
    }
}

fn outline_request(id: u32, uri: &str) -> String {
    format!(
        r#"{{"jsonrpc":"2.0","id":{id},"method":"textDocument/documentSymbol","params":{{"textDocument":{{"uri":{}}}}}}}"#,
        quoted(uri)
    )
}

#[test]
fn lsp_document_outline_uses_only_exact_coherent_buffer_syntax() {
    let project = Project::new("lsp-outline");
    project.write("main.phos", "def disk_only():\n    print(0)\n");
    let root = file_uri(&project.0);
    let uri = format!("{root}/main.phos");
    let other = "untitled:second";
    let original = concat!(
        "# decoy ANSWER Record inspect calculate\n",
        "import .missing\n",
        "ANSWER := 7\n",
        "type Alias Int\n",
        "type Record all:\n",
        "    value Int\n",
        "type Choice one:\n",
        "    Empty\n",
        "def Record.inspect(self):\n",
        "    print(\"inspect\")\n",
        "def calculate():\n",
        "    local := missing_name()\n",
    );
    let invalid_edit = r#"[{"range":{"start":{"line":1,"character":12},"end":{"line":1,"character":12}},"text":"X"}]"#;
    let valid_crlf = "def recover():\r\n    print(\"😀\")\r\n";
    let messages = vec![
        outline_request(10, &uri),
        opened(&uri, 1, original),
        outline_request(11, &uri),
        opened(other, 1, "def independent():\n    unknown_name()\n"),
        outline_request(12, other),
        outline_request(13, &uri),
        replaced(&uri, 2, "def broken(\n"),
        outline_request(14, &uri),
        replaced(&uri, 1, original),
        outline_request(15, &uri),
        replaced(&uri, 3, valid_crlf),
        outline_request(16, &uri),
        changed(&uri, "4", invalid_edit),
        outline_request(17, &uri),
        replaced(&uri, 3, valid_crlf),
        outline_request(18, &uri),
        replaced(&uri, 5, "def next_name():\n    print(1)\n"),
        outline_request(19, &uri),
        changed(&uri, "\"malformed\"", "[]"),
        outline_request(20, &uri),
        replaced(&uri, 6, "def final_name():\n    print(1)\n"),
        outline_request(21, &uri),
        closed(&uri),
        outline_request(22, &uri),
        outline_request(23, other),
        outline_request(24, ""),
        r#"{"jsonrpc":"2.0","id":25,"method":"textDocument/documentSymbol","params":{}}"#
            .to_owned(),
        r#"{"jsonrpc":"2.0","id":26,"method":"textDocument/definition","params":{}}"#.to_owned(),
        replaced(other, 2, "def limited():\n    print(f\"{value}\")\n"),
        outline_request(27, other),
    ];
    let frames = graph_session_frames(&project, &[&root], messages);
    let reply = |id| {
        let matched: Vec<_> = frames
            .iter()
            .filter(|message| message.get("id").and_then(JsonValue::as_u64) == Some(id))
            .collect();
        assert_eq!(matched.len(), 1, "{id}: {matched:?}");
        matched[0]
    };
    let result = |id| reply(id).get("result").unwrap().as_array().unwrap();
    for id in [10, 14, 15, 17, 18, 20, 22, 27] {
        assert!(result(id).is_empty(), "{id}: {:?}", result(id));
    }
    type ExpectedSymbol<'a> = (&'a str, u64, u64, u64, u64, Option<&'a str>);
    let check = |id, source_uri: &str, expected: &[ExpectedSymbol<'_>]| {
        let results = result(id);
        assert_eq!(results.len(), expected.len(), "{id}: {results:?}");
        for (symbol, (name, kind, line, start, end, container)) in results.iter().zip(expected) {
            assert_eq!(symbol.get("name").and_then(JsonValue::as_str), Some(*name));
            assert_eq!(symbol.get("kind").and_then(JsonValue::as_u64), Some(*kind));
            assert_eq!(
                symbol.get("containerName").and_then(JsonValue::as_str),
                *container
            );
            let location = symbol.get("location").unwrap();
            assert_eq!(
                location.get("uri").and_then(JsonValue::as_str),
                Some(source_uri)
            );
            let range = location.get("range").unwrap();
            for (key, character) in [("start", start), ("end", end)] {
                let position = range.get(key).unwrap();
                assert_eq!(
                    position.get("line").and_then(JsonValue::as_u64),
                    Some(*line)
                );
                assert_eq!(
                    position.get("character").and_then(JsonValue::as_u64),
                    Some(*character)
                );
            }
        }
    };
    let original_expected = [
        ("ANSWER", 14, 2, 0, 6, None),
        ("Record", 5, 4, 5, 11, None),
        ("Choice", 10, 6, 5, 11, None),
        ("inspect", 6, 8, 11, 18, Some("Record")),
        ("calculate", 12, 10, 4, 13, None),
    ];
    for id in [11, 13] {
        check(id, &uri, &original_expected);
    }
    for id in [12, 23] {
        check(id, other, &[("independent", 12, 0, 4, 15, None)]);
    }
    check(16, &uri, &[("recover", 12, 0, 4, 11, None)]);
    check(19, &uri, &[("next_name", 12, 0, 4, 13, None)]);
    check(21, &uri, &[("final_name", 12, 0, 4, 14, None)]);
    for (id, code) in [
        (24, -32602.0),
        (25, -32602.0),
        (26, if cfg!(unix) { -32602.0 } else { -32601.0 }),
    ] {
        assert!(
            matches!(reply(id).get("error").unwrap().get("code"), Some(JsonValue::Number(n)) if *n == code)
        );
    }
    assert_eq!(
        std::fs::read_to_string(project.0.join("main.phos")).unwrap(),
        "def disk_only():\n    print(0)\n"
    );
    assert!(!project.0.join("no-cache").exists());
}

#[test]
fn lsp_document_outline_honors_client_symbol_kind_set() {
    let project = Project::new("lsp-outline-kinds");
    let uri = "untitled:kinds";
    for (capabilities, expected) in [
        (
            r#"{"textDocument":{"documentSymbol":{"symbolKind":{"valueSet":[5,6,10,12,14,23]}}}}"#,
            vec![
                ("Record", 23),
                ("Choice", 10),
                ("ANSWER", 14),
                ("inspect", 6),
                ("calculate", 12),
            ],
        ),
        (
            r#"{"textDocument":{"documentSymbol":{"symbolKind":{"valueSet":[5,12]}}}}"#,
            vec![("Record", 5), ("inspect", 12), ("calculate", 12)],
        ),
        (
            r#"{"textDocument":{"documentSymbol":{"symbolKind":{"valueSet":[]}}}}"#,
            vec![],
        ),
    ] {
        let frames = graph_session_frames_with_caps(
            &project,
            &[],
            vec![
                opened(
                    uri,
                    1,
                    "type Record all:\n    value Int\ntype Choice one:\n    Empty\nANSWER := 7\ndef Record.inspect(self):\n    print(0)\ndef calculate():\n    print(1)\n",
                ),
                outline_request(10, uri),
            ],
            capabilities,
        );
        let result = frames
            .iter()
            .find(|frame| frame.get("id").and_then(JsonValue::as_u64) == Some(10))
            .unwrap()
            .get("result")
            .unwrap()
            .as_array()
            .unwrap();
        let actual: Vec<_> = result
            .iter()
            .map(|symbol| {
                (
                    symbol.get("name").and_then(JsonValue::as_str).unwrap(),
                    symbol.get("kind").and_then(JsonValue::as_u64).unwrap(),
                )
            })
            .collect();
        assert_eq!(actual, expected);
        for method in result
            .iter()
            .filter(|symbol| symbol.get("name").and_then(JsonValue::as_str) == Some("inspect"))
        {
            assert_eq!(
                method.get("containerName").and_then(JsonValue::as_str),
                Some("Record")
            );
        }
    }
}

fn hover_request(id: u32, uri: &str, line: u32, character: u32) -> String {
    format!(
        r#"{{"jsonrpc":"2.0","id":{id},"method":"textDocument/hover","params":{{"textDocument":{{"uri":{}}},"position":{{"line":{line},"character":{character}}}}}}}"#,
        quoted(uri)
    )
}

#[test]
fn lsp_hover_is_exact_typed_declaration_syntax_in_coherent_buffer_only() {
    let project = Project::new("lsp-declaration-hover");
    project.write("main.phos", "DISK Str := \"never read\"\n");
    project.write("unopened.phos", "TITLE Str := \"disk only\"\n");
    let root = file_uri(&project.0);
    let uri = format!("{root}/main.phos");
    let alias = format!("{root}/%6dain.phos");
    let unopened = format!("{root}/unopened.phos");
    let other = "untitled:other-hover";
    let source = concat!(
        "# TITLE label decoy\r\n",
        "TITLE Str := \"😀\"\r\n",
        "COUNT := 7\r\n",
        "def label(value Str!read) -> Str:\r\n",
        "    return value\r\n",
        "def plain():\r\n",
        "    print(label(TITLE))\r\n",
        "type Record all:\r\n",
        "    value Int\r\n",
        "def Record.inspect(self) -> Int:\r\n",
        "    return self.value\r\n",
        "def semantic() -> Int:\r\n",
        "    return missing_name\r\n",
    );
    let replacement =
        "TITLE Str := \"😀\"\n\ndef next_label(value Str!read) -> Str:\n    return value\n";
    let bad_edit = r#"[{"range":{"start":{"line":0,"character":15},"end":{"line":0,"character":15}},"text":"X"}]"#;
    let messages = vec![
        hover_request(10, &uri, 0, 0),
        hover_request(11, &unopened, 0, 0),
        opened(&uri, 1, source),
        hover_request(12, &uri, 1, 0),
        hover_request(13, &uri, 1, 4),
        hover_request(14, &uri, 1, 5),
        hover_request(15, &uri, 1, 6),
        hover_request(16, &uri, 1, 15),
        hover_request(17, &uri, 1, 100),
        hover_request(18, &uri, 200, 0),
        hover_request(19, &uri, 3, 4),
        hover_request(20, &uri, 3, 8),
        hover_request(21, &uri, 3, 9),
        hover_request(22, &uri, 3, 11),
        hover_request(23, &uri, 6, 10),
        hover_request(24, &uri, 6, 16),
        hover_request(25, &uri, 0, 2),
        hover_request(26, &uri, 2, 0),
        hover_request(27, &uri, 5, 4),
        hover_request(28, &uri, 9, 11),
        hover_request(29, &uri, 11, 4),
        hover_request(30, &alias, 1, 0),
        opened(other, 1, "TITLE Int := 17\n"),
        hover_request(31, other, 0, 3),
        hover_request(32, &uri, 1, 3),
        replaced(&uri, 2, "def broken(\n"),
        hover_request(33, &uri, 0, 4),
        replaced(&uri, 1, source),
        hover_request(34, &uri, 1, 0),
        replaced(&uri, 3, replacement),
        hover_request(35, &uri, 2, 4),
        hover_request(36, &uri, 2, 14),
        changed(&uri, "4", bad_edit),
        hover_request(37, &uri, 0, 0),
        replaced(&uri, 3, replacement),
        hover_request(38, &uri, 2, 4),
        replaced(&uri, 5, "TITLE U8 := 7\n"),
        hover_request(39, &uri, 0, 2),
        changed(&uri, "\"malformed\"", "[]"),
        hover_request(40, &uri, 0, 2),
        replaced(&uri, 6, "TITLE Int := 9\n"),
        hover_request(41, &uri, 0, 2),
        closed(&uri),
        hover_request(42, &uri, 0, 0),
        hover_request(43, other, 0, 0),
        hover_request(44, "", 0, 0),
        r#"{"jsonrpc":"2.0","id":45,"method":"textDocument/hover","params":{"textDocument":{"uri":"untitled:other-hover"},"position":{"line":-1,"character":0}}}"#.to_owned(),
        r#"{"jsonrpc":"2.0","id":46,"method":"textDocument/hover","params":{"textDocument":{"uri":"untitled:other-hover"},"position":{"line":0,"character":0.5}}}"#.to_owned(),
        r#"{"jsonrpc":"2.0","id":47,"method":"textDocument/hover","params":{"textDocument":{"uri":"untitled:other-hover"},"position":{"line":0}}}"#.to_owned(),
        r#"{"jsonrpc":"2.0","id":48,"method":"textDocument/definition","params":{}}"#.to_owned(),
        replaced(other, 2, "def format_value() -> Str:\n    return f\"{value}\"\n"),
        hover_request(49, other, 0, 4),
        replaced(other, 3, "def!rs foreign_value() -> Int:\n    rs:\n        1\n"),
        hover_request(50, other, 0, 7),
        replaced(other, 4, "def multi(\n    value Str\n) -> Str:\n    return value\n"),
        hover_request(51, other, 0, 4),
        replaced(other, 5, "def label() -> pkg:Container[\n    Int\n]:\n    return missing\n"),
        hover_request(52, other, 0, 4),
    ];
    let frames = graph_session_frames_with_caps(
        &project,
        &[&root],
        messages,
        r#"{"textDocument":{"hover":{"contentFormat":["plaintext"]}}}"#,
    );
    let reply = |id| {
        let matched: Vec<_> = frames
            .iter()
            .filter(|message| message.get("id").and_then(JsonValue::as_u64) == Some(id))
            .collect();
        assert_eq!(matched.len(), 1, "{id}: {matched:?}");
        matched[0]
    };
    assert_eq!(
        reply(1)
            .get("result")
            .unwrap()
            .get("capabilities")
            .unwrap()
            .get("hoverProvider")
            .and_then(JsonValue::as_bool),
        Some(true)
    );
    let check = |id, header: &str, line, start, end| {
        let result = reply(id).get("result").unwrap();
        let contents = result.get("contents").unwrap();
        assert_eq!(
            contents.get("kind").and_then(JsonValue::as_str),
            Some("plaintext")
        );
        assert_eq!(
            contents.get("value").and_then(JsonValue::as_str),
            Some(format!("Deklaration (Syntax, nicht typgeprüft):\n\n{header}").as_str())
        );
        let range = result.get("range").unwrap();
        for (key, character) in [("start", start), ("end", end)] {
            let pos = range.get(key).unwrap();
            assert_eq!(pos.get("line").and_then(JsonValue::as_u64), Some(line));
            assert_eq!(
                pos.get("character").and_then(JsonValue::as_u64),
                Some(character)
            );
        }
    };
    for id in [12, 13, 32] {
        check(id, "TITLE Str", 1, 0, 5);
    }
    for id in [19, 20] {
        check(id, "def label(value Str!read) -> Str", 3, 4, 9);
    }
    check(29, "def semantic() -> Int", 11, 4, 12);
    for id in [31, 43] {
        check(id, "TITLE Int", 0, 0, 5);
    }
    check(35, "def next_label(value Str!read) -> Str", 2, 4, 14);
    check(39, "TITLE U8", 0, 0, 5);
    check(41, "TITLE Int", 0, 0, 5);
    for id in [
        10, 11, 14, 15, 16, 17, 18, 21, 22, 23, 24, 25, 26, 27, 28, 30, 33, 34, 36, 37, 38, 40, 42,
        49, 50, 51, 52,
    ] {
        assert!(
            matches!(reply(id).get("result"), Some(JsonValue::Null)),
            "{id}: {:?}",
            reply(id)
        );
    }
    assert!(matches!(reply(52).get("result"), Some(JsonValue::Null)));
    for (id, code) in [
        (44, -32602.0),
        (45, -32602.0),
        (46, -32602.0),
        (47, -32602.0),
        (48, if cfg!(unix) { -32602.0 } else { -32601.0 }),
    ] {
        assert!(
            matches!(reply(id).get("error").unwrap().get("code"), Some(JsonValue::Number(n)) if *n == code),
            "{id}: {:?}",
            reply(id)
        );
    }
    assert_eq!(
        std::fs::read_to_string(project.0.join("main.phos")).unwrap(),
        "DISK Str := \"never read\"\n"
    );
    assert_eq!(
        std::fs::read_to_string(project.0.join("unopened.phos")).unwrap(),
        "TITLE Str := \"disk only\"\n"
    );
    assert!(!project.0.join("no-cache").exists());
}

#[test]
fn lsp_hover_negotiates_plaintext_without_guessing_other_formats() {
    let project = Project::new("lsp-hover-formats");
    let uri = "untitled:format";
    for (capabilities, enabled) in [
        ("{}", false),
        (
            r#"{"textDocument":{"hover":{"contentFormat":["plaintext","markdown"]}}}"#,
            true,
        ),
        (
            r#"{"textDocument":{"hover":{"contentFormat":["markdown"]}}}"#,
            false,
        ),
        (r#"{"textDocument":{"hover":{"contentFormat":[]}}}"#, false),
        (
            r#"{"textDocument":{"hover":{"contentFormat":"plaintext"}}}"#,
            false,
        ),
        (
            r#"{"textDocument":{"hover":{"contentFormat":[true,"plaintext"]}}}"#,
            false,
        ),
    ] {
        let frames = graph_session_frames_with_caps(
            &project,
            &[],
            vec![
                opened(uri, 1, "TITLE Str := \"text\"\n"),
                hover_request(10, uri, 0, 2),
            ],
            capabilities,
        );
        assert_eq!(
            frames[0]
                .get("result")
                .unwrap()
                .get("capabilities")
                .unwrap()
                .get("hoverProvider")
                .and_then(JsonValue::as_bool),
            Some(enabled)
        );
        let reply = frames
            .iter()
            .find(|frame| frame.get("id").and_then(JsonValue::as_u64) == Some(10))
            .unwrap()
            .get("result")
            .unwrap();
        if enabled {
            assert_eq!(
                reply
                    .get("contents")
                    .unwrap()
                    .get("kind")
                    .and_then(JsonValue::as_str),
                Some("plaintext")
            );
        } else {
            assert!(matches!(reply, JsonValue::Null));
        }
    }
}

fn definition_request(id: u32, uri: &str, line: u32, character: u32) -> String {
    format!(
        r#"{{"jsonrpc":"2.0","id":{id},"method":"textDocument/definition","params":{{"textDocument":{{"uri":{}}},"position":{{"line":{line},"character":{character}}}}}}}"#,
        quoted(uri)
    )
}

#[test]
fn lsp_definition_uses_checker_scope_and_coherent_rooted_buffer() {
    let project = Project::new("lsp-local-definition");
    project.write("main.phos", "def disk_only() -> Int:\n    return 99\n");
    let root = "file:///virtual/work";
    let uri = "file:///virtual/work/main.phos";
    let alias = "file:///virtual/work/%6dain.phos";
    let outside = "file:///virtual/work2/main.phos";
    let source = concat!(
        "# value other word decoy\r\n",
        "def choose(item Int) -> Int:\r\n",
        "    value := item\r\n",
        "    other := value + 1\r\n",
        "    return other\r\n",
        "def sibling() -> Int:\r\n",
        "    value Int := 7\r\n",
        "    return value\r\n",
        "def label() -> Bool:\r\n",
        "    word Str := \"😀\"\r\n",
        "    return \"😀\" == word\r\n",
        "def unresolved() -> Int:\r\n",
        "    return missing_name\r\n",
    );
    let newer = "def choose() -> Int:\n\n    next_value := 7\n    return next_value\n";
    let messages = vec![
        definition_request(10, uri, 3, 13), // not open
        opened(uri, 1, source),
        definition_request(11, uri, 3, 13), // value in first function
        definition_request(12, uri, 3, 17), // last character
        definition_request(13, uri, 3, 18), // half-open end
        definition_request(14, uri, 4, 11), // other
        definition_request(15, uri, 7, 11), // sibling's value
        definition_request(16, uri, 10, 19), // after astral character
        definition_request(17, uri, 10, 13), // half-surrogate
        definition_request(18, uri, 2, 13), // parameter read
        definition_request(19, uri, 2, 4), // declaration not read
        definition_request(20, uri, 0, 2), // comment
        definition_request(21, uri, 10, 100), // past end
        definition_request(22, uri, 12, 11), // unknown identifier
        opened(outside, 1, source),
        definition_request(23, outside, 3, 13),
        opened(alias, 1, "def broken(\n"),
        definition_request(24, uri, 3, 13), // ambiguous logical path
        changed(alias, "\"malformed\"", "[]"),
        definition_request(25, uri, 3, 13), // unavailable alias still ambiguous
        closed(alias),
        definition_request(26, uri, 3, 13),
        replaced(uri, 2, newer),
        definition_request(27, uri, 3, 11),
        replaced(uri, 1, source), // stale ignored
        definition_request(28, uri, 3, 11),
        changed(uri, "3", r#"[{"range":{"start":{"line":99,"character":0},"end":{"line":99,"character":0}},"text":"x"}]"#),
        definition_request(29, uri, 3, 11),
        replaced(uri, 4, newer),
        definition_request(30, uri, 3, 11),
        changed(uri, "\"bad\"", "[]"),
        definition_request(31, uri, 3, 11),
        replaced(uri, 5, "def choose() -> Int:\n    value := 1\n    other := value\n    value := 2\n    return other\n"),
        definition_request(32, uri, 2, 13), // earlier read discarded on checker error
        replaced(uri, 6, "def choose() -> Int:\n    value := 1\n    return call(value)\n"),
        definition_request(33, uri, 2, 16), // unsupported call
        replaced(uri, 7, "import .leaf\ndef choose() -> Int:\n    value := 1\n    return value\n"),
        definition_request(34, uri, 3, 11), // imports unsupported
        replaced(uri, 8, "def choose() -> Int:\n    value := 1\n    if true:\n        return value\n    return value\n"),
        definition_request(35, uri, 4, 11), // outer binding after branch
        replaced(uri, 9, newer),
        definition_request(36, uri, 3, 11),
        closed(uri),
        definition_request(37, uri, 3, 11),
        r#"{"jsonrpc":"2.0","id":38,"method":"textDocument/definition","params":{"textDocument":{"uri":"file:///virtual/work/main.phos"},"position":{"line":0,"character":-1}}}"#.into(),
        r#"{"jsonrpc":"2.0","id":39,"method":"textDocument/definition","params":{}}"#.into(),
    ];
    let frames = graph_session_frames(&project, &[root], messages);
    let reply = |id| {
        let matches: Vec<_> = frames
            .iter()
            .filter(|message| message.get("id").and_then(JsonValue::as_u64) == Some(id))
            .collect();
        assert_eq!(matches.len(), 1, "{id}: {matches:?}");
        matches[0]
    };
    for (id, line, start, end) in [
        (11, 2, 4, 9),
        (12, 2, 4, 9),
        (14, 3, 4, 9),
        (15, 6, 4, 9),
        (16, 9, 4, 8),
        (18, 1, 11, 15),
        (26, 2, 4, 9),
        (27, 2, 4, 14),
        (28, 2, 4, 14),
        (30, 2, 4, 14),
        (35, 1, 4, 9),
        (36, 2, 4, 14),
    ] {
        let result = reply(id).get("result").unwrap();
        assert_eq!(
            result.get("uri").and_then(JsonValue::as_str),
            Some(uri),
            "{id}: {result:?}"
        );
        let range = result.get("range").unwrap();
        for (key, character) in [("start", start), ("end", end)] {
            let position = range.get(key).unwrap();
            assert_eq!(
                position.get("line").and_then(JsonValue::as_u64),
                Some(line),
                "{id}"
            );
            assert_eq!(
                position.get("character").and_then(JsonValue::as_u64),
                Some(character),
                "{id}"
            );
        }
    }
    for id in [
        10, 13, 17, 19, 20, 21, 22, 23, 24, 25, 29, 31, 32, 33, 34, 37,
    ] {
        assert!(
            matches!(reply(id).get("result"), Some(JsonValue::Null)),
            "{id}: {:?}",
            reply(id)
        );
    }
    for id in [38, 39] {
        assert!(
            matches!(reply(id).get("error").unwrap().get("code"), Some(JsonValue::Number(n)) if *n == -32602.0)
        );
    }
    assert_eq!(
        std::fs::read_to_string(project.0.join("main.phos")).unwrap(),
        "def disk_only() -> Int:\n    return 99\n"
    );
}

#[cfg(unix)]
#[test]
fn lsp_definition_never_substitutes_disk_or_unopened_sources() {
    let project = Project::new("lsp-definition-disk");
    project.write(
        "main.phos",
        "def choose() -> Int:\n    disk_value := 1\n    return disk_value\n",
    );
    project.write(
        "other.phos",
        "def choose() -> Int:\n    disk_value := 1\n    return disk_value\n",
    );
    let root = file_uri(&project.0);
    let uri = format!("{root}/main.phos");
    let other = format!("{root}/other.phos");
    let frames = graph_session_frames(
        &project,
        &[&root],
        vec![
            definition_request(10, &uri, 2, 11),
            opened(
                &uri,
                1,
                "def choose() -> Int:\n    memory_value := 2\n    return memory_value\n",
            ),
            definition_request(11, &uri, 2, 11),
            definition_request(12, &other, 2, 11),
            closed(&uri),
            definition_request(13, &uri, 2, 11),
        ],
    );
    let reply = |id| {
        frames
            .iter()
            .find(|frame| frame.get("id").and_then(JsonValue::as_u64) == Some(id))
            .unwrap()
            .get("result")
            .unwrap()
    };
    for id in [10, 12, 13] {
        assert!(matches!(reply(id), JsonValue::Null));
    }
    let result = reply(11);
    assert_eq!(
        result.get("uri").and_then(JsonValue::as_str),
        Some(uri.as_str())
    );
    let range = result.get("range").unwrap();
    assert_eq!(
        range
            .get("start")
            .unwrap()
            .get("line")
            .and_then(JsonValue::as_u64),
        Some(1)
    );
    assert_eq!(
        range
            .get("start")
            .unwrap()
            .get("character")
            .and_then(JsonValue::as_u64),
        Some(4)
    );
    assert_eq!(
        range
            .get("end")
            .unwrap()
            .get("character")
            .and_then(JsonValue::as_u64),
        Some(16)
    );
    assert_eq!(
        std::fs::read_to_string(project.0.join("main.phos")).unwrap(),
        "def choose() -> Int:\n    disk_value := 1\n    return disk_value\n"
    );
}

#[test]
fn lsp_parameter_definition_returns_exact_distinct_name_ranges() {
    let project = Project::new("lsp-parameter-definition");
    let root = "file:///virtual/work";
    let uri = "file:///virtual/work/params.phos";
    let source = concat!(
        "# item decoy\r\n",
        "def choose(item Str) -> Bool:\r\n",
        "    return \"😀\" == item\r\n",
        "def sibling(item Int) -> Int:\r\n",
        "    return item\r\n",
    );
    let newer = "def choose(other Int) -> Int:\n    return other\n";
    let frames = graph_session_frames(
        &project,
        &[root],
        vec![
            opened(uri, 1, source),
            definition_request(10, uri, 2, 19),
            definition_request(11, uri, 2, 22),
            definition_request(12, uri, 2, 23),
            definition_request(13, uri, 2, 13),
            definition_request(14, uri, 4, 11),
            definition_request(15, uri, 1, 11),
            definition_request(16, uri, 0, 2),
            changed(
                uri,
                "2",
                r#"[{"range":{"start":{"line":2,"character":13},"end":{"line":2,"character":13}},"text":"x"}]"#,
            ),
            definition_request(17, uri, 2, 19),
            replaced(uri, 1, source),
            definition_request(18, uri, 2, 19),
            replaced(uri, 3, newer),
            definition_request(19, uri, 1, 11),
            closed(uri),
            definition_request(20, uri, 1, 11),
        ],
    );
    let reply = |id| {
        let matches: Vec<_> = frames
            .iter()
            .filter(|frame| frame.get("id").and_then(JsonValue::as_u64) == Some(id))
            .collect();
        assert_eq!(matches.len(), 1);
        matches[0].get("result").unwrap()
    };
    for (id, line, start, end) in [
        (10, 1, 11, 15),
        (11, 1, 11, 15),
        (14, 3, 12, 16),
        (19, 0, 11, 16),
    ] {
        let result = reply(id);
        assert_eq!(result.get("uri").and_then(JsonValue::as_str), Some(uri));
        let range = result.get("range").unwrap();
        for (key, character) in [("start", start), ("end", end)] {
            let position = range.get(key).unwrap();
            assert_eq!(
                position.get("line").and_then(JsonValue::as_u64),
                Some(line),
                "{id}"
            );
            assert_eq!(
                position.get("character").and_then(JsonValue::as_u64),
                Some(character),
                "{id}"
            );
        }
    }
    for id in [12, 13, 15, 16, 17, 18, 20] {
        assert!(
            matches!(reply(id), JsonValue::Null),
            "{id}: {:?}",
            reply(id)
        );
    }
}

#[test]
fn lsp_definition_resolves_nested_and_sibling_if_scopes() {
    let project = Project::new("lsp-if-definition");
    let root = "file:///virtual/work";
    let uri = "file:///virtual/work/branches.phos";
    let source = concat!(
        "def choose(flag Bool, item Int) -> Int:\n",
        "    outer := item\n",
        "    if flag:\n",
        "        value := outer\n",
        "        if flag:\n",
        "            inner := value\n",
        "            return inner\n",
        "        return value\n",
        "    elseif flag:\n",
        "        value := 2\n",
        "        return value\n",
        "    else:\n",
        "        value := 3\n",
        "        return value\n",
        "    return value\n",
    );
    let frames = graph_session_frames(
        &project,
        &[root],
        vec![
            opened(uri, 1, source),
            definition_request(10, uri, 1, 13), // formal parameter
            definition_request(11, uri, 2, 7),  // if condition
            definition_request(12, uri, 3, 17), // outer binding
            definition_request(13, uri, 4, 11), // nested condition
            definition_request(14, uri, 5, 21), // enclosing branch name
            definition_request(15, uri, 6, 19), // nested branch name
            definition_request(16, uri, 7, 15), // enclosing branch restored
            definition_request(17, uri, 8, 11), // elseif condition
            definition_request(18, uri, 10, 15), // distinct sibling
            definition_request(19, uri, 13, 15), // else sibling
            definition_request(20, uri, 14, 11), // branch name not in scope
            replaced(
                uri,
                2,
                "def choose(flag Bool) -> Int:\n    value := 1\n    if flag:\n        value := 2\n        return value\n    return value\n",
            ),
            definition_request(21, uri, 2, 7), // entire set discarded on shadowing
            replaced(
                uri,
                3,
                "def choose(flag Bool) -> Int:\n    value := 1\n    if flag:\n        return value\n    else:\n        return call(value)\n",
            ),
            definition_request(22, uri, 3, 15), // entire set discarded on unsupported sibling
            replaced(uri, 4, source),
            definition_request(23, uri, 13, 15), // new coherent snapshot
            closed(uri),
            definition_request(24, uri, 13, 15),
        ],
    );
    let reply = |id| {
        let matches: Vec<_> = frames
            .iter()
            .filter(|frame| frame.get("id").and_then(JsonValue::as_u64) == Some(id))
            .collect();
        assert_eq!(matches.len(), 1);
        matches[0].get("result").unwrap()
    };
    for (id, line, start, end) in [
        (10, 0, 22, 26),
        (11, 0, 11, 15),
        (12, 1, 4, 9),
        (13, 0, 11, 15),
        (14, 3, 8, 13),
        (15, 5, 12, 17),
        (16, 3, 8, 13),
        (17, 0, 11, 15),
        (18, 9, 8, 13),
        (19, 12, 8, 13),
        (23, 12, 8, 13),
    ] {
        let result = reply(id);
        assert_eq!(
            result.get("uri").and_then(JsonValue::as_str),
            Some(uri),
            "{id}: {result:?}"
        );
        let range = result.get("range").unwrap();
        for (key, character) in [("start", start), ("end", end)] {
            let position = range.get(key).unwrap();
            assert_eq!(
                position.get("line").and_then(JsonValue::as_u64),
                Some(line),
                "{id}"
            );
            assert_eq!(
                position.get("character").and_then(JsonValue::as_u64),
                Some(character),
                "{id}"
            );
        }
    }
    for id in [20, 21, 22, 24] {
        assert!(
            matches!(reply(id), JsonValue::Null),
            "{id}: {:?}",
            reply(id)
        );
    }
}

#[test]
fn lsp_definition_resolves_plain_local_assignment_targets_only() {
    let project = Project::new("lsp-assignment-definition");
    let root = "file:///virtual/work";
    let uri = "file:///virtual/work/assignment.phos";
    let source = concat!(
        "def choose(item Int) -> Int:\r\n",
        "    value := 1\r\n",
        "    value = value + item\r\n",
        "    item = 2\r\n",
        "    return value\r\n",
    );
    let frames = graph_session_frames(
        &project,
        &[root],
        vec![
            opened(uri, 1, source),
            definition_request(10, uri, 2, 4),
            definition_request(11, uri, 2, 8),
            definition_request(12, uri, 2, 9),
            definition_request(13, uri, 2, 12),
            definition_request(14, uri, 2, 20),
            definition_request(15, uri, 3, 4),
            definition_request(16, uri, 4, 11),
            replaced(
                uri,
                2,
                "def choose() -> Int:\n    value := 1\n    value = value + 1\n    missing = 0\n    return value\n",
            ),
            definition_request(17, uri, 2, 4),
            replaced(
                uri,
                3,
                "def choose() -> Int:\n    value := 1\n    value += 2\n    return value\n",
            ),
            definition_request(18, uri, 2, 4),
            replaced(uri, 4, source),
            definition_request(19, uri, 2, 4),
            closed(uri),
            definition_request(20, uri, 2, 4),
        ],
    );
    let reply = |id| {
        let matches: Vec<_> = frames
            .iter()
            .filter(|frame| frame.get("id").and_then(JsonValue::as_u64) == Some(id))
            .collect();
        assert_eq!(matches.len(), 1);
        matches[0].get("result").unwrap()
    };
    for (id, line, start, end) in [
        (10, 1, 4, 9),
        (11, 1, 4, 9),
        (13, 1, 4, 9),
        (14, 0, 11, 15),
        (16, 1, 4, 9),
        (19, 1, 4, 9),
    ] {
        let result = reply(id);
        assert_eq!(
            result.get("uri").and_then(JsonValue::as_str),
            Some(uri),
            "{id}: {result:?}"
        );
        let range = result.get("range").unwrap();
        for (key, character) in [("start", start), ("end", end)] {
            let position = range.get(key).unwrap();
            assert_eq!(
                position.get("line").and_then(JsonValue::as_u64),
                Some(line),
                "{id}"
            );
            assert_eq!(
                position.get("character").and_then(JsonValue::as_u64),
                Some(character),
                "{id}"
            );
        }
    }
    for id in [12, 15, 17, 18, 20] {
        assert!(
            matches!(reply(id), JsonValue::Null),
            "{id}: {:?}",
            reply(id)
        );
    }
}

fn formatting_request(id: u32, uri: &str, options: &str) -> String {
    format!(
        r#"{{"jsonrpc":"2.0","id":{id},"method":"textDocument/formatting","params":{{"textDocument":{{"uri":{}}},"options":{options}}}}}"#,
        quoted(uri)
    )
}

#[test]
fn lsp_formatting_uses_exact_open_snapshot_and_native_formatter_without_writes() {
    let project = Project::new("lsp-format-snapshots");
    let original = "import:\r\n  math\r\n# 😀";
    let fixed = "import:\r\n    math\r\n# 😀";
    let trailing = "import:\n  math\n";
    let fixed_trailing = "import:\n    math\n";
    project.write("main.phos", "DISK Str := \"do not read or write\"\n");
    project.write("reference.phos", original);
    let native = project.invoke("fmt", &["reference.phos"]);
    assert!(native.status.success(), "{native:?}");
    assert_eq!(
        std::fs::read_to_string(project.0.join("reference.phos")).unwrap(),
        fixed
    );
    let uri = file_uri(&project.0.join("main.phos"));
    let alias = uri.replace("main.phos", "%6dain.phos");
    let unopened = file_uri(&project.0.join("reference.phos"));
    let other = "untitled:formatting";
    let opts = r#"{"tabSize":2,"insertSpaces":false,"insertFinalNewline":true}"#;
    let request = |id, uri: &str| formatting_request(id, uri, opts);
    let frames = graph_session_frames(&project, &[], vec![
        request(10, &uri),
        request(11, &unopened),
        opened(&uri, 1, original),
        request(12, &uri),
        request(13, &uri), // no hidden edit to the stored buffer
        opened(&alias, 1, trailing),
        request(14, &alias),
        request(15, &uri), // exact URI, not alias substitution
        replaced(&uri, 2, fixed),
        request(16, &uri),
        replaced(&uri, 1, original),
        request(17, &uri), // stale ignored
        replaced(&uri, 3, "import:\n  math\ndef missing("),
        request(18, &uri),
        replaced(&uri, 4, original),
        changed(&uri, "5", "[]"),
        request(19, &uri),
        replaced(&uri, 4, original),
        request(20, &uri), // stale cannot recover
        replaced(&uri, 6, trailing),
        request(21, &uri),
        replaced(&uri, 7, "import:\r  math"),
        request(22, &uri),
        replaced(&uri, 8, original),
        request(23, &uri),
        closed(&uri),
        request(24, &uri),
        request(25, &alias),
        opened(other, 1, original),
        request(26, other),
        replaced(other, 2, "TITLE := f\"{value}\"\n"),
        request(27, other),
        formatting_request(28, &alias, r#"{"tabSize":0,"insertSpaces":true}"#),
        formatting_request(29, &alias, r#"{"tabSize":2,"insertSpaces":"yes"}"#),
        formatting_request(30, &alias, r#"{"tabSize":1.5,"insertSpaces":true}"#),
        r#"{"jsonrpc":"2.0","id":31,"method":"textDocument/formatting","params":{"textDocument":{}}}"#.to_owned(),
    ]);
    let reply = |id| {
        let matches: Vec<_> = frames
            .iter()
            .filter(|frame| frame.get("id").and_then(JsonValue::as_u64) == Some(id))
            .collect();
        assert_eq!(matches.len(), 1, "{id}: {matches:?}");
        matches[0]
    };
    assert_eq!(
        reply(1)
            .get("result")
            .unwrap()
            .get("capabilities")
            .unwrap()
            .get("documentFormattingProvider")
            .and_then(JsonValue::as_bool),
        Some(true)
    );
    let check = |id, text: &str, line, character| {
        let [edit] = reply(id)
            .get("result")
            .unwrap()
            .as_array()
            .unwrap()
            .as_slice()
        else {
            panic!("expected one edit for {id}")
        };
        assert_eq!(edit.get("newText").and_then(JsonValue::as_str), Some(text));
        let range = edit.get("range").unwrap();
        for (key, row, col) in [("start", 0, 0), ("end", line, character)] {
            let position = range.get(key).unwrap();
            assert_eq!(position.get("line").and_then(JsonValue::as_u64), Some(row));
            assert_eq!(
                position.get("character").and_then(JsonValue::as_u64),
                Some(col)
            );
        }
    };
    for id in [12, 13, 15, 23, 26] {
        check(id, fixed, 2, 4);
    }
    for id in [14, 21, 25] {
        check(id, fixed_trailing, 2, 0);
    }
    for id in [10, 11, 16, 17, 18, 19, 20, 22, 24, 27] {
        assert!(
            reply(id)
                .get("result")
                .unwrap()
                .as_array()
                .unwrap()
                .is_empty(),
            "{id}"
        );
    }
    for id in 28..=31 {
        assert!(
            matches!(reply(id).get("error").unwrap().get("code"), Some(JsonValue::Number(n)) if *n == -32602.0)
        );
    }
    assert_eq!(
        std::fs::read_to_string(project.0.join("main.phos")).unwrap(),
        "DISK Str := \"do not read or write\"\n"
    );
    assert_eq!(
        std::fs::read_to_string(project.0.join("reference.phos")).unwrap(),
        fixed
    );
    assert!(!project.0.join("no-cache").exists());
}

#[cfg(unix)]
#[test]
fn lsp_relative_import_definition_uses_ready_unique_observed_targets_only() {
    let project = Project::new("lsp-relative-definition");
    project.write("leaf.phos", "def disk_only():\n    print(0)\n");
    let root = file_uri(&project.0);
    let source = format!("{root}/main.phos");
    let target = format!("{root}/leaf.phos");
    let alias = format!("{root}/%6ceaf.phos");
    let folder = format!("{root}/leaf/__init__.phos");
    let dependency = format!("{root}/dependency.phos");
    let other = format!("{root}/other.phos");
    let nested = format!("{root}/nested");
    let nested_source = format!("{nested}/main.phos");
    let code = "import .leaf .missing\r\nfrom .leaf import helper\r\n# .leaf 😀 decoy\r\ndef main():\r\n    print(0)\r\n";
    let good = "def helper() -> Int:\n    return 17\n";
    let frames = graph_session_frames(
        &project,
        &[&root, &nested],
        vec![
            opened(&source, 1, code),
            definition_request(10, &source, 0, 8), // disk only
            opened(&target, 1, good),
            definition_request(11, &source, 0, 7),
            definition_request(12, &source, 0, 11),
            definition_request(13, &source, 0, 12), // exact half-open end
            definition_request(14, &source, 0, 15), // unrelated unresolved import
            definition_request(15, &source, 1, 5),  // from module path
            definition_request(16, &source, 1, 18), // symbol not this slice
            definition_request(17, &source, 2, 4),  // comment decoy
            opened(&alias, 1, good),
            definition_request(18, &source, 0, 8),
            changed(&alias, "2", "[]"),
            definition_request(19, &source, 0, 8),
            closed(&alias),
            definition_request(20, &source, 0, 8),
            opened(&folder, 1, good),
            definition_request(21, &source, 0, 8),
            closed(&target),
            definition_request(22, &source, 0, 8), // exact package URI
            replaced(
                &folder,
                2,
                "import .dependency\ndef helper() -> Int:\n    return 17\n",
            ),
            definition_request(23, &source, 0, 8), // from folder, missing
            replaced(
                &folder,
                3,
                "import ..dependency\ndef helper() -> Int:\n    return 17\n",
            ),
            definition_request(24, &source, 0, 8),
            opened(&dependency, 1, good),
            definition_request(25, &source, 0, 8),
            replaced(&dependency, 2, "def invalid(\n"),
            definition_request(26, &source, 0, 8),
            replaced(
                &dependency,
                3,
                "import .main\ndef helper() -> Int:\n    return 17\n",
            ),
            definition_request(27, &source, 0, 8), // cycle
            replaced(&dependency, 4, good),
            definition_request(28, &source, 0, 8),
            changed(&dependency, "5", "[]"),
            definition_request(29, &source, 0, 8),
            replaced(&dependency, 4, good),
            definition_request(30, &source, 0, 8), // stale
            replaced(&dependency, 6, good),
            definition_request(31, &source, 0, 8),
            opened(
                &nested_source,
                1,
                "import ..leaf\ndef main():\n    print(0)\n",
            ),
            definition_request(32, &nested_source, 0, 8),
            opened(&other, 1, "import other\ndef main():\n    print(0)\n"),
            definition_request(33, &other, 0, 8),
            replaced(
                &source,
                2,
                "import:\n    .leaf as local\n    .dependency\ndef main():\n    print(0)\n",
            ),
            definition_request(34, &source, 1, 5),
            definition_request(35, &source, 1, 15), // alias does not select path
            definition_request(36, &source, 2, 5),
            replaced(&source, 3, "import .main\ndef main():\n    print(0)\n"),
            definition_request(37, &source, 0, 8),
            closed(&source),
            definition_request(38, &source, 0, 8),
        ],
    );
    let reply = |id| {
        let found: Vec<_> = frames
            .iter()
            .filter(|frame| frame.get("id").and_then(JsonValue::as_u64) == Some(id))
            .collect();
        assert_eq!(found.len(), 1, "{id}: {found:?}");
        found[0].get("result").unwrap()
    };
    for (id, uri) in [
        (11, &target),
        (12, &target),
        (15, &target),
        (20, &target),
        (22, &folder),
        (25, &folder),
        (28, &folder),
        (31, &folder),
        (34, &folder),
        (36, &dependency),
    ] {
        let result = reply(id);
        assert_eq!(
            result.get("uri").and_then(JsonValue::as_str),
            Some(uri.as_str()),
            "{id}: {result:?}"
        );
        let range = result.get("range").unwrap();
        for end in ["start", "end"] {
            let point = range.get(end).unwrap();
            assert_eq!(point.get("line").and_then(JsonValue::as_u64), Some(0));
            assert_eq!(point.get("character").and_then(JsonValue::as_u64), Some(0));
        }
    }
    for id in [
        10, 13, 14, 16, 17, 18, 19, 21, 23, 24, 26, 27, 29, 30, 32, 33, 35, 37, 38,
    ] {
        assert!(
            matches!(reply(id), JsonValue::Null),
            "{id}: {:?}",
            reply(id)
        );
    }
    assert_eq!(
        std::fs::read_to_string(project.0.join("leaf.phos")).unwrap(),
        "def disk_only():\n    print(0)\n"
    );
    assert!(!project.0.join("no-cache").exists());
}

#[test]
fn lsp_relative_import_definition_uses_virtual_posix_uris() {
    let project = Project::new("lsp-relative-virtual");
    let source = "file:///virtual/work/main.phos";
    let target = "file:///virtual/work/leaf.phos";
    let frames = graph_session_frames(
        &project,
        &["file:///virtual/work"],
        vec![
            opened(source, 1, "import .leaf\ndef main():\n    print(0)\n"),
            definition_request(10, source, 0, 7),
            opened(target, 1, "def helper() -> Int:\n    return 17\n"),
            definition_request(11, source, 0, 7),
            closed(target),
            definition_request(12, source, 0, 7),
        ],
    );
    let reply = |id| {
        frames
            .iter()
            .find(|frame| frame.get("id").and_then(JsonValue::as_u64) == Some(id))
            .unwrap()
            .get("result")
            .unwrap()
    };
    assert!(matches!(reply(10), JsonValue::Null));
    assert_eq!(
        reply(11).get("uri").and_then(JsonValue::as_str),
        Some(target)
    );
    let range = reply(11).get("range").unwrap();
    for key in ["start", "end"] {
        let point = range.get(key).unwrap();
        assert_eq!(point.get("line").and_then(JsonValue::as_u64), Some(0));
        assert_eq!(point.get("character").and_then(JsonValue::as_u64), Some(0));
    }
    assert!(matches!(reply(12), JsonValue::Null));
    assert!(!project.0.join("no-cache").exists());
}

#[test]
fn lsp_direct_imported_symbol_definition_uses_exact_original_name_and_ready_graph() {
    let project = Project::new("lsp-direct-imported-symbols");
    let root = "file:///virtual/project";
    let source = "file:///virtual/project/main.phos";
    let target = "file:///virtual/project/leaf.phos";
    let alias = "file:///virtual/project/%6ceaf.phos";
    let helper = "file:///virtual/project/helper.phos";
    let original = concat!(
        "from .leaf import helper as alias, ANSWER, Record, Choice\r\n",
        "# helper ANSWER Record Choice 😀\r\n",
        "def main():\r\n    print(0)\r\n"
    );
    let declarations = concat!(
        "# helper decoy\r\n",
        "def helper() -> Int:\r\n    return 17\r\n",
        "ANSWER Int := 42\r\n",
        "type Record all:\r\n    value Int\r\n",
        "type Choice one:\r\n    Empty\r\n",
        "INFERRED := 5\r\n"
    );
    let frames = graph_session_frames(
        &project,
        &[root],
        vec![
            opened(source, 1, original),
            definition_request(10, source, 0, 18),
            opened(target, 1, declarations),
            definition_request(11, source, 0, 18), // original helper
            definition_request(12, source, 0, 28), // alias
            definition_request(13, source, 0, 35), // ANSWER
            definition_request(14, source, 0, 43), // Record
            definition_request(15, source, 0, 51), // Choice
            definition_request(16, source, 1, 4),  // comment
            opened(alias, 1, declarations),
            definition_request(17, source, 0, 18),
            changed(alias, "2", "[]"),
            definition_request(18, source, 0, 18),
            closed(alias),
            definition_request(19, source, 0, 18),
            replaced(source, 2, &format!("import .missing\r\n{original}")),
            definition_request(20, source, 1, 18), // source graph not complete
            definition_request(21, source, 1, 6),  // selected module path still ready
            replaced(
                source,
                3,
                "from .leaf import INFERRED\ndef main():\n    print(0)\n",
            ),
            definition_request(22, source, 0, 18),
            replaced(
                source,
                4,
                "from .leaf import helper\ndef main():\n    print(0)\n",
            ),
            replaced(
                target,
                2,
                "from .helper import helper\ndef direct() -> Int:\n    return 1\n",
            ),
            opened(helper, 1, "def helper() -> Int:\n    return 42\n"),
            definition_request(23, source, 0, 18), // private import is not a public declaration
            replaced(target, 3, "def helper() -> Int:\n    return 42\n"),
            definition_request(24, source, 0, 18),
            replaced(target, 4, "def helper(\n"),
            definition_request(25, source, 0, 18),
            replaced(
                target,
                5,
                "import .main\ndef helper() -> Int:\n    return 17\n",
            ),
            definition_request(26, source, 0, 18),
            replaced(target, 6, "def helper() -> Int:\n    return 17\n"),
            definition_request(27, source, 0, 18),
            changed(target, "7", "[]"),
            definition_request(28, source, 0, 18),
            replaced(target, 6, declarations),
            definition_request(29, source, 0, 18),
            replaced(target, 8, declarations),
            definition_request(30, source, 0, 18),
            closed(target),
            definition_request(31, source, 0, 18),
        ],
    );
    let reply = |id| {
        frames
            .iter()
            .find(|frame| frame.get("id").and_then(JsonValue::as_u64) == Some(id))
            .unwrap()
            .get("result")
            .unwrap()
    };
    // Exact target names, not comment or surrounding declaration.
    for (id, line, start, end) in [
        (11, 1, 4, 10),
        (13, 3, 0, 6),
        (14, 4, 5, 11),
        (15, 6, 5, 11),
        (19, 1, 4, 10),
        (21, 0, 0, 0),
        (24, 0, 4, 10),
        (27, 0, 4, 10),
        (30, 1, 4, 10),
    ] {
        let result = reply(id);
        assert_eq!(
            result.get("uri").and_then(JsonValue::as_str),
            Some(target),
            "{id}: {result:?}"
        );
        let range = result.get("range").unwrap();
        for (key, col) in [("start", start), ("end", end)] {
            let point = range.get(key).unwrap();
            assert_eq!(
                point.get("line").and_then(JsonValue::as_u64),
                Some(line),
                "{id}"
            );
            assert_eq!(
                point.get("character").and_then(JsonValue::as_u64),
                Some(col),
                "{id}"
            );
        }
    }
    for id in [10, 12, 16, 17, 18, 20, 22, 23, 25, 26, 28, 29, 31] {
        assert!(
            matches!(reply(id), JsonValue::Null),
            "{id}: {:?}",
            reply(id)
        );
    }
}

#[test]
fn lsp_observed_include_routes_decline_lexical_path_guesses() {
    let project = Project::new("lsp-include-routes");
    let root = "file:///virtual/project";
    let source = "file:///virtual/project/main.phos";
    let root_init = "file:///virtual/project/__init__.phos";
    let pkg_init = "file:///virtual/project/pkg/__init__.phos";
    let pkg_flat = "file:///virtual/project/pkg.phos";
    let leaf = "file:///virtual/project/leaf.phos";
    let nested = "file:///virtual/project/pkg/leaf.phos";
    let good = "def helper() -> Int:\n    return 17\n";
    let frames = graph_session_frames(
        &project,
        &[root],
        vec![
            opened(source, 1, "import .leaf\ndef main():\n    print(0)\n"),
            opened(leaf, 1, good),
            definition_request(10, source, 0, 8),
            opened(root_init, 1, "include .other as leaf\n"),
            definition_request(11, source, 0, 8),
            replaced(root_init, 2, ""),
            definition_request(12, source, 0, 8),
            changed(root_init, "3", "[]"),
            definition_request(13, source, 0, 8),
            replaced(root_init, 4, ""),
            replaced(source, 2, "import .pkg:leaf\ndef main():\n    print(0)\n"),
            opened(nested, 1, good),
            definition_request(14, source, 0, 12),
            opened(pkg_init, 1, "include .other as leaf\n"),
            definition_request(15, source, 0, 12),
            replaced(pkg_init, 2, ""),
            definition_request(16, source, 0, 12),
            opened(pkg_flat, 1, good),
            definition_request(17, source, 0, 12),
            closed(pkg_flat),
            definition_request(18, source, 0, 12),
        ],
    );
    let reply = |id| {
        frames
            .iter()
            .find(|frame| frame.get("id").and_then(JsonValue::as_u64) == Some(id))
            .unwrap()
            .get("result")
            .unwrap()
    };
    for (id, uri) in [
        (10, leaf),
        (12, leaf),
        (14, nested),
        (16, nested),
        (18, nested),
    ] {
        assert_eq!(reply(id).get("uri").and_then(JsonValue::as_str), Some(uri));
    }
    for id in [11, 13, 15, 17] {
        assert!(
            matches!(reply(id), JsonValue::Null),
            "{id}: {:?}",
            reply(id)
        );
    }
    assert!(!project.0.join("no-cache").exists());
}

#[test]
fn lsp_include_uses_direct_local_bindings_without_guessing_reexports() {
    let project = Project::new("lsp-include-definition");
    let root = "file:///virtual/project";
    let source = "file:///virtual/project/main.phos";
    let target = "file:///virtual/project/leaf.phos";
    let provider = "file:///virtual/project/provider.phos";
    let frames = graph_session_frames(
        &project,
        &[root],
        vec![
            opened(source, 1, "include .leaf\ndef main():\n    print(0)\n"),
            opened(target, 1, "def helper() -> Int:\n    return 17\n"),
            definition_request(10, source, 0, 9),
            replaced(
                source,
                2,
                "from .leaf include helper\ndef main():\n    print(0)\n",
            ),
            definition_request(11, source, 0, 20),
            opened(provider, 1, "def helper() -> Int:\n    return 42\n"),
            replaced(target, 2, "from .provider import helper\n"),
            definition_request(12, source, 0, 20),
            replaced(target, 3, "from .provider include helper\n"),
            definition_request(13, source, 0, 20),
        ],
    );
    let reply = |id| {
        frames
            .iter()
            .find(|frame| frame.get("id").and_then(JsonValue::as_u64) == Some(id))
            .unwrap()
            .get("result")
            .unwrap()
    };
    for id in [10, 11] {
        assert_eq!(
            reply(id).get("uri").and_then(JsonValue::as_str),
            Some(target)
        );
    }
    let range = reply(11).get("range").unwrap();
    for (key, column) in [("start", 4), ("end", 10)] {
        let point = range.get(key).unwrap();
        assert_eq!(point.get("line").and_then(JsonValue::as_u64), Some(0));
        assert_eq!(
            point.get("character").and_then(JsonValue::as_u64),
            Some(column)
        );
    }
    // Private imports must never resolve as exports. Public re-export
    // traversal remains deliberately outside this direct-declaration LSP slice.
    assert!(matches!(reply(12), JsonValue::Null));
    assert!(matches!(reply(13), JsonValue::Null));
    assert!(!project.0.join("no-cache").exists());
}

#[test]
fn lsp_direct_ordinary_named_call_definition_uses_actual_same_document_scope() {
    let project = Project::new("lsp-direct-call-definition");
    let root = "file:///virtual/project";
    let uri = "file:///virtual/project/main.phos";
    let alias = "file:///virtual/project/%6dain.phos";
    let source = concat!(
        "# answer 😀\r\n",
        "def use_it(item Int) -> Int:\r\n",
        "    if item > 0:\r\n",
        "        return answer(item)\r\n",
        "    return answer(1)\r\n",
        "def answer(value Int) -> Int:\r\n",
        "    return value\r\n"
    );
    let frames = graph_session_frames(
        &project,
        &[root],
        vec![
            opened(uri, 1, source),
            definition_request(10, uri, 3, 15),
            definition_request(11, uri, 3, 20),
            definition_request(12, uri, 3, 21),
            definition_request(13, uri, 3, 22), // actual local parameter
            definition_request(14, uri, 4, 11),
            definition_request(15, uri, 0, 3),
            definition_request(16, uri, 5, 4), // declaration not occurrence
            opened(alias, 1, source),
            definition_request(17, uri, 3, 15),
            changed(alias, "2", "[]"),
            definition_request(18, uri, 3, 15),
            closed(alias),
            definition_request(19, uri, 3, 15),
            replaced(
                uri,
                2,
                "def use_it() -> Int:\n    return answer()\ndef answer(value Int) -> Int:\n    return value\n",
            ),
            definition_request(20, uri, 1, 11),
            replaced(uri, 3, source),
            changed(uri, "4", "[]"),
            definition_request(21, uri, 3, 15),
            replaced(uri, 3, source),
            definition_request(22, uri, 3, 15),
            replaced(uri, 5, source),
            definition_request(23, uri, 3, 15),
            closed(uri),
            definition_request(24, uri, 3, 15),
        ],
    );
    let reply = |id| {
        frames
            .iter()
            .find(|frame| frame.get("id").and_then(JsonValue::as_u64) == Some(id))
            .unwrap()
            .get("result")
            .unwrap()
    };
    for (id, line, start, end) in [
        (10, 5, 4, 10),
        (11, 5, 4, 10),
        (13, 1, 11, 15),
        (14, 5, 4, 10),
        (19, 5, 4, 10),
        (23, 5, 4, 10),
    ] {
        let result = reply(id);
        assert_eq!(
            result.get("uri").and_then(JsonValue::as_str),
            Some(uri),
            "{id}: {result:?}"
        );
        let range = result.get("range").unwrap();
        for (key, col) in [("start", start), ("end", end)] {
            let point = range.get(key).unwrap();
            assert_eq!(
                point.get("line").and_then(JsonValue::as_u64),
                Some(line),
                "{id}"
            );
            assert_eq!(
                point.get("character").and_then(JsonValue::as_u64),
                Some(col),
                "{id}"
            );
        }
    }
    for id in [12, 15, 16, 17, 18, 20, 21, 22, 24] {
        assert!(
            matches!(reply(id), JsonValue::Null),
            "{id}: {:?}",
            reply(id)
        );
    }
    assert!(!project.0.join("no-cache").exists());
}

#[test]
fn lsp_direct_imported_call_definition_uses_exact_use_site_and_observed_arity() {
    let project = Project::new("lsp-direct-imported-call");
    let root = "file:///virtual/project";
    let source = "file:///virtual/project/main.phos";
    let target = "file:///virtual/project/leaf.phos";
    let target_alias = "file:///virtual/project/%6ceaf.phos";
    let provider = "file:///virtual/project/provider.phos";
    let original = concat!(
        "import .leaf as local\r\n",
        "from .leaf import helper as alias\r\n",
        "# local:helper alias 😀\r\n",
        "def use_it(item Int) -> Int:\r\n",
        "    value := local:helper(item)\r\n",
        "    return alias(value)\r\n"
    );
    let declaration = "# helper decoy\r\ndef helper(item Int) -> Int:\r\n    return item\r\n";
    let mut requests = vec![
        opened(source, 1, original),
        definition_request(10, source, 4, 19), // provider unopened
        opened(target, 1, declaration),
        definition_request(11, source, 4, 19), // exact qualified member
        definition_request(12, source, 4, 24),
        definition_request(13, source, 5, 11), // exact from-import local name
        definition_request(14, source, 4, 13), // qualifier
        definition_request(15, source, 4, 18), // colon
        definition_request(16, source, 4, 25), // half-open end
        definition_request(17, source, 4, 27), // argument
        definition_request(18, source, 2, 8),  // comment
        opened(target_alias, 1, declaration),
        definition_request(19, source, 4, 19),
        changed(target_alias, "2", "[]"),
        definition_request(20, source, 4, 19),
        closed(target_alias),
        definition_request(21, source, 4, 19),
        replaced(source, 2, &format!("import .missing\r\n{original}")),
        definition_request(22, source, 5, 19),
        definition_request(23, source, 1, 8), // module path still ready
        replaced(source, 3, original),
        replaced(target, 2, "def helper() -> Int:\n    return 17\n"),
        definition_request(24, source, 4, 19), // arity mismatch
        replaced(
            target,
            3,
            "from .provider import helper\ndef other() -> Int:\n    return 1\n",
        ),
        opened(provider, 1, declaration),
        definition_request(25, source, 4, 19), // no re-export traversal
        replaced(
            target,
            4,
            "def helper(item Int!read) -> Int:\n    return item\n",
        ),
        definition_request(26, source, 4, 19),
        replaced(
            target,
            5,
            "def helper[Item](item Item) -> Item:\n    return item\n",
        ),
        definition_request(27, source, 4, 19),
        replaced(
            target,
            6,
            "import .main\ndef helper(item Int) -> Int:\n    return item\n",
        ),
        definition_request(28, source, 4, 19),
        replaced(target, 7, declaration),
        definition_request(29, source, 4, 19),
        changed(target, "8", "[]"),
        definition_request(30, source, 4, 19),
        replaced(target, 7, declaration),
        definition_request(31, source, 4, 19),
        replaced(target, 9, declaration),
        definition_request(32, source, 4, 19),
    ];
    // Reject unsupported expressions, lexical collisions and unrelated
    // invalid/unsupported siblings instead of guessing provider precedence.
    for (id, text) in (40u32..).zip([
        "import .leaf as local\ndef use_it(local Int) -> Int:\n    return local:helper(1)\n",
        "import .leaf as local\ndef use_it() -> Int:\n    local := 1\n    return local:helper(1)\n",
        "from .leaf import helper as alias\ndef use_it(alias Int) -> Int:\n    return alias(1)\n",
        "import .leaf as local\nimport .provider as local\ndef use_it() -> Int:\n    return local:helper(1)\n",
        "import .leaf as local\ndef use_it() -> Int:\n    return local:helper(local:helper(1))\n",
        "import .leaf as local\ndef use_it() -> Int:\n    return local.helper(1)\n",
        "import .leaf as local\ndef use_it() -> Int:\n    return local:helper(1!read)\n",
        "import .leaf as local\ndef use_it() -> Int:\n    return local:helper(item=1)\n",
        "import .leaf as local\ndef use_it() -> Int:\n    return local:helper(1)\ndef sibling() -> Int:\n    return unknown(1)\n",
    ]) {
        requests.push(replaced(source, id - 30, text));
        let (row, line) = text
            .lines()
            .enumerate()
            .find(|(_, line)| {
                line.contains("return ") && (line.contains("helper") || line.contains("alias("))
            })
            .unwrap();
        let col = line.find("helper").or_else(|| line.find("alias(")).unwrap();
        requests.push(definition_request(id, source, row as u32, col as u32));
    }
    requests.extend([
        replaced(source, 30, original),
        definition_request(60, source, 4, 19),
        closed(target),
        definition_request(61, source, 4, 19),
    ]);
    let frames = graph_session_frames(&project, &[root], requests);
    let reply = |id| {
        frames
            .iter()
            .find(|frame| frame.get("id").and_then(JsonValue::as_u64) == Some(id))
            .unwrap()
            .get("result")
            .unwrap()
    };
    for (id, line, start, end) in [
        (11, 1, 4, 10),
        (12, 1, 4, 10),
        (13, 1, 4, 10),
        (21, 1, 4, 10),
        (23, 0, 0, 0),
        (29, 1, 4, 10),
        (32, 1, 4, 10),
        (60, 1, 4, 10),
    ] {
        let result = reply(id);
        assert_eq!(
            result.get("uri").and_then(JsonValue::as_str),
            Some(target),
            "{id}: {result:?}"
        );
        let range = result.get("range").unwrap();
        for (key, col) in [("start", start), ("end", end)] {
            let point = range.get(key).unwrap();
            assert_eq!(
                point.get("line").and_then(JsonValue::as_u64),
                Some(line),
                "{id}"
            );
            assert_eq!(
                point.get("character").and_then(JsonValue::as_u64),
                Some(col),
                "{id}"
            );
        }
    }
    for id in [
        10, 14, 15, 16, 17, 18, 19, 20, 22, 24, 25, 26, 27, 28, 30, 31, 40, 41, 42, 43, 44, 45, 46,
        47, 48, 61,
    ] {
        assert!(
            matches!(reply(id), JsonValue::Null),
            "{id}: {:?}",
            reply(id)
        );
    }
    assert!(!project.0.join("no-cache").exists());
}

#[test]
fn lsp_qualified_imported_call_hover_uses_exact_observed_scalar_signature() {
    let project = Project::new("lsp-imported-call-hover");
    let root = "file:///virtual/project";
    let source = "file:///virtual/project/main.phos";
    let target = "file:///virtual/project/leaf.phos";
    let alias = "file:///virtual/project/%6ceaf.phos";
    let original = concat!(
        "import .leaf as local\r\n",
        "from .leaf import helper as alias\r\n",
        "# local:helper 😀\r\n",
        "def use_it(item Int) -> Int:\r\n",
        "    return local:helper(item)\r\n",
        "def bare(item Int) -> Int:\r\n",
        "    return alias(item)\r\n"
    );
    let declaration = "# helper decoy\r\ndef helper(item Int) -> Int:\r\n    return item\r\n";
    let flags = r#"{"textDocument":{"hover":{"contentFormat":["plaintext"]}}}"#;
    let frames = graph_session_frames_with_caps(
        &project,
        &[root],
        vec![
            opened(source, 1, original),
            hover_request(10, source, 4, 17),
            opened(target, 1, declaration),
            hover_request(11, source, 4, 17),
            hover_request(12, source, 4, 22),
            hover_request(13, source, 4, 11),
            hover_request(14, source, 4, 16),
            hover_request(15, source, 4, 23),
            hover_request(16, source, 4, 25),
            hover_request(17, source, 6, 11), // FROM alias intentionally unsupported for hover
            definition_request(18, source, 6, 11), // definition still supported
            hover_request(19, source, 2, 8),
            opened(alias, 1, declaration),
            hover_request(20, source, 4, 17),
            changed(alias, "2", "[]"),
            hover_request(21, source, 4, 17),
            closed(alias),
            hover_request(22, source, 4, 17),
            replaced(source, 2, &format!("import .missing\r\n{original}")),
            hover_request(23, source, 5, 17),
            replaced(source, 3, original),
            replaced(target, 2, "def helper() -> Int:\n    return 17\n"),
            hover_request(24, source, 4, 17),
            replaced(target, 3, "def helper(item Str) -> Str:\n    return item\n"),
            hover_request(25, source, 4, 17), // declared, not argument-typechecked
            replaced(
                target,
                4,
                "def helper(\n    item Int\n) -> Int:\n    return item\n",
            ),
            hover_request(26, source, 4, 17),
            replaced(target, 5, "def helper(item Int):\n    print(item)\n"),
            hover_request(27, source, 4, 17),
            replaced(
                target,
                6,
                "import .main\ndef helper(item Int) -> Int:\n    return item\n",
            ),
            hover_request(28, source, 4, 17),
            replaced(target, 7, declaration),
            hover_request(29, source, 4, 17),
            changed(target, "8", "[]"),
            hover_request(30, source, 4, 17),
            replaced(target, 7, declaration),
            hover_request(31, source, 4, 17),
            replaced(target, 9, declaration),
            hover_request(32, source, 4, 17),
            replaced(
                source,
                4,
                "import .leaf as local\ndef use_it(local Int) -> Int:\n    return local:helper(1)\n",
            ),
            hover_request(33, source, 2, 17),
            replaced(
                source,
                5,
                "import .leaf as local\ndef use_it() -> Int:\n    return local:helper()\n",
            ),
            replaced(target, 10, "def helper() -> Int:\n    return 2\n"),
            hover_request(34, source, 2, 17),
            closed(target),
            hover_request(35, source, 2, 17),
        ],
        flags,
    );
    let reply = |id| {
        frames
            .iter()
            .find(|frame| frame.get("id").and_then(JsonValue::as_u64) == Some(id))
            .unwrap()
            .get("result")
            .unwrap()
    };
    for (id, line, signature) in [
        (11, 4, "def helper(item Int) -> Int"),
        (12, 4, "def helper(item Int) -> Int"),
        (22, 4, "def helper(item Int) -> Int"),
        (25, 4, "def helper(item Str) -> Str"),
        (29, 4, "def helper(item Int) -> Int"),
        (32, 4, "def helper(item Int) -> Int"),
        (34, 2, "def helper() -> Int"),
    ] {
        let result = reply(id);
        let contents = result
            .get("contents")
            .unwrap_or_else(|| panic!("{id}: {result:?}"));
        assert_eq!(
            contents.get("kind").and_then(JsonValue::as_str),
            Some("plaintext")
        );
        assert_eq!(
            contents.get("value").and_then(JsonValue::as_str),
            Some(format!("Deklaration (beobachtet, nicht typgeprüft):\n{signature}").as_str())
        );
        let range = result.get("range").unwrap();
        for (key, col) in [("start", 17), ("end", 23)] {
            let point = range.get(key).unwrap();
            assert_eq!(
                point.get("line").and_then(JsonValue::as_u64),
                Some(line),
                "{id}"
            );
            assert_eq!(
                point.get("character").and_then(JsonValue::as_u64),
                Some(col),
                "{id}"
            );
        }
    }
    assert_eq!(
        reply(18).get("uri").and_then(JsonValue::as_str),
        Some(target)
    );
    for id in [
        10, 13, 14, 15, 16, 17, 19, 20, 21, 23, 24, 26, 27, 28, 30, 31, 33, 35,
    ] {
        assert!(
            matches!(reply(id), JsonValue::Null),
            "{id}: {:?}",
            reply(id)
        );
    }
    for (roots, caps) in [
        (&[][..], flags),
        (
            &[root][..],
            r#"{"textDocument":{"hover":{"contentFormat":["markdown"]}}}"#,
        ),
    ] {
        let frames = graph_session_frames_with_caps(
            &project,
            roots,
            vec![
                opened(source, 1, original),
                opened(target, 1, declaration),
                hover_request(10, source, 4, 17),
            ],
            caps,
        );
        assert!(frames.iter().any(
            |frame| frame.get("id").and_then(JsonValue::as_u64) == Some(10)
                && matches!(frame.get("result"), Some(JsonValue::Null))
        ));
    }
    assert!(!project.0.join("no-cache").exists());
}

#[test]
fn lsp_importfree_direct_local_call_hover_keeps_exact_signature_and_scope() {
    let project = Project::new("lsp-direct-local-call-hover");
    let root = "file:///virtual/project";
    let uri = "file:///virtual/project/main.phos";
    let alias = "file:///virtual/project/%6dain.phos";
    let module = "file:///virtual/project/leaf.phos";
    let source = concat!(
        "# answer 😀\r\n",
        "def use_it(item Int) -> Int:\r\n",
        "    if item > 0:\r\n",
        "        return answer(item)\r\n",
        "    return answer(1)\r\n",
        "def answer(value Int) -> Int:\r\n",
        "    return value\r\n"
    );
    let caps = r#"{"textDocument":{"hover":{"contentFormat":["plaintext"]}}}"#;
    let frames = graph_session_frames_with_caps(
        &project,
        &[root],
        vec![
            opened(uri, 1, source),
            hover_request(10, uri, 3, 15),
            hover_request(11, uri, 3, 20),
            hover_request(12, uri, 4, 11),
            hover_request(13, uri, 3, 21), // member end
            hover_request(14, uri, 3, 22), // actual local argument
            hover_request(15, uri, 0, 3),  // comment
            hover_request(16, uri, 5, 4),  // declaration hover unchanged
            definition_request(17, uri, 3, 15),
            opened(alias, 1, source),
            hover_request(18, uri, 3, 15),
            changed(alias, "2", "[]"),
            hover_request(19, uri, 3, 15),
            closed(alias),
            hover_request(20, uri, 3, 15),
            replaced(
                uri,
                2,
                "def use_it(answer Int) -> Int:\n    return answer(1)\ndef answer(value Int) -> Int:\n    return value\n",
            ),
            hover_request(21, uri, 1, 11),
            replaced(
                uri,
                3,
                "def use_it() -> Int:\n    return answer()\ndef answer(value Int) -> Int:\n    return value\n",
            ),
            hover_request(22, uri, 1, 11),
            replaced(
                uri,
                4,
                "def use_it() -> Int:\n    return answer(1)\ndef answer(\n    value Int\n) -> Int:\n    return value\n",
            ),
            hover_request(23, uri, 1, 11),
            replaced(uri, 5, &format!("import .leaf\r\n{source}")),
            opened(module, 1, "def other() -> Int:\n    return 17\n"),
            hover_request(24, uri, 4, 15), // import-bearing local use not claimed
            replaced(uri, 6, source),
            changed(uri, "7", "[]"),
            hover_request(25, uri, 3, 15),
            replaced(uri, 6, source),
            hover_request(26, uri, 3, 15),
            replaced(uri, 8, source),
            hover_request(27, uri, 3, 15),
            closed(uri),
            hover_request(28, uri, 3, 15),
        ],
        caps,
    );
    let reply = |id| {
        frames
            .iter()
            .find(|frame| frame.get("id").and_then(JsonValue::as_u64) == Some(id))
            .unwrap()
            .get("result")
            .unwrap()
    };
    for (id, line, start, end) in [
        (10, 3, 15, 21),
        (11, 3, 15, 21),
        (12, 4, 11, 17),
        (20, 3, 15, 21),
        (27, 3, 15, 21),
    ] {
        let result = reply(id);
        let contents = result
            .get("contents")
            .unwrap_or_else(|| panic!("{id}: {result:?}"));
        assert_eq!(
            contents.get("kind").and_then(JsonValue::as_str),
            Some("plaintext")
        );
        assert_eq!(
            contents.get("value").and_then(JsonValue::as_str),
            Some("Deklaration (beobachtet, nicht typgeprüft):\ndef answer(value Int) -> Int")
        );
        let range = result.get("range").unwrap();
        for (key, col) in [("start", start), ("end", end)] {
            let point = range.get(key).unwrap();
            assert_eq!(
                point.get("line").and_then(JsonValue::as_u64),
                Some(line),
                "{id}"
            );
            assert_eq!(
                point.get("character").and_then(JsonValue::as_u64),
                Some(col),
                "{id}"
            );
        }
    }
    assert!(
        reply(16)
            .get("contents")
            .and_then(|c| c.get("value"))
            .and_then(JsonValue::as_str)
            .is_some_and(|s| s.starts_with("Deklaration (Syntax, nicht typgeprüft):"))
    );
    assert_eq!(reply(17).get("uri").and_then(JsonValue::as_str), Some(uri));
    for id in [13, 14, 15, 18, 19, 21, 22, 23, 24, 25, 26, 28] {
        assert!(
            matches!(reply(id), JsonValue::Null),
            "{id}: {:?}",
            reply(id)
        );
    }
    for (roots, capability) in [
        (&[][..], caps),
        (
            &[root][..],
            r#"{"textDocument":{"hover":{"contentFormat":["markdown"]}}}"#,
        ),
    ] {
        let frames = graph_session_frames_with_caps(
            &project,
            roots,
            vec![opened(uri, 1, source), hover_request(10, uri, 3, 15)],
            capability,
        );
        assert!(frames.iter().any(
            |frame| frame.get("id").and_then(JsonValue::as_u64) == Some(10)
                && matches!(frame.get("result"), Some(JsonValue::Null))
        ));
    }
    assert!(!project.0.join("no-cache").exists());
}

fn signature_request(id: u32, uri: &str, line: u32, character: u32) -> String {
    format!(
        r#"{{"jsonrpc":"2.0","id":{id},"method":"textDocument/signatureHelp","params":{{"textDocument":{{"uri":{}}},"position":{{"line":{line},"character":{character}}}}}}}"#,
        quoted(uri)
    )
}

#[test]
fn lsp_qualified_signature_help_uses_exact_observed_active_argument() {
    let project = Project::new("lsp-qualified-signature-help");
    let root = "file:///virtual/project";
    let source = "file:///virtual/project/main.phos";
    let target = "file:///virtual/project/leaf.phos";
    let alias = "file:///virtual/project/%6ceaf.phos";
    let original = concat!(
        "import .leaf as local\r\n",
        "from .leaf import helper as alias\r\n",
        "def use_it(item Int) -> Int:\r\n",
        "    return local:helper(\"😀\", item)\r\n",
        "def bare(item Int) -> Int:\r\n",
        "    return alias(\"😀\", item)\r\n"
    );
    let declaration =
        "# helper decoy\r\ndef helper(item Str, count Int) -> Int:\r\n    return count\r\n";
    let caps = r#"{"textDocument":{"hover":{"contentFormat":["plaintext"]}}}"#;
    let frames = graph_session_frames_with_caps(
        &project,
        &[root],
        vec![
            opened(source, 1, original),
            signature_request(10, source, 3, 24),
            opened(target, 1, declaration),
            signature_request(11, source, 3, 24),
            signature_request(12, source, 3, 25),
            signature_request(13, source, 3, 27),
            signature_request(14, source, 3, 30),
            signature_request(15, source, 3, 33),
            signature_request(16, source, 3, 26), // half surrogate
            signature_request(17, source, 3, 23), // opening
            signature_request(18, source, 3, 28), // comma
            signature_request(19, source, 3, 29), // gap
            signature_request(20, source, 3, 34), // closing
            signature_request(21, source, 3, 17), // member name
            signature_request(22, source, 5, 17), // FROM alias argument
            hover_request(23, source, 3, 17),
            opened(alias, 1, declaration),
            signature_request(24, source, 3, 30),
            changed(alias, "2", "[]"),
            signature_request(25, source, 3, 30),
            closed(alias),
            signature_request(26, source, 3, 30),
            replaced(source, 2, &format!("import .missing\r\n{original}")),
            signature_request(27, source, 4, 30),
            replaced(source, 3, original),
            replaced(target, 2, "def helper(item Str) -> Int:\n    return 17\n"),
            signature_request(28, source, 3, 30),
            replaced(
                target,
                3,
                "def helper(item Str, count Str) -> Str:\n    return count\n",
            ),
            signature_request(29, source, 3, 30), // declared, not typechecked
            replaced(
                target,
                4,
                "def helper(item Str, myitem Str) -> Int:\n    return 1\n",
            ),
            signature_request(30, source, 3, 30), // substring labels ambiguous for string-label signature
            hover_request(31, source, 3, 17),     // hover unaffected
            replaced(
                target,
                5,
                "def helper(\n    item Str, count Int\n) -> Int:\n    return count\n",
            ),
            signature_request(32, source, 3, 30),
            replaced(
                target,
                6,
                "import .main\ndef helper(item Str, count Int) -> Int:\n    return count\n",
            ),
            signature_request(33, source, 3, 30),
            replaced(target, 7, declaration),
            signature_request(34, source, 3, 30),
            changed(target, "8", "[]"),
            signature_request(35, source, 3, 30),
            replaced(target, 7, declaration),
            signature_request(36, source, 3, 30),
            replaced(target, 9, declaration),
            signature_request(37, source, 3, 30),
            replaced(
                source,
                4,
                "import .leaf as local\ndef use_it(item Int) -> Int:\n    return local:helper(\n        \"😀\", item\n    )\n",
            ),
            signature_request(38, source, 3, 8), // multiline
            replaced(
                source,
                5,
                "import .leaf as local\ndef use_it(item Int) -> Int:\n    return local:helper(item=item, count=1)\n",
            ),
            signature_request(39, source, 2, 30),
            replaced(source, 6, original),
            signature_request(40, source, 3, 30),
            r#"{"jsonrpc":"2.0","id":41,"method":"textDocument/signatureHelp","params":{}}"#
                .to_owned(),
            closed(target),
            signature_request(42, source, 3, 30),
        ],
        caps,
    );
    let response = |id| {
        frames
            .iter()
            .find(|frame| frame.get("id").and_then(JsonValue::as_u64) == Some(id))
            .unwrap()
    };
    let reply = |id| response(id).get("result").unwrap();
    let capability = reply(1)
        .get("capabilities")
        .unwrap()
        .get("signatureHelpProvider")
        .unwrap();
    assert!(
        matches!(capability, JsonValue::Object(_)) && capability.get("triggerCharacters").is_none()
    );
    for (id, index, label, parameter) in [
        (11, 0, "def helper(item Str, count Int) -> Int", "count Int"),
        (12, 0, "def helper(item Str, count Int) -> Int", "count Int"),
        (13, 0, "def helper(item Str, count Int) -> Int", "count Int"),
        (14, 1, "def helper(item Str, count Int) -> Int", "count Int"),
        (15, 1, "def helper(item Str, count Int) -> Int", "count Int"),
        (26, 1, "def helper(item Str, count Int) -> Int", "count Int"),
        (29, 1, "def helper(item Str, count Str) -> Str", "count Str"),
        (34, 1, "def helper(item Str, count Int) -> Int", "count Int"),
        (37, 1, "def helper(item Str, count Int) -> Int", "count Int"),
        (40, 1, "def helper(item Str, count Int) -> Int", "count Int"),
    ] {
        let result = reply(id);
        assert_eq!(
            result.get("activeSignature").and_then(JsonValue::as_u64),
            Some(0),
            "{id}: {result:?}"
        );
        assert_eq!(
            result.get("activeParameter").and_then(JsonValue::as_u64),
            Some(index),
            "{id}"
        );
        let signatures = result
            .get("signatures")
            .and_then(JsonValue::as_array)
            .unwrap();
        assert_eq!(signatures.len(), 1);
        assert_eq!(
            signatures[0].get("label").and_then(JsonValue::as_str),
            Some(label)
        );
        let params = signatures[0]
            .get("parameters")
            .and_then(JsonValue::as_array)
            .unwrap();
        assert_eq!(params.len(), 2);
        assert_eq!(
            params[0].get("label").and_then(JsonValue::as_str),
            Some("item Str")
        );
        assert_eq!(
            params[1].get("label").and_then(JsonValue::as_str),
            Some(parameter)
        );
    }
    assert!(reply(23).get("contents").is_some());
    assert!(reply(31).get("contents").is_some());
    for id in [
        10, 16, 17, 18, 19, 20, 21, 22, 24, 25, 27, 28, 30, 32, 33, 35, 36, 38, 39, 42,
    ] {
        assert!(
            matches!(reply(id), JsonValue::Null),
            "{id}: {:?}",
            reply(id)
        );
    }
    assert!(
        matches!(response(41).get("error").and_then(|e| e.get("code")), Some(JsonValue::Number(n)) if *n == -32602.0)
    );
    for (roots, capability, available) in [
        (&[][..], caps, false),
        (
            &[root][..],
            r#"{"textDocument":{"hover":{"contentFormat":["markdown"]}}}"#,
            true,
        ),
    ] {
        let frames = graph_session_frames_with_caps(
            &project,
            roots,
            vec![
                opened(source, 1, original),
                opened(target, 1, declaration),
                signature_request(10, source, 3, 30),
            ],
            capability,
        );
        let response = frames
            .iter()
            .find(|frame| frame.get("id").and_then(JsonValue::as_u64) == Some(10))
            .unwrap()
            .get("result")
            .unwrap();
        let init = frames
            .iter()
            .find(|frame| frame.get("id").and_then(JsonValue::as_u64) == Some(1))
            .unwrap()
            .get("result")
            .unwrap()
            .get("capabilities")
            .unwrap();
        assert_eq!(init.get("signatureHelpProvider").is_some(), available);
        assert_eq!(!matches!(response, JsonValue::Null), available);
    }
    assert!(!project.0.join("no-cache").exists());
}

#[test]
fn lsp_importfree_signature_help_proves_local_positional_argument_and_scope() {
    let project = Project::new("lsp-local-signature-help");
    let root = "file:///virtual/project";
    let uri = "file:///virtual/project/main.phos";
    let alias = "file:///virtual/project/%6dain.phos";
    let leaf = "file:///virtual/project/leaf.phos";
    let source = concat!(
        "def use_it(item Int) -> Int:\r\n",
        "    return helper(\"😀\", item)\r\n",
        "def helper(value Str, count Int) -> Int:\r\n",
        "    return count\r\n"
    );
    let caps = r#"{"textDocument":{"hover":{"contentFormat":["plaintext"]}}}"#;
    let frames = graph_session_frames_with_caps(
        &project,
        &[root],
        vec![
            opened(uri, 1, source),
            signature_request(10, uri, 1, 18),
            signature_request(11, uri, 1, 19),
            signature_request(12, uri, 1, 21),
            signature_request(13, uri, 1, 24),
            signature_request(14, uri, 1, 27),
            signature_request(15, uri, 1, 20), // surrogate half
            signature_request(16, uri, 1, 17), // opening
            signature_request(17, uri, 1, 22), // comma
            signature_request(18, uri, 1, 23), // gap
            signature_request(19, uri, 1, 28), // close
            signature_request(20, uri, 1, 11), // callee
            hover_request(21, uri, 1, 11),
            definition_request(22, uri, 1, 11),
            definition_request(23, uri, 1, 24), // parameter read independently
            opened(alias, 1, source),
            signature_request(24, uri, 1, 24),
            changed(alias, "2", "[]"),
            signature_request(25, uri, 1, 24),
            closed(alias),
            signature_request(26, uri, 1, 24),
            replaced(
                uri,
                2,
                "def use_it(item Int) -> Int:\n    return helper(\"😀\", item)\ndef helper(item Str, myitem Str) -> Int:\n    return 1\n",
            ),
            signature_request(27, uri, 1, 24), // string label ambiguity
            hover_request(28, uri, 1, 11),     // hover unaffected
            replaced(uri, 3, &format!("import .leaf\r\n{source}")),
            opened(leaf, 1, "def other() -> Int:\n    return 17\n"),
            signature_request(29, uri, 2, 24),
            replaced(
                uri,
                4,
                "def use_it(helper Int) -> Int:\n    return helper(1,2)\ndef helper(value Int, count Int) -> Int:\n    return count\n",
            ),
            signature_request(30, uri, 1, 18),
            replaced(
                uri,
                5,
                "def use_it() -> Int:\n    return helper(1)\ndef helper(value Int,count Int) -> Int:\n    return count\n",
            ),
            signature_request(31, uri, 1, 18),
            replaced(
                uri,
                6,
                "def use_it() -> Int:\n    return helper(\n        1,2\n    )\ndef helper(value Int,count Int) -> Int:\n    return count\n",
            ),
            signature_request(32, uri, 2, 8),
            replaced(
                uri,
                7,
                "def use_it() -> Int:\n    return helper()\ndef helper() -> Int:\n    return 1\n",
            ),
            signature_request(33, uri, 1, 18),
            replaced(uri, 8, source),
            changed(uri, "9", "[]"),
            signature_request(34, uri, 1, 24),
            replaced(uri, 8, source),
            signature_request(35, uri, 1, 24),
            replaced(uri, 10, source),
            signature_request(36, uri, 1, 24),
            closed(uri),
            signature_request(37, uri, 1, 24),
        ],
        caps,
    );
    let response = |id| {
        frames
            .iter()
            .find(|f| f.get("id").and_then(JsonValue::as_u64) == Some(id))
            .unwrap()
    };
    let reply = |id| response(id).get("result").unwrap();
    for (id, index) in [
        (10, 0),
        (11, 0),
        (12, 0),
        (13, 1),
        (14, 1),
        (26, 1),
        (36, 1),
    ] {
        let result = reply(id);
        assert_eq!(
            result.get("activeSignature").and_then(JsonValue::as_u64),
            Some(0),
            "{id}: {result:?}"
        );
        assert_eq!(
            result.get("activeParameter").and_then(JsonValue::as_u64),
            Some(index),
            "{id}"
        );
        let sigs = result
            .get("signatures")
            .and_then(JsonValue::as_array)
            .unwrap();
        assert_eq!(sigs.len(), 1);
        assert_eq!(
            sigs[0].get("label").and_then(JsonValue::as_str),
            Some("def helper(value Str, count Int) -> Int")
        );
        let params = sigs[0]
            .get("parameters")
            .and_then(JsonValue::as_array)
            .unwrap();
        assert_eq!(params.len(), 2);
        assert_eq!(
            params[0].get("label").and_then(JsonValue::as_str),
            Some("value Str")
        );
        assert_eq!(
            params[1].get("label").and_then(JsonValue::as_str),
            Some("count Int")
        );
    }
    for id in [
        15, 16, 17, 18, 19, 20, 24, 25, 27, 29, 30, 31, 32, 33, 34, 35, 37,
    ] {
        assert!(
            matches!(reply(id), JsonValue::Null),
            "{id}: {:?}",
            reply(id)
        );
    }
    for id in [21, 28] {
        assert!(reply(id).get("contents").is_some());
    }
    for id in [22, 23] {
        assert_eq!(reply(id).get("uri").and_then(JsonValue::as_str), Some(uri));
    }
    let frames = graph_session_frames_with_caps(
        &project,
        &[root],
        vec![opened(uri, 1, source), signature_request(10, uri, 1, 24)],
        r#"{"textDocument":{"hover":{"contentFormat":["markdown"]}}}"#,
    );
    assert!(frames.iter().any(|frame| {
        frame.get("id").and_then(JsonValue::as_u64) == Some(10)
            && frame
                .get("result")
                .and_then(|v| v.get("activeParameter"))
                .and_then(JsonValue::as_u64)
                == Some(1)
    }));
    assert!(!project.0.join("no-cache").exists());
}

fn references_request(id: u32, uri: &str, line: u32, character: u32, include: bool) -> String {
    format!(
        r#"{{"jsonrpc":"2.0","id":{id},"method":"textDocument/references","params":{{"textDocument":{{"uri":{}}},"position":{{"line":{line},"character":{character}}},"context":{{"includeDeclaration":{include}}}}}}}"#,
        quoted(uri)
    )
}

#[test]
fn lsp_local_references_returns_complete_disjoint_identity_groups_only() {
    let project = Project::new("lsp-complete-local-references");
    let root = "file:///virtual/project";
    let uri = "file:///virtual/project/main.phos";
    let alias = "file:///virtual/project/%6dain.phos";
    let source = concat!(
        "# value 😀\r\n",
        "def choose(item Int) -> Int:\r\n",
        "    value := item\r\n",
        "    other := value + 1\r\n",
        "    value = other\r\n",
        "    return value\r\n",
        "def sibling() -> Int:\r\n",
        "    value := 9\r\n",
        "    return value\r\n",
    );
    let frames = graph_session_frames(
        &project,
        &[root],
        vec![
            references_request(10, uri, 2, 4, true),
            opened(uri, 1, source),
            references_request(11, uri, 2, 4, true),
            references_request(12, uri, 4, 4, false),
            references_request(13, uri, 8, 11, true),
            references_request(14, uri, 1, 11, true),
            references_request(15, uri, 0, 2, true),
            references_request(16, uri, 0, 9, true), // emoji half surrogate
            references_request(17, uri, 2, 9, true), // half-open end
            references_request(18, uri, 1, 4, true), // function declaration
            opened(alias, 1, source),
            references_request(19, uri, 2, 4, true),
            changed(alias, "2", "[]"),
            references_request(20, uri, 2, 4, true),
            closed(alias),
            references_request(21, uri, 2, 4, true),
            replaced(
                uri,
                2,
                "def choose(item Int) -> Int:\n    value := value + item\n    return value\n",
            ),
            references_request(22, uri, 2, 11, true),
            replaced(
                uri,
                3,
                "def choose(item Int) -> Int:\n    item = 2\n    return item\n",
            ),
            references_request(23, uri, 2, 11, true),
            replaced(
                uri,
                4,
                "def choose() -> Int:\n    value := 1\n    return 2\n",
            ),
            references_request(24, uri, 1, 4, true),
            replaced(uri, 5, source),
            changed(uri, "6", "[]"),
            references_request(25, uri, 2, 4, true),
            replaced(uri, 5, source),
            references_request(26, uri, 2, 4, true),
            replaced(uri, 7, source),
            references_request(27, uri, 2, 4, true),
            format!(
                r#"{{"jsonrpc":"2.0","id":28,"method":"textDocument/references","params":{{"textDocument":{{"uri":{}}},"position":{{"line":2,"character":4}},"context":{{}}}}}}"#,
                quoted(uri)
            ),
            closed(uri),
            references_request(29, uri, 2, 4, true),
        ],
    );
    let response = |id| {
        frames
            .iter()
            .find(|frame| frame.get("id").and_then(JsonValue::as_u64) == Some(id))
            .unwrap()
    };
    let reply = |id| response(id).get("result").unwrap();
    assert_eq!(
        reply(1)
            .get("capabilities")
            .and_then(|c| c.get("referencesProvider"))
            .and_then(JsonValue::as_bool),
        Some(true)
    );
    for (id, expected) in [
        (11, vec![(2, 4, 9), (3, 13, 18), (4, 4, 9), (5, 11, 16)]),
        (12, vec![(3, 13, 18), (4, 4, 9), (5, 11, 16)]),
        (13, vec![(7, 4, 9), (8, 11, 16)]),
        (14, vec![(1, 11, 15), (2, 13, 17)]),
        (21, vec![(2, 4, 9), (3, 13, 18), (4, 4, 9), (5, 11, 16)]),
        (27, vec![(2, 4, 9), (3, 13, 18), (4, 4, 9), (5, 11, 16)]),
    ] {
        let locations = reply(id)
            .as_array()
            .unwrap_or_else(|| panic!("{id}: {:?}", reply(id)));
        assert_eq!(locations.len(), expected.len(), "{id}: {locations:?}");
        for (location, (line, start, end)) in locations.iter().zip(expected) {
            assert_eq!(location.get("uri").and_then(JsonValue::as_str), Some(uri));
            let range = location.get("range").unwrap();
            for (key, col) in [("start", start), ("end", end)] {
                let point = range.get(key).unwrap();
                assert_eq!(
                    point.get("line").and_then(JsonValue::as_u64),
                    Some(line),
                    "{id}"
                );
                assert_eq!(
                    point.get("character").and_then(JsonValue::as_u64),
                    Some(col),
                    "{id}"
                );
            }
        }
    }
    for id in [10, 15, 16, 17, 18, 19, 20, 22, 23, 24, 25, 26, 29] {
        assert!(
            matches!(reply(id), JsonValue::Null),
            "{id}: {:?}",
            reply(id)
        );
    }
    assert!(
        matches!(response(28).get("error").and_then(|e|e.get("code")),Some(JsonValue::Number(n)) if *n == -32602.0)
    );
    let unrooted = graph_session_frames(
        &project,
        &[],
        vec![
            opened(uri, 1, source),
            references_request(10, uri, 2, 4, true),
        ],
    );
    assert!(unrooted.iter().any(|frame|frame.get("id").and_then(JsonValue::as_u64)==Some(10)
        && matches!(frame.get("error").and_then(|e|e.get("code")),Some(JsonValue::Number(n)) if *n == -32601.0)));
    assert!(unrooted.iter().any(|frame| {
        frame.get("id").and_then(JsonValue::as_u64) == Some(1)
            && frame
                .get("result")
                .and_then(|r| r.get("capabilities"))
                .and_then(|c| c.get("referencesProvider"))
                .is_none()
    }));
    assert!(!project.0.join("no-cache").exists());
}

#[test]
fn lsp_direct_function_references_require_complete_exact_occurrences() {
    let project = Project::new("lsp-direct-function-references");
    let root = "file:///virtual/project";
    let uri = "file:///virtual/project/main.phos";
    let alias = "file:///virtual/project/%6dain.phos";
    let source = concat!(
        "# answer 😀\r\n",
        "def choose(item Int) -> Int:\r\n",
        "    value := answer(item)\r\n",
        "    return answer(value)\r\n",
        "def answer(value Int) -> Int:\r\n",
        "    return value\r\n"
    );
    let frames = graph_session_frames(
        &project,
        &[root],
        vec![
            opened(uri, 1, source),
            references_request(10, uri, 2, 13, true),
            references_request(11, uri, 4, 4, false),
            references_request(12, uri, 3, 11, true),
            references_request(13, uri, 2, 19, true), // half-open function end
            references_request(14, uri, 0, 2, true),  // comment
            references_request(15, uri, 2, 4, true),  // local value identity
            opened(alias, 1, source),
            references_request(16, uri, 2, 13, true),
            closed(alias),
            references_request(17, uri, 2, 13, true),
            replaced(
                uri,
                2,
                "def answer(value Int) -> Int:\n    return value\ndef choose() -> Int:\n    callback := answer\n    return answer(1)\n",
            ),
            references_request(18, uri, 4, 11, true), // incomplete bare function use
            replaced(
                uri,
                3,
                "def answer(value Int) -> Int:\n    return value\ndef choose(answer Int) -> Int:\n    return answer(1)\n",
            ),
            references_request(19, uri, 3, 11, true),
            replaced(
                uri,
                4,
                "def answer(value Int) -> Int:\n    return value\ndef choose() -> Int:\n    return answer()\n",
            ),
            references_request(20, uri, 3, 11, true),
            replaced(uri, 5, "def answer(value Int) -> Int:\n    return value\n"),
            references_request(21, uri, 0, 4, true), // no positive call fact
            replaced(uri, 6, source),
            changed(uri, "7", "[]"),
            references_request(22, uri, 2, 13, true),
            replaced(uri, 8, source),
            references_request(23, uri, 2, 13, true),
        ],
    );
    let reply = |id| {
        frames
            .iter()
            .find(|frame| frame.get("id").and_then(JsonValue::as_u64) == Some(id))
            .unwrap()
            .get("result")
            .unwrap()
    };
    for (id, expected) in [
        (10, vec![(2, 13, 19), (3, 11, 17), (4, 4, 10)]),
        (11, vec![(2, 13, 19), (3, 11, 17)]),
        (12, vec![(2, 13, 19), (3, 11, 17), (4, 4, 10)]),
        (15, vec![(2, 4, 9), (3, 18, 23)]),
        (17, vec![(2, 13, 19), (3, 11, 17), (4, 4, 10)]),
        (23, vec![(2, 13, 19), (3, 11, 17), (4, 4, 10)]),
    ] {
        let locations = reply(id)
            .as_array()
            .unwrap_or_else(|| panic!("{id}: {:?}", reply(id)));
        assert_eq!(locations.len(), expected.len(), "{id}: {locations:?}");
        for (location, (line, start, end)) in locations.iter().zip(expected) {
            assert_eq!(location.get("uri").and_then(JsonValue::as_str), Some(uri));
            let range = location.get("range").unwrap();
            for (key, col) in [("start", start), ("end", end)] {
                let point = range.get(key).unwrap();
                assert_eq!(
                    point.get("line").and_then(JsonValue::as_u64),
                    Some(line),
                    "{id}"
                );
                assert_eq!(
                    point.get("character").and_then(JsonValue::as_u64),
                    Some(col),
                    "{id}"
                );
            }
        }
    }
    for id in [13, 14, 16, 18, 19, 20, 21, 22] {
        assert!(
            matches!(reply(id), JsonValue::Null),
            "{id}: {:?}",
            reply(id)
        );
    }
    assert!(!project.0.join("no-cache").exists());
}

#[test]
fn lsp_semantic_tokens_use_exact_categories_and_current_rooted_text() {
    let project = Project::new("lsp-semantic-tokens");
    let root = "file:///virtual/project";
    let uri = "file:///virtual/project/main.phos";
    let alias = "file:///virtual/project/%6dain.phos";
    let source = concat!(
        "# answer 😀\r\n",
        "def choose(item Int) -> Int:\r\n",
        "    value := answer(item)\r\n",
        "    return answer(value)\r\n",
        "def answer(value Int) -> Int:\r\n",
        "    return value\r\n"
    );
    let request = |id, uri: &str| {
        format!(
            r#"{{"jsonrpc":"2.0","id":{id},"method":"textDocument/semanticTokens/full","params":{{"textDocument":{{"uri":{}}}}}}}"#,
            quoted(uri)
        )
    };
    let caps = r#"{"textDocument":{"semanticTokens":{"requests":{"full":{"delta":true}},"formats":["relative"],"tokenTypes":["function","variable","parameter","type"],"tokenModifiers":["declaration"]}}}"#;
    let frames = graph_session_frames_with_caps(&project,&[root],vec![
        request(10,uri), opened(uri,1,source), request(11,uri),
        opened(alias,1,source), request(12,uri), closed(alias), request(13,uri),
        changed(uri,"2","[]"), request(14,uri), replaced(uri,3,source), request(15,uri),
        replaced(uri,4,"import .leaf\ndef choose(item Int) -> Int:\n    return item\n"), request(16,uri),
        replaced(uri,5,"def use_it(item Int) -> Int:\n    return helper(\"😀\", item)\ndef helper(label Str, item Int) -> Int:\n    return item\n"), request(17,uri),
        closed(uri),request(18,uri),
        r#"{"jsonrpc":"2.0","id":19,"method":"textDocument/semanticTokens/full","params":{"textDocument":{}}}"#.to_owned(),
    ],caps);
    let response = |id| {
        frames
            .iter()
            .find(|f| f.get("id").and_then(JsonValue::as_u64) == Some(id))
            .unwrap()
    };
    let provider = response(1)
        .get("result")
        .unwrap()
        .get("capabilities")
        .unwrap()
        .get("semanticTokensProvider")
        .unwrap();
    assert_eq!(
        provider.get("full").and_then(JsonValue::as_bool),
        Some(true)
    );
    assert!(provider.get("range").is_none());
    let legend = provider.get("legend").unwrap();
    for (field, expected) in [
        ("tokenTypes", &["function", "variable", "parameter"][..]),
        ("tokenModifiers", &["declaration"][..]),
    ] {
        let values = legend
            .get(field)
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(values, expected);
    }
    let decode = |id| {
        let result = response(id).get("result").unwrap();
        assert!(result.get("resultId").is_none());
        let data = result
            .get("data")
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_u64().unwrap())
            .collect::<Vec<_>>();
        let (mut row, mut start) = (0, 0);
        let (tokens, remainder) = data.as_chunks::<5>();
        assert!(remainder.is_empty());
        tokens
            .iter()
            .map(|d| {
                row += d[0];
                start = if d[0] == 0 { start + d[1] } else { d[1] };
                (row, start, d[2], d[3], d[4])
            })
            .collect::<Vec<_>>()
    };
    let expected = vec![
        (1, 4, 6, 0, 1),
        (1, 11, 4, 2, 1),
        (2, 4, 5, 1, 1),
        (2, 13, 6, 0, 0),
        (2, 20, 4, 2, 0),
        (3, 11, 6, 0, 0),
        (3, 18, 5, 1, 0),
        (4, 4, 6, 0, 1),
        (4, 11, 5, 2, 1),
        (5, 11, 5, 2, 0),
    ];
    for id in [11, 13, 15] {
        assert_eq!(decode(id), expected);
    }
    for id in [10, 12, 14, 16, 18] {
        assert!(
            matches!(response(id).get("result"), Some(JsonValue::Null)),
            "id {id}"
        );
    }
    assert!(decode(17).contains(&(1, 24, 4, 2, 0)), "{:?}", decode(17));
    assert!(response(19).get("error").unwrap().get("code").is_some());
    for (roots, caps) in [
        (&[][..], caps),
        (&[root][..], "{}"),
        (
            &[root][..],
            r#"{"textDocument":{"semanticTokens":{"requests":{"full":false},"formats":["relative"],"tokenTypes":["function","variable","parameter"],"tokenModifiers":["declaration"]}}}"#,
        ),
    ] {
        let frames = graph_session_frames_with_caps(
            &project,
            roots,
            vec![opened(uri, 1, source), request(20, uri)],
            caps,
        );
        assert!(
            frames[0]
                .get("result")
                .unwrap()
                .get("capabilities")
                .unwrap()
                .get("semanticTokensProvider")
                .is_none()
        );
        assert!(matches!(
            frames
                .iter()
                .find(|f| f.get("id").and_then(JsonValue::as_u64) == Some(20))
                .unwrap()
                .get("result"),
            Some(JsonValue::Null)
        ));
    }
}

#[test]
fn lsp_rename_is_an_exact_versioned_suggestion_and_never_mutates_buffer() {
    let project = Project::new("lsp-local-rename");
    let root = "file:///virtual/project";
    let uri = "file:///virtual/project/main.phos";
    let alias = "file:///virtual/project/%6dain.phos";
    let source = concat!(
        "# value 😀\r\n",
        "def choose(item Int) -> Int:\r\n",
        "    value := item\r\n",
        "    other := value + value\r\n",
        "    value = other\r\n",
        "    return value\r\n"
    );
    let caps = r#"{"workspace":{"workspaceEdit":{"documentChanges":true}},"textDocument":{"rename":{"prepareSupport":true}}}"#;
    let request = |id, uri: &str, line, character, name: Option<&str>| {
        let method = if name.is_some() {
            "rename"
        } else {
            "prepareRename"
        };
        let name = name
            .map(|n| format!(r#", "newName":{}"#, quoted(n)))
            .unwrap_or_default();
        format!(
            r#"{{"jsonrpc":"2.0","id":{id},"method":"textDocument/{method}","params":{{"textDocument":{{"uri":{}}},"position":{{"line":{line},"character":{character}}}{name}}}}}"#,
            quoted(uri)
        )
    };
    let frames=graph_session_frames_with_caps(&project,&[root],vec![
        request(10,uri,2,4,None),opened(uri,1,source),request(11,uri,3,14,None),request(12,uri,4,4,Some("replacement")),request(13,uri,2,4,None),
        request(14,uri,2,4,Some("other")),request(15,uri,1,11,Some("input")),request(16,uri,0,9,None),request(17,uri,2,9,None),
        opened(alias,1,source),request(18,uri,2,4,None),changed(alias,"2","[]"),request(19,uri,2,4,None),closed(alias),request(20,uri,2,4,None),
        replaced(uri,2,source),request(21,uri,2,4,Some("result")),changed(uri,"3","[]"),request(22,uri,2,4,None),replaced(uri,2,source),request(23,uri,2,4,None),replaced(uri,4,source),request(24,uri,2,4,Some("result")),
        replaced(uri,5,&format!("{source}def sibling() -> Int:\r\n    value := 9\r\n    return value\r\n")),request(25,uri,2,4,None),references_request(26,uri,2,4,true),
        closed(uri),request(27,uri,2,4,Some("result")),
        format!(r#"{{"jsonrpc":"2.0","id":28,"method":"textDocument/rename","params":{{"textDocument":{{"uri":{}}},"position":{{"line":2,"character":4}},"newName":7}}}}"#,quoted(uri)),
        r#"{"jsonrpc":"2.0","id":29,"method":"textDocument/prepareRename","params":{"textDocument":{},"position":{"line":2,"character":4}}}"#.to_owned(),
    ],caps);
    let response = |id| {
        frames
            .iter()
            .find(|f| f.get("id").and_then(JsonValue::as_u64) == Some(id))
            .unwrap()
    };
    let provider = response(1)
        .get("result")
        .unwrap()
        .get("capabilities")
        .unwrap()
        .get("renameProvider")
        .unwrap();
    assert_eq!(
        provider.get("prepareProvider").and_then(JsonValue::as_bool),
        Some(true)
    );
    let range = |r: &JsonValue| {
        let start = r.get("start").unwrap();
        let end = r.get("end").unwrap();
        let row = start.get("line").and_then(JsonValue::as_u64).unwrap();
        assert_eq!(end.get("line").and_then(JsonValue::as_u64), Some(row));
        (
            row,
            start.get("character").and_then(JsonValue::as_u64).unwrap(),
            end.get("character").and_then(JsonValue::as_u64).unwrap(),
        )
    };
    for (id, expected) in [(11, (3, 13, 18)), (13, (2, 4, 9)), (20, (2, 4, 9))] {
        let result = response(id).get("result").unwrap();
        assert_eq!(range(result.get("range").unwrap()), expected);
        assert_eq!(
            result.get("placeholder").and_then(JsonValue::as_str),
            Some("value")
        );
    }
    for (id, version, name, expected) in [
        (
            12,
            1,
            "replacement",
            vec![(2, 4, 9), (3, 13, 18), (3, 21, 26), (4, 4, 9), (5, 11, 16)],
        ),
        (15, 1, "input", vec![(1, 11, 15), (2, 13, 17)]),
        (
            21,
            2,
            "result",
            vec![(2, 4, 9), (3, 13, 18), (3, 21, 26), (4, 4, 9), (5, 11, 16)],
        ),
        (
            24,
            4,
            "result",
            vec![(2, 4, 9), (3, 13, 18), (3, 21, 26), (4, 4, 9), (5, 11, 16)],
        ),
    ] {
        let result = response(id).get("result").unwrap();
        assert!(result.get("changes").is_none());
        let changes = result.get("documentChanges").unwrap().as_array().unwrap();
        assert_eq!(changes.len(), 1);
        let doc = changes[0].get("textDocument").unwrap();
        assert_eq!(doc.get("uri").and_then(JsonValue::as_str), Some(uri));
        assert_eq!(
            doc.get("version").and_then(JsonValue::as_u64),
            Some(version)
        );
        let actual = changes[0]
            .get("edits")
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .map(|edit| {
                assert_eq!(edit.get("newText").and_then(JsonValue::as_str), Some(name));
                range(edit.get("range").unwrap())
            })
            .collect::<Vec<_>>();
        assert_eq!(actual, expected);
    }
    for id in [10, 14, 16, 17, 18, 19, 22, 23, 25, 27] {
        assert!(
            matches!(response(id).get("result"), Some(JsonValue::Null)),
            "id {id}"
        );
    }
    assert_eq!(
        response(26)
            .get("result")
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        5
    );
    for id in [28, 29] {
        assert!(
            matches!(response(id).get("error").unwrap().get("code"),Some(JsonValue::Number(n)) if *n == -32602.0)
        );
    }
    for (roots, caps) in [
        (&[][..], caps),
        (&[root][..], "{}"),
        (
            &[root][..],
            r#"{"workspace":{"workspaceEdit":{"documentChanges":true}},"textDocument":{"rename":{"prepareSupport":false}}}"#,
        ),
        (
            &[root][..],
            r#"{"workspace":{"workspaceEdit":{"documentChanges":false}},"textDocument":{"rename":{"prepareSupport":true}}}"#,
        ),
    ] {
        let frames = graph_session_frames_with_caps(
            &project,
            roots,
            vec![
                opened(uri, 1, source),
                request(30, uri, 2, 4, None),
                request(31, uri, 2, 4, Some("result")),
            ],
            caps,
        );
        assert!(
            frames[0]
                .get("result")
                .unwrap()
                .get("capabilities")
                .unwrap()
                .get("renameProvider")
                .is_none()
        );
        for id in [30, 31] {
            let frame = frames
                .iter()
                .find(|f| f.get("id").and_then(JsonValue::as_u64) == Some(id))
                .unwrap();
            assert!(
                matches!(frame.get("error").unwrap().get("code"),Some(JsonValue::Number(n)) if *n == -32601.0)
            );
        }
    }
}

#[test]
fn lsp_relative_module_completion_uses_only_exact_open_ready_candidates() {
    let project = Project::new("lsp-module-completion");
    let root = "file:///virtual/project";
    let separate = "file:///virtual/project/pkg/separate";
    let uri = "file:///virtual/project/main.phos";
    let alias = "file:///virtual/project/%6dain.phos";
    let leaf = "file:///virtual/project/leaf.phos";
    let leaf_alias = "file:///virtual/project/%6ceaf.phos";
    let leaf_pkg = "file:///virtual/project/leaf/__init__.phos";
    let learn = "file:///virtual/project/learn/__init__.phos";
    let lead = "file:///virtual/project/lead.phos";
    let source =
        "import .lea\r\nimport .missing\r\n# .leaf 😀 decoy\r\ndef main():\r\n    print(1)\r\n";
    let ready = "def helper() -> Int:\n    return 17\n";
    let request = |id, uri: &str, line, character| {
        format!(
            r#"{{"jsonrpc":"2.0","id":{id},"method":"textDocument/completion","params":{{"textDocument":{{"uri":{}}},"position":{{"line":{line},"character":{character}}}}}}}"#,
            quoted(uri)
        )
    };
    let frames=graph_session_frames(&project,&[root,separate],vec![
        request(10,uri,0,11),opened(uri,1,source),request(11,uri,0,11),
        opened(leaf,1,ready),opened(learn,1,ready),opened(lead,1,"import .missing\n"),
        opened("file:///virtual/project/lea.phos",1,ready),opened("file:///virtual/project/least.phos",1,"def broken(\n"),
        opened("file:///virtual/project/leak.phos",1,"import .main\n"),opened("file:///virtual/project/lea-invalid.phos",1,ready),
        opened("file:///virtual/project/leash.phos",1,"import .lea\ndef broken() -> Int:\n    value := 1\n    value := 2\n    return value\n"),
        request(12,uri,0,11),request(13,uri,0,10),request(14,uri,0,12),request(15,uri,2,7),
        opened(leaf_alias,1,ready),request(16,uri,0,11),changed(leaf_alias,"2","[]"),request(17,uri,0,11),closed(leaf_alias),request(18,uri,0,11),
        opened(leaf_pkg,1,ready),request(19,uri,0,11),closed(leaf_pkg),request(20,uri,0,11),
        opened(alias,1,source),request(21,uri,0,11),closed(alias),changed(uri,"2","[]"),request(22,uri,0,11),replaced(uri,1,source),request(23,uri,0,11),replaced(uri,3,source),request(24,uri,0,11),
        replaced(uri,4,"from .lea import helper\ndef main():\n    print(1)\n"),request(25,uri,0,9),
        replaced(uri,5,"import .pkg:lea\n"),opened("file:///virtual/project/pkg/leaf.phos",1,ready),opened("file:///virtual/project/pkg/separate/learn.phos",1,ready),request(26,uri,0,15),
        replaced(uri,6,"import ..lea\n"),request(27,uri,0,12),
        replaced(uri,7,"import .lea\ndef choose() -> Int:\n    value := 1\n    value := 2\n    return value\n"),request(28,uri,0,11),
        replaced(uri,8,"import .\n"),request(29,uri,0,8),closed(uri),request(30,uri,0,11),
        r#"{"jsonrpc":"2.0","id":31,"method":"textDocument/completion","params":{"textDocument":{},"position":{"line":0,"character":0}}}"#.to_owned(),
    ]);
    let response = |id| {
        frames
            .iter()
            .find(|f| f.get("id").and_then(JsonValue::as_u64) == Some(id))
            .unwrap()
    };
    let provider = response(1)
        .get("result")
        .unwrap()
        .get("capabilities")
        .unwrap()
        .get("completionProvider")
        .unwrap();
    assert!(matches!(provider,JsonValue::Object(map) if map.is_empty()));
    let items = |id| {
        let result = response(id).get("result").unwrap();
        assert_eq!(
            result.get("isIncomplete").and_then(JsonValue::as_bool),
            Some(true)
        );
        result.get("items").unwrap().as_array().unwrap()
    };
    for (id, expected, start, end) in [
        (12, vec!["leaf", "learn"], 8, 11),
        (16, vec!["learn"], 8, 11),
        (17, vec!["learn"], 8, 11),
        (18, vec!["leaf", "learn"], 8, 11),
        (19, vec!["learn"], 8, 11),
        (20, vec!["leaf", "learn"], 8, 11),
        (24, vec!["leaf", "learn"], 8, 11),
        (25, vec!["leaf", "learn"], 6, 9),
        (26, vec!["leaf"], 12, 15),
    ] {
        let actual = items(id)
            .iter()
            .map(|item| {
                let label = item.get("label").and_then(JsonValue::as_str).unwrap();
                assert_eq!(item.get("kind").and_then(JsonValue::as_u64), Some(9));
                let edit = item.get("textEdit").unwrap();
                assert_eq!(edit.get("newText").and_then(JsonValue::as_str), Some(label));
                let range = edit.get("range").unwrap();
                for (key, col) in [("start", start), ("end", end)] {
                    let pos = range.get(key).unwrap();
                    assert_eq!(pos.get("line").and_then(JsonValue::as_u64), Some(0));
                    assert_eq!(pos.get("character").and_then(JsonValue::as_u64), Some(col));
                }
                assert!(item.get("additionalTextEdits").is_none());
                label
            })
            .collect::<Vec<_>>();
        assert_eq!(actual, expected, "request {id}");
    }
    for id in [10, 11, 13, 14, 15, 21, 22, 23, 27, 28, 29, 30] {
        assert!(items(id).is_empty(), "request {id}: {:?}", items(id));
    }
    assert!(
        matches!(response(31).get("error").unwrap().get("code"),Some(JsonValue::Number(n)) if *n == -32602.0)
    );
    let frames = graph_session_frames(
        &project,
        &[],
        vec![
            opened(uri, 1, source),
            opened(leaf, 1, ready),
            request(32, uri, 0, 11),
        ],
    );
    assert!(
        frames[0]
            .get("result")
            .unwrap()
            .get("capabilities")
            .unwrap()
            .get("completionProvider")
            .is_none()
    );
    assert!(
        frames
            .iter()
            .find(|f| f.get("id").and_then(JsonValue::as_u64) == Some(32))
            .unwrap()
            .get("result")
            .unwrap()
            .get("items")
            .unwrap()
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn lsp_qualified_call_completion_reuses_current_call_and_exact_provider_proof() {
    let project = Project::new("lsp-qualified-call-completion");
    let root = "file:///virtual/project";
    let uri = "file:///virtual/project/main.phos";
    let leaf = "file:///virtual/project/leaf.phos";
    let alias = "file:///virtual/project/%6ceaf.phos";
    let source =
        "import .leaf as local\r\ndef use_it(item Int) -> Int:\r\n    return local:hel(item)\r\n";
    let target = concat!(
        "def hel(item Int) -> Int:\n    return item\n",
        "def helper(item Int) -> Int:\n    return item\n",
        "def helpful(item Int) -> Int:\n    return item\n",
        "def helix(item Int, other Int) -> Int:\n    return item + other\n",
        "def _helper(item Int) -> Int:\n    return item\n"
    );
    let request = |id, line, character| {
        format!(
            r#"{{"jsonrpc":"2.0","id":{id},"method":"textDocument/completion","params":{{"textDocument":{{"uri":{}}},"position":{{"line":{line},"character":{character}}}}}}}"#,
            quoted(uri)
        )
    };
    let frames = graph_session_frames(
        &project,
        &[root],
        vec![
            opened(uri, 1, source),
            request(10, 2, 20),
            opened(leaf, 1, target),
            request(11, 2, 20),
            request(12, 2, 19),
            request(13, 2, 16),
            request(14, 2, 21),
            opened(alias, 1, target),
            request(15, 2, 20),
            closed(alias),
            request(16, 2, 20),
            replaced(leaf, 2, &format!("import .missing\n{target}")),
            request(17, 2, 20),
            replaced(leaf, 3, &format!("import .main\n{target}")),
            request(18, 2, 20),
            replaced(leaf, 4, target),
            request(19, 2, 20),
            replaced(uri, 2, &format!("import .missing\n{source}")),
            request(20, 3, 20),
            replaced(
                uri,
                3,
                "import .leaf as local\ndef use_it(local Int) -> Int:\n    return local:hel(local)\n",
            ),
            request(21, 2, 20),
            replaced(
                uri,
                4,
                "from .leaf import helper as hel\ndef use_it(item Int) -> Int:\n    return hel(item)\n",
            ),
            request(22, 2, 14),
            replaced(uri, 5, source),
            changed(uri, "6", "[]"),
            request(23, 2, 20),
            replaced(uri, 7, source),
            request(24, 2, 20),
            replaced(
                leaf,
                5,
                target
                    .strip_prefix("def hel(item Int) -> Int:\n    return item\n")
                    .unwrap(),
            ),
            request(26, 2, 20),
            replaced(
                leaf,
                6,
                "def helix(item Int, other Int) -> Int:\n    return item + other\n",
            ),
            request(27, 2, 20),
            closed(leaf),
            request(25, 2, 20),
        ],
    );
    let response = |id| {
        frames
            .iter()
            .find(|f| f.get("id").and_then(JsonValue::as_u64) == Some(id))
            .unwrap()
    };
    let items = |id| {
        let result = response(id).get("result").unwrap();
        assert_eq!(
            result.get("isIncomplete").and_then(JsonValue::as_bool),
            Some(true)
        );
        result.get("items").unwrap().as_array().unwrap()
    };
    for id in [11, 16, 19, 24, 26] {
        let actual = items(id)
            .iter()
            .map(|item| {
                let label = item.get("label").and_then(JsonValue::as_str).unwrap();
                assert_eq!(item.get("kind").and_then(JsonValue::as_u64), Some(3));
                let edit = item.get("textEdit").unwrap();
                assert_eq!(edit.get("newText").and_then(JsonValue::as_str), Some(label));
                let range = edit.get("range").unwrap();
                for (key, col) in [("start", 17), ("end", 20)] {
                    let pos = range.get(key).unwrap();
                    assert_eq!(pos.get("line").and_then(JsonValue::as_u64), Some(2));
                    assert_eq!(pos.get("character").and_then(JsonValue::as_u64), Some(col));
                }
                label
            })
            .collect::<Vec<_>>();
        assert_eq!(actual, ["helper", "helpful"], "id {id}");
    }
    for id in [10, 12, 13, 14, 15, 17, 18, 20, 21, 22, 23, 25, 27] {
        assert!(items(id).is_empty(), "id {id}: {:?}", items(id));
    }
}

#[test]
fn lsp_bare_call_completion_uses_checked_lexical_shadow_at_exact_callee_end() {
    let project = Project::new("lsp-bare-call-completion");
    let root = "file:///virtual/project";
    let uri = "file:///virtual/project/main.phos";
    let alias = "file:///virtual/project/%6dain.phos";
    let targets = concat!(
        "def helper(item Int) -> Int:\r\n    return item\r\n",
        "def helpful(item Int) -> Int:\r\n    return item\r\n",
        "def helix(item Int, other Int) -> Int:\r\n    return item + other\r\n",
        "def _helper(item Int) -> Int:\r\n    return item\r\n"
    );
    let source = format!(
        "def choose(item Int) -> Int:\r\n    if item > 0:\r\n        helper := 2\r\n        hel(item)\r\n    helper := hel(item)\r\n    return hel(item)\r\ndef hidden(hel Int) -> Int:\r\n    return hel(1)\r\n{targets}"
    );
    let request = |id, line, character| {
        format!(
            r#"{{"jsonrpc":"2.0","id":{id},"method":"textDocument/completion","params":{{"textDocument":{{"uri":{}}},"position":{{"line":{line},"character":{character}}}}}}}"#,
            quoted(uri)
        )
    };
    let frames = graph_session_frames(
        &project,
        &[root],
        vec![
            request(10, 4, 17),
            opened(uri, 1, &source),
            request(11, 3, 11),
            request(12, 4, 17),
            request(13, 5, 14),
            request(14, 7, 14),
            request(15, 4, 16),
            request(16, 4, 18),
            definition_request(17, uri, 4, 15),
            signature_request(18, uri, 4, 18),
            opened(alias, 1, &source),
            request(19, 4, 17),
            closed(alias),
            request(20, 4, 17),
            changed(uri, "2", "[]"),
            request(21, 4, 17),
            replaced(uri, 1, &source),
            request(22, 4, 17),
            replaced(uri, 3, &source),
            request(23, 4, 17),
            replaced(
                uri,
                4,
                &format!("def choose(helper Int) -> Int:\r\n    return hel(1)\r\n{targets}"),
            ),
            request(24, 1, 14),
            replaced(
                uri,
                5,
                &format!(
                    "import .leaf\r\ndef choose(item Int) -> Int:\r\n    return hel(item)\r\n{targets}"
                ),
            ),
            opened(
                "file:///virtual/project/leaf.phos",
                1,
                "def answer() -> Int:\n    return 1\n",
            ),
            request(25, 2, 14),
            replaced(
                uri,
                6,
                &format!("def choose(item Int) -> Int:\r\n    return hel(item + 1)\r\n{targets}"),
            ),
            request(26, 1, 14),
            replaced(
                uri,
                7,
                &format!(
                    "def choose(item Int) -> Int:\r\n    return hel(item)\r\ndef hel(item Int) -> Int:\r\n    return item\r\n{targets}"
                ),
            ),
            request(27, 1, 14),
            replaced(
                uri,
                8,
                &format!(
                    "def _hidden(item Int) -> Int:\r\n    return hel(item)\r\ndef choose(item Int) -> Int:\r\n    return hel(item)\r\n{targets}"
                ),
            ),
            request(29, 1, 14),
            request(30, 3, 14),
            closed(uri),
            request(28, 1, 14),
        ],
    );
    let response = |id| {
        frames
            .iter()
            .find(|f| f.get("id").and_then(JsonValue::as_u64) == Some(id))
            .unwrap()
    };
    let items = |id| {
        let result = response(id).get("result").unwrap();
        assert_eq!(
            result.get("isIncomplete").and_then(JsonValue::as_bool),
            Some(true)
        );
        result.get("items").unwrap().as_array().unwrap()
    };
    for (id, row, col, expected) in [
        (11, 3, 8, vec!["helpful"]),
        (12, 4, 14, vec!["helper", "helpful"]),
        (13, 5, 11, vec!["helpful"]),
        (20, 4, 14, vec!["helper", "helpful"]),
        (23, 4, 14, vec!["helper", "helpful"]),
        (24, 1, 11, vec!["helpful"]),
        (27, 1, 11, vec!["helper", "helpful"]),
        (30, 3, 11, vec!["helper", "helpful"]),
    ] {
        let actual = items(id)
            .iter()
            .map(|item| {
                let name = item.get("label").and_then(JsonValue::as_str).unwrap();
                assert_eq!(item.get("kind").and_then(JsonValue::as_u64), Some(3));
                let edit = item.get("textEdit").unwrap();
                assert_eq!(edit.get("newText").and_then(JsonValue::as_str), Some(name));
                let range = edit.get("range").unwrap();
                for (key, expected) in [("start", col), ("end", col + 3)] {
                    let pos = range.get(key).unwrap();
                    assert_eq!(pos.get("line").and_then(JsonValue::as_u64), Some(row));
                    assert_eq!(
                        pos.get("character").and_then(JsonValue::as_u64),
                        Some(expected)
                    );
                }
                name
            })
            .collect::<Vec<_>>();
        assert_eq!(actual, expected, "request {id}");
    }
    for id in [10, 14, 15, 16, 19, 21, 22, 25, 26, 28, 29] {
        assert!(items(id).is_empty(), "id {id}: {:?}", items(id));
    }
    for id in [17, 18] {
        assert!(matches!(response(id).get("result"), Some(JsonValue::Null)));
    }
}

#[test]
fn lsp_local_value_completion_uses_only_visible_whole_value_prefix_declarations() {
    let project = Project::new("lsp-local-value-completion");
    let root = "file:///virtual/project";
    let uri = "file:///virtual/project/main.phos";
    let alias = "file:///virtual/project/%6dain.phos";
    let source = concat!(
        "def choose(items Int, item_count Int) -> Int:\r\n",
        "    item_total := 3\r\n",
        "    item_temp := it\r\n",
        "    item_total = it\r\n",
        "    return it\r\n",
        "def _hidden(items Int) -> Int:\r\n    return it\r\n"
    );
    let request = |id, line, character| {
        format!(
            r#"{{"jsonrpc":"2.0","id":{id},"method":"textDocument/completion","params":{{"textDocument":{{"uri":{}}},"position":{{"line":{line},"character":{character}}}}}}}"#,
            quoted(uri)
        )
    };
    let frames = graph_session_frames(
        &project,
        &[root],
        vec![
            request(10, 2, 19),
            opened(uri, 1, source),
            request(11, 2, 19),
            request(12, 3, 19),
            request(13, 4, 13),
            request(14, 2, 18),
            request(15, 2, 13),
            request(16, 3, 14),
            request(17, 6, 13),
            definition_request(18, uri, 4, 11),
            opened(alias, 1, source),
            request(19, 2, 19),
            closed(alias),
            request(20, 2, 19),
            changed(uri, "2", "[]"),
            request(21, 2, 19),
            replaced(uri, 1, source),
            request(22, 2, 19),
            replaced(uri, 3, source),
            request(23, 2, 19),
            replaced(
                uri,
                4,
                "def choose(items Int) -> Int:\n    item_total := 2\n    return item_\n",
            ),
            request(24, 2, 16),
            replaced(uri, 5, "def choose(items Int) -> Int:\n    return it + 1\n"),
            request(25, 1, 13),
            replaced(
                uri,
                6,
                "def choose(items Int) -> Int:\n    items = it\n    return it\n",
            ),
            request(26, 2, 13),
            replaced(
                uri,
                7,
                "def choose(items Int) -> Int:\n    if true:\n        return it\n    return 0\n",
            ),
            request(27, 2, 17),
            replaced(
                uri,
                8,
                "def choose(item Str, items Str) -> Str:\n    return item\n",
            ),
            request(28, 1, 15),
            replaced(
                uri,
                9,
                "def choose(items Int) -> Int:\n    return it\ndef it() -> Int:\n    return 1\n",
            ),
            request(29, 1, 13),
            closed(uri),
            request(30, 2, 19),
        ],
    );
    let response = |id| {
        frames
            .iter()
            .find(|f| f.get("id").and_then(JsonValue::as_u64) == Some(id))
            .unwrap()
    };
    let items = |id| {
        let result = response(id).get("result").unwrap();
        assert_eq!(
            result.get("isIncomplete").and_then(JsonValue::as_bool),
            Some(true)
        );
        result.get("items").unwrap().as_array().unwrap()
    };
    for (id, row, col, len, expected) in [
        (11, 2, 17, 2, vec!["item_count", "item_total", "items"]),
        (
            12,
            3,
            17,
            2,
            vec!["item_count", "item_temp", "item_total", "items"],
        ),
        (
            13,
            4,
            11,
            2,
            vec!["item_count", "item_temp", "item_total", "items"],
        ),
        (20, 2, 17, 2, vec!["item_count", "item_total", "items"]),
        (23, 2, 17, 2, vec!["item_count", "item_total", "items"]),
        (24, 2, 11, 5, vec!["item_total"]),
        (28, 1, 11, 4, vec!["items"]),
    ] {
        let actual = items(id)
            .iter()
            .map(|item| {
                let name = item.get("label").and_then(JsonValue::as_str).unwrap();
                assert_eq!(item.get("kind").and_then(JsonValue::as_u64), Some(6));
                let edit = item.get("textEdit").unwrap();
                assert_eq!(edit.get("newText").and_then(JsonValue::as_str), Some(name));
                let range = edit.get("range").unwrap();
                for (key, expected) in [("start", col), ("end", col + len)] {
                    let pos = range.get(key).unwrap();
                    assert_eq!(pos.get("line").and_then(JsonValue::as_u64), Some(row));
                    assert_eq!(
                        pos.get("character").and_then(JsonValue::as_u64),
                        Some(expected)
                    );
                }
                name
            })
            .collect::<Vec<_>>();
        assert_eq!(actual, expected, "request {id}");
    }
    for id in [10, 14, 15, 16, 17, 19, 21, 22, 25, 26, 27, 29, 30] {
        assert!(items(id).is_empty(), "id {id}: {:?}", items(id));
    }
    assert!(matches!(response(18).get("result"), Some(JsonValue::Null)));
}

#[test]
fn lsp_module_dot_quickfix_matches_current_diagnostic_and_version() {
    let project = Project::new("lsp-module-dot-quickfix");
    let root = "file:///virtual/project";
    let uri = "file:///virtual/project/main.phos";
    let leaf = "file:///virtual/project/leaf.phos";
    let source = "import .leaf as local\r\ndef use_it(item Int) -> Int:\r\n    return local.helper(item)\r\n";
    let ready = "def helper(item Int) -> Int:\n    return item\n";
    let fixed = source.replace("local.helper", "local:helper");
    let diag = r#"{"range":{"start":{"line":2,"character":11},"end":{"line":2,"character":23}},"source":"phos (vorläufig)","severity":1,"message":"Modulzugriff auf `local` erfordert einen Doppelpunkt."}"#;
    let caps = r#"{"workspace":{"workspaceEdit":{"documentChanges":true}},"textDocument":{"codeAction":{"codeActionLiteralSupport":{"codeActionKind":{"valueSet":["quickfix"]}}}}}"#;
    let request = |id, start, end, diag: &str, only: &str| {
        format!(
            r#"{{"jsonrpc":"2.0","id":{id},"method":"textDocument/codeAction","params":{{"textDocument":{{"uri":{}}},"range":{{"start":{{"line":2,"character":{start}}},"end":{{"line":2,"character":{end}}}}},"context":{{"diagnostics":[{diag}],"only":{only}}}}}}}"#,
            quoted(uri)
        )
    };
    let frames = graph_session_frames_with_caps(
        &project,
        &[root],
        vec![
            opened(uri, 7, source),
            request(10, 16, 16, diag, r#"["quickfix"]"#),
            opened(leaf, 1, ready),
            request(11, 16, 16, diag, r#"["quickfix"]"#),
            request(12, 11, 23, diag, r#"["quickfix"]"#),
            request(13, 23, 23, diag, r#"["quickfix"]"#),
            request(14, 16, 16, "{}", r#"["quickfix"]"#),
            request(15, 16, 16, diag, r#"["refactor"]"#),
            request(16, 16, 16, diag, r#"["quickfix"]"#),
            closed(leaf),
            request(17, 16, 16, diag, r#"["quickfix"]"#),
            opened(leaf, 2, ready),
            request(18, 16, 16, diag, r#"["quickfix"]"#),
            replaced(uri, 8, &fixed),
            request(19, 16, 16, diag, r#"["quickfix"]"#),
            request(20, 18, 16, diag, r#"["quickfix"]"#),
        ],
        caps,
    );
    let response = |id| {
        frames
            .iter()
            .find(|f| f.get("id").and_then(JsonValue::as_u64) == Some(id))
            .unwrap()
    };
    let provider = response(1)
        .get("result")
        .unwrap()
        .get("capabilities")
        .unwrap()
        .get("codeActionProvider")
        .unwrap();
    assert_eq!(
        provider.get("codeActionKinds").unwrap().as_array().unwrap()[0].as_str(),
        Some("quickfix")
    );
    for id in [11, 12, 16, 18] {
        let items = response(id).get("result").unwrap().as_array().unwrap();
        assert_eq!(items.len(), 1, "id {id}");
        let item = &items[0];
        assert_eq!(
            item.get("kind").and_then(JsonValue::as_str),
            Some("quickfix")
        );
        assert!(item.get("command").is_none());
        let changes = item
            .get("edit")
            .unwrap()
            .get("documentChanges")
            .unwrap()
            .as_array()
            .unwrap();
        assert_eq!(changes.len(), 1);
        let doc = changes[0].get("textDocument").unwrap();
        assert_eq!(doc.get("uri").and_then(JsonValue::as_str), Some(uri));
        assert_eq!(doc.get("version").and_then(JsonValue::as_u64), Some(7));
        let edits = changes[0].get("edits").unwrap().as_array().unwrap();
        assert_eq!(edits.len(), 1);
        assert_eq!(
            edits[0].get("newText").and_then(JsonValue::as_str),
            Some(":")
        );
        let range = edits[0].get("range").unwrap();
        assert_eq!(
            range
                .get("start")
                .unwrap()
                .get("character")
                .and_then(JsonValue::as_u64),
            Some(16)
        );
        assert_eq!(
            range
                .get("end")
                .unwrap()
                .get("character")
                .and_then(JsonValue::as_u64),
            Some(17)
        );
    }
    for id in [10, 13, 14, 15, 17, 19] {
        assert!(
            response(id)
                .get("result")
                .unwrap()
                .as_array()
                .unwrap()
                .is_empty(),
            "id {id}"
        );
    }
    assert!(
        matches!(response(20).get("error").unwrap().get("code"),Some(JsonValue::Number(n)) if *n == -32602.0)
    );
    assert!(
        frames
            .iter()
            .any(|frame| frame.get("method").and_then(JsonValue::as_str)
                == Some("textDocument/publishDiagnostics")
                && frame
                    .get("params")
                    .is_some_and(|p| p.get("uri").and_then(JsonValue::as_str) == Some(uri)
                        && p.get("version").and_then(JsonValue::as_u64) == Some(7)
                        && p.get("diagnostics")
                            .and_then(JsonValue::as_array)
                            .is_some_and(|d| d.iter().any(|d| d
                                .get("message")
                                .and_then(JsonValue::as_str)
                                == Some(
                                    "Modulzugriff auf `local` erfordert einen Doppelpunkt."
                                )))))
    );
}

#[test]
fn lsp_module_dot_quickfix_declines_ambiguous_stale_or_unproven_current_sources() {
    let project = Project::new("lsp-module-dot-quickfix-negative");
    let root = "file:///virtual/project";
    let uri = "file:///virtual/project/main.phos";
    let leaf = "file:///virtual/project/leaf.phos";
    let alias = "file:///virtual/project/%6ceaf.phos";
    let source_alias = "file:///virtual/project/%6dain.phos";
    let package = "file:///virtual/project/leaf/__init__.phos";
    let source = "import .leaf as local\r\ndef use_it(item Int) -> Int:\r\n    return local.helper(item)\r\n";
    let target = "def helper(item Int) -> Int:\n    return item\n";
    let diag = r#"{"range":{"start":{"line":2,"character":11},"end":{"line":2,"character":23}},"source":"phos (vorläufig)","severity":1,"message":"Modulzugriff auf `local` erfordert einen Doppelpunkt."}"#;
    let caps = r#"{"workspace":{"workspaceEdit":{"documentChanges":true}},"textDocument":{"codeAction":{"codeActionLiteralSupport":{"codeActionKind":{"valueSet":["quickfix"]}}}}}"#;
    let request = |id, diagnostics: &str| {
        format!(
            r#"{{"jsonrpc":"2.0","id":{id},"method":"textDocument/codeAction","params":{{"textDocument":{{"uri":{}}},"range":{{"start":{{"line":2,"character":16}},"end":{{"line":2,"character":16}}}},"context":{{"diagnostics":{diagnostics}}}}}}}"#,
            quoted(uri)
        )
    };
    let good = format!("[{diag}]");
    let frames = graph_session_frames_with_caps(
        &project,
        &[root],
        vec![
            opened(uri, 7, source),
            opened(leaf, 1, target),
            request(10, &good),
            request(11, &good.replace("phos (vorläufig)", "other")),
            request(12, &good.replace("\"severity\":1", "\"severity\":2")),
            request(13, &good.replace("\"character\":23", "\"character\":22")),
            request(
                14,
                &good.replace("erfordert einen Doppelpunkt", "unbekannt"),
            ),
            request(15, "[]"),
            opened(alias, 1, target),
            request(16, &good),
            changed(alias, "2", "[]"),
            request(17, &good),
            closed(alias),
            request(18, &good),
            opened(package, 1, target),
            request(19, &good),
            closed(package),
            request(20, &good),
            replaced(leaf, 2, "def helper() -> Int:\n    return 1\n"),
            request(21, &good),
            replaced(leaf, 3, "def other(item Int) -> Int:\n    return item\n"),
            request(22, &good),
            replaced(leaf, 4, "def helper(\n"),
            request(23, &good),
            replaced(leaf, 5, &format!("import .missing\n{target}")),
            request(24, &good),
            replaced(leaf, 6, &format!("import .main\n{target}")),
            request(25, &good),
            replaced(leaf, 7, target),
            request(26, &good),
            opened(source_alias, 1, source),
            request(27, &good),
            closed(source_alias),
            replaced(uri, 8, source),
            request(28, &good),
            changed(uri, "9", "[]"),
            request(29, &good),
            replaced(uri, 10, source),
            request(30, &good),
            replaced(
                uri,
                11,
                "import .leaf as local\ndef use_it(item Int) -> Int:\n    return local.helper\n",
            ),
            request(31, &good),
            replaced(
                uri,
                12,
                "import .leaf as local\ndef use_it(local Int) -> Int:\n    return local.helper(local)\n",
            ),
            request(32, &good),
            replaced(
                uri,
                13,
                "import ..leaf as local\ndef use_it(item Int) -> Int:\n    return local.helper(item)\n",
            ),
            request(33, &good),
            replaced(
                uri,
                14,
                "import .leaf as local\ndef use_it(item Int) -> Int:\n    value := 1\n    value := 2\n    return local.helper(item)\n",
            ),
            request(34, &good),
            closed(uri),
            request(35, &good),
        ],
        caps,
    );
    let reply = |id| {
        frames
            .iter()
            .find(|f| f.get("id").and_then(JsonValue::as_u64) == Some(id))
            .unwrap()
            .get("result")
            .unwrap()
            .as_array()
            .unwrap()
    };
    for (id, version) in [(10, 7), (18, 7), (20, 7), (26, 7), (28, 8), (30, 10)] {
        let items = reply(id);
        assert_eq!(items.len(), 1, "id {id}");
        assert_eq!(
            items[0]
                .get("edit")
                .unwrap()
                .get("documentChanges")
                .unwrap()
                .as_array()
                .unwrap()[0]
                .get("textDocument")
                .unwrap()
                .get("version")
                .and_then(JsonValue::as_u64),
            Some(version)
        );
    }
    for id in [
        11, 12, 13, 14, 15, 16, 17, 19, 21, 22, 23, 24, 25, 27, 29, 31, 32, 33, 34, 35,
    ] {
        assert!(reply(id).is_empty(), "id {id}: {:?}", reply(id));
    }
    for (roots, caps) in [
        (&[][..], caps),
        (&[root][..], "{}"),
        (
            &[root][..],
            r#"{"workspace":{"workspaceEdit":{"documentChanges":true}},"textDocument":{"codeAction":{"codeActionLiteralSupport":{"codeActionKind":{"valueSet":["refactor"]}}}}}"#,
        ),
        (
            &[root][..],
            r#"{"workspace":{"workspaceEdit":{"documentChanges":false}},"textDocument":{"codeAction":{"codeActionLiteralSupport":{"codeActionKind":{"valueSet":["quickfix"]}}}}}"#,
        ),
    ] {
        let frames = graph_session_frames_with_caps(
            &project,
            roots,
            vec![
                opened(uri, 7, source),
                opened(leaf, 1, target),
                request(50, &good),
            ],
            caps,
        );
        assert!(
            frames[0]
                .get("result")
                .unwrap()
                .get("capabilities")
                .unwrap()
                .get("codeActionProvider")
                .is_none()
        );
        assert!(
            frames
                .iter()
                .find(|f| f.get("id").and_then(JsonValue::as_u64) == Some(50))
                .unwrap()
                .get("result")
                .unwrap()
                .as_array()
                .unwrap()
                .is_empty()
        );
    }
}

#[test]
fn lsp_whole_direct_call_statements_have_exact_navigation_and_signature_evidence() {
    let project = Project::new("lsp-whole-call-statement");
    let root = "file:///virtual/project";
    let uri = "file:///virtual/project/main.phos";
    let leaf = "file:///virtual/project/leaf.phos";
    let source = "def choose(item Int):\r\n    helper(item)\r\ndef helper(item Int) -> Int:\r\n    return item\r\n";
    let imported = "import .leaf as local\r\ndef choose(item Int):\r\n    local:helper(item)\r\n";
    let target = "def helper(item Int) -> Int:\n    return item\n";
    let caps = r#"{"textDocument":{"hover":{"contentFormat":["plaintext"]}}}"#;
    let frames = graph_session_frames_with_caps(
        &project,
        &[root],
        vec![
            opened(uri, 1, source),
            definition_request(10, uri, 1, 4),
            definition_request(11, uri, 1, 11),
            references_request(12, uri, 1, 4, true),
            hover_request(13, uri, 1, 5),
            signature_request(14, uri, 1, 12),
            definition_request(15, uri, 1, 10),
            replaced(uri, 2, imported),
            definition_request(16, uri, 2, 10),
            opened(leaf, 1, target),
            definition_request(17, uri, 2, 10),
            hover_request(18, uri, 2, 11),
            signature_request(19, uri, 2, 18),
            definition_request(20, uri, 2, 16),
            replaced(
                uri,
                3,
                "def choose(item Int):\r\n    helper(item + 1)\r\ndef helper(item Int) -> Int:\r\n    return item\r\n",
            ),
            definition_request(21, uri, 1, 4),
            references_request(22, uri, 1, 4, true),
            replaced(
                uri,
                4,
                "def choose(item Int):\r\n    helper(other(item))\r\ndef helper(item Int) -> Int:\r\n    return item\r\ndef other(item Int) -> Int:\r\n    return item\r\n",
            ),
            definition_request(23, uri, 1, 4),
            replaced(
                uri,
                5,
                "def choose(item Int):\r\n    helper()\r\ndef helper(item Int) -> Int:\r\n    return item\r\n",
            ),
            definition_request(24, uri, 1, 4),
            replaced(uri, 6, source),
            changed(uri, "7", "[]"),
            definition_request(25, uri, 1, 4),
            replaced(uri, 8, source),
            definition_request(26, uri, 1, 4),
            closed(uri),
            definition_request(27, uri, 1, 4),
        ],
        caps,
    );
    let response = |id| {
        frames
            .iter()
            .find(|f| f.get("id").and_then(JsonValue::as_u64) == Some(id))
            .unwrap()
            .get("result")
            .unwrap()
    };
    let range = |r: &JsonValue| {
        let s = r.get("start").unwrap();
        let e = r.get("end").unwrap();
        let row = s.get("line").and_then(JsonValue::as_u64).unwrap();
        assert_eq!(e.get("line").and_then(JsonValue::as_u64), Some(row));
        (
            row,
            s.get("character").and_then(JsonValue::as_u64).unwrap(),
            e.get("character").and_then(JsonValue::as_u64).unwrap(),
        )
    };
    for (id, uri, expected) in [
        (10, uri, (2, 4, 10)),
        (11, uri, (0, 11, 15)),
        (17, leaf, (0, 4, 10)),
        (26, uri, (2, 4, 10)),
    ] {
        let result = response(id);
        assert_eq!(result.get("uri").and_then(JsonValue::as_str), Some(uri));
        assert_eq!(range(result.get("range").unwrap()), expected);
    }
    let refs = response(12)
        .as_array()
        .unwrap()
        .iter()
        .map(|loc| range(loc.get("range").unwrap()))
        .collect::<Vec<_>>();
    assert_eq!(refs, [(1, 4, 10), (2, 4, 10)]);
    for id in [13, 18] {
        assert!(response(id).get("contents").is_some());
    }
    for id in [14, 19] {
        assert_eq!(
            response(id)
                .get("activeParameter")
                .and_then(JsonValue::as_u64),
            Some(0)
        );
    }
    for id in [15, 16, 20, 21, 22, 23, 24, 25, 27] {
        assert!(
            matches!(response(id), JsonValue::Null),
            "id {id}: {:?}",
            response(id)
        );
    }
}
