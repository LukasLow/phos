//! Evaluate only checked, same-width floating-point constants. A dynamic
//! operand or overflowing intermediate leaves the runtime checks in place.
use crate::{
    ast::{BinaryOp, Expr, UnaryOp, WideLiteral},
    binary_arithmetic::Operation,
    binary_format::Format,
};

pub(super) fn evaluate<'a>(
    expr: &Expr,
    lookup: &impl Fn(&Expr) -> Option<&'a WideLiteral>,
) -> Option<WideLiteral> {
    match expr {
        Expr::WideNumber(..) | Expr::Ident(..) | Expr::ModuleAccess { .. } => {
            let value = match expr {
                Expr::WideNumber(value, _) => value,
                _ => lookup(expr)?,
            };
            let WideLiteral::Checked { kind, .. } = value else {
                return None;
            };
            kind.float_words()?;
            Some(value.clone())
        }
        Expr::Unary {
            op: UnaryOp::Neg,
            expr,
            ..
        } => {
            let mut value = evaluate(expr, lookup)?;
            if let WideLiteral::Checked {
                negative,
                magnitude,
                ..
            } = &mut value
            {
                *negative = !*negative && magnitude.iter().any(|&w| w != 0);
            }
            Some(value)
        }
        Expr::Binary {
            op, left, right, ..
        } => {
            let op = match op {
                BinaryOp::Add => Operation::Add,
                BinaryOp::Sub => Operation::Sub,
                BinaryOp::Mul => Operation::Mul,
                BinaryOp::Div => Operation::Div,
                _ => return None,
            };
            let WideLiteral::Checked {
                kind,
                negative: ln,
                magnitude: left,
            } = evaluate(left, lookup)?
            else {
                return None;
            };
            let WideLiteral::Checked {
                kind: other,
                negative: rn,
                magnitude: right,
            } = evaluate(right, lookup)?
            else {
                return None;
            };
            if kind != other {
                return None;
            }
            let (negative, magnitude) =
                Format::new(kind.float_words()?).calculate(op, (ln, &left), (rn, &right))?;
            Some(WideLiteral::Checked {
                kind,
                negative,
                magnitude: magnitude.into(),
            })
        }
        _ => None,
    }
}
