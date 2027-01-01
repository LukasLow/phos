//! Conservative evaluation of numeric literal expressions.
use crate::ast::{BinaryOp, Expr, UnaryOp, WideLiteral, WideNumberKind};

// Evaluate only literal trees. The caller supplies the numeric context, since
// the same expression can fit in one integer type and overflow in another.
macro_rules! evaluate_integer {
    ($name:ident, $ty:ty) => {
        fn $name(e: &Expr) -> Option<Result<$ty, ()>> {
            let value = match e {
                Expr::Int(n, _) => <$ty>::try_from(*n).ok(),
                Expr::WideNumber(
                    WideLiteral::Checked {
                        magnitude,
                        negative,
                        ..
                    },
                    _,
                ) => {
                    // Evaluate small constants only when the conversion is lossless.
                    if magnitude.iter().skip(2).any(|&word| word != 0) {
                        return None;
                    }
                    let value = u128::from(magnitude.first().copied().unwrap_or(0))
                        | (u128::from(magnitude.get(1).copied().unwrap_or(0)) << 64);
                    let value = i128::try_from(value).ok()?;
                    <$ty>::try_from(if *negative { -value } else { value }).ok()
                }
                Expr::Unary {
                    op: UnaryOp::Neg,
                    expr,
                    ..
                } => {
                    if let Expr::Int(n, _) = **expr
                        && n == (<$ty>::MIN as i128).unsigned_abs()
                    {
                        return Some(Ok(<$ty>::MIN));
                    }
                    $name(expr)?.ok()?.checked_neg()
                }
                Expr::Binary {
                    op, left, right, ..
                } => {
                    let l = $name(left)?.ok()?;
                    let r = $name(right)?.ok()?;
                    match op {
                        BinaryOp::Add => l.checked_add(r),
                        BinaryOp::Sub => l.checked_sub(r),
                        BinaryOp::Mul => l.checked_mul(r),
                        BinaryOp::FloorDiv => l.checked_div(r),
                        BinaryOp::Rem => l.checked_rem(r),
                        _ => return None,
                    }
                }
                _ => return None,
            };
            Some(value.ok_or(()))
        }
    };
}

evaluate_integer!(eval_i8, i8);
evaluate_integer!(eval_i16, i16);
evaluate_integer!(eval_i32, i32);
evaluate_integer!(eval_i64, i64);
evaluate_integer!(eval_i128, i128);
evaluate_integer!(eval_u8, u8);
evaluate_integer!(eval_u16, u16);
evaluate_integer!(eval_u32, u32);
evaluate_integer!(eval_u64, u64);
evaluate_integer!(eval_u128, u128);
evaluate_integer!(eval_usize, usize);

pub(super) fn integer_value(e: &Expr) -> Option<i128> {
    eval_i128(e)?.ok()
}

pub(super) fn integer_overflow(e: &Expr, ty: &str) -> bool {
    match ty {
        "i8" => eval_i8(e).is_some_and(|v| v.is_err()),
        "i16" => eval_i16(e).is_some_and(|v| v.is_err()),
        "i32" => eval_i32(e).is_some_and(|v| v.is_err()),
        "i64" => eval_i64(e).is_some_and(|v| v.is_err()),
        "i128" => eval_i128(e).is_some_and(|v| v.is_err()),
        "u8" => eval_u8(e).is_some_and(|v| v.is_err()),
        "u16" => eval_u16(e).is_some_and(|v| v.is_err()),
        "u32" => eval_u32(e).is_some_and(|v| v.is_err()),
        "u64" => eval_u64(e).is_some_and(|v| v.is_err()),
        "u128" => eval_u128(e).is_some_and(|v| v.is_err()),
        "usize" => eval_usize(e).is_some_and(|v| v.is_err()),
        _ => false,
    }
}

macro_rules! evaluate_float {
    ($name:ident, $ty:ty) => {
        fn $name(e: &Expr) -> Option<$ty> {
            Some(match e {
                Expr::Float(n, _) => n.native as $ty,
                Expr::Unary {
                    op: UnaryOp::Neg,
                    expr,
                    ..
                } => -$name(expr)?,
                Expr::Binary {
                    op, left, right, ..
                } => {
                    let l = $name(left)?;
                    let r = $name(right)?;
                    match op {
                        BinaryOp::Add => l + r,
                        BinaryOp::Sub => l - r,
                        BinaryOp::Mul => l * r,
                        _ => return None,
                    }
                }
                _ => return None,
            })
        }
    };
}

evaluate_float!(eval_f32, f32);
evaluate_float!(eval_f64, f64);

// Directly compare normalized words so cancellation is exact even beyond
// the range of i128 or the precision of f64.
fn wide_parts(e: &Expr) -> Option<(WideNumberKind, bool, &[u64], i64)> {
    match e {
        Expr::WideNumber(
            WideLiteral::Checked {
                kind,
                magnitude,
                negative,
            },
            _,
        ) => Some((*kind, *negative, magnitude, 0)),
        Expr::WideNumber(
            WideLiteral::BinaryFloat {
                negative,
                significand,
                exponent,
            },
            _,
        ) => Some((WideNumberKind::BigFloat, *negative, significand, *exponent)),
        _ => None,
    }
}

fn wide_terms_cancel(op: BinaryOp, left: &Expr, right: &Expr) -> bool {
    let (Some((lk, ln, l, le)), Some((rk, rn, r, re))) = (wide_parts(left), wide_parts(right))
    else {
        return false;
    };
    if lk != rk {
        return false;
    }
    match op {
        BinaryOp::Sub => le == re && l == r && ln == rn,
        BinaryOp::Add => le == re && l == r && (ln != rn || zero(left)),
        BinaryOp::Mul => zero(left) || zero(right),
        _ => false,
    }
}

pub(crate) fn zero(e: &Expr) -> bool {
    match e {
        Expr::Int(n, _) => *n == 0,
        Expr::WideNumber(WideLiteral::Checked { magnitude, .. }, _) => {
            magnitude.iter().all(|&word| word == 0)
        }
        Expr::WideNumber(WideLiteral::BinaryFloat { significand, .. }, _) => significand.is_empty(),
        Expr::Float(n, _) => n.native == 0.0,
        Expr::Unary {
            op: UnaryOp::Neg,
            expr,
            ..
        }
        | Expr::UnitWrap(_, expr, _)
        | Expr::UnitRaw(expr, _)
        | Expr::Convert(expr, ..)
        | Expr::Cast(expr, _) => zero(expr),
        Expr::Binary {
            op, left, right, ..
        } => {
            wide_terms_cancel(*op, left, right)
                || integer_value(e) == Some(0)
                || (eval_f32(e) == Some(0.0) && eval_f64(e) == Some(0.0))
        }
        _ => false,
    }
}
