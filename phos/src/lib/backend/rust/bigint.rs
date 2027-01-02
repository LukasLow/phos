use crate::{
    integer_words as words,
    prelude::{Integer, PhosShow, fail},
};
use std::{borrow::Cow, cmp::Ordering, fmt};

// Canonical little-endian magnitude. Zero is empty and never negative.
// Literal words live in read-only program storage. Arithmetic owns its results.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BigInt {
    negative: bool,
    magnitude: Cow<'static, [u64]>,
}

fn trim(words: &mut Vec<u64>) {
    while words.last() == Some(&0) {
        words.pop();
    }
}

fn compare(a: &[u64], b: &[u64]) -> Ordering {
    a.len()
        .cmp(&b.len())
        .then_with(|| a.iter().rev().cmp(b.iter().rev()))
}

impl BigInt {
    pub const fn from_words(negative: bool, words: &'static [u64]) -> Self {
        assert!(words.is_empty() || words[words.len() - 1] != 0);
        Self {
            negative: negative && !words.is_empty(),
            magnitude: Cow::Borrowed(words),
        }
    }

    fn new(negative: bool, mut words: Vec<u64>) -> Self {
        trim(&mut words);
        Self {
            negative: negative && !words.is_empty(),
            magnitude: Cow::Owned(words),
        }
    }

    pub(crate) fn from_magnitude(negative: bool, value: u128) -> Self {
        Self::new(negative, vec![value as u64, (value >> 64) as u64])
    }
    pub(crate) fn is_negative(&self) -> bool {
        self.negative
    }
    pub(crate) fn is_zero(&self) -> bool {
        self.magnitude.is_empty()
    }
    pub(crate) fn word_count(&self) -> usize {
        self.magnitude.len()
    }
    pub(crate) fn small_magnitude(&self) -> Option<u128> {
        match self.magnitude.as_ref() {
            [] => Some(0),
            [word] => Some(u128::from(*word)),
            [lo, hi] => Some((u128::from(*hi) << 64) | u128::from(*lo)),
            _ => None,
        }
    }

    pub fn compare(&self, rhs: &Self) -> Ordering {
        match (self.negative, rhs.negative) {
            (true, false) => Ordering::Less,
            (false, true) => Ordering::Greater,
            (true, true) => compare(&rhs.magnitude, &self.magnitude),
            _ => compare(&self.magnitude, &rhs.magnitude),
        }
    }

    pub fn accumulate(&mut self, rhs: &Self, subtract: bool) {
        let right = rhs.magnitude.as_ref();
        if right.is_empty() {
            return;
        }
        let left = self.magnitude.to_mut();
        if self.negative == (rhs.negative ^ subtract) {
            if left.len() < right.len() {
                left.resize(right.len(), 0);
            }
            let carry = words::add(left, right);
            if carry != 0 {
                left.push(carry);
            }
        } else {
            if compare(left, right).is_lt() {
                let mut out = right.to_vec();
                words::subtract(&mut out, left);
                *left = out;
                self.negative = !self.negative;
            } else {
                words::subtract(left, right);
            }
            trim(left);
            if left.is_empty() {
                self.negative = false;
            }
        }
    }

    pub fn add_checked(&self, rhs: &Self) -> Self {
        let mut out = self.clone();
        out.accumulate(rhs, false);
        out
    }
    pub fn sub_checked(&self, rhs: &Self) -> Self {
        let mut out = self.clone();
        out.accumulate(rhs, true);
        out
    }
    pub fn neg_checked(&self) -> Self {
        Self {
            negative: !self.negative && !self.magnitude.is_empty(),
            magnitude: self.magnitude.clone(),
        }
    }

    pub fn mul_checked(&self, rhs: &Self) -> Self {
        if self.magnitude.is_empty() || rhs.magnitude.is_empty() {
            return Self::from_words(false, &[]);
        }
        let mut out = vec![0; self.magnitude.len() + rhs.magnitude.len()];
        words::multiply(&mut out, &self.magnitude, &rhs.magnitude);
        Self::new(self.negative ^ rhs.negative, out)
    }

    pub(crate) fn div_rem(&self, rhs: &Self) -> (Self, Self) {
        let divisor = rhs.magnitude.as_ref();
        if divisor.is_empty() {
            fail("Division durch 0");
        }
        let sign = self.negative ^ rhs.negative;
        if let [word] = divisor {
            let mut quotient = self.magnitude.to_vec();
            let rem = words::divide_word(&mut quotient, *word);
            return (
                Self::new(sign, quotient),
                Self::new(self.negative, vec![rem]),
            );
        }
        if compare(&self.magnitude, divisor).is_lt() {
            return (Self::from_words(false, &[]), self.clone());
        }
        // Append one bit at a time. The previous remainder was smaller
        // than the divisor, so a single subtraction restores the invariant.
        let mut quotient = vec![0; self.magnitude.len()];
        let mut rem = Vec::<u64>::with_capacity(divisor.len() + 1);
        for (i, &word) in self.magnitude.iter().enumerate().rev() {
            for bit in (0..64).rev() {
                let mut carry = (word >> bit) & 1;
                for part in &mut rem {
                    let next = *part >> 63;
                    *part = (*part << 1) | carry;
                    carry = next;
                }
                if carry != 0 {
                    rem.push(carry);
                }
                if !compare(&rem, divisor).is_lt() {
                    words::subtract(&mut rem, divisor);
                    trim(&mut rem);
                    quotient[i] |= 1 << bit;
                }
            }
        }
        (Self::new(sign, quotient), Self::new(self.negative, rem))
    }

    pub fn quotient_checked(&self, rhs: &Self) -> Self {
        self.div_rem(rhs).0
    }
    pub fn remainder_checked(&self, rhs: &Self) -> Self {
        self.div_rem(rhs).1
    }

    fn bits(&self, len: usize) -> Vec<u64> {
        let mut words = self.magnitude.to_vec();
        words.resize(len, 0);
        if self.negative {
            words::complement(&mut words);
        }
        words
    }

    fn from_bits(mut bits: Vec<u64>) -> Self {
        let negative = bits.last().is_some_and(|v| v >> 63 != 0);
        if negative {
            words::complement(&mut bits);
        }
        Self::new(negative, bits)
    }

    fn bitwise(&self, rhs: &Self, op: fn(u64, u64) -> u64) -> Self {
        // One additional sign word models infinite sign extension.
        let len = self.magnitude.len().max(rhs.magnitude.len()) + 1;
        let mut out = self.bits(len);
        for (a, b) in out.iter_mut().zip(rhs.bits(len)) {
            *a = op(*a, b);
        }
        Self::from_bits(out)
    }

    pub fn bit_and(&self, rhs: &Self) -> Self {
        self.bitwise(rhs, |a, b| a & b)
    }
    pub fn bit_or(&self, rhs: &Self) -> Self {
        self.bitwise(rhs, |a, b| a | b)
    }
    pub fn bit_xor(&self, rhs: &Self) -> Self {
        self.bitwise(rhs, |a, b| a ^ b)
    }

    pub fn shift_checked<C: Integer + TryInto<u128>>(&self, count: C, left: bool) -> Self {
        let distance = count
            .try_into()
            .ok()
            .and_then(|n| usize::try_from(n).ok())
            .unwrap_or_else(|| fail("Ungültiger Shift-Abstand"));
        if self.magnitude.is_empty() {
            return self.clone();
        }
        let (offset, shift) = (distance / 64, distance % 64);
        if left {
            let len = self.magnitude.len() + offset + 1;
            let mut out = Vec::new();
            out.try_reserve_exact(len)
                .unwrap_or_else(|_| fail("BigInt ist zu groß"));
            out.resize(len, 0);
            for (i, word) in self.magnitude.iter().enumerate() {
                out[i + offset] |= word << shift;
                if shift != 0 {
                    out[i + offset + 1] = word >> (64 - shift);
                }
            }
            return Self::new(self.negative, out);
        }
        if offset >= self.magnitude.len() {
            return if self.negative {
                Self::from_words(true, &[1])
            } else {
                Self::from_words(false, &[])
            };
        }
        let mut bits = self.bits(self.magnitude.len() + 1);
        bits.drain(..offset);
        if shift != 0 {
            let mut high = if self.negative { u64::MAX } else { 0 };
            for word in bits.iter_mut().rev() {
                let original = *word;
                *word = (*word >> shift) | (high << (64 - shift));
                high = original;
            }
        }
        Self::from_bits(bits)
    }
}

impl Ord for BigInt {
    fn cmp(&self, rhs: &Self) -> Ordering {
        self.compare(rhs)
    }
}
impl PartialOrd for BigInt {
    fn partial_cmp(&self, rhs: &Self) -> Option<Ordering> {
        Some(self.cmp(rhs))
    }
}
impl fmt::Display for BigInt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.negative {
            f.write_str("-")?;
        }
        f.write_str(&words::decimal(&mut self.magnitude.to_vec()))
    }
}
impl PhosShow for BigInt {
    fn phos_show(&self) -> String {
        self.to_string()
    }
}
