//! Evaluate rational literal trees for zero-divisor diagnostics. No conversion
//! through f64. Always store zero as 0/1 so repeated operations stay small.
use crate::ast::{BinaryOp, Expr, UnaryOp, WideLiteral};

#[allow(dead_code)]
#[path = "../../backend/rust/integer_words.rs"]
mod words;

struct Fraction {
    negative: bool,
    num: Vec<u64>,
    den: Vec<u64>,
}

fn trim(value: &mut Vec<u64>) {
    while value.last() == Some(&0) {
        value.pop();
    }
}

fn product(a: &[u64], b: &[u64]) -> Vec<u64> {
    let mut result = vec![0; a.len() + b.len()];
    let fits = words::multiply(&mut result, a, b);
    debug_assert!(fits);
    trim(&mut result);
    result
}

impl Fraction {
    fn zero() -> Self {
        Self {
            negative: false,
            num: Vec::new(),
            den: vec![1],
        }
    }

    fn add(mut self, mut other: Self) -> Self {
        if other.num.is_empty() {
            return self;
        }
        if self.num.is_empty() {
            return other;
        }
        if self.den != other.den {
            self.num = product(&self.num, &other.den);
            other.num = product(&other.num, &self.den);
            self.den = product(&self.den, &other.den);
        }
        // Keep the larger magnitude on the left for unsigned limb operations.
        if self
            .num
            .len()
            .cmp(&other.num.len())
            .then_with(|| self.num.iter().rev().cmp(other.num.iter().rev()))
            .is_lt()
        {
            std::mem::swap(&mut self.num, &mut other.num);
            std::mem::swap(&mut self.negative, &mut other.negative);
        }
        if self.negative == other.negative {
            let carry = words::add(&mut self.num, &other.num);
            if carry != 0 {
                self.num.push(carry);
            }
        } else {
            words::subtract(&mut self.num, &other.num);
            trim(&mut self.num);
            if self.num.is_empty() {
                return Self::zero();
            }
        }
        self
    }

    fn eval<'a>(expr: &Expr, lookup: &impl Fn(&Expr) -> Option<&'a WideLiteral>) -> Option<Self> {
        match expr {
            Expr::WideNumber(..) | Expr::Ident(..) | Expr::ModuleAccess { .. } => {
                let literal = match expr {
                    Expr::WideNumber(literal, _) => literal,
                    other => lookup(other)?,
                };
                let WideLiteral::Fraction {
                    negative,
                    numerator,
                    denominator,
                } = literal
                else {
                    return None;
                };
                if numerator.is_empty() {
                    return Some(Self::zero());
                }
                // Bound growth when fixed bindings repeatedly square previous
                // results. Dynamic checks remain for values beyond this budget.
                if !matches!(expr, Expr::WideNumber(..))
                    && numerator.len() + denominator.len() > 1024
                {
                    return None;
                }
                Some(Self {
                    negative: *negative,
                    num: numerator.to_vec(),
                    den: denominator.to_vec(),
                })
            }
            Expr::Unary {
                op: UnaryOp::Neg,
                expr,
                ..
            } => {
                let mut value = Self::eval(expr, lookup)?;
                value.negative = !value.negative && !value.num.is_empty();
                Some(value)
            }
            Expr::Binary {
                op, left, right, ..
            } => {
                let lhs = Self::eval(left, lookup)?;
                let mut rhs = Self::eval(right, lookup)?;
                match op {
                    BinaryOp::Add | BinaryOp::Sub => {
                        rhs.negative ^= *op == BinaryOp::Sub;
                        Some(lhs.add(rhs))
                    }
                    BinaryOp::Mul | BinaryOp::Div => {
                        if *op == BinaryOp::Div {
                            if rhs.num.is_empty() {
                                return None;
                            }
                            std::mem::swap(&mut rhs.num, &mut rhs.den);
                        }
                        if lhs.num.is_empty() || rhs.num.is_empty() {
                            return Some(Self::zero());
                        }
                        Some(Self {
                            negative: lhs.negative ^ rhs.negative,
                            num: product(&lhs.num, &rhs.num),
                            den: product(&lhs.den, &rhs.den),
                        })
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }
}

pub(super) fn evaluate<'a>(
    expr: &Expr,
    lookup: impl Fn(&Expr) -> Option<&'a WideLiteral>,
) -> Option<WideLiteral> {
    let value = Fraction::eval(expr, &lookup)?;
    Some(WideLiteral::Fraction {
        negative: value.negative && !value.num.is_empty(),
        numerator: value.num.into(),
        denominator: value.den.into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::span::Span;

    #[test]
    fn rational_constant_zero_has_a_unit_denominator() {
        let span = Span::default();
        let name = || Box::new(Expr::Ident("VALUE".into(), span));
        let binary = |op| Expr::Binary {
            op,
            left: name(),
            right: name(),
            span,
        };
        let mut value = WideLiteral::Fraction {
            negative: false,
            numerator: Box::new([]),
            denominator: Box::new([u64::MAX, u64::MAX]),
        };
        let assert_zero = |value: &WideLiteral| {
            assert!(
                matches!(value, WideLiteral::Fraction { negative: false, numerator, denominator }
                if numerator.is_empty() && denominator.as_ref() == [1])
            );
        };
        for _ in 0..16 {
            value = evaluate(&binary(BinaryOp::Mul), |_| Some(&value)).unwrap();
            assert_zero(&value);
        }
        assert!(evaluate(&binary(BinaryOp::Div), |_| Some(&value)).is_none());
        let third = WideLiteral::Fraction {
            negative: false,
            numerator: Box::new([1]),
            denominator: Box::new([3]),
        };
        assert_zero(&evaluate(&binary(BinaryOp::Sub), |_| Some(&third)).unwrap());
    }
}
