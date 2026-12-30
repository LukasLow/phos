use super::{Token, TokenKind};

#[derive(Debug, Clone, Copy)]
pub(super) struct IndentLevel {
    pub(super) col: usize,
    pub(super) inline_if_col: Option<usize>,
    pub(super) expect_body_gt: Option<usize>,
}

impl IndentLevel {
    pub(super) fn new(col: usize) -> Self {
        Self {
            col,
            inline_if_col: None,
            expect_body_gt: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LineBranchKind {
    None,
    ElseIf,
    Else,
}

pub(super) fn line_branch_kind(rest: &[u8]) -> LineBranchKind {
    let is_boundary = |idx: usize| {
        rest.get(idx)
            .is_none_or(|b| !b.is_ascii_alphanumeric() && *b != b'_')
    };
    if (rest.starts_with(b"elseif") && is_boundary(6))
        || (rest.starts_with(b"elif") && is_boundary(4))
    {
        LineBranchKind::ElseIf
    } else if rest.starts_with(b"else") && is_boundary(4) {
        LineBranchKind::Else
    } else {
        LineBranchKind::None
    }
}

pub(super) fn find_inline_if_col(
    tokens: &[Token],
    lines: &[&str],
    current_col: usize,
) -> Option<usize> {
    if !matches!(tokens.last().map(|t| &t.kind), Some(TokenKind::Colon)) {
        return None;
    }
    let start = tokens
        .iter()
        .rposition(|t| {
            matches!(
                t.kind,
                TokenKind::Newline | TokenKind::Indent | TokenKind::Dedent
            )
        })
        .map_or(0, |idx| idx + 1);
    let mut depth = 0usize;
    for idx in start..tokens.len() {
        match &tokens[idx].kind {
            TokenKind::LParen | TokenKind::LBracket | TokenKind::LBrace => depth += 1,
            TokenKind::RParen | TokenKind::RBracket | TokenKind::RBrace => {
                depth = depth.saturating_sub(1);
            }
            TokenKind::If if depth == 0 => {
                let prev = idx.checked_sub(1).and_then(|p| {
                    if p >= start {
                        Some(&tokens[p].kind)
                    } else {
                        None
                    }
                });
                if matches!(prev, Some(TokenKind::Comptime | TokenKind::Else)) {
                    continue;
                }
                let tok = &tokens[idx];
                let byte_col = tok.span.col_start.saturating_sub(1);
                let visual_col = lines
                    .get(tok.span.line.saturating_sub(1))
                    .and_then(|line| line.get(..byte_col))
                    .map_or(byte_col, |prefix| prefix.chars().count());
                if visual_col > current_col {
                    return Some(visual_col);
                }
            }
            _ => {}
        }
    }
    None
}
