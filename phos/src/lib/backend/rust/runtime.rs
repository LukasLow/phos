//! ABI used by generated Rust. This crate has no dependency on Phos modules.
pub mod prelude {
    use std::{
        collections::{BTreeMap, HashMap},
        fmt::{self, Debug},
        sync::{
            Arc, Mutex,
            atomic::{AtomicBool, Ordering},
        },
    };

    #[derive(Debug, Copy, Clone, PartialEq, Eq)]
    #[repr(transparent)]
    pub struct ReadOnlyValue<T> {
        pub value: T,
    }

    pub fn fail(message: &str) -> ! {
        eprintln!("Phos: {message}");
        std::process::exit(1)
    }
    fn checked<T>(value: Option<T>) -> T {
        value.unwrap_or_else(|| fail("Ganzzahl-Überlauf (overflow)"))
    }
    pub fn divide(x: f64, y: f64) -> f64 {
        if y == 0.0 {
            fail("Division durch 0")
        }
        x / y
    }
    pub trait Arithmetic: Copy {
        fn add(self, other: Self) -> Self;
        fn sub(self, other: Self) -> Self;
        fn mul(self, other: Self) -> Self;
        fn neg(self) -> Self;
    }
    pub trait Integer: Arithmetic {
        fn quotient(self, other: Self) -> Self;
        fn remainder(self, other: Self) -> Self;
        fn shift(self, amount: u32, left: bool) -> Self;
    }
    macro_rules! integral {
        ($($ty:ty),+) => {$(
            impl Arithmetic for $ty {
                fn add(self, x:Self)->Self { checked(self.checked_add(x)) }
                fn sub(self, x:Self)->Self { checked(self.checked_sub(x)) }
                fn mul(self, x:Self)->Self { checked(self.checked_mul(x)) }
                fn neg(self)->Self { checked(self.checked_neg()) }
            }
            impl Integer for $ty {
                fn quotient(self, x:Self)->Self {
                    if x==0 { fail("Division durch 0") }
                    checked(self.checked_div(x))
                }
                fn remainder(self, x:Self)->Self {
                    if x==0 { fail("Division durch 0") }
                    checked(self.checked_rem(x))
                }
                fn shift(self, n:u32, left:bool)->Self {
                    if n>=Self::BITS { fail("Ungültiger Shift-Abstand") }
                    if left {self << n} else {self >> n}
                }
            }
        )+};
    }
    integral!(
        i8, i16, i32, i64, i128, isize, u8, u16, u32, u64, u128, usize
    );
    macro_rules! floating {
        ($($ty:ty),+) => {$(
            impl Arithmetic for $ty {
                fn add(self,x:Self)->Self { self+x }
                fn sub(self,x:Self)->Self { self-x }
                fn mul(self,x:Self)->Self { self*x }
                fn neg(self)->Self { -self }
            }
        )+};
    }
    floating!(f32, f64);

    // Compiler-owned fixed-width values. Deliberately separate from the
    // primitive Copy arithmetic traits; no public layout or ABI contract.
    #[derive(Debug, Clone, PartialEq, Eq)]
    struct Magnitude<const N: usize>([u64; N]);

    impl<const N: usize> Magnitude<N> {
        fn parse(digits: &str) -> Option<Self> {
            if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let mut limbs = [0_u64; N];
            for digit in digits.bytes() {
                let mut carry = u128::from(digit - b'0');
                for limb in &mut limbs {
                    let next = u128::from(*limb) * 10 + carry;
                    *limb = next as u64;
                    carry = next >> 64;
                }
                if carry != 0 {
                    return None;
                }
            }
            Some(Self(limbs))
        }

        fn is_zero(&self) -> bool {
            self.0.iter().all(|&limb| limb == 0)
        }

        // The array is little-endian; compare the highest limb first.
        fn compare(&self, other: &Self) -> std::cmp::Ordering {
            self.0.iter().rev().cmp(other.0.iter().rev())
        }

        fn checked_add(&self, other: &Self) -> Option<Self> {
            let mut result = [0_u64; N];
            let mut carry = 0_u128;
            for (i, limb) in result.iter_mut().enumerate() {
                let sum = u128::from(self.0[i]) + u128::from(other.0[i]) + carry;
                *limb = sum as u64;
                carry = sum >> 64;
            }
            (carry == 0).then_some(Self(result))
        }

        fn checked_sub(&self, other: &Self) -> Option<Self> {
            let mut result = [0_u64; N];
            let mut borrow = false;
            for (i, limb) in result.iter_mut().enumerate() {
                let (difference, first) = self.0[i].overflowing_sub(other.0[i]);
                let (difference, second) = difference.overflowing_sub(u64::from(borrow));
                *limb = difference;
                borrow = first || second;
            }
            (!borrow).then_some(Self(result))
        }

        fn checked_mul(&self, other: &Self) -> Option<Self> {
            let mut result = [0_u64; N];
            for (i, &left) in self.0.iter().enumerate() {
                if left == 0 { continue; }
                let remaining = N - i;
                // All magnitude terms are nonnegative. Any nonzero
                // omitted term contributes above the representable limbs.
                if other.0[remaining..].iter().any(|&limb| limb != 0) {
                    return None;
                }
                let mut carry = 0_u128;
                for (j, &right) in other.0[..remaining].iter().enumerate() {
                    let k = i + j;
                    // product + prior limb + carry <= u128::MAX.
                    let sum = u128::from(left) * u128::from(right) + u128::from(result[k]) + carry;
                    result[k] = sum as u64;
                    carry = sum >> 64;
                }
                if carry != 0 { return None; }
            }
            Some(Self(result))
        }

        fn div_rem(&self, divisor: &Self) -> Option<(Self, Self)> {
            if divisor.is_zero() { return None; }
            let mut quotient = Self([0_u64; N]);
            let mut remainder = Self([0_u64; N]);
            for bit in (0..N * 64).rev() {
                let mut carry = (self.0[bit / 64] >> (bit % 64)) & 1;
                // The remainder is at most the processed dividend prefix.
                // Appending its next bit therefore fits the original width,
                // even if the divisor has its highest bit set.
                for limb in &mut remainder.0 {
                    let next = *limb >> 63;
                    *limb = (*limb << 1) | carry;
                    carry = next;
                }
                if carry != 0 { return None; }
                // The old remainder is strictly below divisor, so this
                // single subtraction is sufficient after appending a bit.
                if remainder.compare(divisor) != std::cmp::Ordering::Less {
                    remainder = remainder.checked_sub(divisor)?;
                    quotient.0[bit / 64] |= 1_u64 << (bit % 64);
                }
            }
            Some((quotient, remainder))
        }

        // A temporary declared-width bit pattern, not the signed storage
        // representation or a wrapping arithmetic rule for source values.
        fn twos_complement_bits(&self) -> Self {
            let mut result = self.0;
            let mut carry = true;
            for limb in &mut result {
                let (value, overflow) = (!*limb).overflowing_add(u64::from(carry));
                *limb = value;
                carry = overflow;
            }
            // The final carry is discarded only for this modular bit pattern.
            Self(result)
        }

        fn bitwise(&self, other: &Self, operation: fn(u64, u64) -> u64) -> Self {
            let mut result = [0_u64; N];
            for (i, limb) in result.iter_mut().enumerate() {
                *limb = operation(self.0[i], other.0[i]);
            }
            Self(result)
        }

        // Shift a logical fixed-width bit pattern, discarding bits beyond N.
        fn shift_bits(&self, distance: usize, left: bool, fill: u64) -> Self {
            let words = distance / 64;
            let bits = distance % 64;
            let mut result = [0_u64; N];
            for (i, limb) in result.iter_mut().enumerate() {
                if left {
                    if i < words { continue; }
                    let source = i - words;
                    *limb = self.0[source] << bits;
                    if bits != 0 && source > 0 {
                        *limb |= self.0[source - 1] >> (64 - bits);
                    }
                } else {
                    let source = i + words;
                    let low = self.0.get(source).copied().unwrap_or(fill);
                    *limb = low >> bits;
                    if bits != 0 {
                        *limb |= self.0.get(source + 1).copied().unwrap_or(fill) << (64 - bits);
                    }
                }
            }
            Self(result)
        }

        fn fits_signed(&self, negative: bool) -> bool {
            let Some((&high, rest)) = self.0.split_last() else { return false };
            high < (1_u64 << 63)
                || (negative && high == (1_u64 << 63) && rest.iter().all(|&limb| limb == 0))
        }

        fn decimal(&self) -> String {
            let mut limbs = self.0;
            let mut reversed = Vec::new();
            while limbs.iter().any(|&limb| limb != 0) {
                let mut remainder = 0_u128;
                for limb in limbs.iter_mut().rev() {
                    let value = (remainder << 64) | u128::from(*limb);
                    *limb = (value / 10) as u64;
                    remainder = value % 10;
                }
                reversed.push(char::from(b'0' + remainder as u8));
            }
            if reversed.is_empty() {
                return "0".into();
            }
            reversed.into_iter().rev().collect()
        }
    }

    // Distinct public concrete types, private shared magnitude implementation.
    // No Copy or primitive arithmetic implementation is introduced.
    fn wide_shift_distance<C: TryInto<u128>>(count: C, width: usize) -> usize {
        let distance = count.try_into().ok().filter(|n| *n < width as u128)
            .unwrap_or_else(|| fail("Ungültiger Shift-Abstand"));
        distance as usize
    }

    macro_rules! wide_pair {
        ($signed:ident, $unsigned:ident, $limbs:literal) => {
            #[derive(Debug, Clone, PartialEq, Eq)]
            pub struct $signed {
                magnitude: Magnitude<$limbs>,
                negative: bool,
            }

            impl $signed {
                pub fn from_decimal(decimal: &str) -> Self {
                    let (negative, digits) = decimal
                        .strip_prefix('-')
                        .map_or((false, decimal), |s| (true, s));
                    let magnitude = Magnitude::parse(digits)
                        .filter(|m| m.fits_signed(negative))
                        .unwrap_or_else(|| fail(concat!("Ganzzahl außerhalb des ", stringify!($signed), "-Bereichs")));
                    let negative = negative && !magnitude.is_zero();
                    Self { magnitude, negative }
                }

                pub fn compare(&self, other: &Self) -> std::cmp::Ordering {
                    match (self.negative, other.negative) {
                        (true, false) => std::cmp::Ordering::Less,
                        (false, true) => std::cmp::Ordering::Greater,
                        (false, false) => self.magnitude.compare(&other.magnitude),
                        (true, true) => self.magnitude.compare(&other.magnitude).reverse(),
                    }
                }

                fn sum_with_sign(&self, other: &Self, subtract: bool) -> Option<Self> {
                    // Do not materialize a negated operand: the signed minimum
                    // itself cannot be negated, but e.g. min - min is valid.
                    let other_negative = other.negative ^ subtract;
                    let (magnitude, negative) = if self.negative == other_negative {
                        (self.magnitude.checked_add(&other.magnitude)?, self.negative)
                    } else {
                        match self.magnitude.compare(&other.magnitude) {
                            std::cmp::Ordering::Less =>
                                (other.magnitude.checked_sub(&self.magnitude)?, other_negative),
                            _ => (self.magnitude.checked_sub(&other.magnitude)?, self.negative),
                        }
                    };
                    if !magnitude.fits_signed(negative) {
                        return None;
                    }
                    let negative = negative && !magnitude.is_zero();
                    Some(Self { magnitude, negative })
                }

                pub fn add_checked(&self, other: &Self) -> Self {
                    checked(self.sum_with_sign(other, false))
                }

                pub fn sub_checked(&self, other: &Self) -> Self {
                    checked(self.sum_with_sign(other, true))
                }

                pub fn mul_checked(&self, other: &Self) -> Self {
                    let negative = self.negative ^ other.negative;
                    let magnitude = checked(self.magnitude.checked_mul(&other.magnitude)
                        .filter(|m| m.fits_signed(negative)));
                    let negative = negative && !magnitude.is_zero();
                    Self { magnitude, negative }
                }

                fn div_rem_checked(&self, other: &Self) -> (Self, Self) {
                    if other.magnitude.is_zero() { fail("Division durch 0"); }
                    let (quotient, remainder) = checked(self.magnitude.div_rem(&other.magnitude));
                    let quotient_negative = self.negative ^ other.negative;
                    let remainder_negative = self.negative;
                    // Both operations reject signed MIN / -1, even though
                    // the mathematical remainder in that case would be zero.
                    checked((quotient.fits_signed(quotient_negative)
                        && remainder.fits_signed(remainder_negative)).then(|| {
                        let quotient_negative = quotient_negative && !quotient.is_zero();
                        let remainder_negative = remainder_negative && !remainder.is_zero();
                        (
                            Self { magnitude: quotient, negative: quotient_negative },
                            Self { magnitude: remainder, negative: remainder_negative },
                        )
                    }))
                }

                pub fn quotient_checked(&self, other: &Self) -> Self {
                    self.div_rem_checked(other).0
                }

                pub fn remainder_checked(&self, other: &Self) -> Self {
                    self.div_rem_checked(other).1
                }

                fn bits(&self) -> Magnitude<$limbs> {
                    if self.negative {
                        self.magnitude.twos_complement_bits()
                    } else {
                        Magnitude(self.magnitude.0)
                    }
                }

                fn from_bits(bits: Magnitude<$limbs>) -> Self {
                    // Every declared-width bit pattern is a valid signed
                    // value: high bit set means magnitude 2^W - pattern.
                    let negative = bits.0[$limbs - 1] >> 63 != 0;
                    let magnitude = if negative { bits.twos_complement_bits() } else { bits };
                    let negative = negative && !magnitude.is_zero();
                    Self { magnitude, negative }
                }

                fn bitwise(&self, other: &Self, operation: fn(u64, u64) -> u64) -> Self {
                    Self::from_bits(self.bits().bitwise(&other.bits(), operation))
                }

                pub fn bit_and(&self, other: &Self) -> Self {
                    self.bitwise(other, |left, right| left & right)
                }

                pub fn bit_or(&self, other: &Self) -> Self {
                    self.bitwise(other, |left, right| left | right)
                }

                pub fn bit_xor(&self, other: &Self) -> Self {
                    self.bitwise(other, |left, right| left ^ right)
                }

                pub fn shift_checked<C: TryInto<u128>>(&self, count: C, left: bool) -> Self {
                    let distance = wide_shift_distance(count, $limbs * 64);
                    let fill = if !left && self.negative { u64::MAX } else { 0 };
                    Self::from_bits(self.bits().shift_bits(distance, left, fill))
                }

                pub fn neg_checked(&self) -> Self {
                    let negative = !self.negative && !self.magnitude.is_zero();
                    checked(self.magnitude.fits_signed(negative).then(|| Self {
                        magnitude: Magnitude(self.magnitude.0),
                        negative,
                    }))
                }
            }

            impl fmt::Display for $signed {
                fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                    if self.negative {
                        f.write_str("-")?;
                    }
                    f.write_str(&self.magnitude.decimal())
                }
            }

            #[derive(Debug, Clone, PartialEq, Eq)]
            pub struct $unsigned(Magnitude<$limbs>);

            impl $unsigned {
                pub fn from_decimal(decimal: &str) -> Self {
                    Self(Magnitude::parse(decimal).unwrap_or_else(|| fail(concat!("Ganzzahl außerhalb des ", stringify!($unsigned), "-Bereichs"))))
                }

                pub fn compare(&self, other: &Self) -> std::cmp::Ordering {
                    self.0.compare(&other.0)
                }

                pub fn add_checked(&self, other: &Self) -> Self {
                    Self(checked(self.0.checked_add(&other.0)))
                }

                pub fn sub_checked(&self, other: &Self) -> Self {
                    Self(checked(self.0.checked_sub(&other.0)))
                }

                pub fn mul_checked(&self, other: &Self) -> Self {
                    Self(checked(self.0.checked_mul(&other.0)))
                }

                fn div_rem_checked(&self, other: &Self) -> (Self, Self) {
                    if other.0.is_zero() { fail("Division durch 0"); }
                    let (quotient, remainder) = checked(self.0.div_rem(&other.0));
                    (Self(quotient), Self(remainder))
                }

                pub fn quotient_checked(&self, other: &Self) -> Self {
                    self.div_rem_checked(other).0
                }

                pub fn remainder_checked(&self, other: &Self) -> Self {
                    self.div_rem_checked(other).1
                }

                pub fn bit_and(&self, other: &Self) -> Self {
                    Self(self.0.bitwise(&other.0, |left, right| left & right))
                }

                pub fn bit_or(&self, other: &Self) -> Self {
                    Self(self.0.bitwise(&other.0, |left, right| left | right))
                }

                pub fn bit_xor(&self, other: &Self) -> Self {
                    Self(self.0.bitwise(&other.0, |left, right| left ^ right))
                }

                pub fn shift_checked<C: TryInto<u128>>(&self, count: C, left: bool) -> Self {
                    let distance = wide_shift_distance(count, $limbs * 64);
                    Self(self.0.shift_bits(distance, left, 0))
                }
            }

            impl fmt::Display for $unsigned {
                fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                    f.write_str(&self.0.decimal())
                }
            }

            impl PhosShow for $signed {
                fn phos_show(&self) -> String { self.to_string() }
            }
            impl PhosShow for $unsigned {
                fn phos_show(&self) -> String { self.to_string() }
            }
        };
    }
    wide_pair!(I256, U256, 4);
    wide_pair!(I512, U512, 8);
    wide_pair!(I1024, U1024, 16);
    wide_pair!(I2048, U2048, 32);
    wide_pair!(I4096, U4096, 64);

    pub trait PhosShow {
        fn phos_show(&self) -> String;
    }
    macro_rules! display {
        ($($ty:ty),+) => {$(
            impl PhosShow for $ty {
                fn phos_show(&self)->String { self.to_string() }
            }
        )+};
    }
    display!(
        i8, i16, i32, i64, i128, isize, u8, u16, u32, u64, u128, usize, f32, f64, bool, char, str,
        String, AnyErr
    );
    macro_rules! debug_show {
        ($ty:ty, $($param:ident),+) => {
            impl<$($param:Debug),+> PhosShow for $ty {
                fn phos_show(&self)->String { format!("{self:?}") }
            }
        };
    }
    debug_show!([T], T);
    debug_show!(Vec<T>, T);
    debug_show!(Option<T>, T);
    debug_show!(Result<T,E>,T,E);
    debug_show!(HashMap<K,V>,K,V);
    debug_show!(BTreeMap<K,V>,K,V);
    pub fn print_line(parts: &[String]) {
        println!("{}", parts.join(" "));
    }
    pub fn str_eq(a: impl AsRef<str>, b: impl AsRef<str>) -> bool {
        a.as_ref() == b.as_ref()
    }
    pub fn str_concat(a: impl AsRef<str>, b: impl AsRef<str>) -> String {
        [a.as_ref(), b.as_ref()].concat()
    }

    pub trait PhosLen {
        fn phos_len(&self) -> i64;
    }
    impl PhosLen for str {
        fn phos_len(&self) -> i64 {
            self.chars().count() as i64
        }
    }
    impl PhosLen for String {
        fn phos_len(&self) -> i64 {
            self.as_str().phos_len()
        }
    }
    macro_rules! count {
        ($ty:ty, $($param:ident),+) => {
            impl<$($param),+> PhosLen for $ty {
                fn phos_len(&self)->i64 {self.len() as i64}
            }
        };
    }
    count!([T], T);
    count!(Vec<T>, T);
    count!(HashMap<K,V>,K,V);
    count!(BTreeMap<K,V>,K,V);
    pub fn len<T: PhosLen + ?Sized>(xs: &T) -> i64 {
        xs.phos_len()
    }

    pub trait PhosContains<T> {
        fn phos_in(&self, x: &T) -> bool;
    }
    impl<T: PartialEq> PhosContains<T> for Vec<T> {
        fn phos_in(&self, x: &T) -> bool {
            self.contains(x)
        }
    }
    impl<T: PartialOrd> PhosContains<T> for std::ops::Range<T> {
        fn phos_in(&self, x: &T) -> bool {
            self.contains(x)
        }
    }
    impl<T: PartialOrd> PhosContains<T> for std::ops::RangeInclusive<T> {
        fn phos_in(&self, x: &T) -> bool {
            self.contains(x)
        }
    }
    macro_rules! forward {
        ($reference:ty) => {
            impl<T: PhosShow + ?Sized> PhosShow for $reference {
                fn phos_show(&self) -> String {
                    (**self).phos_show()
                }
            }
            impl<T: PhosLen + ?Sized> PhosLen for $reference {
                fn phos_len(&self) -> i64 {
                    (**self).phos_len()
                }
            }
            impl<I, T: PhosContains<I> + ?Sized> PhosContains<I> for $reference {
                fn phos_in(&self, x: &I) -> bool {
                    (**self).phos_in(x)
                }
            }
        };
    }
    forward!(&T);
    forward!(&mut T);
    pub trait PhosOr<T> {
        fn phos_or_else(self, f: impl FnOnce() -> T) -> T;
    }
    impl<T> PhosOr<T> for Option<T> {
        fn phos_or_else(self, f: impl FnOnce() -> T) -> T {
            self.unwrap_or_else(f)
        }
    }
    impl<T, E> PhosOr<T> for Result<T, E> {
        fn phos_or_else(self, f: impl FnOnce() -> T) -> T {
            self.unwrap_or_else(|_| f())
        }
    }

    #[derive(Clone, PartialEq, Eq)]
    pub struct AnyErr(String);
    impl AnyErr {
        pub fn new(message: impl Into<String>) -> Self {
            Self(message.into())
        }
        pub fn message(&self) -> &str {
            &self.0
        }
    }
    impl fmt::Display for AnyErr {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str(&self.0)
        }
    }
    impl Debug for AnyErr {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(f, "AnyErr({self})")
        }
    }
    impl std::error::Error for AnyErr {}
    pub trait PhosErrorValue {
        fn phos_err_message(&self) -> String;
    }
    impl PhosErrorValue for String {
        fn phos_err_message(&self) -> String {
            self.clone()
        }
    }
    impl PhosErrorValue for &str {
        fn phos_err_message(&self) -> String {
            self.to_string()
        }
    }
    impl PhosErrorValue for std::io::Error {
        fn phos_err_message(&self) -> String {
            self.to_string()
        }
    }
    impl<E: PhosErrorValue> From<E> for AnyErr {
        fn from(e: E) -> Self {
            Self(e.phos_err_message())
        }
    }

    // A group arbitrates its first failure and exposes cancellation only to its workers.
    #[derive(Default, Clone)]
    pub struct CancelToken(Arc<AtomicBool>);
    thread_local! {static ACTIVE:std::cell::RefCell<Option<CancelToken>> = const {std::cell::RefCell::new(None)};}
    impl CancelToken {
        pub fn cancelled() -> bool {
            ACTIVE.with_borrow(|slot| slot.as_ref().is_some_and(|t| t.0.load(Ordering::Acquire)))
        }
    }
    pub struct TaskGroup<E> {
        cancel: CancelToken,
        error: Mutex<Option<E>>,
    }
    impl<E> TaskGroup<E> {
        pub fn new() -> Self {
            Self {
                cancel: CancelToken::default(),
                error: Mutex::new(None),
            }
        }
        pub fn run<T>(&self, worker: impl FnOnce() -> Result<T, E>) -> Option<T> {
            let outer = ACTIVE.replace(Some(self.cancel.clone()));
            let outcome = worker();
            ACTIVE.replace(outer);
            outcome
                .map_err(|error| {
                    if !self.cancel.0.swap(true, Ordering::AcqRel) {
                        *self.error.lock().unwrap() = Some(error);
                    }
                })
                .ok()
        }
        pub fn continue_with<T>(&self, body: impl FnOnce() -> Result<T, E>) -> Result<T, E> {
            body().inspect_err(|_| self.cancel.0.store(true, Ordering::Release))
        }
        pub fn finish(self) -> Result<(), E> {
            self.error.into_inner().unwrap().map_or(Ok(()), Err)
        }
    }
    pub struct TaskValue<T>(pub T);
    pub trait PlainTask<T> {
        fn resolve<E>(self) -> Result<T, E>;
    }
    impl<T> PlainTask<T> for TaskValue<T> {
        fn resolve<E>(self) -> Result<T, E> {
            Ok(self.0)
        }
    }
    impl<T, E> TaskValue<Result<T, E>> {
        pub fn resolve(self) -> Result<T, E> {
            self.0
        }
    }
}
