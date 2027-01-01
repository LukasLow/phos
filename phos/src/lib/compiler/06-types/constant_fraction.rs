//! Evaluate rational literal trees for zero-divisor diagnostics. No conversion
//! through f64 and no normalization required: only the numerator's zero matters.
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
    fn add(mut self, mut other: Self) -> Self {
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
        }
        self
    }

    fn eval(expr: &Expr) -> Option<Self> {
        match expr {
            Expr::WideNumber(
                WideLiteral::Fraction {
                    negative,
                    numerator,
                    denominator,
                },
                _,
            ) => Some(Self {
                negative: *negative,
                num: numerator.to_vec(),
                den: denominator.to_vec(),
            }),
            Expr::Unary {
                op: UnaryOp::Neg,
                expr,
                ..
            } => {
                let mut value = Self::eval(expr)?;
                value.negative = !value.negative;
                Some(value)
            }
            Expr::Binary {
                op, left, right, ..
            } => {
                let lhs = Self::eval(left)?;
                let mut rhs = Self::eval(right)?;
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

pub(super) fn zero(expr: &Expr) -> bool {
    Fraction::eval(expr).is_some_and(|value| value.num.is_empty())
}
