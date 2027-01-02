use super::*;

#[derive(Debug, Clone)]
pub enum Stmt {
    With {
        name: String,
        body: Vec<Stmt>,
        span: Span,
    },
    ComptimeIf {
        branches: Vec<(Expr, Vec<Stmt>)>,
        else_body: Option<Vec<Stmt>>,
        span: Span,
    },
    /// Local `extern "./checksum.c"` / `extern "math.h"` / `extern "m"!dynamic` (ONLY inside `def!c` / `def!rs`)
    Extern {
        path: String,
        dynamic: bool,
        span: Span,
    },
    Bind {
        name: String,
        name_span: Span,
        ty: Option<TypeExpr>,
        value: Expr,
        span: Span,
    },
    Assign {
        target: Expr,
        ty: Option<TypeExpr>,
        value: Expr,
        span: Span,
    },
    CompoundAssign {
        target: Expr,
        op: CompoundOp,
        value: Expr,
        span: Span,
    },
    Return {
        /// The parser supplied the outer Ok/Err for a split exit.
        wrapped: bool,
        value: Option<Expr>,
        span: Span,
    },
    Break {
        span: Span,
    },
    Continue {
        span: Span,
    },
    If {
        branches: Vec<(Expr, Vec<Stmt>)>,
        else_body: Option<Vec<Stmt>>,
        span: Span,
    },
    While {
        cond: Expr,
        body: Vec<Stmt>,
        span: Span,
    },

    For {
        second: Option<String>,
        var: String,
        var_span: Span,
        iter: Expr,
        body: Vec<Stmt>,
        span: Span,
    },
    Match {
        scrutinee: Option<Expr>,
        arms: Vec<MatchArm>,
        span: Span,
    },
    Start {
        tasks: Vec<Stmt>,
        span: Span,
    },
    Wait {
        tasks: Vec<Stmt>,
        span: Span,
    },
    Drop {
        expr: Expr,
        span: Span,
    },
    Expr {
        expr: Expr,
        span: Span,
    },
}

#[derive(Debug, Clone)]
pub struct MatchArm {
    pub pattern: Pattern,
    pub body: MatchBody,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum MatchBody {
    Expr(Expr),
    Block(Vec<Stmt>),
}

#[derive(Debug, Clone)]
pub enum Pattern {
    Condition(Expr),
    Wildcard(Span),
    Ident(String, Span),
    Int(u128, Span),
    Str(String, Span),
    Variant {
        path: Vec<String>,
        /// The first two segments when separated by a dot. Only binding
        /// analysis knows whether the first segment names a module.
        dotted_prefix: Option<Span>,
        bindings: Vec<Pattern>,
        span: Span,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompoundOp {
    Add,
    Sub,
    Mul,
    Div,
}
