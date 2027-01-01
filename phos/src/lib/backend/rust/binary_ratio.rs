// One rounding step for decimal literals and arithmetic alike. Inputs are
// unsigned, trimmed and little-endian. The sign is handled by the caller.
use crate::unsigned::{compare, div_rem, trim};

pub const PRECISION: usize = 128;

fn bits(words: &[u64]) -> usize {
    words.len() * 64 - words.last().unwrap().leading_zeros() as usize
}

fn shifted(words: &[u64], amount: usize) -> Vec<u64> {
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

// Return (significand, exponent) for n/d, rounded to nearest, ties to even.
pub fn rounded(n: &[u64], d: &[u64], precision: usize) -> (Vec<u64>, i64) {
    assert!(!d.is_empty() && precision > 0);
    if n.is_empty() {
        return (vec![], 0);
    }
    if d == [1] {
        return normalize(n.to_vec(), precision);
    }
    let mut top = bits(n) as i64 - bits(d) as i64;
    let below = if top >= 0 {
        compare(n, &shifted(d, top as usize)).is_lt()
    } else {
        compare(&shifted(n, (-top) as usize), d).is_lt()
    };
    if below {
        top -= 1;
    }
    let exp = top + 1 - precision as i64;
    let scaled;
    let (n, d) = if exp < 0 {
        scaled = shifted(n, (-exp) as usize);
        (scaled.as_slice(), d)
    } else {
        scaled = shifted(d, exp as usize);
        (n, scaled.as_slice())
    };
    let (value, rem) = div_rem(n, d);
    let half = compare(&shifted(&rem, 1), d);
    let up = half.is_gt() || (half.is_eq() && value[0] & 1 != 0);
    finish(value, exp, precision, up)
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
        if carry || bits(&value) > precision {
            value = shifted(&[1], precision - 1);
            exp += 1;
        }
    }
    (value, exp)
}

// A sum or product already has a binary scale. Discard low bits directly
// and use the highest discarded bit plus the sticky bit for ties to even.
pub fn normalize(mut value: Vec<u64>, precision: usize) -> (Vec<u64>, i64) {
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
    fn integer_rounding_matches_exact_division_across_word_boundaries() {
        for precision in [3, 63, 64, 65, 127, 128, 129, 256] {
            for limbs in 1..=6 {
                for low in [0, 1, 1 << 63, u64::MAX] {
                    let mut n = vec![u64::MAX; limbs];
                    n[0] = low;
                    trim(&mut n);
                    let twice = shifted(&n, 1);
                    assert_eq!(normalize(n, precision), rounded(&twice, &[2], precision));
                }
            }
        }
    }

    #[test]
    fn ratio_rounding_obeys_precision_and_renormalizes_carry() {
        assert_eq!(rounded(&[9], &[8], 3), (vec![4], -2));
        assert_eq!(rounded(&[15], &[8], 3), (vec![4], -1));
        assert_eq!(rounded(&[1], &[1], 256), (vec![0, 0, 0, 1 << 63], -255));
    }
}
