use crate::{
    bigint::BigInt,
    binary_arithmetic::Operation,
    binary_format::Format,
    prelude::{PhosShow, fail},
};
use std::{cmp::Ordering, fmt};

// Exactly N words in storage. Intermediate arithmetic uses unpacked words.
#[repr(transparent)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Float<const N: usize>([u64; N]);

const SIGN: u64 = 1 << 63;

impl<const N: usize> Float<N> {
    const FORMAT: Format = Format::new(N);
    pub const fn from_words(negative: bool, mut magnitude: [u64; N]) -> Self {
        if negative {
            magnitude[N - 1] |= SIGN;
        }
        Self(magnitude)
    }
    fn negative(&self) -> bool {
        self.0[N - 1] & SIGN != 0
    }
    fn zero(&self) -> bool {
        self.0 == [0; N]
    }
    fn calculate(&self, op: Operation, rhs: &Self) -> Self {
        let (negative, words) = Self::FORMAT
            .calculate(op, (self.negative(), &self.0), (rhs.negative(), &rhs.0))
            .unwrap_or_else(|| fail("Gleitkommaüberlauf"));
        let mut result = [0; N];
        result.copy_from_slice(&words);
        Self::from_words(negative, result)
    }
    pub fn compare(&self, rhs: &Self) -> Ordering {
        let magnitude = self.0.iter().rev().cmp(rhs.0.iter().rev());
        match (self.negative(), rhs.negative()) {
            (true, true) => magnitude.reverse(),
            (true, false) => Ordering::Less,
            (false, true) => Ordering::Greater,
            (false, false) => magnitude,
        }
    }
    pub fn neg_checked(&self) -> Self {
        let mut result = self.clone();
        if !self.zero() {
            result.0[N - 1] ^= SIGN;
        }
        result
    }
    pub fn add_checked(&self, rhs: &Self) -> Self {
        if self.zero() {
            return rhs.clone();
        }
        if rhs.zero() {
            return self.clone();
        }
        self.calculate(Operation::Add, rhs)
    }
    pub fn sub_checked(&self, rhs: &Self) -> Self {
        self.calculate(Operation::Sub, rhs)
    }
    pub fn mul_checked(&self, rhs: &Self) -> Self {
        self.calculate(Operation::Mul, rhs)
    }
    pub fn divide_checked(&self, rhs: &Self) -> Self {
        if rhs.zero() {
            fail("Division durch 0");
        }
        self.calculate(Operation::Div, rhs)
    }
}
impl<const N: usize> Ord for Float<N> {
    fn cmp(&self, rhs: &Self) -> Ordering {
        self.compare(rhs)
    }
}
impl<const N: usize> PartialOrd for Float<N> {
    fn partial_cmp(&self, rhs: &Self) -> Option<Ordering> {
        Some(self.cmp(rhs))
    }
}
impl<const N: usize> PhosShow for Float<N> {
    fn phos_show(&self) -> String {
        self.to_string()
    }
}

impl<const N: usize> fmt::Display for Float<N> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.zero() {
            return f.write_str("0");
        }
        let (words, exponent) = Self::FORMAT.unpack(&self.0);
        let value = BigInt::new(self.negative(), words);
        // Bound the size of expanded output for very large exponents.
        if exponent.unsigned_abs() > 16384 {
            return write!(f, "{value} * 2^{}", exponent);
        }
        if exponent >= 0 {
            return write!(f, "{}", value.shift_checked(exponent, true));
        }
        // m / 2^k = m * 5^k / 10^k. This prints the exact stored value.
        let places = (-exponent) as usize;
        let mut power = BigInt::from_words(false, &[5]);
        let mut result = value;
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
        if result.is_negative() {
            f.write_str("-")?;
            result = result.neg_checked();
        }
        let mut digits = result.to_string();
        if digits.len() <= places {
            digits = format!("{digits:0>width$}", width = places + 1);
        }
        digits.insert(digits.len() - places, '.');
        f.write_str(digits.trim_end_matches('0').trim_end_matches('.'))
    }
}
