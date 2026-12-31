use super::*;

#[derive(Debug, Clone)]
pub struct CallArg {
    pub name: Option<String>,
    pub value: Expr,
    pub span: Span,
}

/// Compiler-owned fixed wide value kinds, distinct from primitive Copy types.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WideIntKind {
    I256,
    U256,
    I512,
    U512,
    I1024,
    U1024,
    I2048,
    U2048,
    I4096,
    U4096,
}
impl WideIntKind {
    // ceil(log10(2^4096)); lexer retains exact decimal text up to this limit.
    pub(crate) const MAX_DECIMAL_DIGITS: usize = 1234;

    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "I256" => Some(Self::I256),
            "U256" => Some(Self::U256),
            "I512" => Some(Self::I512),
            "U512" => Some(Self::U512),
            "I1024" => Some(Self::I1024),
            "U1024" => Some(Self::U1024),
            "I2048" => Some(Self::I2048),
            "U2048" => Some(Self::U2048),
            "I4096" => Some(Self::I4096),
            "U4096" => Some(Self::U4096),
            _ => None,
        }
    }

    // Only the unqualified annotation context reserves these spellings.
    pub(crate) fn is_lowercase_name(name: &str) -> bool {
        matches!(
            name,
            "i256"
                | "u256"
                | "i512"
                | "u512"
                | "i1024"
                | "u1024"
                | "i2048"
                | "u2048"
                | "i4096"
                | "u4096"
        )
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::I256 => "I256",
            Self::U256 => "U256",
            Self::I512 => "I512",
            Self::U512 => "U512",
            Self::I1024 => "I1024",
            Self::U1024 => "U1024",
            Self::I2048 => "I2048",
            Self::U2048 => "U2048",
            Self::I4096 => "I4096",
            Self::U4096 => "U4096",
        }
    }

    fn limbs(self) -> usize {
        match self {
            Self::I256 | Self::U256 => 4,
            Self::I512 | Self::U512 => 8,
            Self::I1024 | Self::U1024 => 16,
            Self::I2048 | Self::U2048 => 32,
            Self::I4096 | Self::U4096 => 64,
        }
    }

    pub(crate) fn width(self) -> u128 {
        (self.limbs() * 64) as u128
    }

    pub(crate) fn signed(self) -> bool {
        matches!(
            self,
            Self::I256 | Self::I512 | Self::I1024 | Self::I2048 | Self::I4096
        )
    }

    pub(crate) fn from_type(ty: &TypeExpr) -> Option<Self> {
        let TypeExpr::Named { path, args, .. } = ty else {
            return None;
        };
        let [name] = path.as_slice() else { return None };
        if !args.is_empty() {
            return None;
        }
        Self::from_name(name)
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
            || (negative && !self.signed())
        {
            return None;
        }
        let digits = digits.trim_start_matches('0');
        let digits = if digits.is_empty() { "0" } else { digits };
        if digits.len() > Self::MAX_DECIMAL_DIGITS {
            return None;
        }
        // Accumulate in exactly the selected number of little-endian limbs.
        // A carry beyond the last limb rejects the unsigned-width overflow;
        // signed magnitude additionally permits exactly 2^(bits-1) only when
        // negative. No primitive truncation or floating-point approximation.
        let mut storage = [0_u64; 64];
        let limbs = &mut storage[..self.limbs()];
        for digit in digits.bytes() {
            let mut carry = u128::from(digit - b'0');
            for limb in &mut *limbs {
                let next = u128::from(*limb) * 10 + carry;
                *limb = next as u64;
                carry = next >> 64;
            }
            if carry != 0 {
                return None;
            }
        }
        if self.signed() {
            let (&high, rest) = limbs.split_last()?;
            let sign_bit = 1_u64 << 63;
            if high >= sign_bit
                && !(negative && high == sign_bit && rest.iter().all(|&limb| limb == 0))
            {
                return None;
            }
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
    /// A narrow source shape for comparisons of two direct local names.
    /// The caller must independently prove their types and context.
    pub(crate) fn direct_comparison(&self) -> Option<(BinaryOp, &str, &str)> {
        let Self::Binary {
            op, left, right, ..
        } = self
        else {
            return None;
        };
        if !matches!(
            op,
            BinaryOp::Eq | BinaryOp::Ne | BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge
        ) {
            return None;
        }
        let (Self::Ident(left, _), Self::Ident(right, _)) = (left.as_ref(), right.as_ref()) else {
            return None;
        };
        Some((*op, left, right))
    }

    /// Direct identifier arithmetic; callers prove exact kinds and context.
    pub(crate) fn direct_wide_binary(&self) -> Option<(BinaryOp, &str, &str)> {
        let Self::Binary {
            op, left, right, ..
        } = self
        else {
            return None;
        };
        if !matches!(
            op,
            BinaryOp::Add
                | BinaryOp::Sub
                | BinaryOp::Mul
                | BinaryOp::FloorDiv
                | BinaryOp::Rem
                | BinaryOp::BitAnd
                | BinaryOp::BitOr
                | BinaryOp::BitXor
        ) {
            return None;
        }
        let (Self::Ident(left, _), Self::Ident(right, _)) = (left.as_ref(), right.as_ref()) else {
            return None;
        };
        Some((*op, left, right))
    }

    pub(crate) fn direct_integer_literal(&self) -> bool {
        matches!(self, Self::Int(..))
            || matches!(self, Self::Unary { op: UnaryOp::Neg, expr, .. } if matches!(expr.as_ref(), Self::Int(..)))
    }

    /// Local count initialization shape only. The caller supplies prior
    /// exact native-kind evidence; ordinary scalar checking still owns bounds.
    pub(crate) fn wide_shift_count_initializer(&self, proven: &impl Fn(&str) -> bool) -> bool {
        if self.direct_integer_literal() {
            return true;
        }
        match self {
            Self::Ident(name, _) => proven(name),
            Self::Binary {
                op: BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul,
                left,
                right,
                ..
            } => {
                left.wide_shift_count_initializer(proven)
                    && right.wide_shift_count_initializer(proven)
            }
            _ => false,
        }
    }

    pub(crate) fn wide_shift_literal_distance(&self) -> Option<u128> {
        match self {
            Self::Int(value, _) => Some(*value),
            Self::Unary {
                op: UnaryOp::Neg,
                expr,
                ..
            } if matches!(expr.as_ref(), Self::Int(0, _)) => Some(0),
            _ => None,
        }
    }

    /// The left has a wide kind; the count is a separate native integer.
    pub(crate) fn direct_wide_shift(&self) -> Option<(BinaryOp, &str, &Expr)> {
        let Self::Binary {
            op, left, right, ..
        } = self
        else {
            return None;
        };
        let Self::Ident(left, _) = left.as_ref() else {
            return None;
        };
        if !matches!(op, BinaryOp::Shl | BinaryOp::Shr)
            || !(matches!(right.as_ref(), Self::Ident(..)) || right.direct_integer_literal())
        {
            return None;
        }
        Some((*op, left, right))
    }

    /// Direct signed negation candidate (no literals or nested expressions).
    pub(crate) fn direct_negated_identifier(&self) -> Option<&str> {
        let Self::Unary {
            op: UnaryOp::Neg,
            expr,
            ..
        } = self
        else {
            return None;
        };
        let Self::Ident(name, _) = expr.as_ref() else {
            return None;
        };
        Some(name)
    }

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
