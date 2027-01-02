use super::*;

#[derive(Debug, Clone)]
pub struct CallArg {
    pub name: Option<String>,
    pub value: Expr,
    pub span: Span,
}

/// Compiler-owned wide value kinds, distinct from primitive Copy types.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WideNumberKind {
    BigInt,
    Rational,
    F128,
    F256,
    F512,
    F1024,
    F2048,
    F4096,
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
impl WideNumberKind {
    // ceil(log10(2^4096)); only fixed-width integers use this limit.
    pub(crate) const MAX_DECIMAL_DIGITS: usize = 1234;

    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "F128" => Some(Self::F128),
            "F256" => Some(Self::F256),
            "F512" => Some(Self::F512),
            "F1024" => Some(Self::F1024),
            "F2048" => Some(Self::F2048),
            "F4096" => Some(Self::F4096),
            "Rational" => Some(Self::Rational),
            "BigInt" => Some(Self::BigInt),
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

    pub fn name(self) -> &'static str {
        match self {
            Self::F128 => "F128",
            Self::F256 => "F256",
            Self::F512 => "F512",
            Self::F1024 => "F1024",
            Self::F2048 => "F2048",
            Self::F4096 => "F4096",
            Self::Rational => "Rational",
            Self::BigInt => "BigInt",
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

    pub(crate) fn float_words(self) -> Option<usize> {
        match self {
            Self::F128 => Some(2),
            Self::F256 => Some(4),
            Self::F512 => Some(8),
            Self::F1024 => Some(16),
            Self::F2048 => Some(32),
            Self::F4096 => Some(64),
            _ => None,
        }
    }

    pub(crate) fn fractional(self) -> bool {
        self == Self::Rational || self.float_words().is_some()
    }

    fn fixed_limbs(self) -> Option<usize> {
        Some(match self {
            Self::F128
            | Self::F256
            | Self::F512
            | Self::F1024
            | Self::F2048
            | Self::F4096
            | Self::BigInt
            | Self::Rational => return None,
            Self::I256 | Self::U256 => 4,
            Self::I512 | Self::U512 => 8,
            Self::I1024 | Self::U1024 => 16,
            Self::I2048 | Self::U2048 => 32,
            Self::I4096 | Self::U4096 => 64,
        })
    }

    pub(crate) fn accepts_shift(self, distance: u128) -> bool {
        self.fixed_limbs().map_or_else(
            || usize::try_from(distance).is_ok(),
            |n| distance < (n * 64) as u128,
        )
    }

    pub(crate) fn signed(self) -> bool {
        self.fractional()
            || matches!(
                self,
                Self::BigInt | Self::I256 | Self::I512 | Self::I1024 | Self::I2048 | Self::I4096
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

    pub(crate) fn literal(self, digits: &str, negative: bool) -> Option<WideLiteral> {
        if self.fractional() {
            let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
            let fraction = fraction.trim_end_matches('0');
            let numerator = format!("{whole}{fraction}");
            let divisor = format!("1{}", "0".repeat(fraction.len()));
            let words = |text: &str| match Self::BigInt.literal(text, false)? {
                WideLiteral::Checked { magnitude, .. } => Some(magnitude),
                _ => None,
            };
            let numerator = words(&numerator)?;
            let denominator = words(&divisor)?;
            if let Some(size) = self.float_words() {
                let magnitude =
                    crate::binary_format::Format::new(size).pack(&numerator, &denominator, 0)?;
                return Some(WideLiteral::Checked {
                    kind: self,
                    negative: negative && magnitude.iter().any(|&w| w != 0),
                    magnitude: magnitude.into(),
                });
            }
            return Some(WideLiteral::Fraction {
                negative: negative && !numerator.is_empty(),
                numerator,
                denominator,
            });
        }
        if digits.is_empty()
            || !digits.bytes().all(|b| b.is_ascii_digit())
            || (negative && !self.signed())
        {
            return None;
        }
        let digits = digits.trim_start_matches('0');
        let digits = if digits.is_empty() { "0" } else { digits };
        let fixed = self.fixed_limbs();
        if fixed.is_some() && digits.len() > Self::MAX_DECIMAL_DIGITS {
            return None;
        }
        // Build little-endian words, growing only when a digit generates a carry.
        let mut limbs = Vec::<u64>::new();
        for digit in digits.bytes() {
            let mut carry = u128::from(digit - b'0');
            for limb in &mut limbs {
                let next = u128::from(*limb) * 10 + carry;
                *limb = next as u64;
                carry = next >> 64;
            }
            if carry != 0 {
                if fixed == Some(limbs.len()) {
                    return None;
                }
                limbs.push(carry as u64);
            }
        }
        if let Some(size) = fixed {
            limbs.resize(size, 0);
        }
        if fixed.is_some() && self.signed() {
            let (&high, rest) = limbs.split_last()?;
            let sign_bit = 1_u64 << 63;
            if high >= sign_bit
                && !(negative && high == sign_bit && rest.iter().all(|&limb| limb == 0))
            {
                return None;
            }
        }
        Some(WideLiteral::Checked {
            kind: self,
            negative: negative && digits != "0",
            magnitude: limbs.into(),
        })
    }
}

/// Keep exact source digits until a width is known. Codegen receives the
/// final little-endian words, so loops never parse decimal strings at runtime.
#[derive(Debug, Clone)]
pub enum WideLiteral {
    Decimal(String),
    Fraction {
        negative: bool,
        numerator: Box<[u64]>,
        denominator: Box<[u64]>,
    },
    Checked {
        kind: WideNumberKind,
        negative: bool,
        magnitude: Box<[u64]>,
    },
}

impl WideLiteral {
    pub(crate) fn ty(&self, span: Span) -> Option<TypeExpr> {
        match self {
            Self::Decimal(_) => None,
            Self::Fraction { .. } => Some(WideNumberKind::Rational.ty(span)),
            Self::Checked { kind, .. } => Some(kind.ty(span)),
        }
    }
}

// Retain the original decimal for contextual Rational conversion and cache keys.
#[derive(Debug, Clone)]
pub struct FloatLiteral {
    pub native: f64,
    pub digits: String,
}

impl std::fmt::Display for FloatLiteral {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.native.fmt(f)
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
    /// Decimal text above U128 is kept exact until its context selects a width.
    WideNumber(WideLiteral, Span),
    Float(FloatLiteral, Span),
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
        err_name: Option<String>,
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

/// Preserve the source of a fixed, unannotated number for contextual typing.
#[derive(Debug, Clone)]
pub enum UntypedNumber {
    Integer(u128, bool),
    Decimal(String, bool),
}

impl Expr {
    pub(crate) fn number_literal(&self) -> Option<UntypedNumber> {
        let (value, negative) = match self {
            Self::Unary {
                op: UnaryOp::Neg,
                expr,
                ..
            } => (expr.as_ref(), true),
            value => (value, false),
        };
        match value {
            Self::Int(n, _) => Some(UntypedNumber::Integer(*n, negative)),
            Self::Float(n, _) => Some(UntypedNumber::Decimal(n.digits.clone(), negative)),
            _ => None,
        }
    }

    /// The iteration mode changes ownership, not the element types.
    pub(crate) fn iteration_types(
        &self,
        iterable: Option<TypeExpr>,
        pair: bool,
    ) -> (Option<TypeExpr>, Option<TypeExpr>) {
        let index = || {
            Some(TypeExpr::Named {
                path: vec!["Int".into()],
                args: vec![],
                span: self.span(),
            })
        };
        if matches!(self, Self::Range { .. }) {
            return (index(), None);
        }
        if let Some(TypeExpr::Named { path, args, .. }) = iterable
            && let [name] = path.as_slice()
        {
            let mut types = args.into_iter();
            match name.as_str() {
                "Map" | "map" => return (types.next(), types.next()),
                "List" | "list" | "Slice" => {
                    return if pair {
                        (index(), types.next())
                    } else {
                        (types.next(), None)
                    };
                }
                _ => {}
            }
        }
        (if pair { index() } else { None }, None)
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
            | Expr::WideNumber(_, s)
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
