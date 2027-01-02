use crate::span::Span;

#[derive(Debug, Clone, PartialEq)]
pub enum TokenKind {
    Newline,
    Indent,
    Dedent,
    Eof,

    /// Brace-balanced raw code captured for `c(...) -> typ { ... }` / `rs(...) -> typ { ... }`
    RawForeignBlock {
        code: String,
        start_line: usize,
    },

    Embed(crate::embed::Asset),
    Ident(String),
    Int(u128),
    WideDecimal(String),
    Float(String),
    Str(String),

    // Keywords
    Import,
    Include,
    From,
    As,
    Extern,
    Fn,
    Type,
    Contract,
    Struct,
    Enum,
    Return,
    Fail,
    Comptime,
    If,
    ElseIf,
    Break,
    Continue,
    FloorDiv,

    BitAnd,
    BitOr,
    BitXor,
    Shl,
    Shr,
    LBrace,
    RBrace,
    /// Decoded value and byte indices of escapes shortened by one byte.
    Format(String, Vec<usize>),
    Else,
    For,
    In,
    While,
    Match,
    Start,
    Wait,
    True,
    False,
    And,
    Or,
    Not,
    SelfKw,

    // Operators & delimiters
    ColonEq,  // :=
    Eq,       // =
    PlusEq,   // +=
    MinusEq,  // -=
    StarEq,   // *=
    SlashEq,  // /=
    Arrow,    // ->
    DotDot,   // ..
    DotDotEq, // ..=
    PipePipe, // ||
    EqEq,     // ==
    NotEq,    // !=
    LtEq,     // <=
    GtEq,     // >=
    Lt,       // <
    Gt,       // >
    Plus,     // +
    Minus,    // -
    Star,     // *
    Slash,    // /

    Percent,  // %
    Bang,     // !
    Question, // ?
    Colon,    // :
    Comma,    // ,
    Dot,      // .
    LParen,   // (
    RParen,   // )
    LBracket, // [
    RBracket, // ]
}

#[derive(Debug, Clone)]
pub struct Token {
    pub kind: TokenKind,
    pub span: Span,
}
