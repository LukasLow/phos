//! Single-line quoted strings in manifests and API descriptions.
pub(super) fn quoted(input: &mut &str) -> Result<String, String> {
    let mut chars = input.chars();
    let Some(quote @ ('\'' | '"')) = chars.next() else {
        return Err("String erwartet".into());
    };
    let mut value = String::new();
    while let Some(c) = chars.next() {
        if c == quote {
            *input = chars.as_str().trim_start();
            return Ok(value);
        }
        if quote == '\'' || c != '\\' {
            value.push(c);
            continue;
        }
        value.push(match chars.next() {
            Some(c @ ('"' | '\\')) => c,
            Some('n') => '\n',
            Some('t') => '\t',
            Some('r') => '\r',
            Some('f') => '\x0c',
            Some('b') => '\x08',
            Some(c @ ('u' | 'U')) => {
                let mut code = 0;
                for _ in 0..if c == 'u' { 4 } else { 8 } {
                    code = code * 16
                        + chars
                            .next()
                            .and_then(|d| d.to_digit(16))
                            .ok_or("Ungültiger Unicode-Escape")?;
                }
                char::from_u32(code).ok_or("Ungültiges Unicode-Zeichen")?
            }
            _ => return Err("Ungültiger Escape".into()),
        });
    }
    Err("Nicht geschlossener String".into())
}
