use crate::span::{PhosError, Span};

mod foreign;
mod indentation;
mod token;
use foreign::*;
use indentation::*;
pub use token::{Token, TokenKind};

pub fn lex(source: &str, file: &str) -> Result<Vec<Token>, PhosError> {
    let _timing = crate::timings::span("lexing");
    let mut tokens: Vec<Token> = Vec::new();
    let mut indent_stack: Vec<IndentLevel> = vec![IndentLevel::new(0)];
    let mut paren_depth: usize = 0;

    let lines: Vec<&str> = source.split('\n').collect();
    let mut line_idx = 0usize;

    while line_idx < lines.len() {
        let mut line_num = line_idx + 1;
        let mut line = lines[line_idx]
            .strip_suffix('\r')
            .unwrap_or(lines[line_idx]);
        let mut bytes = line.as_bytes();

        let mut i = 0;
        let mut indent = 0;
        while i < bytes.len() {
            match bytes[i] {
                b' ' => {
                    indent += 1;
                    i += 1;
                }
                b'\t' => {
                    return Err(PhosError::new(
                        file,
                        Span::point(line_num, i + 1),
                        "Tabulatoren sind zur Einrückung nicht erlaubt — nutze 4 Leerzeichen.",
                    ));
                }
                _ => break,
            }
        }
        if i >= bytes.len() || bytes[i] == b'#' {
            line_idx += 1;
            continue;
        }

        if paren_depth == 0 {
            let current = *indent_stack.last().unwrap();
            let branch_kind = line_branch_kind(&bytes[i..]);
            // Keep relative paths on separate lines in an import block.
            if indent >= current.col
                && current.expect_body_gt.is_none()
                && tokens.iter().rev().nth(1).is_some_and(|t| {
                    matches!(t.kind, TokenKind::RParen | TokenKind::RBracket)
                        || (indent > current.col && matches!(t.kind, TokenKind::Ident(_)))
                })
                && bytes[i] == b'.'
                && bytes.get(i + 1) != Some(&b'.')
                && matches!(tokens.last().map(|t| &t.kind), Some(TokenKind::Newline))
            {
                tokens.pop();
            } else if let Some(min_col) = current.expect_body_gt {
                if indent > min_col {
                    indent_stack.last_mut().unwrap().expect_body_gt = None;
                    indent_stack.push(IndentLevel::new(indent));
                    tokens.push(Token {
                        kind: TokenKind::Indent,
                        span: Span::point(line_num, indent + 1),
                    });
                } else if indent > current.col {
                    return Err(PhosError::new(
                        file,
                        Span::point(line_num, indent + 1),
                        "Uneinheitliche Einrückung — der Block nach `elseif`/`else` muss tiefer eingerückt sein.",
                    ));
                } else {
                    indent_stack.last_mut().unwrap().expect_body_gt = None;
                    indent_stack.last_mut().unwrap().inline_if_col = None;
                    while indent < indent_stack.last().unwrap().col {
                        indent_stack.pop();
                        tokens.push(Token {
                            kind: TokenKind::Dedent,
                            span: Span::point(line_num, indent + 1),
                        });
                    }
                    if indent != indent_stack.last().unwrap().col {
                        return Err(PhosError::new(
                            file,
                            Span::point(line_num, indent + 1),
                            "Uneinheitliche Einrückung — Einrückungsebene passt zu keinem äußeren Block.",
                        ));
                    }
                }
            } else if indent > current.col {
                if let Some(if_col) = current.inline_if_col
                    && indent <= if_col
                {
                    indent_stack.last_mut().unwrap().inline_if_col = None;
                }
                indent_stack.push(IndentLevel::new(indent));
                tokens.push(Token {
                    kind: TokenKind::Indent,
                    span: Span::point(line_num, indent + 1),
                });
            } else if indent < current.col {
                while indent < indent_stack.last().unwrap().col {
                    indent_stack.pop();
                    tokens.push(Token {
                        kind: TokenKind::Dedent,
                        span: Span::point(line_num, indent + 1),
                    });
                }
                let top = indent_stack.last_mut().unwrap();
                if indent == top.col {
                    top.inline_if_col = None;
                } else if branch_kind != LineBranchKind::None && top.inline_if_col == Some(indent) {
                    if branch_kind == LineBranchKind::Else {
                        top.inline_if_col = None;
                    }
                    top.expect_body_gt = Some(indent);
                } else {
                    return Err(PhosError::new(
                        file,
                        Span::point(line_num, indent + 1),
                        "Uneinheitliche Einrückung — Einrückungsebene passt zu keinem äußeren Block.",
                    ));
                }
            } else {
                indent_stack.last_mut().unwrap().inline_if_col = None;
            }
        }

        let mut jumped_lines = false;
        while i < bytes.len() {
            let ch = bytes[i];
            let col = i + 1;

            if ch == b' ' {
                i += 1;
                continue;
            }
            if ch == b'#' {
                break;
            }

            if ch == b';' {
                return Err(PhosError::new(
                    file,
                    Span::point(line_num, col),
                    "In Phos gibt es keine Semikolons `;`.",
                )
                .with_hint("Ein Zeilenumbruch beendet die Anweisung automatisch."));
            }

            // Foreign blocks have priority over map literals.
            if ch == b'{' {
                if looks_like_foreign_block_header(&tokens) {
                    let (code, start_line, end_line_idx, next_col_idx) =
                        capture_braced_block(&lines, line_idx, i, file)?;
                    tokens.push(Token {
                        kind: TokenKind::RawForeignBlock { code, start_line },
                        span: Span::point(start_line, col),
                    });
                    if end_line_idx == line_idx {
                        i = next_col_idx;
                        continue;
                    } else {
                        // Multi-line `{ ... }` finished on `end_line_idx`; emit Newline and advance past it
                        let rest = lines[end_line_idx]
                            .strip_suffix('\r')
                            .unwrap_or(lines[end_line_idx]);
                        let trailing = rest[next_col_idx..].trim();
                        if !trailing.is_empty() && !trailing.starts_with('#') {
                            return Err(PhosError::new(
                                file,
                                Span::point(end_line_idx + 1, next_col_idx + 1),
                                "Nach der schließenden `}` eines `c(...)`/`rs(...)`-Blocks muss ein Zeilenumbruch folgen.",
                            ));
                        }
                        if paren_depth == 0 {
                            tokens.push(Token {
                                kind: TokenKind::Newline,
                                span: Span::point(end_line_idx + 1, rest.len() + 1),
                            });
                        }
                        line_idx = end_line_idx + 1;
                        jumped_lines = true;
                        break;
                    }
                }
                if matches!(tokens.last().map(|t| &t.kind), Some(TokenKind::RParen)) {
                    return Err(PhosError::new(
                        file,
                        Span::point(line_num, col),
                        "Keine geschweiften Klammern für Blöcke. Nutze `:`.",
                    ));
                }
            }

            if i + 2 < bytes.len() && ch == b'.' && bytes[i + 1] == b'.' && bytes[i + 2] == b'=' {
                tokens.push(Token {
                    kind: TokenKind::DotDotEq,
                    span: Span::new(line_num, col, col + 3),
                });
                i += 3;
                continue;
            }

            if i + 1 < bytes.len() {
                let next = bytes[i + 1];
                let two = match (ch, next) {
                    (b'/', b'/') => Some(TokenKind::FloorDiv),
                    (b'<', b'<') => Some(TokenKind::Shl),
                    (b'>', b'>') => Some(TokenKind::Shr),
                    (b':', b':') => {
                        return Err(PhosError::new(
                            file,
                            Span::new(line_num, col, col + 2),
                            "In Phos gibt es kein `::`.",
                        )
                        .with_hint("Nutze `.` für Varianten/Methoden (`Color.Rgb`) oder `:` für Module (`http:ok`, `import http`)."));
                    }
                    (b':', b'=') => Some(TokenKind::ColonEq),
                    (b'+', b'=') => Some(TokenKind::PlusEq),
                    (b'-', b'=') => Some(TokenKind::MinusEq),
                    (b'*', b'=') => Some(TokenKind::StarEq),

                    (b'/', b'=') => Some(TokenKind::SlashEq),
                    (b'-', b'>') => Some(TokenKind::Arrow),
                    (b'.', b'.') => Some(TokenKind::DotDot),
                    (b'|', b'|') => Some(TokenKind::PipePipe),
                    (b'=', b'=') => Some(TokenKind::EqEq),
                    (b'!', b'=') => Some(TokenKind::NotEq),
                    (b'<', b'=') => Some(TokenKind::LtEq),
                    (b'>', b'=') => Some(TokenKind::GtEq),
                    _ => None,
                };
                if let Some(kind) = two {
                    tokens.push(Token {
                        kind,
                        span: Span::new(line_num, col, col + 2),
                    });
                    i += 2;
                    continue;
                }
            }

            if line[i..].starts_with("\"\"\"") {
                let start = Span::point(line_num, col);
                i += 3;
                let mut value = String::new();
                loop {
                    if let Some(n) = line[i..].find("\"\"\"") {
                        value.push_str(&line[i..i + n]);
                        i += n + 3;
                        break;
                    }
                    value.push_str(&line[i..]);
                    value.push('\n');
                    line_idx += 1;
                    line = lines
                        .get(line_idx)
                        .ok_or_else(|| {
                            PhosError::new(file, start, "Mehrzeiler nicht geschlossen.")
                        })?
                        .trim_end_matches('\r');
                    bytes = line.as_bytes();
                    line_num += 1;
                    i = 0;
                }
                tokens.push(Token {
                    kind: TokenKind::Str(value),
                    span: start,
                });
                continue;
            }
            let formatted = line[i..].starts_with("f\"");
            if formatted {
                i += 1;
            }
            if formatted || ch == b'"' {
                let start_col = col;
                i += 1;
                let mut value = String::new();
                let mut shortened = Vec::new();
                let mut closed = false;
                while i < bytes.len() {
                    if bytes[i] == b'\\' && i + 1 < bytes.len() {
                        i += 1;
                        let before = value.len();
                        match bytes[i] {
                            b'n' => value.push('\n'),
                            b'r' => value.push('\r'),
                            b't' => value.push('\t'),
                            b'"' => value.push('"'),
                            b'\\' => value.push('\\'),
                            other => {
                                value.push('\\');
                                value.push(other as char);
                            }
                        }
                        if formatted && value.len() == before + 1 {
                            shortened.push(before);
                        }
                        i += 1;
                    } else if bytes[i] == b'"' {
                        i += 1;
                        closed = true;
                        break;
                    } else {
                        let ch_str = &line[i..];
                        let c = ch_str.chars().next().unwrap();
                        value.push(c);
                        i += c.len_utf8();
                    }
                }
                if !closed {
                    return Err(PhosError::new(
                        file,
                        Span::new(line_num, start_col, i + 1),
                        "Nicht geschlossene Zeichenkette `\"...`.",
                    ));
                }
                tokens.push(Token {
                    kind: if formatted {
                        TokenKind::Format(value, shortened)
                    } else {
                        TokenKind::Str(value)
                    },
                    span: Span::new(line_num, start_col, i + 1),
                });
                continue;
            }

            if ch.is_ascii_digit() {
                let start = i;
                while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
                    i += 1;
                }
                let mut is_float = false;
                if i + 1 < bytes.len() && bytes[i] == b'.' && bytes[i + 1].is_ascii_digit() {
                    is_float = true;
                    i += 1;
                    while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
                        i += 1;
                    }
                }
                let text = line[start..i].replace('_', "");
                let span = Span::new(line_num, start + 1, i + 1);
                if is_float {
                    tokens.push(Token {
                        kind: TokenKind::Float(text),
                        span,
                    });
                } else {
                    let kind = match text.parse::<u128>() {
                        Ok(val) => TokenKind::Int(val),
                        Err(_)
                            if text.bytes().all(|b| b.is_ascii_digit())
                                && text.trim_start_matches('0').len()
                                    <= crate::ast::WideIntKind::MAX_DECIMAL_DIGITS =>
                        {
                            TokenKind::WideDecimal(text.trim_start_matches('0').to_owned())
                        }
                        Err(_) => {
                            return Err(PhosError::new(
                                file,
                                span,
                                "Ungültige Ganzzahl außerhalb des unterstützten 4096-Bit-Bereichs.",
                            ));
                        }
                    };
                    tokens.push(Token { kind, span });
                }
                continue;
            }

            if ch.is_ascii_alphabetic() || ch == b'_' {
                let start = i;
                while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                    i += 1;
                }
                let word = &line[start..i];
                let span = Span::new(line_num, start + 1, i + 1);

                if word == "try" {
                    return Err(PhosError::new(
                        file,
                        span,
                        "Phos hat kein `try`. Verwende `?`.",
                    ));
                }
                if word == "let" {
                    return Err(PhosError::new(file, span, "In Phos gibt es kein `let`.")
                        .with_hint("Nutze `name := wert` für änderbare Variablen oder `NAME := wert` (GROSS) für feste Werte."));
                }
                if word == "mut" && !matches!(tokens.last().map(|t| &t.kind), Some(TokenKind::Bang))
                {
                    return Err(PhosError::new(
                        file,
                        span,
                        "In Phos gibt es kein freistehendes `mut`.",
                    )
                    .with_hint(
                        "Lege änderbare Variablen mit `:=` an und übergebe sie mit `!mut`.",
                    ));
                }

                let kind = match word {
                    "import" => TokenKind::Import,
                    "include" => TokenKind::Include,
                    "from" => TokenKind::From,
                    "as" => TokenKind::As,
                    "extern" => TokenKind::Extern,
                    "fn" | "def" => TokenKind::Fn,
                    "type" => TokenKind::Type,
                    "struct" => TokenKind::Struct,
                    "enum" => TokenKind::Enum,
                    "return" => TokenKind::Return,
                    "comptime" => TokenKind::Comptime,
                    "if" => TokenKind::If,
                    "elseif" => TokenKind::ElseIf,
                    "elif" => {
                        return Err(PhosError::new(
                            file,
                            span,
                            "Phos hat kein `elif` — nutze `elseif` oder `match:`!",
                        ));
                    }
                    "break" => TokenKind::Break,
                    "continue" => TokenKind::Continue,
                    "else" => TokenKind::Else,
                    "for" => TokenKind::For,
                    "in" => TokenKind::In,
                    "while" => TokenKind::While,
                    "match" => TokenKind::Match,
                    "start" => TokenKind::Start,
                    "wait" => TokenKind::Wait,
                    "true" => TokenKind::True,
                    "false" => TokenKind::False,
                    "and" => TokenKind::And,
                    "or" => TokenKind::Or,
                    "not" => TokenKind::Not,
                    "self" => TokenKind::SelfKw,
                    _ => TokenKind::Ident(word.to_string()),
                };
                tokens.push(Token { kind, span });
                continue;
            }

            let single = match ch {
                b'{' => {
                    paren_depth += 1;
                    TokenKind::LBrace
                }
                b'}' => {
                    paren_depth = paren_depth.saturating_sub(1);
                    TokenKind::RBrace
                }
                b'&' => TokenKind::BitAnd,
                b'|' => TokenKind::BitOr,
                b'^' => TokenKind::BitXor,
                b'=' => TokenKind::Eq,
                b'+' => TokenKind::Plus,
                b'-' => TokenKind::Minus,
                b'*' => TokenKind::Star,
                b'/' => TokenKind::Slash,
                b'%' => TokenKind::Percent,
                b'<' => TokenKind::Lt,
                b'>' => TokenKind::Gt,
                b'!' => TokenKind::Bang,
                b'?' => TokenKind::Question,
                b':' => TokenKind::Colon,
                b',' => TokenKind::Comma,
                b'.' => TokenKind::Dot,
                b'(' => {
                    paren_depth += 1;
                    TokenKind::LParen
                }
                b')' => {
                    paren_depth = paren_depth.saturating_sub(1);
                    TokenKind::RParen
                }
                b'[' => {
                    paren_depth += 1;
                    TokenKind::LBracket
                }
                b']' => {
                    paren_depth = paren_depth.saturating_sub(1);
                    TokenKind::RBracket
                }
                _ => {
                    let bad = line[i..].chars().next().unwrap();
                    return Err(PhosError::new(
                        file,
                        Span::point(line_num, col),
                        format!("Unbekanntes Zeichen `{bad}`."),
                    ));
                }
            };
            tokens.push(Token {
                kind: single,
                span: Span::point(line_num, col),
            });
            i += 1;
        }

        if !jumped_lines {
            if paren_depth == 0 {
                let top = indent_stack.last_mut().unwrap();
                if let Some(if_col) = find_inline_if_col(&tokens, &lines, top.col) {
                    top.inline_if_col = Some(if_col);
                }
                tokens.push(Token {
                    kind: TokenKind::Newline,
                    span: Span::point(line_num, line.len() + 1),
                });
            }
            line_idx += 1;
        }
    }

    let last_line = lines.len().max(1);
    while indent_stack.len() > 1 {
        indent_stack.pop();
        tokens.push(Token {
            kind: TokenKind::Dedent,
            span: Span::point(last_line, 1),
        });
    }
    tokens.push(Token {
        kind: TokenKind::Eof,
        span: Span::point(last_line, 1),
    });
    Ok(tokens)
}
