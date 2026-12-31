//! Lanes: what the machine does to many numbers at once is a loop here, docs/language/lanes.md.

use super::Machine;
use crate::layout::Scalar;

/// A number type and how many of it there are, or none for a number alone.
type Lane = (Scalar, usize);

pub struct Lanes {
    how: How,
    arguments: Vec<(Lane, u32)>,
    gives: Lane,
}

#[derive(Clone, Copy)]
enum How {
    Splat,
    Load,
    Store,
    Swizzle,
    ZipLow,
    ZipHigh,
    Even,
    Odd,
    Cast,
    Bits,
    Signs,
    Shl,
    Shr,
    /// Each lane of two values: what comes out of two numbers.
    Each(Each),
    Fold(Each),
}

#[derive(Clone, Copy)]
enum Each {
    Add,
    Sub,
    Mul,
    Div,
    And,
    Or,
    Xor,
    Min,
    Max,
    Eq,
    Lt,
    Le,
    AddSat,
    SubSat,
    Halves,
    Sqrt,
    Trunc,
}

impl Lanes {
    pub fn new(
        name: &str,
        kinds: &[Lane],
        gives: Lane,
        starts: impl Iterator<Item = u32>,
    ) -> Option<Lanes> {
        let how = match name {
            "splat" => How::Splat,
            "lanes_load" => How::Load,
            "lanes_store" => How::Store,
            "lanes_swizzle" => How::Swizzle,
            "lanes_zip_low" => How::ZipLow,
            "lanes_zip_high" => How::ZipHigh,
            "lanes_unzip_even" => How::Even,
            "lanes_unzip_odd" => How::Odd,
            "lanes_cast" => How::Cast,
            "lanes_bits" => How::Bits,
            "lanes_signs" => How::Signs,
            "lanes_shl" => How::Shl,
            "lanes_shr" => How::Shr,
            "lanes_add" => How::Each(Each::Add),
            "lanes_sub" => How::Each(Each::Sub),
            "lanes_mul" => How::Each(Each::Mul),
            "lanes_div" => How::Each(Each::Div),
            "lanes_and" => How::Each(Each::And),
            "lanes_or" => How::Each(Each::Or),
            "lanes_xor" => How::Each(Each::Xor),
            "lanes_min" => How::Each(Each::Min),
            "lanes_max" => How::Each(Each::Max),
            "lanes_eq" => How::Each(Each::Eq),
            "lanes_lt" => How::Each(Each::Lt),
            "lanes_le" => How::Each(Each::Le),
            "lanes_add_sat" => How::Each(Each::AddSat),
            "lanes_sub_sat" => How::Each(Each::SubSat),
            "lanes_evens" => How::Each(Each::Halves),
            "lanes_sqrt" => How::Each(Each::Sqrt),
            "lanes_trunc" => How::Each(Each::Trunc),
            "reduce_add" => How::Fold(Each::Add),
            "reduce_mul" => How::Fold(Each::Mul),
            "reduce_and" => How::Fold(Each::And),
            "reduce_or" => How::Fold(Each::Or),
            "reduce_min" => How::Fold(Each::Min),
            "reduce_max" => How::Fold(Each::Max),
            _ => return None,
        };
        Some(Lanes { how, arguments: kinds.iter().copied().zip(starts).collect(), gives })
    }
}

impl Each {
    fn of(self, kind: Scalar, a: i64, b: i64) -> i64 {
        let truth = |yes: bool| kind.cut(-(yes as i64));
        match self {
            Each::And => return a & b,
            Each::Or => return a | b,
            Each::Xor => return kind.cut(a ^ b),
            _ => {}
        }
        if kind.is_float() {
            let (x, y) = (kind.real(a), kind.real(b));
            return match self {
                Each::Add => kind.float(x + y),
                Each::Sub => kind.float(x - y),
                Each::Mul => kind.float(x * y),
                Each::Div => kind.float(x / y),
                // The second one, where neither is less than the other.
                Each::Min => {
                    if x < y {
                        a
                    } else {
                        b
                    }
                }
                Each::Max => {
                    if x > y {
                        a
                    } else {
                        b
                    }
                }
                Each::Eq => truth(x == y),
                Each::Lt => truth(x < y),
                Each::Le => truth(x <= y),
                Each::Sqrt => kind.float(x.sqrt()),
                _ => kind.float(x.trunc()),
            };
        }
        let (x, y) = (kind.wide(a), kind.wide(b));
        match self {
            Each::Add => kind.cut(a.wrapping_add(b)),
            Each::Sub => kind.cut(a.wrapping_sub(b)),
            Each::Mul => kind.cut(a.wrapping_mul(b)),
            Each::Min => {
                if x < y {
                    a
                } else {
                    b
                }
            }
            Each::Max => {
                if x > y {
                    a
                } else {
                    b
                }
            }
            Each::Eq => truth(x == y),
            Each::Lt => truth(x < y),
            Each::Le => truth(x <= y),
            Each::AddSat | Each::SubSat => {
                let sum = if matches!(self, Each::AddSat) { x + y } else { x - y };
                let bits = kind.size() * 8;
                let (least, most) = if kind.is_signed() {
                    (-(1i128 << (bits - 1)), (1i128 << (bits - 1)) - 1)
                } else {
                    (0, (1i128 << bits) - 1)
                };
                sum.clamp(least, most) as i64
            }
            Each::Halves => {
                let half = |all: i64| match kind {
                    Scalar::I64 => all as i32 as i64,
                    _ => all as u32 as i64,
                };
                half(a).wrapping_mul(half(b))
            }
            // The library has these for floats only, and the first ones are done above.
            Each::Div | Each::Sqrt | Each::Trunc | Each::And | Each::Or | Each::Xor => {
                unreachable!("no operator of integers")
            }
        }
    }
}

impl Machine {
    fn lane(&self, kind: Scalar, at: usize, i: usize) -> i64 {
        kind.cut(self.read(at + i * kind.size() as usize, kind.size()))
    }

    pub fn lanes(&mut self, how: u32, to: usize, from: usize) {
        let one = &self.lanes[how as usize];
        let how = one.how;
        let ((into, many), arguments) = (one.gives, &one.arguments);
        let place = |i: usize| from + arguments[i].1 as usize;
        let ((kind, count), a) = (arguments[0].0, place(0));
        let b = if arguments.len() > 1 { place(1) } else { a };
        let last = if arguments.len() > 2 { place(2) } else { b };
        let mask = arguments.get(1).map_or(kind, |one| one.0.0);
        let size = kind.size() as usize;
        let mut out: Vec<i64> = Vec::with_capacity(many);
        match how {
            How::Splat => out.resize(many, self.word(a)),
            How::Load | How::Store => {
                // The list is behind a reference, and `at` says which item is the first.
                let (list, at) =
                    if let How::Load = how { (self.word(a), b) } else { (self.word(b), last) };
                let (first, items) = (self.word(list as usize), self.word(list as usize + 8));
                let at = self.word(at);
                let lanes = if let How::Load = how { many } else { count };
                if at < 0 || at + lanes as i64 > items {
                    self.stop(&format!("{lanes} lanes from {at} of {items}"));
                }
                let there = first as usize + at as usize * into.size() as usize;
                if let How::Store = how {
                    let there = first as usize + at as usize * size;
                    return self.copy(a, there, count * size);
                }
                return self.copy(there, to, many * into.size() as usize);
            }
            How::Swizzle => {
                for i in 0..many {
                    let which = self.lane(mask, b, i) as usize;
                    out.push(if which < count { self.lane(kind, a, which) } else { 0 });
                }
            }
            How::ZipLow | How::ZipHigh => {
                let from = if let How::ZipLow = how { 0 } else { count / 2 };
                for i in 0..count {
                    let place = if i % 2 == 0 { a } else { b };
                    out.push(self.lane(kind, place, from + i / 2));
                }
            }
            How::Even | How::Odd => {
                let odd = matches!(how, How::Odd) as usize;
                for i in 0..count {
                    let (place, i) = if i < count / 2 { (a, i) } else { (b, i - count / 2) };
                    out.push(self.lane(kind, place, i * 2 + odd));
                }
            }
            How::Cast => {
                for i in 0..many {
                    let value = self.lane(kind, a, i);
                    out.push(match (kind.is_float(), into.is_float()) {
                        (false, false) => into.cut(value),
                        (true, true) => into.float(kind.real(value)),
                        (false, true) if into == Scalar::F32 => {
                            (kind.wide(value) as f32).to_bits() as i64
                        }
                        (false, true) => into.float(kind.wide(value) as f64),
                        (true, false) => into.cut(kind.real(value) as i64),
                    });
                }
            }
            How::Bits => return self.copy(a, to, count * size),
            How::Signs => {
                // One word for every 32 bytes, with the highest bit of each lane.
                let each = 32 / size;
                for (i, first) in (0..count).step_by(each).enumerate() {
                    let lanes = first..count.min(first + each);
                    let bit = |j: usize| {
                        (self.lane(kind, a, j) as u64 >> (size * 8 - 1) & 1) << (j - first)
                    };
                    let word = lanes.map(bit).fold(0, |all, bit| all | bit);
                    let room = (count * size - i * 32).min(8);
                    self.write(to + i * 32, room as u32, word as i64);
                }
                return;
            }
            How::Shl | How::Shr => {
                let by = self.word(b) as u32;
                let whole = if size == 8 { u64::MAX } else { (1 << (size * 8)) - 1 };
                for i in 0..count {
                    let value = self.lane(kind, a, i) as u64;
                    let moved =
                        if let How::Shl = how { value << by } else { (value & whole) >> by };
                    out.push(kind.cut(moved as i64));
                }
            }
            How::Each(each) => {
                for i in 0..count {
                    out.push(each.of(kind, self.lane(kind, a, i), self.lane(kind, b, i)));
                }
            }
            How::Fold(each) => {
                // In pairs, so that floats are rounded as on every machine.
                let mut all: Vec<i64> = (0..count).map(|i| self.lane(kind, a, i)).collect();
                while all.len() > 1 {
                    let half = all.len() / 2;
                    all = (0..half).map(|i| each.of(kind, all[i], all[i + half])).collect();
                }
                return self.put(to, all[0]);
            }
        }
        for (i, value) in out.into_iter().enumerate() {
            self.write(to + i * into.size() as usize, into.size(), value);
        }
    }
}
