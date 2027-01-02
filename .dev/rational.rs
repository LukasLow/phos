// rustc --edition 2024 -O .dev/rational.rs -o .dev/results/rational
// Run the executable after building. No external dependencies.
#![allow(dead_code)]
#[path = "../phos/src/lib/backend/rust/rational.rs"]
mod rational;
#[allow(unused_imports)]
#[path = "../phos/src/lib/backend/rust/runtime.rs"]
mod runtime;
use runtime::prelude;
#[path = "../phos/src/lib/backend/rust/bigint.rs"]
mod bigint;
#[path = "../phos/src/lib/backend/rust/fraction.rs"]
mod fraction;
#[path = "../phos/src/lib/backend/rust/integer_words.rs"]
mod integer_words;
#[path = "../phos/src/lib/backend/rust/unsigned.rs"]
mod unsigned;
#[path = "../phos/src/lib/backend/rust/binary_arithmetic.rs"]
mod binary_arithmetic;
#[path = "../phos/src/lib/backend/rust/binary_format.rs"]
mod binary_format;
#[path = "../phos/src/lib/backend/rust/fixed_float.rs"]
mod fixed_float;
use bigint::BigInt as Int;
use fraction::{ONE, ZERO, reduce};
use std::{hint::black_box, mem::size_of, time::Instant};

#[derive(Clone)]
struct Pair(Int, Int);
#[derive(Clone)]
struct Mixed {
    whole: Int,
    part: Pair,
}
#[derive(Clone, Copy)]
enum Op {
    Add,
    Sub,
    Mul,
    Div,
}

impl Pair {
    fn new(n: Int, d: Int, limit: usize) -> Self {
        if d.word_count() <= limit {
            return Self(n, d);
        }
        let (n, d) = reduce(n, d);
        Self(n, d)
    }
    fn add(&self, r: &Self, limit: usize) -> Self {
        if self.1 == r.1 {
            return Self::new(self.0.add_checked(&r.0), self.1.clone(), limit);
        }
        Self::new(
            self.0
                .mul_checked(&r.1)
                .add_checked(&r.0.mul_checked(&self.1)),
            self.1.mul_checked(&r.1),
            limit,
        )
    }
    fn op(&self, r: &Self, op: Op, limit: usize) -> Self {
        match op {
            Op::Add => self.add(r, limit),
            Op::Sub => {
                if self.1 == r.1 {
                    return Self::new(self.0.sub_checked(&r.0), self.1.clone(), limit);
                }
                Self::new(
                    self.0
                        .mul_checked(&r.1)
                        .sub_checked(&r.0.mul_checked(&self.1)),
                    self.1.mul_checked(&r.1),
                    limit,
                )
            }
            Op::Mul => Self::new(self.0.mul_checked(&r.0), self.1.mul_checked(&r.1), limit),
            Op::Div => Self::new(self.0.mul_checked(&r.1), self.1.mul_checked(&r.0), limit),
        }
    }
    fn canonical(&self) -> (Int, Int) {
        reduce(self.0.clone(), self.1.clone())
    }
}

// Nonnegative inputs. Keep the fractional part proper after each operation.
// For a sum the carry is at most one. For products use a single div_rem.
impl Mixed {
    fn split(p: Pair) -> Self {
        let Pair(n, d) = p;
        if n < d {
            return Self {
                whole: ZERO,
                part: Pair(n, d),
            };
        }
        let (whole, rest) = n.div_rem(&d);
        Self {
            whole,
            part: Pair(rest, d),
        }
    }
    fn join(&self) -> Pair {
        if self.whole.is_zero() {
            return self.part.clone();
        }
        Pair(
            self.whole
                .mul_checked(&self.part.1)
                .add_checked(&self.part.0),
            self.part.1.clone(),
        )
    }
    fn op(&self, r: &Self, op: Op, limit: usize) -> Self {
        if matches!(op, Op::Sub) {
            let mut whole = self.whole.sub_checked(&r.whole);
            let mut part = self.part.op(&r.part, Op::Sub, limit);
            if part.0.is_negative() {
                part.0.accumulate(&part.1, false);
                whole.accumulate(&ONE, true);
            }
            Self { whole, part }
        } else if matches!(op, Op::Add) {
            let mut whole = self.whole.add_checked(&r.whole);
            let mut part = self.part.add(&r.part, limit);
            if part.0 >= part.1 {
                part.0.accumulate(&part.1, true);
                whole.accumulate(&ONE, false);
            }
            Self { whole, part }
        } else {
            Self::split(self.join().op(&r.join(), op, limit))
        }
    }
}

fn int(value: u64) -> Int {
    Int::from_magnitude(false, value.into())
}

fn pair(whole: u64, num: u64, den: u64) -> Pair {
    let n = int(whole).mul_checked(&int(den)).add_checked(&int(num));
    Pair::new(n, int(den), 0)
}

fn main() {
    println!(
        "bytes pair {} mixed {} (without heap)",
        size_of::<Pair>(),
        size_of::<Mixed>()
    );
    println!(
        "case | pair eager | mixed eager | pair lazy64 | mixed lazy64 | pair lazy128 | mixed lazy128 (ns/op median)"
    );
    for (name, op) in [
        ("thirds", Op::Add),
        ("different", Op::Add),
        ("large whole", Op::Add),
        ("512-bit whole", Op::Add),
        ("wide product of denominators", Op::Add),
        ("subtract", Op::Sub),
        ("multiply", Op::Mul),
        ("divide", Op::Div),
        ("chain", Op::Add),
    ] {
        let inputs: Vec<_> = (1..=96)
            .map(|i| match name {
                "thirds" => (pair(i, 1, 3), pair(i + 5, 2, 3)),
                "large whole" => (pair(u64::MAX - i, 1, 3), pair(u64::MAX - i * 2, 3, 7)),
                "subtract" => (pair(i + 5, 1, 3 + i % 11), pair(i, 1, 5 + i % 13)),
                "512-bit whole" => {
                    let wide = |den| {
                        let mut p = pair(i, 1, den);
                        p.0.accumulate(&p.1.shift_checked(511_u64, true), false);
                        p
                    };
                    (wide(3), wide(7))
                }
                "wide product of denominators" => {
                    (pair(i, 1, (1 << 34) + 3), pair(i + 1, 1, (1 << 34) + 5))
                }
                "chain" => (
                    pair(0, 1, 3),
                    pair(0, 1, [3, 6, 9, 10, 12, 15][i as usize % 6]),
                ),
                _ => (pair(i, 1, 3 + i % 11), pair(i + 3, 1, 5 + i % 13)),
            })
            .collect();
        let mixed: Vec<_> = inputs
            .iter()
            .map(|(a, b)| (Mixed::split(a.clone()), Mixed::split(b.clone())))
            .collect();
        let chain = name == "chain";
        let run = |mode: usize, check: bool| {
            let limit = mode / 2;
            let mut values = Vec::new();
            if mode % 2 == 0 {
                let mut acc = Pair(ZERO, ONE);
                for (a, b) in black_box(&inputs) {
                    acc = black_box(if chain { &acc } else { a }).op(b, op, limit);
                    black_box(&acc);
                    if check {
                        values.push(acc.canonical());
                    }
                }
            } else {
                let mut acc = Mixed::split(Pair(ZERO, ONE));
                for (a, b) in black_box(&mixed) {
                    acc = black_box(if chain { &acc } else { a }).op(b, op, limit);
                    black_box(&acc);
                    if check {
                        values.push(acc.join().canonical());
                    }
                }
            }
            values
        };
        let expected = run(0, true);
        for mode in 0..6 {
            assert_eq!(run(mode, true), expected);
            for _ in 0..10 {
                run(mode, false);
            }
        }
        let mut times: [Vec<f64>; 6] = std::array::from_fn(|_| vec![]);
        let repeats = if name == "wide product of denominators" {
            10
        } else {
            200
        };
        for round in 0..18 {
            for j in 0..6 {
                let mode = (round + j) % 6;
                let start = Instant::now();
                for _ in 0..repeats {
                    run(mode, false);
                }
                times[mode]
                    .push(start.elapsed().as_nanos() as f64 / (repeats * inputs.len()) as f64);
            }
        }
        print!("{name}");
        for mut t in times {
            t.sort_by(f64::total_cmp);
            print!(" | {:.1} [{:.1}-{:.1}]", (t[8] + t[9]) / 2., t[4], t[13]);
        }
        println!();
    }
}
