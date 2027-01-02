//! Resolve exact decimal literals after names and function signatures are known.
//! The width comes from a declaration or an operand, never from a shift count.
use super::*;

// A quotient of integer literals can be stored in a Rust const without
// a runtime division. Keep the sign on the numerator, including for -1/-3.
fn integer_words(expr: &Expr) -> Option<(bool, Box<[u64]>)> {
    let (value, negative) = match expr {
        Expr::Unary {
            op: UnaryOp::Neg,
            expr,
            ..
        } => (expr.as_ref(), true),
        other => (other, false),
    };
    let digits = match value {
        Expr::Int(n, _) => n.to_string(),
        Expr::WideNumber(WideLiteral::Decimal(text), _) => text.clone(),
        _ => return None,
    };
    match WideNumberKind::BigInt.literal(&digits, negative)? {
        WideLiteral::Checked {
            negative,
            magnitude,
            ..
        } => Some((negative, magnitude)),
        _ => None,
    }
}

pub(super) fn literal(
    expr: &mut Expr,
    kind: WideNumberKind,
    file: &str,
    constant: Option<UntypedNumber>,
) -> Result<bool, PhosError> {
    let span = expr.span();
    if kind == WideNumberKind::Rational
        && let Expr::Binary {
            op: BinaryOp::Div,
            left,
            right,
            ..
        } = expr
        && let Some((ln, numerator)) = integer_words(left)
        && let Some((rn, denominator)) = integer_words(right)
    {
        if denominator.is_empty() {
            return Err(PhosError::new(
                file,
                right.span(),
                "Division durch 0 ist nicht erlaubt.",
            ));
        }
        *expr = Expr::WideNumber(
            WideLiteral::Fraction {
                negative: (ln ^ rn) && !numerator.is_empty(),
                numerator,
                denominator,
            },
            span,
        );
        return Ok(true);
    }
    let (digits, negative) = match constant.or_else(|| expr.number_literal()) {
        Some(UntypedNumber::Integer(value, negative)) => (value.to_string(), negative),
        Some(UntypedNumber::Decimal(digits, negative)) if kind.fractional() => (digits, negative),
        _ => {
            let (magnitude, negative) = match &*expr {
                Expr::Unary {
                    op: UnaryOp::Neg,
                    expr,
                    ..
                } => (&**expr, true),
                other => (other, false),
            };
            let Expr::WideNumber(WideLiteral::Decimal(text), _) = magnitude else {
                return Ok(false);
            };
            (text.clone(), negative)
        }
    };
    let literal = kind.literal(&digits, negative).ok_or_else(|| {
        PhosError::new(
            file,
            span,
            if kind.float_words().is_some() {
                format!("Gleitkommaüberlauf für {}.", kind.name())
            } else {
                format!("Ganzzahl außerhalb des {}-Bereichs.", kind.name())
            },
        )
    })?;
    *expr = Expr::WideNumber(literal, span);
    Ok(true)
}

pub(super) fn same_width(op: BinaryOp) -> bool {
    matches!(
        op,
        BinaryOp::Add
            | BinaryOp::Sub
            | BinaryOp::Mul
            | BinaryOp::FloorDiv
            | BinaryOp::Rem
            | BinaryOp::BitAnd
            | BinaryOp::BitOr
            | BinaryOp::BitXor
    )
}

impl BodyChecker<'_> {
    fn imported_constant<'b, 'c>(&'b self, expr: &'c Expr) -> Option<(&'b ModuleTypeInfo, &'c str)>
    where
        'b: 'c,
    {
        let (module, member) = match expr {
            Expr::Ident(name, _)
                if !self.var_types.iter().any(|scope| scope.contains_key(name)) =>
            {
                let (module, member) = self.info.imported_symbols.get(name)?;
                (module, member)
            }
            Expr::ModuleAccess { module, member, .. } => (module, member),
            _ => return None,
        };
        Some((self.dep_infos.get(module)?, member))
    }

    fn local_constant(&self, expr: &Expr) -> Option<&LocalBinding> {
        let Expr::Ident(name, _) = expr else {
            return None;
        };
        self.var_types.iter().rev().find_map(|s| s.get(name))
    }

    pub(super) fn untyped_number(&self, expr: &Expr) -> Option<UntypedNumber> {
        if let Some(binding) = self.local_constant(expr) {
            return binding.untyped_number.clone();
        }
        let (info, member) = self.imported_constant(expr)?;
        info.untyped_numbers.get(member).cloned()
    }

    fn fractional_constant(&self, expr: &Expr) -> Option<&WideLiteral> {
        if let Some(binding) = self.local_constant(expr) {
            return binding.fractional.as_ref();
        }
        let (info, member) = self.imported_constant(expr)?;
        info.fractional_constants.get(member)
    }

    pub(super) fn fractional_value(&self, expr: &Expr) -> Option<WideLiteral> {
        let lookup = |term: &Expr| self.fractional_constant(term);
        constant_fraction::evaluate(expr, lookup)
            .or_else(|| constant_float::evaluate(expr, &lookup))
    }

    pub(super) fn check_zero_divisor(&self, expr: &Expr) -> Result<(), PhosError> {
        let mut value = expr;
        while let Expr::Unary {
            op: UnaryOp::Neg,
            expr: inner,
            ..
        } = value
        {
            value = inner;
        }
        let fractional_zero = match self.fractional_value(expr) {
            Some(WideLiteral::Fraction { numerator, .. }) => numerator.is_empty(),
            Some(WideLiteral::Checked { magnitude, .. }) => magnitude.iter().all(|&w| w == 0),
            _ => false,
        };
        if fractional_zero
            || self.local_constant(value).is_some_and(|b| b.known_zero)
            || self
                .imported_constant(value)
                .is_some_and(|(info, name)| info.zero_constants.contains(name))
        {
            return Err(PhosError::new(
                self.hl_file,
                expr.span(),
                "Division durch 0 ist nicht erlaubt.",
            ));
        }
        Ok(())
    }

    pub(super) fn wide_kind(&self, expr: &Expr) -> Option<WideNumberKind> {
        WideNumberKind::from_type(&self.infer_expr_type(expr)?)
    }

    pub(super) fn check_binary(
        &mut self,
        op: BinaryOp,
        left: &mut Expr,
        right: &mut Expr,
        expected: Option<&TypeExpr>,
        facts: &mut FactEnv,
    ) -> Result<(), PhosError> {
        let shift = matches!(op, BinaryOp::Shl | BinaryOp::Shr);
        let compare = matches!(
            op,
            BinaryOp::Eq | BinaryOp::Ne | BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge
        );
        if (same_width(op) || shift || compare || op == BinaryOp::Div)
            && let Some(kind) = expected
                .and_then(WideNumberKind::from_type)
                .filter(|k| k.fractional())
                .or_else(|| self.wide_kind(left).filter(|k| k.fractional()))
                .or_else(|| self.wide_kind(right).filter(|k| k.fractional()))
        {
            if !compare
                && !matches!(
                    op,
                    BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div
                )
            {
                return Err(PhosError::new(
                    self.hl_file,
                    left.span(),
                    format!("Dieser Operator ist für {} nicht definiert.", kind.name()),
                ));
            }
            let ty = kind.ty(left.span());
            self.check_expected(left, Some(&ty), facts)?;
            self.check_expected(right, Some(&ty), facts)?;
            if op == BinaryOp::Div {
                self.check_zero_divisor(right)?;
            }
            return Ok(());
        }
        if matches!(op, BinaryOp::Div | BinaryOp::FloorDiv | BinaryOp::Rem) {
            self.check_zero_divisor(right)?;
        }
        if !same_width(op) && !shift && !compare {
            self.check_expr(left, facts)?;
            self.check_expr(right, facts)?;
            if op == BinaryOp::Div
                && (self.wide_kind(left).is_some() || self.wide_kind(right).is_some())
            {
                return Err(PhosError::new(
                    self.hl_file,
                    left.span(),
                    "Breite Ganzzahlen verwenden // für Ganzzahldivision.",
                ));
            }
            return Ok(());
        }
        let hint = if compare {
            None
        } else {
            expected.and_then(WideNumberKind::from_type)
        };
        let hint = hint.or_else(|| if shift { None } else { self.wide_kind(right) });
        self.check_expected(left, hint.map(|k| k.ty(left.span())).as_ref(), facts)?;
        let kind = self.wide_kind(left).or(hint);
        if shift {
            if self.wide_kind(right).is_some() {
                return Err(PhosError::new(
                    self.hl_file,
                    right.span(),
                    "Shift-Abstand muss eine native Ganzzahl sein.",
                ));
            }
            if let Some(kind) = kind {
                let literal = matches!(right, Expr::Int(..) | Expr::WideNumber(..))
                    || matches!(right, Expr::Unary { op: UnaryOp::Neg, expr, .. }
                        if matches!(**expr, Expr::Int(..) | Expr::WideNumber(..)));
                if literal
                    && !right
                        .wide_shift_literal_distance()
                        .is_some_and(|count| kind.accepts_shift(count))
                {
                    return Err(PhosError::new(
                        self.hl_file,
                        right.span(),
                        format!("Ungültiger Shift-Abstand für {}.", kind.name()),
                    ));
                }
                if !literal
                    && let Some(TypeExpr::Named { path, .. }) = self.infer_expr_type(right)
                    && let [name] = path.as_slice()
                    && !crate::data_types_check::number(name).is_some_and(|n| !n.starts_with('f'))
                {
                    return Err(PhosError::new(
                        self.hl_file,
                        right.span(),
                        "Shift-Abstand muss eine native Ganzzahl sein.",
                    ));
                }
            }
            self.check_expr(right, facts)?;
            // Native literal validation must not override the resolved wide width.
            if kind.is_none() {
                self.check_shift_distance(left, right, None)?;
            }
            return Ok(());
        }
        self.check_expected(right, kind.map(|k| k.ty(right.span())).as_ref(), facts)
    }
}
