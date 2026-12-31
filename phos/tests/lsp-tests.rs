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
