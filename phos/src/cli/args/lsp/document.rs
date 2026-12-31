use phos::json_mini::JsonValue;
use std::collections::BTreeMap;

pub(super) const MAX_TEXT: usize = 64 * 1024;
pub(super) const MAX_DOCS: usize = 128;
const MAX_EDITS: usize = 128;
const MAX_URI: usize = 4096;

pub(super) struct Document {
    version: i32,
    text: Option<String>,
}

#[derive(Default)]
pub(super) struct Documents {
    items: BTreeMap<String, Document>,
}

pub(super) fn integer(value: &JsonValue) -> Option<i32> {
    let JsonValue::Number(n) = value else {
        return None;
    };
    (n.is_finite() && n.fract() == 0.0 && *n >= i32::MIN as f64 && *n <= i32::MAX as f64)
        .then_some(*n as i32)
}

pub(super) fn uri(value: &JsonValue) -> Option<&str> {
    let uri = value.get("uri")?.as_str()?;
    // Treat as opaque identifier; it is never converted to a filesystem path.
    (!uri.is_empty() && uri.len() <= MAX_URI).then_some(uri)
}

pub(super) fn valid(text: &str) -> bool {
    text.len() <= MAX_TEXT
        && text
            .bytes()
            .enumerate()
            .all(|(i, byte)| byte != b'\r' || text.as_bytes().get(i + 1) == Some(&b'\n'))
}

pub(super) fn position(value: &JsonValue) -> Option<(usize, usize)> {
    let row = usize::try_from(integer(value.get("line")?)?).ok()?;
    let column = usize::try_from(integer(value.get("character")?)?).ok()?;
    Some((row, column))
}

fn offset(text: &str, value: &JsonValue) -> Option<usize> {
    text_offset(text, position(value)?)
}

pub(super) fn text_offset(text: &str, (row, column): (usize, usize)) -> Option<usize> {
    let mut base = 0usize;
    for (index, line) in text.split('\n').enumerate() {
        if index != row {
            base += line.len() + 1;
            continue;
        }
        let line = line.strip_suffix('\r').unwrap_or(line);
        let mut units = 0;
        for (byte, ch) in line.char_indices() {
            if units == column {
                return Some(base + byte);
            }
            units += ch.len_utf16();
            if units > column {
                return None;
            }
        }
        return (units == column).then_some(base + line.len());
    }
    None
}

fn edited(current: Option<&str>, edits: &[JsonValue]) -> Option<String> {
    if edits.is_empty() || edits.len() > MAX_EDITS {
        return None;
    }
    let mut result = current.map(str::to_owned);
    for edit in edits {
        let replacement = edit.get("text")?.as_str()?;
        if replacement.len() > MAX_TEXT {
            return None;
        }
        if let Some(range) = edit.get("range") {
            let text = result.as_mut()?;
            let start = offset(text, range.get("start")?)?;
            let end = offset(text, range.get("end")?)?;
            if end < start || text.len() - (end - start) + replacement.len() > MAX_TEXT {
                return None;
            }
            if let Some(length) = edit.get("rangeLength")
                && usize::try_from(integer(length)?).ok()?
                    != text[start..end].encode_utf16().count()
            {
                return None;
            }
            text.replace_range(start..end, replacement);
            if !valid(text) {
                return None;
            }
        } else {
            if edit.get("rangeLength").is_some() || !valid(replacement) {
                return None;
            }
            result = Some(replacement.to_owned());
        }
    }
    result
}

impl Documents {
    pub(super) fn open(&mut self, params: &JsonValue) -> Option<(&str, i32, Option<&str>)> {
        let td = params.get("textDocument")?;
        let key = uri(td)?;
        let version = integer(td.get("version")?)?;
        if self.items.len() >= MAX_DOCS || self.items.contains_key(key) {
            return None;
        }
        let text = td
            .get("text")
            .and_then(JsonValue::as_str)
            .filter(|s| valid(s))
            .map(str::to_owned);
        self.items
            .insert(key.to_owned(), Document { version, text });
        self.view(key)
    }

    pub(super) fn change(
        &mut self,
        params: &JsonValue,
    ) -> Option<(&str, Option<i32>, Option<&str>)> {
        let td = params.get("textDocument")?;
        let key = uri(td)?;
        let doc = self.items.get_mut(key)?;
        let observed = td.get("version").and_then(integer);
        if let Some(version) = observed {
            if version <= doc.version {
                return None;
            }
            let next = params
                .get("contentChanges")
                .and_then(JsonValue::as_array)
                .and_then(|edits| edited(doc.text.as_deref(), edits));
            doc.version = version;
            doc.text = next;
        } else {
            // A malformed version cannot establish a newer coherent snapshot.
            doc.text = None;
        }
        let (key, _, text) = self.view(key)?;
        Some((key, observed, text))
    }

    pub(super) fn close(&mut self, params: &JsonValue) -> Option<String> {
        let key = uri(params.get("textDocument")?)?;
        self.items.remove(key).map(|_| key.to_owned())
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = (&str, i32, Option<&str>)> {
        self.items
            .iter()
            .map(|(key, doc)| (key.as_str(), doc.version, doc.text.as_deref()))
    }

    pub(super) fn view(&self, key: &str) -> Option<(&str, i32, Option<&str>)> {
        let (key, doc) = self.items.get_key_value(key)?;
        Some((key.as_str(), doc.version, doc.text.as_deref()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use phos::json_mini::parse_json_strict;
    fn json(s: &str) -> JsonValue {
        parse_json_strict(s).unwrap()
    }
    #[test]
    fn atomic_utf16_edits_and_recovery() {
        let mut docs = Documents::default();
        assert_eq!(
            docs.open(&json(
                r#"{"textDocument":{"uri":"file:///x.phos","version":1,"text":"a😀b\r\nz"}}"#
            ))
            .unwrap()
            .2,
            Some("a😀b\r\nz")
        );
        let change = json(
            r#"{"textDocument":{"uri":"file:///x.phos","version":2},"contentChanges":[{"range":{"start":{"line":0,"character":1},"end":{"line":0,"character":3}},"text":"X"}]}"#,
        );
        assert_eq!(docs.change(&change).unwrap().2, Some("aXb\r\nz"));
        assert!(docs.change(&change).is_none());
        let bad = json(
            r#"{"textDocument":{"uri":"file:///x.phos","version":3},"contentChanges":[{"range":{"start":{"line":0,"character":0},"end":{"line":0,"character":1}},"text":"Q"},{"range":{"start":{"line":5,"character":0},"end":{"line":5,"character":0}},"text":"?"}]}"#,
        );
        assert_eq!(docs.change(&bad).unwrap().2, None);
        let fixed = json(
            r#"{"textDocument":{"uri":"file:///x.phos","version":4},"contentChanges":[{"text":"😀"}]}"#,
        );
        assert_eq!(docs.change(&fixed).unwrap().2, Some("😀"));
        assert!(offset("😀", &json(r#"{"line":0,"character":1}"#)).is_none());
        let crlf = json(
            r#"{"textDocument":{"uri":"file:///x.phos","version":5},"contentChanges":[{"text":"a\nb"},{"range":{"start":{"line":0,"character":1},"end":{"line":0,"character":1}},"text":"\r"}]}"#,
        );
        assert_eq!(docs.change(&crlf).unwrap().2, Some("a\r\nb"));
        let lone_cr = json(
            r#"{"textDocument":{"uri":"file:///x.phos","version":6},"contentChanges":[{"text":"a\rb"}]}"#,
        );
        assert_eq!(docs.change(&lone_cr).unwrap().2, None);
    }
}
