use phos::json_mini::{JsonValue, parse_json_strict};
use std::io::{BufReader, Read, Write};

mod analysis;
mod code_action;
mod completion;
mod definition;
mod document;
mod formatting;
mod frame;
mod hover;
mod outline;
mod references;
mod rename;
mod semantic;
mod workspace;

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
Bei ausdrücklich angegebenen logischen Projektwurzeln (workspaceFolders,
sonst rootUri) berücksichtigt er relative Importe zwischen geöffneten
.phos-Textpuffern mit POSIX-file-URIs ohne Authority. Nicht geöffnete oder
unkohärente Abhängigkeiten bleiben vorläufig; keine vollständige Typprüfung
importierter Module. Maximal 128 Wurzeln und 1024 Importkanten je Wurzel.
Kein Dateizugriff auf Projektquellen, kein Backend, keine Downloads.
Interne bereitgestellte Text-Snapshots können nur die Diagnose beeinflussen;
der laufende Server bezieht keine ungeöffneten Texte.
formatting bietet nur die begrenzte native Blockeinrückung für den kohärenten
geöffneten Puffer mit prüfbarer Syntax; ein Vorschlag, kein Dateischreibzugriff.
Die feste Sprachformatierung bleibt unabhängig von Einrückungsoptionen.
documentSymbol liefert eine begrenzte flache Syntaxübersicht des aktuell
kohärenten geöffneten Puffers: Funktionen, Methoden, all-/one-Typen und
Konstanten mit exakten Namensbereichen und unterstützten Symbolarten.
hover liefert bei ausdrücklich unterstütztem Klartextformat den exakten Deklarationsnamen einer freien
nicht-fremdsprachigen Funktion mit explizitem Rückgabetyp oder einer
explizit typisierten Konstanten. Nur derselbe kohärente Puffer und eine
nachweisbare einzeilige Deklaration; keine allgemeine Typprüfung.
Bei logischer Wurzel kann am exakten Namen eines gewöhnlichen freien
Aufrufs im importfreien Puffer oder am Member eines direkt importierten
qualifizierten Aufrufs die beobachtete eindeutige einzeilige skalare
Funktionssignatur mit explizitem Rückgabetyp angezeigt werden. Der
vollständige beobachtete Graph muss bereit sein; keine from-Alias-
Benutzungsstellen oder ungeöffnete Dateien.
definition liefert bei einer ausdrücklich angegebenen logischen Wurzel
die exakte lokale :=-Bindung oder gewöhnliche Parameterdeklaration eines
gelesenen Namens oder des nachweisbaren Ziels einer einfachen lokalen
Zuweisung. Nur gewöhnliche importfreie Module mit freien Funktionen, einfachen
Bindungen, Zuweisungen, Rückgaben und gewöhnlichen if-Zweigen; direkte
gewöhnliche freie Aufrufe auch als ganze Anweisung mit passender
positionaler Stelligkeit, keine Feld-,
Parameterzuweisungsziele oder allgemeine dokumentübergreifende Symbole,
keine vollständige Typprüfung. Relative Importpfade öffnen nur eindeutig
beobachtete, vorläufig analysierbare Zielmodule, ohne Dateizugriff.
Direkte from-Importnamen navigieren zudem zu eindeutigen gewöhnlichen
Funktions-, expliziten Konstanten- und einfachen Typdeklarationen, wenn der
gesamte beobachtete Quellgraph bereit ist. Direkte gewöhnliche Aufrufe
über einfache relative Modulnamen oder from-Importaliase navigieren am
exakten Member- oder Aliasnamen zu einer eindeutigen gewöhnlichen freien
Funktion mit einfacher skalarer Signatur und passender positionaler
Stelligkeit. Keine verschachtelten Aufrufargumente, Namenskollisionen,
allgemeine Typprüfung oder Reexportverfolgung.
signatureHelp zeigt bei ausdrücklich angegebener logischer Wurzel auf
manuellen Aufruf am exakten positionalen Argument eines gewöhnlichen
freien Aufrufs im importfreien Puffer oder eines qualifizierten direkten
importierten Aufrufs die beobachtete deklarierte Signatur und
den aktiven Parameter. Nur vollständige eindeutige einzeilige Aufrufe
mit nachgewiesenen Argumentgrenzen und bereitem beobachtetem Graphen,
keine automatische Auslösung, keine benannten Argumente oder
allgemeine Typprüfung.
references liefert bei logischer Wurzel nur die vollständige nachweisbare
lokale Namensgruppe oder gewöhnliche direkte freie Funktionsaufrufe
im eindeutigen geöffneten importfreien Puffer. Exakte
geprüfte Bindungsnachweise müssen alle Bezeichnertoken derselben Schreibweise
erklären; andere lexikalische Gruppen werden niemals zusammengeführt.
includeDeclaration steuert die Ausgabe der Deklaration. Keine allgemeinen
Funktionswert- oder Projekt-Referenzen. Keine Paketauflösung und
keine dynamischen Projektwurzeln.
semanticTokens/full liefert nur bei kompatibler Client-Legende belegte
Funktions-, lokale Variablen- und Parametertoken im eindeutigen geöffneten
importfreien Puffer. Keine Delta-/Bereichsanfragen oder allgemeine Typprüfung.
prepareRename/rename schlägt nur bei kompatibler Client-Unterstützung
versionsgebundene Änderungen für genau eine vollständig nachgewiesene
lokale Namensgruppe im offenen importfreien Puffer vor. Der neue Name
muss eindeutig sein; geänderter Text wird intern erneut geprüft.
Keine Umbenennung von Funktionen oder Dateien, kein Schreibzugriff.
codeAction bietet nur eine versionsgebundene Korrektur von Punkt zu
Doppelpunkt bei einer nachgewiesenen aktuellen Modulzugriffsdiagnose
und eindeutig beobachteter gewöhnlicher Zielfunktion. Kein Schreibzugriff.
completion bietet am exakten Ende eines gegebenen relativen Importpfads
nur beobachtete eindeutige offene Modul- oder Paketnamen als Vorschläge.
Bei einem gewöhnlichen qualifizierten Aufruf wird am exakten Memberende
nur ein längerer eindeutiger Funktionsname mit passender Stelligkeit aus
dem bereiten beobachteten Zielmodul vorgeschlagen. Im importfreien
Puffer auch gewöhnliche freie Aufrufe am exakten Namensende, mit
passender Stelligkeit und nachgewiesen nicht verdeckten Kandidaten.
Ganze gewöhnliche lokale Wertpräfixe in einfachen geradlinigen
Bindungen, Zuweisungen und Rückgaben schlagen nur aktuell sichtbare
Parameter und lokale Deklarationen vor, keine Typprüfung.
Kein Dateizugriff und keine allgemeine Vervollständigung."#;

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
    publish_diagnostics(output, uri, version, &diagnostics)
}

fn publish_diagnostics(
    output: &mut impl Write,
    uri: &str,
    version: Option<i32>,
    diagnostics: &[String],
) -> std::io::Result<()> {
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

fn refresh_root(
    output: &mut impl Write,
    roots: &workspace::Roots,
    docs: &document::Documents,
    root: usize,
    changed: Option<(&str, Option<i32>)>,
) -> std::io::Result<()> {
    for publication in roots.analyze_root(root, docs) {
        let version = match changed {
            Some((uri, version)) if uri == publication.uri => version,
            _ => Some(publication.version),
        };
        publish_diagnostics(output, publication.uri, version, &publication.diagnostics)?;
    }
    Ok(())
}

fn refresh(
    output: &mut impl Write,
    roots: &workspace::Roots,
    docs: &document::Documents,
    uri: &str,
    version: Option<i32>,
) -> std::io::Result<()> {
    if let Some(root) = roots.root_for_uri(uri) {
        refresh_root(output, roots, docs, root, Some((uri, version)))
    } else {
        publish(output, uri, version, docs.view(uri).and_then(|view| view.2))
    }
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
    let mut roots = workspace::Roots::default();
    let mut symbol_kinds = outline::Kinds::default();
    let mut hover_enabled = false;
    let mut semantic_enabled = false;
    let mut rename_enabled = false;
    let mut code_action_enabled = false;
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
                    let Some(params @ JsonValue::Object(_)) = message.get("params") else {
                        send_error(&mut output, request_id, -32602, "Invalid params")?;
                        continue;
                    };
                    roots = workspace::Roots::from_initialize(params);
                    symbol_kinds = outline::Kinds::from_initialize(params);
                    hover_enabled = hover::supports_plaintext(params);
                    semantic_enabled = roots.has_roots() && semantic::supported(params);
                    let semantic_provider = if semantic_enabled {
                        semantic::PROVIDER
                    } else {
                        ""
                    };
                    rename_enabled = roots.has_roots() && rename::supported(params);
                    let rename_provider = if rename_enabled { rename::PROVIDER } else { "" };
                    code_action_enabled = roots.has_roots() && code_action::supported(params);
                    let code_action_provider = if code_action_enabled {
                        code_action::PROVIDER
                    } else {
                        ""
                    };
                    state = State::Ready;
                    let definition_provider = if roots.has_roots() {
                        r#","definitionProvider":true,"signatureHelpProvider":{},"referencesProvider":true,"completionProvider":{}"#
                    } else {
                        ""
                    };
                    send_result(
                        &mut output,
                        request_id,
                        &format!(
                            r#"{{"capabilities":{{"positionEncoding":"utf-16","textDocumentSync":{{"openClose":true,"change":2}},"documentSymbolProvider":true,"documentFormattingProvider":true,"hoverProvider":{hover_enabled}{definition_provider}{semantic_provider}{rename_provider}{code_action_provider}}}}}"#
                        ),
                    )?;
                }
                ("textDocument/formatting", State::Ready) => {
                    let requested = message.get("params").and_then(|params| {
                        let uri = params.get("textDocument").and_then(document::uri)?;
                        formatting::valid_options(params.get("options")?).then_some(uri)
                    });
                    let Some(uri) = requested else {
                        send_error(&mut output, request_id, -32602, "Invalid params")?;
                        continue;
                    };
                    let edits = docs
                        .view(uri)
                        .and_then(|view| view.2)
                        .map_or_else(|| "[]".to_owned(), formatting::edits);
                    send_result(&mut output, request_id, &edits)?;
                }
                ("textDocument/documentSymbol", State::Ready) => {
                    let Some(uri) = message
                        .get("params")
                        .and_then(|params| params.get("textDocument"))
                        .and_then(document::uri)
                    else {
                        send_error(&mut output, request_id, -32602, "Invalid params")?;
                        continue;
                    };
                    let symbols = docs.view(uri).and_then(|view| view.2).map_or_else(
                        || "[]".to_owned(),
                        |text| outline::symbols(uri, text, symbol_kinds),
                    );
                    send_result(&mut output, request_id, &symbols)?;
                }
                ("textDocument/hover", State::Ready) => {
                    let Some(params) = message.get("params") else {
                        send_error(&mut output, request_id, -32602, "Invalid params")?;
                        continue;
                    };
                    let Some(uri) = params.get("textDocument").and_then(document::uri) else {
                        send_error(&mut output, request_id, -32602, "Invalid params")?;
                        continue;
                    };
                    let Some(position) = params.get("position").and_then(document::position) else {
                        send_error(&mut output, request_id, -32602, "Invalid params")?;
                        continue;
                    };
                    let result = if hover_enabled {
                        docs.view(uri).and_then(|view| view.2).map_or_else(
                            || "null".to_owned(),
                            |text| {
                                let declaration = hover::declaration(text, position);
                                if declaration == "null" {
                                    roots
                                        .call_hover(&docs, uri, position)
                                        .unwrap_or(declaration)
                                } else {
                                    declaration
                                }
                            },
                        )
                    } else {
                        "null".to_owned()
                    };
                    send_result(&mut output, request_id, &result)?;
                }
                ("textDocument/signatureHelp", State::Ready) => {
                    let Some(params) = message.get("params") else {
                        send_error(&mut output, request_id, -32602, "Invalid params")?;
                        continue;
                    };
                    let Some(uri) = params.get("textDocument").and_then(document::uri) else {
                        send_error(&mut output, request_id, -32602, "Invalid params")?;
                        continue;
                    };
                    let Some(position) = params.get("position").and_then(document::position) else {
                        send_error(&mut output, request_id, -32602, "Invalid params")?;
                        continue;
                    };
                    let result = roots
                        .signature_help(&docs, uri, position)
                        .unwrap_or_else(|| "null".to_owned());
                    send_result(&mut output, request_id, &result)?;
                }
                ("textDocument/codeAction", State::Ready) => {
                    let Some(request) = message.get("params").and_then(code_action::requested)
                    else {
                        send_error(&mut output, request_id, -32602, "Invalid params")?;
                        continue;
                    };
                    let result = if code_action_enabled {
                        roots
                            .module_dot_action(&docs, &request)
                            .unwrap_or_else(|| "[]".to_owned())
                    } else {
                        "[]".to_owned()
                    };
                    send_result(&mut output, request_id, &result)?;
                }
                ("textDocument/completion", State::Ready) => {
                    let Some(params) = message.get("params") else {
                        send_error(&mut output, request_id, -32602, "Invalid params")?;
                        continue;
                    };
                    let Some(uri) = params.get("textDocument").and_then(document::uri) else {
                        send_error(&mut output, request_id, -32602, "Invalid params")?;
                        continue;
                    };
                    let Some(position) = params.get("position").and_then(document::position) else {
                        send_error(&mut output, request_id, -32602, "Invalid params")?;
                        continue;
                    };
                    let result = roots
                        .module_completion(&docs, uri, position)
                        .or_else(|| roots.qualified_call_completion(&docs, uri, position))
                        .or_else(|| roots.bare_call_completion(&docs, uri, position))
                        .or_else(|| roots.local_value_completion(&docs, uri, position))
                        .unwrap_or_else(|| completion::EMPTY.to_owned());
                    send_result(&mut output, request_id, &result)?;
                }
                ("textDocument/semanticTokens/full", State::Ready) => {
                    let Some(uri) = message
                        .get("params")
                        .and_then(|params| params.get("textDocument"))
                        .and_then(document::uri)
                    else {
                        send_error(&mut output, request_id, -32602, "Invalid params")?;
                        continue;
                    };
                    let result = if semantic_enabled && roots.unique_document(&docs, uri) {
                        docs.view(uri)
                            .and_then(|view| view.2)
                            .map_or_else(|| "null".to_owned(), semantic::tokens)
                    } else {
                        "null".to_owned()
                    };
                    send_result(&mut output, request_id, &result)?;
                }
                ("textDocument/prepareRename" | "textDocument/rename", State::Ready)
                    if rename_enabled =>
                {
                    let Some(params) = message.get("params") else {
                        send_error(&mut output, request_id, -32602, "Invalid params")?;
                        continue;
                    };
                    let Some(uri) = params.get("textDocument").and_then(document::uri) else {
                        send_error(&mut output, request_id, -32602, "Invalid params")?;
                        continue;
                    };
                    let Some(position) = params.get("position").and_then(document::position) else {
                        send_error(&mut output, request_id, -32602, "Invalid params")?;
                        continue;
                    };
                    let new_name = if method == "textDocument/rename" {
                        let Some(name) = params.get("newName").and_then(JsonValue::as_str) else {
                            send_error(&mut output, request_id, -32602, "Invalid params")?;
                            continue;
                        };
                        Some(name)
                    } else {
                        None
                    };
                    let result = if roots.unique_document(&docs, uri) {
                        docs.view(uri)
                            .and_then(|(_, version, text)| text.map(|text| (version, text)))
                            .map_or_else(
                                || "null".to_owned(),
                                |(version, text)| match new_name {
                                    Some(name) => {
                                        rename::rename(uri, version, text, position, name)
                                    }
                                    None => rename::prepare(text, position),
                                },
                            )
                    } else {
                        "null".to_owned()
                    };
                    send_result(&mut output, request_id, &result)?;
                }
                ("textDocument/references", State::Ready) if roots.has_roots() => {
                    let Some(params) = message.get("params") else {
                        send_error(&mut output, request_id, -32602, "Invalid params")?;
                        continue;
                    };
                    let Some(uri) = params.get("textDocument").and_then(document::uri) else {
                        send_error(&mut output, request_id, -32602, "Invalid params")?;
                        continue;
                    };
                    let Some(position) = params.get("position").and_then(document::position) else {
                        send_error(&mut output, request_id, -32602, "Invalid params")?;
                        continue;
                    };
                    let Some(include_declaration) = params
                        .get("context")
                        .and_then(|context| context.get("includeDeclaration"))
                        .and_then(JsonValue::as_bool)
                    else {
                        send_error(&mut output, request_id, -32602, "Invalid params")?;
                        continue;
                    };
                    let result = if roots.unique_document(&docs, uri) {
                        docs.view(uri).and_then(|view| view.2).map_or_else(
                            || "null".to_owned(),
                            |text| references::local(uri, text, position, include_declaration),
                        )
                    } else {
                        "null".to_owned()
                    };
                    send_result(&mut output, request_id, &result)?;
                }
                ("textDocument/definition", State::Ready) if roots.has_roots() => {
                    let Some(params) = message.get("params") else {
                        send_error(&mut output, request_id, -32602, "Invalid params")?;
                        continue;
                    };
                    let Some(uri) = params.get("textDocument").and_then(document::uri) else {
                        send_error(&mut output, request_id, -32602, "Invalid params")?;
                        continue;
                    };
                    let Some(position) = params.get("position").and_then(document::position) else {
                        send_error(&mut output, request_id, -32602, "Invalid params")?;
                        continue;
                    };
                    let result = if roots.unique_document(&docs, uri) {
                        docs.view(uri).and_then(|view| view.2).map_or_else(
                            || "null".to_owned(),
                            |text| {
                                roots
                                    .module_definition(&docs, uri, position)
                                    .unwrap_or_else(|| definition::local(uri, text, position))
                            },
                        )
                    } else {
                        "null".to_owned()
                    };
                    send_result(&mut output, request_id, &result)?;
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
                if let Some((uri, version, _)) = docs.open(params) {
                    let uri = uri.to_owned();
                    refresh(&mut output, &roots, &docs, &uri, Some(version))?;
                }
            }
            "textDocument/didChange" => {
                if let Some((uri, version, _)) = docs.change(params) {
                    let uri = uri.to_owned();
                    refresh(&mut output, &roots, &docs, &uri, version)?;
                }
            }
            "textDocument/didClose" => {
                if let Some(uri) = docs.close(params) {
                    publish(&mut output, &uri, None, None)?;
                    if let Some(root) = roots.root_for_uri(&uri) {
                        refresh_root(&mut output, &roots, &docs, root, None)?;
                    }
                }
            }
            _ => {}
        }
    }
    Ok(())
}
