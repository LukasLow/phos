use crate::{
    bigint::BigInt,
    fraction::{ONE, ZERO, reduce},
    prelude::{PhosShow, fail},
};
use std::{cmp::Ordering, fmt};

// The denominator is positive. Equality and ordering must also work
// on unreduced pairs, so never derive them from the stored words.
#[derive(Clone)]
pub struct Rational {
    numerator: BigInt,
    denominator: BigInt,
}

impl Rational {
    pub const fn from_words(
        negative: bool,
        numerator: &'static [u64],
        denominator: &'static [u64],
    ) -> Self {
        assert!(!denominator.is_empty());
        Self {
            numerator: BigInt::from_words(negative, numerator),
            denominator: BigInt::from_words(false, denominator),
        }
    }

    fn new(numerator: BigInt, denominator: BigInt) -> Self {
        if denominator.is_zero() {
            fail("Division durch 0");
        }
        if numerator.is_zero() {
            return Self {
                numerator: ZERO,
                denominator: ONE,
            };
        }
        let (numerator, denominator) = if denominator.is_negative() {
            (numerator.neg_checked(), denominator.neg_checked())
        } else {
            (numerator, denominator)
        };
        // Defer reduction as long as the denominator occupies a single word.
        let (numerator, denominator) = if denominator.word_count() <= 1 {
            (numerator, denominator)
        } else {
            reduce(numerator, denominator)
        };
        Self {
            numerator,
            denominator,
        }
    }

    fn cross_products(&self, rhs: &Self) -> (BigInt, BigInt) {
        (
            self.numerator.mul_checked(&rhs.denominator),
            rhs.numerator.mul_checked(&self.denominator),
        )
    }

    fn sum(&self, rhs: &Self, subtract: bool) -> Self {
        if self.denominator == rhs.denominator {
            let mut num = self.numerator.clone();
            num.accumulate(&rhs.numerator, subtract);
            return Self::new(num, self.denominator.clone());
        }
        let (mut left, right) = self.cross_products(rhs);
        left.accumulate(&right, subtract);
        Self::new(left, self.denominator.mul_checked(&rhs.denominator))
    }

    pub fn add_checked(&self, rhs: &Self) -> Self {
        self.sum(rhs, false)
    }
    pub fn sub_checked(&self, rhs: &Self) -> Self {
        self.sum(rhs, true)
    }
    pub fn neg_checked(&self) -> Self {
        Self {
            numerator: self.numerator.neg_checked(),
            denominator: self.denominator.clone(),
        }
    }
    pub fn mul_checked(&self, rhs: &Self) -> Self {
        Self::new(
            self.numerator.mul_checked(&rhs.numerator),
            self.denominator.mul_checked(&rhs.denominator),
        )
    }
    pub fn divide_checked(&self, rhs: &Self) -> Self {
        if rhs.numerator.is_zero() {
            fail("Division durch 0");
        }
        let (num, den) = self.cross_products(rhs);
        Self::new(num, den)
    }
    pub fn compare(&self, rhs: &Self) -> Ordering {
        if self.denominator == rhs.denominator {
            return self.numerator.cmp(&rhs.numerator);
        }
        let (left, right) = self.cross_products(rhs);
        left.cmp(&right)
    }
}

impl Ord for Rational {
    fn cmp(&self, rhs: &Self) -> Ordering {
        self.compare(rhs)
    }
}
impl PartialOrd for Rational {
    fn partial_cmp(&self, rhs: &Self) -> Option<Ordering> {
        Some(self.cmp(rhs))
    }
}
impl PartialEq for Rational {
    fn eq(&self, rhs: &Self) -> bool {
        self.cmp(rhs).is_eq()
    }
}
impl Eq for Rational {}
impl PhosShow for Rational {
    fn phos_show(&self) -> String {
        self.to_string()
    }
}
// Option and collections use Debug to render their contents.
impl fmt::Debug for Rational {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}
impl fmt::Display for Rational {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (num, den) = reduce(self.numerator.clone(), self.denominator.clone());
        if den == ONE {
            write!(f, "{num}")
        } else {
            write!(f, "{num}/{den}")
        }
    }
}
