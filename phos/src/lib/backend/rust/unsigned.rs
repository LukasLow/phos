// Shared by constant conversion in the compiler and by runtime arithmetic.
use std::cmp::Ordering;

pub fn subtract(left: &mut [u64], right: &[u64]) -> bool {
    let mut borrow = false;
    for (i, dst) in left.iter_mut().enumerate() {
        let (diff, first) = dst.overflowing_sub(*right.get(i).unwrap_or(&0));
        let (diff, second) = diff.overflowing_sub(u64::from(borrow));
        *dst = diff;
        borrow = first || second;
    }
    borrow
}
pub fn divide_word(limbs: &mut [u64], divisor: u64) -> u64 {
    let mut rem = 0u128;
    for limb in limbs.iter_mut().rev() {
        let value = (rem << 64) | u128::from(*limb);
        *limb = (value / u128::from(divisor)) as u64;
        rem = value % u128::from(divisor);
    }
    rem as u64
}
pub fn trim(words: &mut Vec<u64>) {
    while words.last() == Some(&0) {
        words.pop();
    }
}

pub fn compare(a: &[u64], b: &[u64]) -> Ordering {
    a.len()
        .cmp(&b.len())
        .then_with(|| a.iter().rev().cmp(b.iter().rev()))
}

pub fn div_rem(input: &[u64], divisor: &[u64]) -> (Vec<u64>, Vec<u64>) {
    assert!(!divisor.is_empty());
    if let [word] = divisor {
        let mut quotient = input.to_vec();
        let remainder = divide_word(&mut quotient, *word);
        trim(&mut quotient);
        let mut rem = vec![remainder];
        trim(&mut rem);
        return (quotient, rem);
    }
    if compare(input, divisor).is_lt() {
        return (vec![], input.to_vec());
    }
    // Append one bit at a time. The previous remainder was smaller
    // than the divisor, so a single subtraction restores the invariant.
    let mut quotient = vec![0; input.len()];
    let mut rem = Vec::<u64>::with_capacity(divisor.len() + 1);
    for (i, &word) in input.iter().enumerate().rev() {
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
                subtract(&mut rem, divisor);
                trim(&mut rem);
                quotient[i] |= 1 << bit;
            }
        }
    }
    trim(&mut quotient);
    (quotient, rem)
}
