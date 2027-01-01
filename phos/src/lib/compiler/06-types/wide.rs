//! Resolve exact decimal literals after names and function signatures are known.
//! The width comes from a declaration or an operand, never from a shift count.
use super::*;

pub(super) fn literal(
    expr: &mut Expr,
    kind: WideIntKind,
    file: &str,
    constant: Option<(u128, bool)>,
) -> Result<bool, PhosError> {
    let span = expr.span();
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
            let Expr::WideInt(WideLiteral::Decimal(text), _) = magnitude else {
                return Ok(false);
            };
            (text.clone(), negative)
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
