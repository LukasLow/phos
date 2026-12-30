//! Exact decimal literals and positive scale factors. No float participates
//! until the final rounding of the canonical value.
use crate::ast::Scale;

fn cancel(a: &mut u128, b: &mut u128) {
    let (mut x, mut y) = (*a, *b);
    while y != 0 {
        (x, y) = (y, x % y);
    }
    *a /= x;
    *b /= x;
}

// Return the next bit of a fractional remainder without overflowing 2*r.
fn bit(r: &mut u128, d: u128) -> u64 {
    if *r >= d - *r {
        *r -= d - *r;
        1
    } else {
        *r *= 2;
        0
    }
}

fn rounded(n: u128, d: u128, precision: u32) -> f64 {
    if n == 0 {
        return 0.0;
    }
    let mut r = n % d;
    let whole = n / d;
    let width = 128 - whole.leading_zeros();
    let mut exponent = width as i32 - 1;
    let (mut mantissa, guard, sticky) = if width > precision {
        let shift = width - precision;
        let half = 1u128 << (shift - 1);
        (
            (whole >> shift) as u64,
            whole & half != 0,
            whole & (half - 1) != 0 || r != 0,
        )
    } else {
        let mut m = whole as u64;
        if m == 0 {
            while bit(&mut r, d) == 0 {
                exponent -= 1;
            }
            m = 1;
        }
        for _ in width.max(1)..precision {
            m = (m << 1) | bit(&mut r, d);
        }
        (m, bit(&mut r, d) != 0, r != 0)
    };
    if guard && (sticky || mantissa % 2 == 1) {
        mantissa += 1;
    }
    mantissa as f64 * 2f64.powi(exponent - precision as i32 + 1)
}

pub fn literal(text: &str, scale: &Scale, repr: &str) -> Result<String, &'static str> {
    const OVERFLOW: &str = "Zahlenbereich bei Einheitenskalierung überschritten.";
    let decimal = text.split_once('.').map_or(0, |(_, s)| s.len());
    let mut n = text
        .replace('.', "")
        .parse::<u128>()
        .map_err(|_| OVERFLOW)?;
    let mut d = 10u128.checked_pow(decimal as u32).ok_or(OVERFLOW)?;
    let (mut a, mut b) = (scale.num, scale.den);
    cancel(&mut n, &mut d);
    cancel(&mut a, &mut b);
    cancel(&mut n, &mut b);
    cancel(&mut a, &mut d);
    n = n.checked_mul(a).ok_or(OVERFLOW)?;
    d = d.checked_mul(b).ok_or(OVERFLOW)?;
    match repr {
        "f64" => Ok(format!("{:?}f64", rounded(n, d, 53))),
        "f32" => {
            let v = rounded(n, d, 24) as f32;
            if !v.is_finite() {
                return Err(OVERFLOW);
            }
            Ok(format!("{v:?}f32"))
        }
        _ if d != 1 => Err("Skalierung ergibt keinen ganzzahligen Basiswert."),
        _ => {
            let bits =
                repr[1..].parse::<u32>().map_err(|_| OVERFLOW)? - u32::from(repr.starts_with('i'));
            if bits < 128 && n >= 1u128 << bits {
                return Err(OVERFLOW);
            }
            Ok(format!("{n}{repr}"))
        }
    }
}
