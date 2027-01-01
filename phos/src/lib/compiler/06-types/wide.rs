//! Resolve exact decimal literals after names and function signatures are known.
//! The width comes from a declaration or an operand, never from a shift count.
use super::*;

pub(super) fn literal(expr: &mut Expr, kind: WideIntKind, file: &str) -> Result<bool, PhosError> {
    let span = expr.span();
    let (magnitude, negative) = match &*expr {
        Expr::Unary {
            op: UnaryOp::Neg,
            expr,
            ..
        } => (&**expr, true),
        _ => (&*expr, false),
    };
    let digits = match magnitude {
        Expr::Int(value, _) => value.to_string(),
        Expr::WideInt(WideLiteral::Decimal(text), _) => text.clone(),
        _ => return Ok(false),
    };
    let literal = kind.literal(&digits, negative).ok_or_else(|| {
        PhosError::new(
            file,
            span,
            format!("Ganzzahl außerhalb des {}-Bereichs.", kind.name()),
        )
    })?;
    *expr = Expr::WideInt(literal, span);
    Ok(true)
}

impl BodyChecker<'_> {
    pub(super) fn wide_kind(&self, expr: &Expr) -> Option<WideIntKind> {
        WideIntKind::from_type(&self.infer_expr_type(expr)?)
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
        let same = matches!(
            op,
            BinaryOp::Add
                | BinaryOp::Sub
                | BinaryOp::Mul
                | BinaryOp::FloorDiv
                | BinaryOp::Rem
                | BinaryOp::BitAnd
                | BinaryOp::BitOr
                | BinaryOp::BitXor
        );
        let compare = matches!(
            op,
            BinaryOp::Eq | BinaryOp::Ne | BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge
        );
        if !same && !shift && !compare {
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
            expected.and_then(WideIntKind::from_type)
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
                let literal = matches!(right, Expr::Int(..) | Expr::WideInt(..))
                    || matches!(right, Expr::Unary { op: UnaryOp::Neg, expr, .. }
                        if matches!(**expr, Expr::Int(..) | Expr::WideInt(..)));
                if literal
                    && !right
                        .wide_shift_literal_distance()
                        .is_some_and(|count| count < kind.width())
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
