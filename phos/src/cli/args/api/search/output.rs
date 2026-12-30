use super::Hit;
use std::io::{self, Write};

pub(crate) fn clean(value: &str) -> String {
    value
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c,'\u{2028}'..='\u{202e}'|'\u{2066}'..='\u{2069}') {
                ' '
            } else {
                c
            }
        })
        .collect()
}

fn quoted(value: &str) -> String {
    use std::fmt::Write;
    let mut s = String::from("\"");
    for c in value.chars() {
        match c {
            '"' => s.push_str("\\\""),
            '\\' => s.push_str("\\\\"),
            '\n' => s.push_str("\\n"),
            '\t' => s.push_str("\\t"),
            '\r' => s.push_str("\\r"),
            '\0'..='\x1f' | '\u{2028}' | '\u{2029}' => write!(s, "\\u{:04x}", c as u32).unwrap(),
            _ => s.push(c),
        }
    }
    s.push('"');
    s
}

pub(super) fn print(hits: &[Hit], json: bool) -> io::Result<()> {
    let mut out = io::BufWriter::new(io::stdout().lock());
    if json {
        write!(out, "[")?;
        for (i, h) in hits.iter().enumerate() {
            if i > 0 {
                write!(out, ",")?;
            }
            write!(
                out,
                r#"{{"source":"{}","kind":"{}","name":{},"description":{},"file":{},"line":{}}}"#,
                h.source.name(),
                h.kind,
                quoted(&h.name),
                quoted(&h.description),
                quoted(&h.file),
                h.line
            )?;
        }
        writeln!(out, "]")?;
    } else {
        let width = hits
            .iter()
            .map(|h| h.name.chars().count())
            .max()
            .unwrap_or_default();
        for h in hits {
            write!(
                out,
                "{:<7}  {:<5}  {:width$}  {}",
                h.source.name(),
                h.kind,
                clean(&h.name),
                clean(&h.file)
            )?;
            if h.line > 0 {
                write!(out, ":{}", h.line)?;
            }
            if !h.description.is_empty() {
                write!(out, "  {}", clean(&h.description))?;
            }
            writeln!(out)?;
        }
    }
    out.flush()
}
