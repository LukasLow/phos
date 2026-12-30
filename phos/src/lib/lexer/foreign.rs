use super::*;

/// Checks whether the tokens immediately preceding `{` form `c(...) [-> Type]` or `rs(...) [-> Type]`.
pub(super) fn looks_like_foreign_block_header(tokens: &[Token]) -> bool {
    if tokens.is_empty() {
        return false;
    }
    let mut idx = tokens.len() - 1;

    // Optional `-> Type` before `{`: walk backwards over type tokens to find `)` after `c(` / `rs(`
    let mut bracket_depth = 0usize;

    let rp = loop {
        match &tokens[idx].kind {
            TokenKind::RParen if bracket_depth == 0 => break idx,
            TokenKind::RBracket => bracket_depth += 1,
            TokenKind::LBracket => {
                if bracket_depth == 0 {
                    return false;
                }
                bracket_depth -= 1;
            }
            TokenKind::Arrow if bracket_depth == 0 => {
                if idx == 0 {
                    return false;
                }
                if tokens[idx - 1].kind == TokenKind::RParen {
                    break idx - 1;
                }
                return false;
            }
            TokenKind::Ident(_)
            | TokenKind::Dot
            | TokenKind::Colon
            | TokenKind::Comma
            | TokenKind::Question => {}
            _ => return false,
        }
        if idx == 0 {
            return false;
        }
        idx -= 1;
    };
    // Walk backwards from `)` to matching `(`
    let mut depth = 1usize;
    let mut j = rp;
    while j > 0 {
        j -= 1;
        match tokens[j].kind {
            TokenKind::RParen => depth += 1,
            TokenKind::LParen => {
                depth -= 1;
                if depth == 0 {
                    // Check token directly before `(` is `Ident("c")` or `Ident("rs")`
                    return j > 0
                        && matches!(
                            &tokens[j - 1].kind,
                            TokenKind::Ident(s) if s == "c" || s == "rs"
                        );
                }
            }
            TokenKind::Newline | TokenKind::Indent | TokenKind::Dedent => return false,
            _ => {}
        }
    }
    false
}

/// Captures a brace-balanced `{ ... }` block across one or more lines, respecting C/Rust strings & comments.
pub(super) fn capture_braced_block(
    lines: &[&str],
    start_line_idx: usize,
    open_col_idx: usize,
    file: &str,
) -> Result<(String, usize, usize, usize), PhosError> {
    let mut depth = 0usize;
    let mut out = String::new();
    let mut in_block_comment = false;
    let mut li = start_line_idx;
    let mut ci = open_col_idx;
    let mut first_body_line: Option<usize> = None;

    while li < lines.len() {
        let line = lines[li].strip_suffix('\r').unwrap_or(lines[li]);
        let bytes = line.as_bytes();
        let mut in_str = false;
        let mut in_char = false;

        while ci < bytes.len() {
            let b = bytes[ci];
            if in_block_comment {
                if b == b'*' && ci + 1 < bytes.len() && bytes[ci + 1] == b'/' {
                    out.push_str("*/");
                    in_block_comment = false;
                    ci += 2;
                } else {
                    let c = line[ci..].chars().next().unwrap();
                    out.push(c);
                    ci += c.len_utf8();
                }
                continue;
            }
            if in_str {
                if b == b'\\' && ci + 1 < bytes.len() {
                    out.push('\\');
                    out.push(bytes[ci + 1] as char);
                    ci += 2;
                    continue;
                }
                if b == b'"' {
                    in_str = false;
                }
                let c = line[ci..].chars().next().unwrap();
                out.push(c);
                ci += c.len_utf8();
                continue;
            }
            if in_char {
                if b == b'\\' && ci + 1 < bytes.len() {
                    out.push('\\');
                    out.push(bytes[ci + 1] as char);
                    ci += 2;
                    continue;
                }
                if b == b'\'' {
                    in_char = false;
                }
                let c = line[ci..].chars().next().unwrap();
                out.push(c);
                ci += c.len_utf8();
                continue;
            }

            // Line comment `//`
            if b == b'/' && ci + 1 < bytes.len() && bytes[ci + 1] == b'/' {
                out.push_str(&line[ci..]);
                break;
            }
            // Block comment `/*`
            if b == b'/' && ci + 1 < bytes.len() && bytes[ci + 1] == b'*' {
                out.push_str("/*");
                in_block_comment = true;
                ci += 2;
                continue;
            }
            if b == b'"' {
                in_str = true;
                out.push('"');
                ci += 1;
                continue;
            }
            if b == b'\'' {
                in_char = true;
                out.push('\'');
                ci += 1;
                continue;
            }
            if b == b'{' {
                depth += 1;
                if depth > 1 {
                    out.push('{');
                } else if first_body_line.is_none() {
                    first_body_line = Some(li + 1);
                }
                ci += 1;
                continue;
            }
            if b == b'}' {
                depth -= 1;
                if depth == 0 {
                    let trimmed = out.trim().to_string();
                    let sl = if out.starts_with('\n') {
                        first_body_line.unwrap_or(start_line_idx + 1) + 1
                    } else {
                        first_body_line.unwrap_or(start_line_idx + 1)
                    };
                    return Ok((trimmed, sl, li, ci + 1));
                }
                out.push('}');
                ci += 1;
                continue;
            }

            let c = line[ci..].chars().next().unwrap();
            out.push(c);
            ci += c.len_utf8();
        }
        out.push('\n');
        li += 1;
        ci = 0;
    }

    Err(PhosError::new(
        file,
        Span::point(start_line_idx + 1, open_col_idx + 1),
        "Nicht geschlossener `c(...)`- oder `rs(...)`-Block (fehlende `}`).",
    ))
}
