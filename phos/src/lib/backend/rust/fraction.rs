// Canonicalize a fraction whose denominator is already positive.
use crate::bigint::BigInt;

pub const ONE: BigInt = BigInt::from_words(false, &[1]);
pub const ZERO: BigInt = BigInt::from_words(false, &[]);

fn gcd_small(mut a: u128, mut b: u128) -> u128 {
    while b > u64::MAX as u128 {
        (a, b) = (b, a % b);
    }
    if b == 0 {
        return a;
    }
    let (mut a, mut b) = (b as u64, (a % b) as u64);
    while b != 0 {
        (a, b) = (b, a % b);
    }
    u128::from(a)
}

pub fn reduce(num: BigInt, den: BigInt) -> (BigInt, BigInt) {
    if num.is_zero() {
        return (ZERO, ONE);
    }
    if den == ONE {
        return (num, den);
    }
    let factor = if let (Some(a), Some(b)) = (num.small_magnitude(), den.small_magnitude()) {
        let factor = gcd_small(a, b);
        if factor == 1 {
            return (num, den);
        }
        return (
            BigInt::from_magnitude(num.is_negative(), a / factor),
            BigInt::from_magnitude(false, b / factor),
        );
    } else {
        let mut a = if num.is_negative() {
            num.neg_checked()
        } else {
            num.clone()
        };
        let mut b = den.clone();
        while !b.is_zero() {
            if let (Some(x), Some(y)) = (a.small_magnitude(), b.small_magnitude()) {
                a = BigInt::from_magnitude(false, gcd_small(x, y));
                break;
            }
            let rem = a.remainder_checked(&b);
            a = b;
            b = rem;
        }
        a
    };
    if factor == ONE {
        (num, den)
    } else {
        (num.quotient_checked(&factor), den.quotient_checked(&factor))
    }
}
