use crate::{
    bigint::BigInt,
    binary_ratio::{PRECISION, rounded},
    prelude::{PhosShow, fail},
};
use std::{cmp::Ordering, fmt};

// A finite value is a signed integer times 2^exponent. Every nonzero
// significand has exactly PRECISION bits, including the leading one.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BigFloat {
    significand: BigInt,
    exponent: i64,
}

impl BigFloat {
    pub const fn from_words(negative: bool, words: &'static [u64], exponent: i64) -> Self {
        Self {
            significand: BigInt::from_words(negative, words),
            exponent,
        }
    }

    fn normalized(value: BigInt, exponent: i128) -> Self {
        let (words, adjustment) =
            crate::binary_ratio::normalize(value.magnitude.into_owned(), PRECISION);
        Self::from_parts(value.negative, words, exponent + i128::from(adjustment))
    }
    fn from_parts(negative: bool, words: Vec<u64>, exponent: i128) -> Self {
        let exponent = if words.is_empty() {
            0
        } else {
            i64::try_from(exponent)
                .unwrap_or_else(|_| fail("BigFloat-Exponent außerhalb des Bereichs"))
        };
        Self {
            significand: BigInt::new(negative, words),
            exponent,
        }
    }

    pub fn compare(&self, rhs: &Self) -> Ordering {
        let a = &self.significand;
        let b = &rhs.significand;
        if a.negative != b.negative || a.magnitude.is_empty() || b.magnitude.is_empty() {
            return a.compare(b);
        }
        let order = self.exponent.cmp(&rhs.exponent);
        (if a.negative { order.reverse() } else { order }).then_with(|| a.compare(b))
    }

    pub fn neg_checked(&self) -> Self {
        Self {
            significand: self.significand.neg_checked(),
            exponent: self.exponent,
        }
    }

    pub fn add_checked(&self, rhs: &Self) -> Self {
        if self.significand.magnitude.is_empty() {
            return rhs.clone();
        }
        if rhs.significand.magnitude.is_empty() {
            return self.clone();
        }
        let (large, small) = if self.exponent >= rhs.exponent {
            (self, rhs)
        } else {
            (rhs, self)
        };
        let gap = large.exponent.abs_diff(small.exponent);
        // Even just below a power of two this is less than half an ulp.
        if gap > PRECISION as u64 + 1 {
            return large.clone();
        }
        let mut aligned = large.significand.shift_checked(gap, true);
        aligned.accumulate(&small.significand, false);
        Self::normalized(aligned, i128::from(small.exponent))
    }

    pub fn sub_checked(&self, rhs: &Self) -> Self {
        self.add_checked(&rhs.neg_checked())
    }
    pub fn mul_checked(&self, rhs: &Self) -> Self {
        let product = self.significand.mul_checked(&rhs.significand);
        Self::normalized(
            product,
            i128::from(self.exponent) + i128::from(rhs.exponent),
        )
    }
    pub fn divide_checked(&self, rhs: &Self) -> Self {
        if rhs.significand.magnitude.is_empty() {
            fail("Division durch 0");
        }
        let (words, adjustment) = rounded(
            &self.significand.magnitude,
            &rhs.significand.magnitude,
            PRECISION,
        );
        let exponent =
            i128::from(self.exponent) - i128::from(rhs.exponent) + i128::from(adjustment);
        Self::from_parts(
            self.significand.negative ^ rhs.significand.negative,
            words,
            exponent,
        )
    }
}

impl Ord for BigFloat {
    fn cmp(&self, rhs: &Self) -> Ordering {
        self.compare(rhs)
    }
}
impl PartialOrd for BigFloat {
    fn partial_cmp(&self, rhs: &Self) -> Option<Ordering> {
        Some(self.cmp(rhs))
    }
}
impl PhosShow for BigFloat {
    fn phos_show(&self) -> String {
        self.to_string()
    }
}

impl fmt::Display for BigFloat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let value = &self.significand;
        // Bound the size of expanded output for very large exponents.
        if self.exponent.unsigned_abs() > 16384 {
            return write!(f, "{value} * 2^{}", self.exponent);
        }
        if self.exponent >= 0 {
            return write!(f, "{}", value.shift_checked(self.exponent, true));
        }
        // m / 2^k = m * 5^k / 10^k. This prints the exact stored value.
        let places = (-self.exponent) as usize;
        let mut power = BigInt::from_words(false, &[5]);
        let mut result = value.clone();
        let mut n = places;
        while n != 0 {
            if n & 1 != 0 {
                result = result.mul_checked(&power);
            }
            n >>= 1;
            if n != 0 {
                power = power.mul_checked(&power);
            }
        }
        if result.negative {
            f.write_str("-")?;
        }
        result.negative = false;
        let mut digits = result.to_string();
        if digits.len() <= places {
            digits = format!("{digits:0>width$}", width = places + 1);
        }
        digits.insert(digits.len() - places, '.');
        f.write_str(digits.trim_end_matches('0').trim_end_matches('.'))
    }
}
