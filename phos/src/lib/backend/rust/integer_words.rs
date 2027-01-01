// Little-endian arithmetic shared by fixed-width arrays and growing integers.
// A nonzero return carry or borrow is overflow only for a fixed-size caller.
pub fn add(left: &mut [u64], right: &[u64]) -> u64 {
    let mut carry = 0u128;
    for (dst, &word) in left.iter_mut().zip(right) {
        let sum = u128::from(*dst) + u128::from(word) + carry;
        *dst = sum as u64;
        carry = sum >> 64;
    }
    for dst in &mut left[right.len()..] {
        if carry == 0 {
            break;
        }
        let (sum, overflow) = dst.overflowing_add(1);
        *dst = sum;
        carry = u128::from(overflow);
    }
    carry as u64
}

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

// The output starts zeroed. Product + existing word + carry fits u128.
pub fn multiply(result: &mut [u64], left: &[u64], right: &[u64]) -> bool {
    for (i, &a) in left.iter().enumerate() {
        if a == 0 {
            continue;
        }
        let row = &mut result[i..];
        let count = row.len().min(right.len());
        if right[count..].iter().any(|&v| v != 0) {
            return false;
        }
        let mut carry = 0u128;
        for (dst, &b) in row.iter_mut().zip(right) {
            let sum = u128::from(a) * u128::from(b) + u128::from(*dst) + carry;
            *dst = sum as u64;
            carry = sum >> 64;
        }
        if carry != 0 {
            let Some(high) = row.get_mut(count) else {
                return false;
            };
            *high = carry as u64;
        }
    }
    true
}

pub fn complement(words: &mut [u64]) {
    let mut carry = true;
    for limb in words {
        let (value, overflow) = (!*limb).overflowing_add(u64::from(carry));
        *limb = value;
        carry = overflow;
    }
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

pub fn decimal(limbs: &mut [u64]) -> String {
    use std::fmt::Write;
    let mut chunks = Vec::new();
    while limbs.iter().any(|&word| word != 0) {
        chunks.push(divide_word(limbs, 10_000_000_000_000_000_000));
    }
    let mut output = chunks.pop().unwrap_or(0).to_string();
    for chunk in chunks.into_iter().rev() {
        write!(output, "{chunk:019}").unwrap();
    }
    output
}
