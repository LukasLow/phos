// The checker and generated runtime round at the same expression boundaries.
use crate::{
    binary_format::{Format, shifted},
    integer_words::{add, multiply, subtract},
    unsigned::{compare, trim},
};

pub enum Operation {
    Add,
    Sub,
    Mul,
    Div,
}

impl Format {
    // The sign is supplied separately. The runtime keeps it in the top bit,
    // while the compiler stores it beside the magnitude.
    pub fn unpack(self, packed: &[u64]) -> (Vec<u64>, i64) {
        let mut words = packed.to_vec();
        let top = &mut words[self.words - 1];
        let field = ((*top & (u64::MAX >> 1)) >> self.high_bits) as i64;
        *top &= (1 << self.high_bits) - 1;
        if field != 0 {
            *top |= 1 << self.high_bits;
        }
        trim(&mut words);
        (
            words,
            field.max(1) - self.bias - (self.precision as i64 - 1),
        )
    }

    // None leaves an invalid operation to the caller (overflow or zero divisor).
    pub fn calculate(
        self,
        op: Operation,
        left: (bool, &[u64]),
        right: (bool, &[u64]),
    ) -> Option<(bool, Vec<u64>)> {
        let (mut a, ae) = self.unpack(left.1);
        let (mut b, be) = self.unpack(right.1);
        let (negative, words) = match op {
            Operation::Div => {
                if b.is_empty() {
                    return None;
                }
                (left.0 ^ right.0, self.pack(&a, &b, ae - be)?)
            }
            Operation::Mul => {
                let mut product = vec![0; a.len() + b.len()];
                let fits = multiply(&mut product, &a, &b);
                debug_assert!(fits);
                trim(&mut product);
                (left.0 ^ right.0, self.pack(&product, &[1], ae + be)?)
            }
            Operation::Add | Operation::Sub => {
                let mut sign = left.0;
                let other = right.0 ^ matches!(op, Operation::Sub);
                let gap = ae.abs_diff(be);
                // Even at a power of two the smaller operand cannot change
                // rounding beyond this gap. Never allocate by exponent range.
                if gap > self.precision as u64 + 1 {
                    if ae > be {
                        (sign, self.pack(&a, &[1], ae)?)
                    } else {
                        (other, self.pack(&b, &[1], be)?)
                    }
                } else {
                    if ae > be {
                        a = shifted(&a, gap as usize);
                    }
                    if be > ae {
                        b = shifted(&b, gap as usize);
                    }
                    let same = sign == other;
                    if compare(&a, &b).is_lt() {
                        std::mem::swap(&mut a, &mut b);
                        sign = other;
                    }
                    if same {
                        if add(&mut a, &b) != 0 {
                            a.push(1);
                        }
                    } else {
                        let borrow = subtract(&mut a, &b);
                        debug_assert!(!borrow);
                        trim(&mut a);
                    }
                    (sign, self.pack(&a, &[1], ae.min(be))?)
                }
            }
        };
        Some((negative && words.iter().any(|&w| w != 0), words))
    }
}
