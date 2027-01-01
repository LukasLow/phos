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
    constant: Option<(u128, bool)>,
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
    let (digits, negative) =
        if let Some((value, negative)) = constant.or_else(|| expr.integer_literal()) {
            (value.to_string(), negative)
        } else {
            let (magnitude, negative) = match &*expr {
                Expr::Unary {
                    op: UnaryOp::Neg,
                    expr,
                    ..
                } => (&**expr, true),
                other => (other, false),
            };
            match magnitude {
                Expr::WideNumber(WideLiteral::Decimal(text), _) => (text.clone(), negative),
                Expr::Float(value, _) if kind == WideNumberKind::Rational => {
                    (value.digits.clone(), negative)
                }
                _ => return Ok(false),
            }
        };
    let literal = kind.literal(&digits, negative).ok_or_else(|| {
        PhosError::new(
            file,
            span,
            format!("Ganzzahl außerhalb des {}-Bereichs.", kind.name()),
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
    fn imported_constant<'b>(&'b self, expr: &'b Expr) -> Option<(&'b ModuleTypeInfo, &'b str)> {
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

    pub(super) fn untyped_integer(&self, expr: &Expr) -> Option<(u128, bool)> {
        if let Expr::Ident(name, _) = expr
            && let Some(binding) = self.var_types.iter().rev().find_map(|s| s.get(name))
        {
            return binding.untyped_integer;
        }
        let (info, member) = self.imported_constant(expr)?;
        info.untyped_integers.get(member).copied()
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
        if matches!(op, BinaryOp::Div | BinaryOp::FloorDiv | BinaryOp::Rem)
            && self
                .imported_constant(right)
                .is_some_and(|(info, name)| info.zero_constants.contains(name))
        {
            return Err(PhosError::new(
                self.hl_file,
                right.span(),
                "Division durch 0 ist nicht erlaubt.",
            ));
        }
        let shift = matches!(op, BinaryOp::Shl | BinaryOp::Shr);
        let compare = matches!(
            op,
            BinaryOp::Eq | BinaryOp::Ne | BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge
        );
        if (same_width(op) || shift || compare || op == BinaryOp::Div)
            && (expected.and_then(WideNumberKind::from_type) == Some(WideNumberKind::Rational)
                || self.wide_kind(left) == Some(WideNumberKind::Rational)
                || self.wide_kind(right) == Some(WideNumberKind::Rational))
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
                    "Dieser Operator ist für Rational nicht definiert.",
                ));
            }
            let ty = WideNumberKind::Rational.ty(left.span());
            self.check_expected(left, Some(&ty), facts)?;
            return self.check_expected(right, Some(&ty), facts);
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
            return self.check_expr(right, facts);
        }
        self.check_expected(right, kind.map(|k| k.ty(right.span())).as_ref(), facts)
    }
}
