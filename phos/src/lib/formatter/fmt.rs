//! Scoped formatter for multi-line block expressions in Phos.
//!
//! Aligns `if`/`elseif`/`else`, `match` (including `|| match`), and other unambiguous
//! keyword-headed multi-line block expressions relative to the actual column of the
//! block keyword. Preserves all non-indentation content, line endings, strings,
//! comments, FFI blocks, and leaves ambiguous or malformed regions untouched.

const INDENT_STEP: usize = 4;

#[derive(Debug, Clone, PartialEq, Eq)]
enum TokKind {
    Word(String),
    Str,
    ColonEq,
    Eq,
    AssignOp, // +=, -=, *=, /=
    PipePipe,
    Colon,
    Arrow,
    LParen,
    RParen,
    LBracket,
    RBracket,
    LBrace,
    RBrace,
    Dot,
    Comma,
    Question,
    ForeignInline,
    Other,
}

#[derive(Debug, Clone)]
struct Tok {
    kind: TokKind,
    col: usize,     // 0-based char column from start of line
    end_col: usize, // exclusive 0-based char column
    byte_start: usize,
    depth: usize, // bracket depth before this token (for open brackets, depth before opening)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LineKind {
    Blank,
    Comment,
    Code,
    MultiLineStrCont,
    ForeignCont,
}

#[derive(Debug, Clone)]
struct LineInfo<'a> {
    raw: &'a str,
    ending: &'a str,
    indent: usize,
    has_leading_tab: bool,
    kind: LineKind,
    tokens: Vec<Tok>,
    paren_depth_before: usize,
    paren_depth_after: usize,
    contains_multiline_str_start: bool,
    contains_multiline_foreign_start: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BlockKind {
    If,
    Match,
    Simple,
}

#[derive(Debug, Clone, Copy)]
struct InlineBlock {
    kind: BlockKind,
    kw_offset: usize, // char column offset of keyword relative to line.indent
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ClauseKind {
    ElseIf,
    Else,
}

/// Formats multi-line keyword block expressions in `source`.
///
/// Guarantees:
/// - Idempotent: `format_source(&format_source(s)) == format_source(s)`.
/// - Never alters anything other than leading spaces on lines in recognized block expressions.
/// - Preserves line endings (`\n` / `\r\n`) and trailing newline state.
/// - Protects strings, comments, FFI blocks, tabs, and malformed/ambiguous regions.
pub fn format_source(source: &str) -> String {
    format_source_bounded(source, usize::MAX).unwrap_or_else(|| source.to_owned())
}

/// The same formatter, with a byte limit on both input and output.
/// Compute the exact planned output length before allocating replacement text.
pub fn format_source_bounded(source: &str, max_bytes: usize) -> Option<String> {
    if source.len() > max_bytes {
        return None;
    }
    let Some(lines) = scan_lines(source) else {
        return Some(source.to_owned());
    };
    let mut target_indents: Vec<usize> = lines.iter().map(|l| l.indent).collect();
    let _ = format_region(&lines, 0, lines.len(), 0, None, &mut target_indents);

    let mut length = 0_usize;
    for (line, &indent) in lines.iter().zip(&target_indents) {
        let raw_len = line
            .raw
            .len()
            .checked_sub(line.indent)?
            .checked_add(indent)?;
        length = length
            .checked_add(raw_len)?
            .checked_add(line.ending.len())?;
        if length > max_bytes {
            return None;
        }
    }
    let mut out = String::with_capacity(length);
    for (line, &new_indent) in lines.iter().zip(target_indents.iter()) {
        if new_indent == line.indent {
            out.push_str(line.raw);
        } else {
            for _ in 0..new_indent {
                out.push(' ');
            }
            out.push_str(&line.raw[line.indent..]);
        }
        out.push_str(line.ending);
    }
    Some(out)
}

fn split_lines_preserving_endings(source: &str) -> Vec<(&str, &str)> {
    let mut result = Vec::new();
    let bytes = source.as_bytes();
    let mut start = 0;
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\n' {
            if i > start && bytes[i - 1] == b'\r' {
                result.push((&source[start..i - 1], "\r\n"));
            } else {
                result.push((&source[start..i], "\n"));
            }
            start = i + 1;
        }
        i += 1;
    }
    if start < bytes.len() {
        result.push((&source[start..], ""));
    }
    result
}

fn scan_lines(source: &str) -> Option<Vec<LineInfo<'_>>> {
    let raw_lines = split_lines_preserving_endings(source);
    let mut out: Vec<LineInfo<'_>> = Vec::with_capacity(raw_lines.len());
    let mut li = 0usize;
    let mut brackets: Vec<u8> = Vec::new();

    while li < raw_lines.len() {
        let (raw, ending) = raw_lines[li];
        let (indent, has_leading_tab, content_byte) = measure_leading_ws(raw);
        let depth_before = brackets.len();

        if content_byte >= raw.len() {
            out.push(LineInfo {
                raw,
                ending,
                indent,
                has_leading_tab,
                kind: LineKind::Blank,
                tokens: Vec::new(),
                paren_depth_before: depth_before,
                paren_depth_after: brackets.len(),
                contains_multiline_str_start: false,
                contains_multiline_foreign_start: false,
            });
            li += 1;
            continue;
        }

        if raw.as_bytes()[content_byte] == b'#' {
            out.push(LineInfo {
                raw,
                ending,
                indent,
                has_leading_tab,
                kind: LineKind::Comment,
                tokens: Vec::new(),
                paren_depth_before: depth_before,
                paren_depth_after: brackets.len(),
                contains_multiline_str_start: false,
                contains_multiline_foreign_start: false,
            });
            li += 1;
            continue;
        }

        let mut tokens = Vec::new();
        let mut ml_str_start = false;
        let mut ml_foreign_start = false;
        let mut cont_lines: Vec<LineInfo<'_>> = Vec::new();

        let mut cur_li = li;
        let mut cur_raw = raw;
        let mut byte_idx = content_byte;
        let mut col = raw[..content_byte].chars().count();
        let mut in_continuation_line = false;

        'scan: loop {
            let bytes = cur_raw.as_bytes();
            while byte_idx < bytes.len() {
                let b = bytes[byte_idx];
                if b == b' ' || b == b'\t' {
                    byte_idx += 1;
                    col += 1;
                    continue;
                }
                if b == b'#' {
                    break;
                }

                // Triple-quoted string literal `"""..."""`
                if cur_raw[byte_idx..].starts_with("\"\"\"") {
                    let start_byte = byte_idx;
                    let start_col = col;
                    byte_idx += 3;
                    col += 3;
                    if let Some(rel) = cur_raw[byte_idx..].find("\"\"\"") {
                        let advance_bytes = rel + 3;
                        col += cur_raw[byte_idx..byte_idx + advance_bytes].chars().count();
                        byte_idx += advance_bytes;
                        if !in_continuation_line {
                            tokens.push(Tok {
                                kind: TokKind::Str,
                                col: start_col,
                                end_col: col,
                                byte_start: start_byte,
                                depth: brackets.len(),
                            });
                        }
                        continue;
                    }
                    // Multi-line triple-quoted string
                    ml_str_start = true;
                    if !in_continuation_line {
                        tokens.push(Tok {
                            kind: TokKind::Str,
                            col: start_col,
                            end_col: col,
                            byte_start: start_byte,
                            depth: brackets.len(),
                        });
                    }
                    loop {
                        cur_li += 1;
                        let (next_raw, next_ending) = *raw_lines.get(cur_li)?;
                        let (n_indent, n_tab, _) = measure_leading_ws(next_raw);
                        if let Some(close_pos) = next_raw.find("\"\"\"") {
                            cont_lines.push(LineInfo {
                                raw: next_raw,
                                ending: next_ending,
                                indent: n_indent,
                                has_leading_tab: n_tab,
                                kind: LineKind::MultiLineStrCont,
                                tokens: Vec::new(),
                                paren_depth_before: brackets.len(),
                                paren_depth_after: brackets.len(),
                                contains_multiline_str_start: false,
                                contains_multiline_foreign_start: false,
                            });
                            cur_raw = next_raw;
                            byte_idx = close_pos + 3;
                            col = cur_raw[..byte_idx].chars().count();
                            in_continuation_line = true;
                            continue 'scan;
                        }
                        cont_lines.push(LineInfo {
                            raw: next_raw,
                            ending: next_ending,
                            indent: n_indent,
                            has_leading_tab: n_tab,
                            kind: LineKind::MultiLineStrCont,
                            tokens: Vec::new(),
                            paren_depth_before: brackets.len(),
                            paren_depth_after: brackets.len(),
                            contains_multiline_str_start: false,
                            contains_multiline_foreign_start: false,
                        });
                    }
                }

                // Single-line string literal `"..."` or `f"..."`
                let is_fstr = cur_raw[byte_idx..].starts_with("f\"");
                if is_fstr || b == b'"' {
                    let start_byte = byte_idx;
                    let start_col = col;
                    if is_fstr {
                        byte_idx += 1;
                        col += 1;
                    }
                    byte_idx += 1;
                    col += 1;
                    let mut closed = false;
                    while byte_idx < bytes.len() {
                        if bytes[byte_idx] == b'\\' && byte_idx + 1 < bytes.len() {
                            let c = cur_raw[byte_idx + 1..].chars().next()?;
                            byte_idx += 1 + c.len_utf8();
                            col += 2;
                        } else if bytes[byte_idx] == b'"' {
                            byte_idx += 1;
                            col += 1;
                            closed = true;
                            break;
                        } else {
                            let c = cur_raw[byte_idx..].chars().next()?;
                            byte_idx += c.len_utf8();
                            col += 1;
                        }
                    }
                    if !closed {
                        return None;
                    }
                    if !in_continuation_line {
                        tokens.push(Tok {
                            kind: TokKind::Str,
                            col: start_col,
                            end_col: col,
                            byte_start: start_byte,
                            depth: brackets.len(),
                        });
                    }
                    continue;
                }

                // Foreign FFI block `c(...) [-> Type] { ... }` / `rs(...) [-> Type] { ... }`
                if b == b'{' && !in_continuation_line && looks_like_foreign_header(&tokens) {
                    let start_byte = byte_idx;
                    let start_col = col;
                    let (end_li, end_byte) = scan_foreign_braced(&raw_lines, cur_li, byte_idx)?;
                    if end_li == cur_li {
                        col += cur_raw[byte_idx..end_byte].chars().count();
                        byte_idx = end_byte;
                        tokens.push(Tok {
                            kind: TokKind::ForeignInline,
                            col: start_col,
                            end_col: col,
                            byte_start: start_byte,
                            depth: brackets.len(),
                        });
                        continue;
                    }
                    ml_foreign_start = true;
                    tokens.push(Tok {
                        kind: TokKind::ForeignInline,
                        col: start_col,
                        end_col: col + 1,
                        byte_start: start_byte,
                        depth: brackets.len(),
                    });
                    for &(f_raw, f_end) in &raw_lines[(cur_li + 1)..=end_li] {
                        let (f_ind, f_tab, _) = measure_leading_ws(f_raw);
                        cont_lines.push(LineInfo {
                            raw: f_raw,
                            ending: f_end,
                            indent: f_ind,
                            has_leading_tab: f_tab,
                            kind: LineKind::ForeignCont,
                            tokens: Vec::new(),
                            paren_depth_before: brackets.len(),
                            paren_depth_after: brackets.len(),
                            contains_multiline_str_start: false,
                            contains_multiline_foreign_start: false,
                        });
                    }
                    let (end_raw, _) = raw_lines[end_li];
                    let trailing = end_raw[end_byte..].trim();
                    if !trailing.is_empty() && !trailing.starts_with('#') {
                        return None;
                    }
                    cur_li = end_li;
                    break 'scan;
                }

                // Two-char operators
                if byte_idx + 1 < bytes.len() {
                    let two = match (b, bytes[byte_idx + 1]) {
                        (b':', b'=') => Some(TokKind::ColonEq),
                        (b'+', b'=') | (b'-', b'=') | (b'*', b'=') | (b'/', b'=') => {
                            Some(TokKind::AssignOp)
                        }
                        (b'|', b'|') => Some(TokKind::PipePipe),
                        (b'-', b'>') => Some(TokKind::Arrow),
                        (b'=', b'=')
                        | (b'!', b'=')
                        | (b'<', b'=')
                        | (b'>', b'=')
                        | (b'.', b'.')
                        | (b'/', b'/')
                        | (b'<', b'<')
                        | (b'>', b'>') => Some(TokKind::Other),
                        _ => None,
                    };
                    if let Some(kind) = two {
                        if !in_continuation_line {
                            tokens.push(Tok {
                                kind,
                                col,
                                end_col: col + 2,
                                byte_start: byte_idx,
                                depth: brackets.len(),
                            });
                        }
                        byte_idx += 2;
                        col += 2;
                        continue;
                    }
                }

                // ASCII word (identifier or keyword)
                if b.is_ascii_alphabetic() || b == b'_' {
                    let start_byte = byte_idx;
                    let start_col = col;
                    while byte_idx < bytes.len()
                        && (bytes[byte_idx].is_ascii_alphanumeric() || bytes[byte_idx] == b'_')
                    {
                        byte_idx += 1;
                        col += 1;
                    }
                    if !in_continuation_line {
                        tokens.push(Tok {
                            kind: TokKind::Word(cur_raw[start_byte..byte_idx].to_string()),
                            col: start_col,
                            end_col: col,
                            byte_start: start_byte,
                            depth: brackets.len(),
                        });
                    }
                    continue;
                }

                // Brackets & single-char tokens
                let start_byte = byte_idx;
                let start_col = col;
                let tok_depth = brackets.len();
                let kind = match b {
                    b'(' => {
                        brackets.push(b')');
                        TokKind::LParen
                    }
                    b')' => {
                        if brackets.pop() != Some(b')') {
                            return None;
                        }
                        TokKind::RParen
                    }
                    b'[' => {
                        brackets.push(b']');
                        TokKind::LBracket
                    }
                    b']' => {
                        if brackets.pop() != Some(b']') {
                            return None;
                        }
                        TokKind::RBracket
                    }
                    b'{' => {
                        brackets.push(b'}');
                        TokKind::LBrace
                    }
                    b'}' => {
                        if brackets.pop() != Some(b'}') {
                            return None;
                        }
                        TokKind::RBrace
                    }
                    b'=' => TokKind::Eq,
                    b':' => TokKind::Colon,
                    b'.' => TokKind::Dot,
                    b',' => TokKind::Comma,
                    b'?' => TokKind::Question,
                    _ => TokKind::Other,
                };
                let c = cur_raw[byte_idx..].chars().next()?;
                byte_idx += c.len_utf8();
                col += 1;
                if !in_continuation_line {
                    let record_depth = match kind {
                        TokKind::RParen | TokKind::RBracket | TokKind::RBrace => brackets.len(),
                        _ => tok_depth,
                    };
                    tokens.push(Tok {
                        kind,
                        col: start_col,
                        end_col: col,
                        byte_start: start_byte,
                        depth: record_depth,
                    });
                }
            }
            break 'scan;
        }

        if let Some(last_cont) = cont_lines.last_mut() {
            last_cont.paren_depth_after = brackets.len();
        }
        out.push(LineInfo {
            raw,
            ending,
            indent,
            has_leading_tab,
            kind: LineKind::Code,
            tokens,
            paren_depth_before: depth_before,
            paren_depth_after: if cont_lines.is_empty() {
                brackets.len()
            } else {
                cont_lines[0].paren_depth_before
            },
            contains_multiline_str_start: ml_str_start,
            contains_multiline_foreign_start: ml_foreign_start,
        });
        out.extend(cont_lines);
        li = cur_li + 1;
    }

    if !brackets.is_empty() {
        return None;
    }
    Some(out)
}

fn measure_leading_ws(raw: &str) -> (usize, bool, usize) {
    let bytes = raw.as_bytes();
    let mut i = 0;
    let mut spaces = 0;
    let mut has_tab = false;
    while i < bytes.len() {
        match bytes[i] {
            b' ' => {
                if !has_tab {
                    spaces += 1;
                }
                i += 1;
            }
            b'\t' => {
                has_tab = true;
                i += 1;
            }
            _ => break,
        }
    }
    (spaces, has_tab, i)
}

fn looks_like_foreign_header(tokens: &[Tok]) -> bool {
    if tokens.is_empty() {
        return false;
    }
    let mut idx = tokens.len() - 1;
    let mut bracket_depth = 0usize;
    let rp = loop {
        match &tokens[idx].kind {
            TokKind::RParen if bracket_depth == 0 => break idx,
            TokKind::RBracket => bracket_depth += 1,
            TokKind::LBracket => {
                if bracket_depth == 0 {
                    return false;
                }
                bracket_depth -= 1;
            }
            TokKind::Arrow if bracket_depth == 0 => {
                if idx == 0 || tokens[idx - 1].kind != TokKind::RParen {
                    return false;
                }
                break idx - 1;
            }
            TokKind::Word(_)
            | TokKind::Dot
            | TokKind::Colon
            | TokKind::Comma
            | TokKind::Question => {}
            _ => return false,
        }
        if idx == 0 {
            return false;
        }
        idx -= 1;
    };

    let mut depth = 1usize;
    let mut j = rp;
    while j > 0 {
        j -= 1;
        match &tokens[j].kind {
            TokKind::RParen => depth += 1,
            TokKind::LParen => {
                depth -= 1;
                if depth == 0 {
                    return j > 0
                        && matches!(&tokens[j - 1].kind, TokKind::Word(s) if s == "c" || s == "rs");
                }
            }
            _ => {}
        }
    }
    false
}

/// Scans a brace-balanced C/Rust `{ ... }` block starting at `open_byte` on `start_li`.
/// Returns `(end_li, byte_after_closing_brace)`.
fn scan_foreign_braced(
    raw_lines: &[(&str, &str)],
    start_li: usize,
    open_byte: usize,
) -> Option<(usize, usize)> {
    let mut depth = 0usize;
    let mut in_block_comment = false;
    let mut raw_str_hashes: Option<usize> = None;
    let mut li = start_li;
    let mut ci = open_byte;

    while li < raw_lines.len() {
        let line = raw_lines[li].0;
        let bytes = line.as_bytes();
        let mut in_str = false;

        while ci < bytes.len() {
            let b = bytes[ci];

            if let Some(hashes) = raw_str_hashes {
                if b == b'"' {
                    let mut count = 0;
                    while count < hashes
                        && ci + 1 + count < bytes.len()
                        && bytes[ci + 1 + count] == b'#'
                    {
                        count += 1;
                    }
                    if count == hashes {
                        raw_str_hashes = None;
                        ci += 1 + hashes;
                        continue;
                    }
                }
                ci += line[ci..].chars().next()?.len_utf8();
                continue;
            }

            if in_block_comment {
                if b == b'*' && ci + 1 < bytes.len() && bytes[ci + 1] == b'/' {
                    in_block_comment = false;
                    ci += 2;
                } else {
                    ci += line[ci..].chars().next()?.len_utf8();
                }
                continue;
            }

            if in_str {
                if b == b'\\' && ci + 1 < bytes.len() {
                    let c = line[ci + 1..].chars().next()?;
                    ci += 1 + c.len_utf8();
                } else if b == b'"' {
                    in_str = false;
                    ci += 1;
                } else {
                    ci += line[ci..].chars().next()?.len_utf8();
                }
                continue;
            }

            if b == b'/' && ci + 1 < bytes.len() && bytes[ci + 1] == b'/' {
                break;
            }
            if b == b'/' && ci + 1 < bytes.len() && bytes[ci + 1] == b'*' {
                in_block_comment = true;
                ci += 2;
                continue;
            }

            // Rust raw string: `r"..."` or `r#"..."#` (not preceded by ident char)
            if b == b'r'
                && (ci == 0 || !(bytes[ci - 1].is_ascii_alphanumeric() || bytes[ci - 1] == b'_'))
            {
                let mut k = ci + 1;
                while k < bytes.len() && bytes[k] == b'#' {
                    k += 1;
                }
                if k < bytes.len() && bytes[k] == b'"' {
                    raw_str_hashes = Some(k - (ci + 1));
                    ci = k + 1;
                    continue;
                }
            }

            if b == b'"' {
                in_str = true;
                ci += 1;
                continue;
            }

            // Char literal `'x'` or `'\x'` (avoid confusing with Rust lifetimes like `'a`)
            if b == b'\'' {
                if let Some(next_ci) = skip_char_literal(line, ci) {
                    ci = next_ci;
                    continue;
                }
                ci += 1;
                continue;
            }

            if b == b'{' {
                depth += 1;
                ci += 1;
                continue;
            }
            if b == b'}' {
                depth -= 1;
                ci += 1;
                if depth == 0 {
                    return Some((li, ci));
                }
                continue;
            }

            ci += line[ci..].chars().next()?.len_utf8();
        }
        li += 1;
        ci = 0;
    }
    None
}

fn skip_char_literal(line: &str, quote_idx: usize) -> Option<usize> {
    let bytes = line.as_bytes();
    let mut i = quote_idx + 1;
    if i >= bytes.len() {
        return None;
    }
    if bytes[i] == b'\\' {
        i += 1;
        if i >= bytes.len() {
            return None;
        }
        while i < bytes.len() && bytes[i] != b'\'' {
            let c = line[i..].chars().next()?;
            if c == ' ' || c == ';' || c == '{' || c == '}' {
                return None;
            }
            i += c.len_utf8();
            if i - quote_idx > 12 {
                return None;
            }
        }
        if i < bytes.len() && bytes[i] == b'\'' {
            return Some(i + 1);
        }
        return None;
    }
    let c = line[i..].chars().next()?;
    let after = i + c.len_utf8();
    if after < bytes.len() && bytes[after] == b'\'' {
        Some(after + 1)
    } else {
        None
    }
}

fn is_header_eligible(line: &LineInfo<'_>) -> bool {
    line.kind == LineKind::Code
        && !line.has_leading_tab
        && line.paren_depth_before == 0
        && line.paren_depth_after == 0
        && !line.contains_multiline_str_start
        && !line.contains_multiline_foreign_start
        && matches!(line.tokens.last().map(|t| &t.kind), Some(TokKind::Colon))
}

fn detect_clause(line: &LineInfo<'_>) -> Option<ClauseKind> {
    if !is_header_eligible(line) {
        return None;
    }
    match line.tokens.first().map(|t| &t.kind) {
        Some(TokKind::Word(w)) if w == "elseif" && line.tokens.len() >= 3 => {
            Some(ClauseKind::ElseIf)
        }
        Some(TokKind::Word(w)) if w == "else" && line.tokens.len() == 2 => Some(ClauseKind::Else),
        _ => None,
    }
}

fn is_statement_if(line: &LineInfo<'_>) -> bool {
    if !is_header_eligible(line) {
        return false;
    }
    match line.tokens.as_slice() {
        [
            Tok {
                kind: TokKind::Word(w),
                ..
            },
            ..,
        ] if w == "if" => line.tokens.len() >= 3,
        [
            Tok {
                kind: TokKind::Word(w1),
                ..
            },
            Tok {
                kind: TokKind::Word(w2),
                ..
            },
            ..,
        ] if w1 == "comptime" && w2 == "if" => line.tokens.len() >= 4,
        _ => false,
    }
}

fn is_statement_match(line: &LineInfo<'_>) -> bool {
    if !is_header_eligible(line) {
        return false;
    }
    matches!(
        line.tokens.first().map(|t| &t.kind),
        Some(TokKind::Word(w)) if w == "match"
    ) && line.tokens.len() >= 2
}

fn find_match_arm_colon(tokens: &[Tok]) -> Option<usize> {
    for (i, tok) in tokens.iter().enumerate() {
        if tok.depth != 0 || tok.kind != TokKind::Colon {
            continue;
        }
        // Skip module access `mod:Member` where `:` is immediately between two words.
        let is_module_colon = i > 0
            && i + 1 < tokens.len()
            && matches!(tokens[i - 1].kind, TokKind::Word(_))
            && matches!(tokens[i + 1].kind, TokKind::Word(_))
            && tokens[i - 1].end_col == tok.col
            && tok.end_col == tokens[i + 1].col;
        if !is_module_colon {
            return Some(i);
        }
    }
    None
}

fn detect_inline_block(line: &LineInfo<'_>, in_match_arm: bool) -> Option<InlineBlock> {
    if !is_header_eligible(line) {
        return None;
    }
    let tokens = &line.tokens;
    if matches!(tokens.as_slice(), [Tok {kind: TokKind::Word(word), ..}, Tok {kind: TokKind::Colon, ..}] if word == "import" || word == "include")
    {
        return Some(InlineBlock {
            kind: BlockKind::Simple,
            kw_offset: 0,
        });
    }
    let found = if in_match_arm {
        let sep = find_match_arm_colon(tokens)?;
        if sep + 1 >= tokens.len() {
            return None;
        }
        detect_expr_block_in_slice(&tokens[sep + 1..], true)?
    } else {
        detect_expr_block_in_slice(tokens, false)?
    };
    let (kind, kw_tok) = found;
    if kw_tok.col <= line.indent {
        return None;
    }
    // Protect if there is any raw tab on this line before the keyword.
    if line.raw[..kw_tok.byte_start].contains('\t') {
        return None;
    }
    Some(InlineBlock {
        kind,
        kw_offset: kw_tok.col - line.indent,
    })
}

fn detect_expr_block_in_slice(tokens: &[Tok], allow_direct: bool) -> Option<(BlockKind, &Tok)> {
    if tokens.is_empty() {
        return None;
    }

    if allow_direct && let Some(hit) = match_block_keyword(tokens) {
        return Some(hit);
    }

    if let TokKind::Word(first) = &tokens[0].kind {
        if matches!(first.as_str(), "return" | "fail") {
            let rest = &tokens[1..];
            if let Some(hit) = match_block_keyword(rest) {
                return Some(hit);
            }
            return find_after_pipe_pipe(rest);
        }
        if matches!(
            first.as_str(),
            "def"
                | "fn"
                | "type"
                | "contract"
                | "struct"
                | "enum"
                | "api"
                | "test"
                | "templ"
                | "import"
                | "include"
                | "from"
                | "extern"
                | "if"
                | "elseif"
                | "else"
                | "for"
                | "while"
                | "match"
                | "comptime"
                | "start"
                | "wait"
        ) {
            return None;
        }
    }

    // First depth-0 assignment operator (`:=`, `=`, `+=`, `-=`, `*=`, `/=`)
    if let Some(op_idx) = tokens.iter().position(|t| {
        t.depth == 0 && matches!(t.kind, TokKind::ColonEq | TokKind::Eq | TokKind::AssignOp)
    }) {
        let rhs = &tokens[op_idx + 1..];
        if let Some(hit) = match_block_keyword(rhs) {
            return Some(hit);
        }
        return find_after_pipe_pipe(rhs);
    }

    // Statement-level fallback expression like `load(code) || match err:`
    find_after_pipe_pipe(tokens)
}

fn find_after_pipe_pipe(tokens: &[Tok]) -> Option<(BlockKind, &Tok)> {
    let pp_idx = tokens
        .iter()
        .rposition(|t| t.depth == 0 && t.kind == TokKind::PipePipe)?;
    match_block_keyword(&tokens[pp_idx + 1..])
}

fn match_block_keyword(tokens: &[Tok]) -> Option<(BlockKind, &Tok)> {
    match tokens {
        [
            tok @ Tok {
                kind: TokKind::Word(w),
                ..
            },
            ..,
        ] if w == "if" && tokens.len() >= 3 => Some((BlockKind::If, tok)),
        [
            tok @ Tok {
                kind: TokKind::Word(w1),
                ..
            },
            Tok {
                kind: TokKind::Word(w2),
                ..
            },
            ..,
        ] if w1 == "comptime" && w2 == "if" && tokens.len() >= 4 => Some((BlockKind::If, tok)),
        [
            tok @ Tok {
                kind: TokKind::Word(w),
                ..
            },
            ..,
        ] if w == "match" && tokens.len() >= 2 => Some((BlockKind::Match, tok)),
        [
            tok @ Tok {
                kind: TokKind::Word(w),
                ..
            },
            Tok {
                kind: TokKind::Colon,
                ..
            },
        ] if matches!(w.as_str(), "comptime" | "start" | "wait") => Some((BlockKind::Simple, tok)),
        [
            tok @ Tok {
                kind: TokKind::Word(w),
                ..
            },
            ..,
        ] if matches!(w.as_str(), "for" | "while") && tokens.len() >= 3 => {
            Some((BlockKind::Simple, tok))
        }
        _ => None,
    }
}

fn next_code_line(lines: &[LineInfo<'_>], start: usize, end: usize) -> Option<usize> {
    (start..end).find(|&i| lines[i].kind == LineKind::Code)
}

fn apply_shift(orig: usize, delta: isize) -> Result<usize, ()> {
    orig.checked_add_signed(delta).ok_or(())
}

/// Scans a single block body starting after `header_idx` (whose own indent is `owner_indent`).
/// Returns `(first_code_idx, last_code_idx, scan_end)` where `scan_end` is the next code line
/// strictly dedented below `orig_body_indent` (or `region_end`).
fn scan_indented_body(
    lines: &[LineInfo<'_>],
    header_idx: usize,
    owner_indent: usize,
    region_end: usize,
    is_match_body: bool,
) -> Result<(usize, usize, usize), ()> {
    let first_code = next_code_line(lines, header_idx + 1, region_end).ok_or(())?;
    if lines[first_code].paren_depth_before != 0 || lines[first_code].has_leading_tab {
        return Err(());
    }
    let body_indent = lines[first_code].indent;
    if body_indent <= owner_indent {
        return Err(());
    }

    let mut i = first_code;
    let mut last_code = first_code;
    let mut open_if_indents: Vec<usize> = Vec::new();

    while i < region_end {
        let line = &lines[i];
        match line.kind {
            LineKind::Blank
            | LineKind::Comment
            | LineKind::MultiLineStrCont
            | LineKind::ForeignCont => {
                i += 1;
            }
            LineKind::Code => {
                if line.paren_depth_before > 0 {
                    if line.indent < body_indent || line.has_leading_tab {
                        return Err(());
                    }
                    last_code = i;
                    i += 1;
                    continue;
                }
                if line.indent < body_indent {
                    break;
                }
                if line.has_leading_tab {
                    return Err(());
                }
                if let Some(clause) = detect_clause(line) {
                    while open_if_indents.last().is_some_and(|&ind| ind > line.indent) {
                        open_if_indents.pop();
                    }
                    if open_if_indents.last() != Some(&line.indent) {
                        if line.indent == body_indent {
                            return Err(());
                        }
                    } else if clause == ClauseKind::Else {
                        open_if_indents.pop();
                    }
                } else {
                    while open_if_indents
                        .last()
                        .is_some_and(|&ind| ind >= line.indent)
                    {
                        open_if_indents.pop();
                    }
                    let in_arm = is_match_body && line.indent == body_indent;
                    if is_statement_if(line)
                        || detect_inline_block(line, in_arm)
                            .is_some_and(|b| b.kind == BlockKind::If)
                    {
                        open_if_indents.push(line.indent);
                    }
                }
                last_code = i;
                i += 1;
            }
        }
    }

    Ok((first_code, last_code, i))
}

fn contains_protected_multiline(lines: &[LineInfo<'_>], start: usize, end: usize) -> bool {
    lines[start..end].iter().any(|l| {
        matches!(l.kind, LineKind::MultiLineStrCont | LineKind::ForeignCont)
            || l.contains_multiline_str_start
            || l.contains_multiline_foreign_start
            || (l.kind == LineKind::Code && l.has_leading_tab)
    })
}

fn shift_comments_in_body(
    lines: &[LineInfo<'_>],
    start: usize,
    end: usize,
    orig_body_indent: usize,
    delta: isize,
    target_indents: &mut [usize],
) -> Result<(), ()> {
    for i in start..end {
        if lines[i].kind == LineKind::Comment {
            if lines[i].has_leading_tab {
                if delta != 0 {
                    return Err(());
                }
                continue;
            }
            if lines[i].indent >= orig_body_indent {
                target_indents[i] = apply_shift(lines[i].indent, delta)?;
            }
        }
    }
    Ok(())
}

/// Formats lines in `[start..end)` applying `base_delta` to every code line in the region.
/// If `match_arm_orig_indent` is `Some(arm_indent)`, lines at `orig_indent == arm_indent` are
/// treated as `match` arms (allowing inline block expressions after the arm `:`).
fn format_region(
    lines: &[LineInfo<'_>],
    start: usize,
    end: usize,
    base_delta: isize,
    match_arm_orig_indent: Option<usize>,
    target_indents: &mut [usize],
) -> Result<(), ()> {
    let mut i = start;
    while i < end {
        let line = &lines[i];
        match line.kind {
            LineKind::Blank | LineKind::Comment => {
                i += 1;
            }
            LineKind::MultiLineStrCont | LineKind::ForeignCont => {
                if base_delta != 0 {
                    return Err(());
                }
                i += 1;
            }
            LineKind::Code => {
                if line.has_leading_tab {
                    if base_delta != 0 {
                        return Err(());
                    }
                    i += 1;
                    continue;
                }
                if (line.contains_multiline_str_start || line.contains_multiline_foreign_start)
                    && base_delta != 0
                {
                    return Err(());
                }

                let new_indent = apply_shift(line.indent, base_delta)?;
                target_indents[i] = new_indent;

                let is_arm_line = match_arm_orig_indent.is_some_and(|a| line.indent == a);

                if let Some(inline_blk) = detect_inline_block(line, is_arm_line) {
                    let saved = target_indents[i..end].to_vec();
                    match format_inline_block(
                        lines,
                        i,
                        end,
                        new_indent,
                        inline_blk,
                        base_delta,
                        target_indents,
                    ) {
                        Ok(next_i) => {
                            i = next_i;
                            continue;
                        }
                        Err(()) => {
                            target_indents[i..end].copy_from_slice(&saved);
                            if base_delta != 0 {
                                return Err(());
                            }
                            i += 1;
                            continue;
                        }
                    }
                }

                // Statement-level `match`: recurse into its arm block with `match_arm_orig_indent`
                // so inline block expressions on arm lines (`None: if ok:`) are recognized.
                if is_statement_match(line)
                    && let Ok((first_arm, last_arm, _)) =
                        scan_indented_body(lines, i, line.indent, end, true)
                {
                    let saved = target_indents[first_arm..=last_arm].to_vec();
                    let arm_indent = lines[first_arm].indent;
                    let arm_res = format_match_arms(
                        lines,
                        i,
                        first_arm,
                        last_arm + 1,
                        arm_indent,
                        base_delta,
                        target_indents,
                    );
                    match arm_res {
                        Ok(()) => {
                            i = last_arm + 1;
                            continue;
                        }
                        Err(()) => {
                            target_indents[first_arm..=last_arm].copy_from_slice(&saved);
                            if base_delta != 0 {
                                return Err(());
                            }
                        }
                    }
                }

                i += 1;
            }
        }
    }
    Ok(())
}

fn format_inline_block(
    lines: &[LineInfo<'_>],
    header_idx: usize,
    region_end: usize,
    new_header_indent: usize,
    blk: InlineBlock,
    outer_delta: isize,
    target_indents: &mut [usize],
) -> Result<usize, ()> {
    let orig_header_indent = lines[header_idx].indent;
    let new_kw_col = new_header_indent + blk.kw_offset;
    let target_body_col = new_kw_col + INDENT_STEP;

    match blk.kind {
        BlockKind::If => {
            struct BranchSpan {
                clause_idx: Option<usize>,
                first_code: usize,
                last_code: usize,
                orig_body_indent: usize,
                leading_comment_start: usize,
            }

            let (first_code, last_code, mut cursor) = scan_indented_body(
                lines,
                header_idx,
                orig_header_indent,
                region_end,
                blk.kind == BlockKind::Match,
            )?;
            let mut branches = vec![BranchSpan {
                clause_idx: None,
                first_code,
                last_code,
                orig_body_indent: lines[first_code].indent,
                leading_comment_start: header_idx + 1,
            }];

            let mut seen_else = false;
            while let Some(next_idx) = next_code_line(lines, cursor, region_end) {
                let next_line = &lines[next_idx];
                if next_line.paren_depth_before != 0 || next_line.has_leading_tab {
                    if next_line.indent > orig_header_indent {
                        return Err(());
                    }
                    break;
                }
                let prev_body_indent = branches.last().unwrap().orig_body_indent;
                if next_line.indent < orig_header_indent {
                    break;
                }
                if next_line.indent >= prev_body_indent {
                    return Err(());
                }
                if let Some(clause) = detect_clause(next_line) {
                    if seen_else {
                        return Err(());
                    }
                    if clause == ClauseKind::Else {
                        seen_else = true;
                    }
                    let (b_first, b_last, b_next) =
                        scan_indented_body(lines, next_idx, next_line.indent, region_end, false)?;
                    branches.push(BranchSpan {
                        clause_idx: Some(next_idx),
                        first_code: b_first,
                        last_code: b_last,
                        orig_body_indent: lines[b_first].indent,
                        leading_comment_start: next_idx + 1,
                    });
                    cursor = b_next;
                } else if next_line.indent > orig_header_indent {
                    // Inconsistent dedent strictly between header and branch body: unsafe.
                    return Err(());
                } else {
                    break;
                }
            }

            let block_end = branches.last().unwrap().last_code + 1;
            let any_shift = outer_delta != 0
                || branches.iter().any(|b| {
                    b.orig_body_indent != target_body_col
                        || b.clause_idx
                            .is_some_and(|ci| lines[ci].indent != new_kw_col)
                });
            if any_shift && contains_protected_multiline(lines, header_idx + 1, block_end) {
                return Err(());
            }

            for (bi, branch) in branches.iter().enumerate() {
                if let Some(ci) = branch.clause_idx {
                    target_indents[ci] = new_kw_col;
                    let prev = &branches[bi - 1];
                    let prev_delta = target_body_col as isize - prev.orig_body_indent as isize;
                    let clause_orig_indent = lines[ci].indent;
                    for k in (prev.last_code + 1)..ci {
                        if lines[k].kind == LineKind::Comment {
                            if lines[k].has_leading_tab {
                                if prev_delta != 0 || clause_orig_indent != new_kw_col {
                                    return Err(());
                                }
                                continue;
                            }
                            if lines[k].indent >= prev.orig_body_indent {
                                target_indents[k] = apply_shift(lines[k].indent, prev_delta)?;
                            } else if lines[k].indent == clause_orig_indent {
                                target_indents[k] = new_kw_col;
                            }
                        }
                    }
                }

                let body_delta = target_body_col as isize - branch.orig_body_indent as isize;
                shift_comments_in_body(
                    lines,
                    branch.leading_comment_start,
                    branch.last_code + 1,
                    branch.orig_body_indent,
                    body_delta,
                    target_indents,
                )?;
                format_region(
                    lines,
                    branch.first_code,
                    branch.last_code + 1,
                    body_delta,
                    None,
                    target_indents,
                )?;
            }

            Ok(block_end)
        }

        BlockKind::Match => {
            let (first_arm, last_arm, next_cursor) = scan_indented_body(
                lines,
                header_idx,
                orig_header_indent,
                region_end,
                blk.kind == BlockKind::Match,
            )?;
            let orig_arms_indent = lines[first_arm].indent;
            if let Some(after) = next_code_line(lines, next_cursor, region_end)
                && lines[after].paren_depth_before == 0
                && lines[after].indent > orig_header_indent
                && lines[after].indent < orig_arms_indent
            {
                return Err(());
            }

            let block_end = last_arm + 1;
            let arms_delta = target_body_col as isize - orig_arms_indent as isize;
            if (arms_delta != 0 || outer_delta != 0)
                && contains_protected_multiline(lines, header_idx + 1, block_end)
            {
                return Err(());
            }

            format_match_arms(
                lines,
                header_idx,
                first_arm,
                block_end,
                orig_arms_indent,
                arms_delta,
                target_indents,
            )?;
            Ok(block_end)
        }

        BlockKind::Simple => {
            let (first_code, last_code, next_cursor) = scan_indented_body(
                lines,
                header_idx,
                orig_header_indent,
                region_end,
                blk.kind == BlockKind::Match,
            )?;
            let orig_body_indent = lines[first_code].indent;
            if let Some(after) = next_code_line(lines, next_cursor, region_end)
                && lines[after].paren_depth_before == 0
                && lines[after].indent > orig_header_indent
                && lines[after].indent < orig_body_indent
            {
                return Err(());
            }

            let block_end = last_code + 1;
            let body_delta = target_body_col as isize - orig_body_indent as isize;
            if (body_delta != 0 || outer_delta != 0)
                && contains_protected_multiline(lines, header_idx + 1, block_end)
            {
                return Err(());
            }

            shift_comments_in_body(
                lines,
                header_idx + 1,
                block_end,
                orig_body_indent,
                body_delta,
                target_indents,
            )?;
            format_region(
                lines,
                first_code,
                block_end,
                body_delta,
                None,
                target_indents,
            )?;
            Ok(block_end)
        }
    }
}

fn format_match_arms(
    lines: &[LineInfo<'_>],
    header_idx: usize,
    first_arm: usize,
    block_end: usize,
    orig_arms_indent: usize,
    arms_delta: isize,
    target_indents: &mut [usize],
) -> Result<(), ()> {
    shift_comments_in_body(
        lines,
        header_idx + 1,
        block_end,
        orig_arms_indent,
        arms_delta,
        target_indents,
    )?;

    let mut i = first_arm;
    while i < block_end {
        let line = &lines[i];
        match line.kind {
            LineKind::Blank | LineKind::Comment => {
                i += 1;
            }
            LineKind::MultiLineStrCont | LineKind::ForeignCont => {
                if arms_delta != 0 {
                    return Err(());
                }
                i += 1;
            }
            LineKind::Code => {
                if line.has_leading_tab {
                    if arms_delta != 0 {
                        return Err(());
                    }
                    i += 1;
                    continue;
                }
                if line.indent == orig_arms_indent && line.paren_depth_before == 0 {
                    if find_match_arm_colon(&line.tokens).is_none() {
                        return Err(());
                    }
                    let new_arm_indent = apply_shift(line.indent, arms_delta)?;
                    target_indents[i] = new_arm_indent;

                    if let Some(inline_blk) = detect_inline_block(line, true) {
                        i = format_inline_block(
                            lines,
                            i,
                            block_end,
                            new_arm_indent,
                            inline_blk,
                            arms_delta,
                            target_indents,
                        )?;
                        continue;
                    }

                    if is_header_eligible(line) {
                        if let Ok((b_first, b_last, _)) =
                            scan_indented_body(lines, i, orig_arms_indent, block_end, false)
                        {
                            format_region(
                                lines,
                                b_first,
                                b_last + 1,
                                arms_delta,
                                None,
                                target_indents,
                            )?;
                            i = b_last + 1;
                            continue;
                        }
                        return Err(());
                    }

                    // Single-line arm: may still span multiple lines inside open brackets or `.` chain.
                    i += 1;
                    while i < block_end {
                        match lines[i].kind {
                            LineKind::Blank | LineKind::Comment => i += 1,
                            LineKind::MultiLineStrCont | LineKind::ForeignCont => {
                                if arms_delta != 0 {
                                    return Err(());
                                }
                                i += 1;
                            }
                            LineKind::Code => {
                                if lines[i].paren_depth_before > 0 {
                                    target_indents[i] = apply_shift(lines[i].indent, arms_delta)?;
                                    i += 1;
                                } else if lines[i].indent > orig_arms_indent {
                                    let is_dot_cont = matches!(
                                        lines[i].tokens.first().map(|t| &t.kind),
                                        Some(TokKind::Dot)
                                    );
                                    if !is_dot_cont {
                                        return Err(());
                                    }
                                    target_indents[i] = apply_shift(lines[i].indent, arms_delta)?;
                                    i += 1;
                                } else {
                                    break;
                                }
                            }
                        }
                    }
                } else {
                    return Err(());
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::format_source;

    fn assert_fmt(input: &str, expected: &str) {
        let once = format_source(input);
        assert_eq!(once, expected, "first format pass mismatch");
        let twice = format_source(&once);
        assert_eq!(twice, expected, "formatter is not idempotent");
    }

    #[test]
    fn prompt_if_and_match_examples() {
        let input = "\
display := if name == None:
    fallback
elseif other:
    alternative
else:
    name
display := match name:
    None: fallback
    value: value
";
        let expected = "\
display := if name == None:
               fallback
           elseif other:
               alternative
           else:
               name
display := match name:
               None: fallback
               value: value
";
        assert_fmt(input, expected);
    }

    #[test]
    fn relative_inside_def_and_return() {
        let input = "\
def greet(name Str?, other Bool) -> Str:
    display := if name == None:
        fallback
    elseif other:
        alternative
    else:
        name
    return match display:
        \"\": \"empty\"
        text: text
";
        let expected = "\
def greet(name Str?, other Bool) -> Str:
    display := if name == None:
                   fallback
               elseif other:
                   alternative
               else:
                   name
    return match display:
               \"\": \"empty\"
               text: text
";
        assert_fmt(input, expected);
    }

    #[test]
    fn nested_block_expressions() {
        let input = "\
def pick(a Bool, b Bool, name Str?) -> Str:
    result := if a:
        inner := if b:
            \"both\"
        else:
            \"only a\"
        inner
    else:
        match name:
            None: if b:
                \"none-b\"
            else:
                \"none\"
            value: value
    return result
";
        let expected = "\
def pick(a Bool, b Bool, name Str?) -> Str:
    result := if a:
                  inner := if b:
                               \"both\"
                           else:
                               \"only a\"
                  inner
              else:
                  match name:
                      None: if b:
                                \"none-b\"
                            else:
                                \"none\"
                      value: value
    return result
";
        assert_fmt(input, expected);
    }

    #[test]
    fn or_match_and_other_keyword_blocks() {
        let input = "\
def run(code Int) -> Result[Str, IoErr]:
    text := load(code) || match err:
        IoErr.NotFound(_): \"leer\"
        IoErr.PermissionDenied(profile):
            print(\"denied:\", profile)
            \"gesperrt\"
        _:
            return Err(err)
    mode := comptime if DEBUG:
        \"dev\"
    else:
        \"prod\"
    job := start:
        work()
    return text
";
        let expected = "\
def run(code Int) -> Result[Str, IoErr]:
    text := load(code) || match err:
                              IoErr.NotFound(_): \"leer\"
                              IoErr.PermissionDenied(profile):
                                  print(\"denied:\", profile)
                                  \"gesperrt\"
                              _:
                                  return Err(err)
    mode := comptime if DEBUG:
                \"dev\"
            else:
                \"prod\"
    job := start:
               work()
    return text
";
        assert_fmt(input, expected);
    }

    #[test]
    fn protects_strings_comments_ffi_and_unsafe_cases() {
        let input = "\
# display := if name == None:
#     fallback
# else:
#     name

def!rs helper(x Int) -> Int:
    note := \"\"\"
    display := if name == None:
        fallback
    else:
        name
    \"\"\"
    raw := rs(x) -> Int {
        let y = if x > 0 {
            x
        } else {
            0
        };
        y
    }
    return raw
";
        assert_fmt(input, input);
    }

    #[test]
    fn protects_multiline_str_and_ffi_inside_block_expr() {
        let with_ml_str = "\
def f(ok Bool) -> Str:
    msg := if ok:
        \"\"\"
hello
world
\"\"\"
    else:
        \"no\"
    return msg
";
        assert_fmt(with_ml_str, with_ml_str);

        let with_ffi = "\
def!rs f(ok Bool, x Int) -> Int:
    val := if ok:
        rs(x) -> Int {
            x + 1
        }
    else:
        0
    return val
";
        assert_fmt(with_ffi, with_ffi);
    }

    #[test]
    fn protects_dangling_else_and_tabs_and_malformed() {
        let dangling_else = "\
def f(a Bool, b Bool):
    if a:
        x := if b:
            1
    else:
        print(\"outer else\")
";
        let expected_dangling = "\
def f(a Bool, b Bool):
    if a:
        x := if b:
                 1
    else:
        print(\"outer else\")
";
        assert_fmt(dangling_else, expected_dangling);

        let with_tabs = "display := if ok:\n\tfallback\nelse:\n\tname\n";
        assert_fmt(with_tabs, with_tabs);

        let unclosed_str = "display := if ok:\n    \"oops\nelse:\n    \"ok\"\n";
        assert_fmt(unclosed_str, unclosed_str);

        let duplicate_else = "\
display := if ok:
    1
else:
    2
else:
    3
";
        assert_fmt(duplicate_else, duplicate_else);
    }

    #[test]
    fn preserves_crlf_and_no_trailing_newline() {
        let input = "display := if ok:\r\n    1\r\nelse:\r\n    2";
        let expected =
            "display := if ok:\r\n               1\r\n           else:\r\n               2";
        assert_fmt(input, expected);
    }
}
