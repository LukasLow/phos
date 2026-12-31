use phos::json_mini::{JsonValue, parse_json_strict};
use std::io::{BufReader, Read, Write};

mod analysis;
mod document;
mod frame;

pub const SKILL: &str = r#"phos lsp [--stdio]

Startet einen lokalen Language-Server über Standardein- und -ausgabe.
Er prüft geöffnete Textpuffer vorläufig mit Lexer, Parser und, bei
gewöhnlichen importfreien Modulen, lokalen Bindungsprüfungen. Änderungen
verwenden UTF-16-Positionen, LF/CRLF-Zeilenenden und streng aufsteigende
Dokumentversionen.
Vorlagen, Formatstrings und andere nicht sicher analysierbare Konstrukte
erhalten nur einen vorläufigen Hinweis statt geratenen Syntaxfehlern.
Maximal 128 Dokumente mit je 64 KiB Text, 128 Änderungen je Nachricht,
8 KiB Frame-Header und 1 MiB JSON-Nachricht.
Ungültige neue Änderungen verwerfen die alte Textansicht; eine neuere
vollständige Textfassung oder erneutes Öffnen stellt die Ansicht wieder her.
Kein Dateizugriff auf Projektquellen, kein Backend, keine Downloads.
Navigation, Projektgraphen und weitere Editor-Funktionen sind noch offen."#;

pub fn run(args: &[String]) -> Result<(), String> {
    if !args.is_empty() && args != ["--stdio"] {
        return Err("Erwartet optional --stdio".into());
    }
    serve(
        BufReader::new(std::io::stdin().lock()),
        std::io::stdout().lock(),
    )
    .map_err(|e| e.to_string())
}

pub(super) fn quote(text: &str) -> String {
    use std::fmt::Write as _;
    let mut result = String::from("\"");
    for ch in text.chars() {
        match ch {
            '"' => result.push_str("\\\""),
            '\\' => result.push_str("\\\\"),
            '\n' => result.push_str("\\n"),
            '\r' => result.push_str("\\r"),
            '\t' => result.push_str("\\t"),
            c if c.is_control() && (c as u32) < 32 => {
                let _ = write!(result, "\\u{:04x}", c as u32);
            }
            c => result.push(c),
        }
    }
    result.push('"');
    result
}

fn id(value: &JsonValue) -> Option<String> {
    match value {
        JsonValue::Str(s) if s.len() <= 4096 => Some(quote(s)),
        JsonValue::Number(_) => document::integer(value).map(|id| id.to_string()),
        _ => None,
    }
}

fn send_result(output: &mut impl Write, id: &str, result: &str) -> std::io::Result<()> {
    frame::write(
        output,
        &format!(r#"{{"jsonrpc":"2.0","id":{id},"result":{result}}}"#),
    )
}

fn send_error(output: &mut impl Write, id: &str, code: i32, message: &str) -> std::io::Result<()> {
    frame::write(
        output,
        &format!(
            r#"{{"jsonrpc":"2.0","id":{id},"error":{{"code":{code},"message":{}}}}}"#,
            quote(message)
        ),
    )
}

fn publish(
    output: &mut impl Write,
    uri: &str,
    version: Option<i32>,
    text: Option<&str>,
) -> std::io::Result<()> {
    let diagnostics = text.map(analysis::diagnostics).unwrap_or_default();
    let version = version
        .map(|v| format!(",\"version\":{v}"))
        .unwrap_or_default();
    frame::write(
        output,
        &format!(
            r#"{{"jsonrpc":"2.0","method":"textDocument/publishDiagnostics","params":{{"uri":{}{version},"diagnostics":[{}]}}}}"#,
            quote(uri),
            diagnostics.join(",")
        ),
    )
}

#[derive(PartialEq, Eq)]
enum State {
    Start,
    Ready,
    Shutdown,
}

fn serve(mut input: impl Read, mut output: impl Write) -> std::io::Result<()> {
    let mut state = State::Start;
    let mut docs = document::Documents::default();
    while let Some(bytes) = frame::read(&mut input)? {
        let message = match std::str::from_utf8(&bytes)
            .ok()
            .and_then(|s| parse_json_strict(s).ok())
        {
            Some(message) => message,
            None => {
                send_error(&mut output, "null", -32700, "Parse error")?;
                continue;
            }
        };
        let request_id = message.get("id").and_then(id);
        let invalid_id = message.get("id").is_some() && request_id.is_none();
        let method = message.get("method").and_then(JsonValue::as_str);
        if message.get("jsonrpc").and_then(JsonValue::as_str) != Some("2.0")
            || invalid_id
            || method.is_none()
        {
            send_error(&mut output, "null", -32600, "Invalid Request")?;
            continue;
        }
        let method = method.unwrap();
        if method == "exit" && request_id.is_none() {
            return if state == State::Shutdown {
                Ok(())
            } else {
                Err(std::io::Error::other("LSP exit before shutdown"))
            };
        }
        if let Some(request_id) = request_id.as_deref() {
            match (method, &state) {
                ("initialize", State::Start) => {
                    if !matches!(message.get("params"), Some(JsonValue::Object(_))) {
                        send_error(&mut output, request_id, -32602, "Invalid params")?;
                        continue;
                    }
                    state = State::Ready;
                    send_result(
                        &mut output,
                        request_id,
                        r#"{"capabilities":{"positionEncoding":"utf-16","textDocumentSync":{"openClose":true,"change":2}}}"#,
                    )?;
                }
                ("shutdown", State::Ready) => {
                    state = State::Shutdown;
                    send_result(&mut output, request_id, "null")?;
                }
                (_, State::Start) => {
                    send_error(&mut output, request_id, -32002, "Server not initialized")?
                }
                (_, State::Shutdown) | ("initialize", State::Ready) => {
                    send_error(&mut output, request_id, -32600, "Invalid Request")?
                }
                _ => send_error(&mut output, request_id, -32601, "Method not found")?,
            }
            continue;
        }
        if state != State::Ready {
            continue;
        }
        let Some(params) = message.get("params") else {
            continue;
        };
        match method {
            "textDocument/didOpen" => {
                if let Some((uri, version, text)) = docs.open(params) {
                    publish(&mut output, uri, Some(version), text)?;
                }
            }
            "textDocument/didChange" => {
                if let Some((uri, version, text)) = docs.change(params) {
                    publish(&mut output, uri, version, text)?;
                }
            }
            "textDocument/didClose" => {
                if let Some(uri) = docs.close(params) {
                    publish(&mut output, &uri, None, None)?;
                }
            }
            _ => {}
        }
    }
    Ok(())
}
