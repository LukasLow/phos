use super::*;

#[derive(Debug, Clone)]
pub struct CallArg {
    pub name: Option<String>,
    pub value: Expr,
    pub span: Span,
}

/// Compiler-owned wide value kinds, distinct from primitive Copy types.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WideIntKind {
    I256,
    U256,
}
impl WideIntKind {
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "I256" => Some(Self::I256),
            "U256" => Some(Self::U256),
            _ => None,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::I256 => "I256",
            Self::U256 => "U256",
        }
    }
    pub fn ty(self, span: Span) -> TypeExpr {
        TypeExpr::Named {
            path: vec![self.name().into()],
            args: vec![],
            span,
        }
    }
    pub fn literal(self, digits: &str, negative: bool) -> Option<String> {
        if digits.is_empty()
            || !digits.bytes().all(|b| b.is_ascii_digit())
            || (negative && self == Self::U256)
        {
            return None;
        }
        let digits = digits.trim_start_matches('0');
        let digits = if digits.is_empty() { "0" } else { digits };
        let limit = match (self, negative) {
            (Self::I256, false) => {
                "57896044618658097711785492504343953926634992332820282019728792003956564819967"
            }
            (Self::I256, true) => {
                "57896044618658097711785492504343953926634992332820282019728792003956564819968"
            }
            (Self::U256, _) => {
                "115792089237316195423570985008687907853269984665640564039457584007913129639935"
            }
        };
        if digits.len() > limit.len() || (digits.len() == limit.len() && digits > limit) {
            return None;
        }
        Some(if negative && digits != "0" {
            format!("-{digits}")
        } else {
            digits.to_owned()
        })
    }
}

#[derive(Debug, Clone)]
pub enum Expr {
    Object {
        head: Box<Expr>,
        body: Vec<Stmt>,
        span: Span,
    },
    Embed(crate::embed::Asset, Span),
    Quantity {
        number: String,
        unit: Option<String>,
        scale: String,
        span: Span,
    },
    // Checked unit operations, introduced only after fingerprinting.
    UnitNumber(String, Span),
    UnitWrap(String, Box<Expr>, Span),
    UnitRaw(Box<Expr>, Span),
    Convert(Box<Expr>, u128, u128, Span),

    Int(u128, Span),
    WideInt(WideIntKind, String, Span),
    Float(f64, Span),
    Str(String, Span),
    Bool(bool, Span),
    Ident(String, Span),
    Map(Vec<(Expr, Expr)>, Span),
    Format(Vec<Expr>, Span),
    Cast(Box<Expr>, String),
    List(Vec<Expr>, Span),
    ModuleAccess {
        module: String,
        member: String,
        span: Span,
    },
    Field {
        /// Set only when the type checker qualifies a prefix-free enum variant.
        /// Its receiver is a type even if a local value has the same spelling.
        inferred_variant: bool,
        object: Box<Expr>,
        field: String,
        span: Span,
    },
    Call {
        callee: Box<Expr>,
        args: Vec<CallArg>,
        span: Span,
    },
    Index {
        object: Box<Expr>,
        index: Box<Expr>,
        span: Span,
    },
    Range {
        start: Box<Expr>,
        end: Box<Expr>,
        inclusive: bool,
        span: Span,
    },
    Unary {
        op: UnaryOp,
        expr: Box<Expr>,
        span: Span,
    },
    Binary {
        op: BinaryOp,
        left: Box<Expr>,
        right: Box<Expr>,
        span: Span,
    },
    OrElse {
        expr: Box<Expr>,
        fallback: Box<Expr>,
        span: Span,
    },
    OrMatch {
        expr: Box<Expr>,
        err_name: String,
        arms: Vec<MatchArm>,
        span: Span,
    },
    Try {
        expr: Box<Expr>,
        span: Span,
    },
    Attach {
        expr: Box<Expr>,
        kind: AttachKind,
        span: Span,
    },
    Match {
        scrutinee: Option<Box<Expr>>,
        arms: Vec<MatchArm>,
        span: Span,
    },
    If {
        branches: Vec<(Expr, Vec<Stmt>)>,
        else_body: Vec<Stmt>,
        span: Span,
    },
    /// Handshake block `c(inputs) -> typ { ... }` or `rs(inputs) -> typ { ... }`
    ForeignBlock {
        lang: ForeignLang,
        inputs: Vec<Expr>,
        ret: Option<TypeExpr>,
        code: String,
        start_line: usize,
        span: Span,
    },
}

/// A module selection written with a dot. Keep the original source
/// range so diagnostics and lint corrections agree.
pub(crate) struct ModuleDot {
    pub span: Span,
    pub module: String,
    pub member: String,
}

impl ModuleDot {
    pub fn error(&self, file: &str) -> crate::span::PhosError {
        crate::span::PhosError::new(
            file,
            self.span,
            format!(
                "Modulzugriff auf `{}` erfordert einen Doppelpunkt.",
                self.module
            ),
        )
        .with_hint(format!(
            "Verwende `{}:{}`. Der Punkt bleibt für Felder, Methoden und Typmitglieder.",
            self.module, self.member
        ))
    }
}

impl Expr {
    /// Only a colon can select a member of an imported module.
    pub(crate) fn module_member(&self) -> Option<(&str, &str)> {
        match self {
            Self::ModuleAccess { module, member, .. } => Some((module, member)),
            _ => None,
        }
    }

    pub(crate) fn is_slice_range(&self) -> bool {
        matches!(self, Self::Index { index, .. } if matches!(index.as_ref(), Self::Range { .. }))
    }

    pub fn span(&self) -> Span {
        match self {
            Expr::Cast(e, _) => e.span(),
            Expr::Object { span: s, .. }
            | Expr::Embed(_, s)
            | Expr::Quantity { span: s, .. }
            | Expr::UnitNumber(_, s)
            | Expr::UnitWrap(_, _, s)
            | Expr::UnitRaw(_, s)
            | Expr::Convert(_, _, _, s)
            | Expr::Map(_, s)
            | Expr::Format(_, s)
            | Expr::Int(_, s)
            | Expr::WideInt(_, _, s)
            | Expr::Float(_, s)
            | Expr::Str(_, s)
            | Expr::Bool(_, s)
            | Expr::Ident(_, s)
            | Expr::List(_, s)
            | Expr::ModuleAccess { span: s, .. }
            | Expr::Field { span: s, .. }
            | Expr::Call { span: s, .. }
            | Expr::Index { span: s, .. }
            | Expr::Range { span: s, .. }
            | Expr::Unary { span: s, .. }
            | Expr::Binary { span: s, .. }
            | Expr::OrElse { span: s, .. }
            | Expr::OrMatch { span: s, .. }
            | Expr::Try { span: s, .. }
            | Expr::Attach { span: s, .. }
            | Expr::Match { span: s, .. }
            | Expr::If { span: s, .. }
            | Expr::ForeignBlock { span: s, .. } => *s,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnaryOp {
    Neg,
    Not,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinaryOp {
    Add,
    Sub,
    Mul,
    Div,
    FloorDiv,
    BitAnd,
    BitOr,
    BitXor,
    Shl,
    Shr,
    Rem,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    In,
    NotIn,
    And,
    Or,
}
