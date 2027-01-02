// Shared by the compiler and runtime. All magnitudes are trimmed, low word first.
use crate::unsigned::{compare, div_rem, trim};

#[derive(Clone, Copy)]
pub struct Format {
    pub words: usize,
    pub precision: usize,
    pub bias: i64,
    pub high_bits: usize,
}

impl Format {
    pub const fn new(words: usize) -> Self {
        // IEEE 754-2019 table 3.5, for power-of-two widths from 128 to 4096.
        let width = words * 64;
        let exponent_bits = 4 * width.ilog2() as usize - 13;
        Self {
            words,
            precision: width - exponent_bits,
            bias: (1_i64 << (exponent_bits - 1)) - 1,
            high_bits: 63 - exponent_bits,
        }
    }

    // Pack the magnitude n / d * 2^scale. None means finite overflow.
    // Quantize directly to the subnormal grid to avoid a second rounding.
    pub fn pack(self, n: &[u64], d: &[u64], scale: i64) -> Option<Vec<u64>> {
        assert!(!d.is_empty());
        let mut output = vec![0; self.words];
        if n.is_empty() {
            return Some(output);
        }
        let fraction_bits = self.precision as i64 - 1;
        let minimum = 1 - self.bias - fraction_bits;
        let mut top = bits(n) as i64 - bits(d) as i64;
        let below = if d == [1] {
            false
        } else if top >= 0 {
            compare(n, &shifted(d, top as usize)).is_lt()
        } else {
            compare(&shifted(n, (-top) as usize), d).is_lt()
        };
        if below {
            top -= 1;
        }
        if top + scale < minimum - 1 {
            return Some(output);
        }
        if top + scale > self.bias {
            return None;
        }
        let (mut value, exp) = if d == [1] && top + scale >= 1 - self.bias {
            let (value, adjust) = normalize(n.to_vec(), self.precision);
            (value, adjust + scale)
        } else {
            let exp = (top + scale - fraction_bits).max(minimum);
            let shift = scale - exp;
            let (value, rem, den) = if shift >= 0 {
                let (q, r) = div_rem(&shifted(n, shift as usize), d);
                (q, r, d.to_vec())
            } else {
                let den = shifted(d, (-shift) as usize);
                let (q, r) = div_rem(n, &den);
                (q, r, den)
            };
            let half = compare(&shifted(&rem, 1), &den);
            let up = half.is_gt() || (half.is_eq() && value.first().is_some_and(|x| x & 1 != 0));
            finish(value, exp, self.precision, up)
        };
        if value.is_empty() {
            return Some(output);
        }
        if exp + fraction_bits > self.bias {
            return None;
        }
        if bits(&value) == self.precision {
            // Replace the implicit leading bit with the biased exponent.
            let biased = (exp + fraction_bits + self.bias) as u64;
            value[self.words - 1] ^= 1 << self.high_bits;
            value[self.words - 1] |= biased << self.high_bits;
        }
        output[..value.len()].copy_from_slice(&value);
        Some(output)
    }
}

fn bits(words: &[u64]) -> usize {
    words.len() * 64 - words.last().unwrap().leading_zeros() as usize
}

pub(super) fn shifted(words: &[u64], amount: usize) -> Vec<u64> {
    let (offset, shift) = (amount / 64, amount % 64);
    let mut result = vec![0; words.len() + offset + 1];
    for (i, &word) in words.iter().enumerate() {
        result[i + offset] |= word << shift;
        if shift != 0 {
            result[i + offset + 1] = word >> (64 - shift);
        }
    }
    trim(&mut result);
    result
}

fn finish(mut value: Vec<u64>, mut exp: i64, precision: usize, up: bool) -> (Vec<u64>, i64) {
    if up {
        let mut carry = true;
        for word in &mut value {
            (*word, carry) = word.overflowing_add(1);
            if !carry {
                break;
            }
        }
        if carry {
            value.push(1);
        }
        if bits(&value) > precision {
            value = shifted(&[1], precision - 1);
            exp += 1;
        }
    }
    (value, exp)
}

// A sum or product already has a binary scale. Discard low bits directly
// and use the highest discarded bit plus the sticky bit for ties to even.
fn normalize(mut value: Vec<u64>, precision: usize) -> (Vec<u64>, i64) {
    if value.is_empty() {
        return (value, 0);
    }
    let size = bits(&value);
    if size < precision {
        return (
            shifted(&value, precision - size),
            size as i64 - precision as i64,
        );
    }
    let discard = size - precision;
    if discard == 0 {
        return (value, 0);
    }
    let guard = discard - 1;
    let mask = 1u64 << (guard % 64);
    let above = value[guard / 64] & mask != 0;
    let sticky = value[guard / 64] & (mask - 1) != 0 || value[..guard / 64].iter().any(|&v| v != 0);
    let (offset, shift) = (discard / 64, discard % 64);
    for pos in 0..value.len() - offset {
        let index = pos + offset;
        let mut word = value[index] >> shift;
        if shift != 0 && index + 1 < value.len() {
            word |= value[index + 1] << (64 - shift);
        }
        value[pos] = word;
    }
    value.truncate(precision.div_ceil(64));
    let up = above && (sticky || value[0] & 1 != 0);
    finish(value, discard as i64, precision, up)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fixed_float_rounding_and_gradual_underflow() {
        for words in [2, 4, 8, 16, 32, 64] {
            let f = Format::new(words);
            let min = 2 - f.bias - f.precision as i64;
            let mut smallest = vec![0; words];
            smallest[0] = 1;
            assert_eq!(f.pack(&[1], &[1], min), Some(smallest.clone()));
            assert_eq!(f.pack(&[1], &[2], min), Some(vec![0; words]));
            assert_eq!(f.pack(&[4], &[7], min), Some(smallest.clone()));
            smallest[0] = 2;
            assert_eq!(f.pack(&[3], &[2], min), Some(smallest));
            assert!(f.pack(&[1], &[1], f.bias + 1).is_none());
            let mut one = vec![0; words];
            one[words - 1] = (f.bias as u64) << f.high_bits;
            assert_eq!(f.pack(&[1], &[1], 0), Some(one));
        }
    }
}
