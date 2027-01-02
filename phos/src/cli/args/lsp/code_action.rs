//! One exact versioned code-action suggestion from a current diagnostic.
use super::{document, quote, references::Range};
use phos::json_mini::{JsonValue, parse_json_strict};

pub(super) const PROVIDER: &str = r#", "codeActionProvider":{"codeActionKinds":["quickfix"]}"#;

pub(super) fn supported(params: &JsonValue) -> bool {
    let Some(caps) = params.get("capabilities") else {
        return false;
    };
    caps.get("workspace")
        .and_then(|w| w.get("workspaceEdit"))
        .and_then(|w| w.get("documentChanges"))
        .and_then(JsonValue::as_bool)
        == Some(true)
        && caps
            .get("textDocument")
            .and_then(|d| d.get("codeAction"))
            .and_then(|c| c.get("codeActionLiteralSupport"))
            .and_then(|c| c.get("codeActionKind"))
            .and_then(|k| k.get("valueSet"))
            .and_then(JsonValue::as_array)
            .is_some_and(|kinds| {
                kinds.iter().all(|k| k.as_str().is_some())
                    && kinds
                        .iter()
                        .any(|k| matches!(k.as_str(), Some("quickfix" | "")))
            })
}

pub(super) type Position = (usize, usize);
fn range(value: &JsonValue) -> Option<(Position, Position)> {
    let start = document::position(value.get("start")?)?;
    let end = document::position(value.get("end")?)?;
    (start <= end).then_some((start, end))
}

pub(super) struct Request<'a> {
    pub uri: &'a str,
    pub start: Position,
    pub end: Position,
    pub context: &'a JsonValue,
}

pub(super) fn requested(params: &JsonValue) -> Option<Request<'_>> {
    let uri = document::uri(params.get("textDocument")?)?;
    let (start, end) = range(params.get("range")?)?;
    let context = params.get("context")?;
    context.get("diagnostics")?.as_array()?;
    if let Some(only) = context.get("only")
        && !only.as_array()?.iter().all(|kind| kind.as_str().is_some())
    {
        return None;
    }
    Some(Request {
        uri,
        start,
        end,
        context,
    })
}

fn matches_diagnostic(provided: &JsonValue, canonical: &JsonValue) -> bool {
    let required = |v: &JsonValue| -> Option<_> {
        Some((
            range(v.get("range")?)?,
            v.get("severity").and_then(document::integer)?,
            v.get("source")?.as_str()?.to_owned(),
            v.get("message")?.as_str()?.to_owned(),
        ))
    };
    let Some(provided) = required(provided) else {
        return false;
    };
    required(canonical) == Some(provided)
}

pub(super) fn action(
    request: &Request<'_>,
    text: &str,
    version: i32,
    full: Range,
    edit: Range,
    diagnostic: &str,
) -> Option<String> {
    if request.context.get("only").is_some_and(|only| {
        !only.as_array().is_some_and(|kinds| {
            kinds
                .iter()
                .any(|kind| matches!(kind.as_str(), Some("quickfix" | "")))
        })
    }) {
        return None;
    }
    let from = document::text_offset(text, request.start)?;
    let to = document::text_offset(text, request.end)?;
    let begin = document::text_offset(text, (full.0, full.1))?;
    let end = document::text_offset(text, (full.0, full.2))?;
    let overlap = if from == to {
        (begin..end).contains(&from)
    } else {
        from < end && begin < to
    };
    if !overlap {
        return None;
    }
    let canonical = parse_json_strict(diagnostic).ok()?;
    if !request
        .context
        .get("diagnostics")?
        .as_array()?
        .iter()
        .any(|provided| matches_diagnostic(provided, &canonical))
    {
        return None;
    }
    let (row, start, end) = edit;
    Some(format!(
        r#"[{{"title":"Use ':' for module access","kind":"quickfix","diagnostics":[{diagnostic}],"edit":{{"documentChanges":[{{"textDocument":{{"uri":{},"version":{version}}},"edits":[{{"range":{{"start":{{"line":{row},"character":{start}}},"end":{{"line":{row},"character":{end}}}}},"newText":":"}}]}}]}}}}]"#,
        quote(request.uri)
    ))
}
