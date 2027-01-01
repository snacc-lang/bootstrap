//! The loop.

use super::system::{CLONE, EXECVE, EXIT};
use super::{HEAP, MARGIN};
use crate::layout::Scalar;
use crate::machine::step::{Counted, Step};
use crate::syntax::name::Name;
use crate::syntax::tree::Op;
use crate::types::Ty;
use crate::world::{Value, World};

impl World {
    /// Calls a function with words, and gives the word that comes back.
    pub fn invoke(&mut self, function: u32, arguments: &[i64], result: usize) -> i64 {
        let window = self.machine.top();
        let first = 8 + result.div_ceil(8) * 8;
        for (i, &one) in arguments.iter().enumerate() {
            self.machine.put(window + first + i * 8, one);
        }
        self.go(function, window);
        self.machine.word(window + 8)
    }

    fn go(&mut self, function: u32, frame: usize) {
        let before = self.machine.now;
        if self.machine.starts[function as usize] == 0 {
            self.prepare(function);
        }
        let start = self.machine.starts[function as usize] as usize;
        self.run(start, frame);
        self.machine.now = before;
    }

    /// Where the value of a constant stands. The first one who asks has it worked out.
    pub fn global_at(&mut self, id: usize) -> usize {
        let typed = match &self.globals[id].value {
            Value::At(at) => return *at,
            Value::Typed(typed) => typed.clone(),
        };
        let function = self.machine.reserve();
        self.lower(function, &typed);
        let size = self.layout(typed.gives).size as usize;
        let window = self.machine.top();
        self.go(function, window);
        let at = self.machine.allocate(size.max(8));
        // A number stands in a slot as it does in memory, and the bytes behind it are free.
        self.machine.copy(window + 8, at, size);
        self.globals[id].value = Value::At(at);
        at
    }

    /// The number that a constant is.
    pub fn number_at(&mut self, id: usize) -> i64 {
        let at = self.global_at(id);
        let of = self.layout(self.globals[id].ty).scalar.unwrap_or(Scalar::I64);
        of.cut(self.machine.read(at, of.size()))
    }

    /// The function behind a call through an `any`.
    fn method(&mut self, site: u32, of: Ty) -> u32 {
        if let Some(&known) = self.machine.methods.get(&(site, of)) {
            return known;
        }
        let one = &self.machine.sites[site as usize];
        let (name, arguments, gives) = (one.name, one.arguments.clone(), one.gives);
        let mut callee = match self.member(of, name) {
            Some(callee) => callee,
            None if name == Name::new("str") => self.core_function("shown", of),
            None => self.machine.stop(&format!("{} has no {name}", self.show(of))),
        };
        let (parameters, to) = self.signature(&mut callee);
        for (one, other) in parameters.into_iter().skip(1).zip(arguments) {
            self.types.unite(one, other);
        }
        self.types.unite(to, gives);
        let id = self.function(&callee);
        self.machine.methods.insert((site, of), id);
        id
    }

    /// Finds the pieces that are free again, between two steps: then all that the program holds
    /// stands in its frames, in its constants and its strings, or in a piece that those lead to.
    fn collect(&mut self, pc: usize, fp: usize) {
        self.machine.now = Some((pc, fp));
        let top = self.machine.top();
        let constants = self.globals.iter().filter_map(|one| match one.value {
            Value::At(at) => Some(at),
            Value::Typed(_) => None,
        });
        let texts = self.machine.texts.iter().map(|&(at, _)| at);
        let words = self.machine.memory[..top].as_chunks::<8>().0;
        let words = words.iter().map(|&word| u64::from_le_bytes(word) as usize);
        self.machine.heap.collect(&self.machine.memory, words.chain(constants).chain(texts));
    }

    /// Runs from a step on until the function that it belongs to gives its result.
    fn run(&mut self, mut pc: usize, mut fp: usize) {
        let depth = self.machine.frames.len();
        macro_rules! get {
            ($slot:expr) => {
                self.machine.word(fp + $slot as usize)
            };
        }
        macro_rules! set {
            ($slot:expr, $value:expr) => {{
                let value = $value;
                self.machine.put(fp + $slot as usize, value)
            }};
        }
        macro_rules! stop {
            ($($why:tt)*) => {{
                self.machine.now = Some((pc, fp));
                self.machine.stop(&format!($($why)*))
            }};
        }
        macro_rules! checked {
            ($to:expr, $value:expr) => {
                match $value {
                    Some(value) => set!($to, value),
                    None => stop!("an integer overflow"),
                }
            };
        }
        macro_rules! jump {
            ($by:expr, $when:expr) => {
                if $when {
                    pc = pc.wrapping_add_signed($by as isize);
                    continue;
                }
            };
        }
        // Enters a function whose frame begins at a slot.
        macro_rules! call {
            ($window:expr, $function:expr) => {{
                let function = $function as usize;
                if self.machine.starts[function] == 0 {
                    self.machine.now = Some((pc, fp));
                    self.prepare(function as u32);
                }
                self.machine.frames.push((pc as u32 + 1, fp));
                fp += $window as usize;
                if fp > HEAP - MARGIN {
                    stop!("a stack overflow");
                }
                pc = self.machine.starts[function] as usize;
                continue;
            }};
        }
        // In front of every step that asks for memory.
        macro_rules! room {
            () => {
                if self.machine.heap.is_due() {
                    self.collect(pc, fp);
                }
            };
        }
        loop {
            match self.machine.steps[pc] {
                Step::Number { to, value } => set!(to, value as i64),
                Step::Wide { to, low, high } => set!(to, (high as i64) << 32 | low as i64),
                Step::Move { to, from } => set!(to, get!(from)),
                Step::Add { to, a, b } => checked!(to, get!(a).checked_add(get!(b))),
                Step::AddNumber { to, a, value } => {
                    checked!(to, get!(a).checked_add(value as i64))
                }
                Step::Sub { to, a, b } => checked!(to, get!(a).checked_sub(get!(b))),
                Step::Mul { to, a, b } => checked!(to, get!(a).checked_mul(get!(b))),
                Step::AddWraps { to, a, b } => set!(to, get!(a).wrapping_add(get!(b))),
                Step::SubWraps { to, a, b } => set!(to, get!(a).wrapping_sub(get!(b))),
                Step::Arith { op, of, to, a, b } => match arith(op, of, get!(a), get!(b)) {
                    Ok(value) => set!(to, value),
                    Err(why) => stop!("{why}"),
                },
                Step::Negate { of, to, a } => {
                    let value = get!(a);
                    if of.is_float() {
                        set!(to, of.float(-of.real(value)));
                    } else {
                        let value = -of.wide(value);
                        if !of.has(value) {
                            stop!("an integer overflow");
                        }
                        set!(to, value as i64);
                    }
                }
                Step::And { to, a, b } => set!(to, get!(a) & get!(b)),
                Step::Or { to, a, b } => set!(to, get!(a) | get!(b)),
                Step::Xor { to, a, b } => set!(to, get!(a) ^ get!(b)),
                Step::Shl { bits, to, a, b } => {
                    let by = get!(b) as u64;
                    if by >= bits as u64 {
                        stop!("a shift by {by} of {bits} bits");
                    }
                    set!(to, get!(a) << by);
                }
                Step::Shr { bits, to, a, b } => {
                    let by = get!(b) as u64;
                    if by >= bits as u64 {
                        stop!("a shift by {by} of {bits} bits");
                    }
                    set!(to, (get!(a) as u64 >> by) as i64);
                }
                Step::Cut { of, to, from } => set!(to, of.cut(get!(from))),
                Step::Convert { from, into, checked, to, a } => {
                    match convert(from, into, checked, get!(a)) {
                        Some(value) => set!(to, value),
                        None => stop!("a number that does not fit {into:?}"),
                    }
                }
                Step::Fits { from, into, to, a } => set!(to, into.has(from.wide(get!(a))) as i64),
                Step::Count { how, to, a, b } => {
                    let (a, b) = (get!(a), get!(b));
                    set!(
                        to,
                        match how {
                            Counted::Leading => a.leading_zeros() as i64,
                            Counted::Trailing => a.trailing_zeros() as i64,
                            Counted::High => {
                                ((a as u64 as u128 * b as u64 as u128) >> 64) as u64 as i64
                            }
                            Counted::Trunc => f64::from_bits(a as u64) as i64,
                            Counted::Sqrt => f64::from_bits(a as u64).sqrt().to_bits() as i64,
                        }
                    );
                }
                Step::Copy { to, from, size } => {
                    self.machine.copy(fp + from as usize, fp + to as usize, size as usize);
                }
                Step::Unpack { of, to, from } => {
                    set!(to, of.cut(self.machine.read(fp + from as usize, of.size())))
                }
                Step::Pack { of, to, from } => {
                    let value = get!(from);
                    self.machine.write(fp + to as usize, of.size(), value);
                }
                Step::LoadWord { to, at, plus } => {
                    set!(to, self.machine.word(get!(at) as usize + plus as usize))
                }
                Step::LoadByte { to, at, plus } => {
                    set!(to, self.machine.memory[get!(at) as usize + plus as usize] as i64)
                }
                Step::Load { of, to, at, plus } => {
                    let at = get!(at) as usize + plus as usize;
                    set!(to, of.cut(self.machine.read(at, of.size())));
                }
                Step::LoadMany { to, at, plus, size } => {
                    let from = get!(at) as usize + plus as usize;
                    self.machine.copy(from, fp + to as usize, size as usize);
                }
                Step::StoreWord { at, plus, from } => {
                    let value = get!(from);
                    self.machine.put(get!(at) as usize + plus as usize, value);
                }
                Step::StoreByte { at, plus, from } => {
                    let at = get!(at) as usize + plus as usize;
                    self.machine.memory[at] = get!(from) as u8;
                }
                Step::Store { of, at, plus, from } => {
                    let value = get!(from);
                    self.machine.write(get!(at) as usize + plus as usize, of.size(), value);
                }
                Step::StoreMany { at, plus, from, size } => {
                    let to = get!(at) as usize + plus as usize;
                    self.machine.copy(fp + from as usize, to, size as usize);
                }
                Step::Here { to, plus } => set!(to, (fp + plus as usize) as i64),
                Step::Item { to, list, index, stride } => {
                    let (index, count) = (get!(index), get!(list + 8));
                    if index as u64 >= count as u64 {
                        stop!("index {index} of {count}");
                    }
                    set!(to, get!(list) + index * stride as i64);
                }
                Step::ItemAt { to, at, index, stride, plus } => {
                    let list = get!(at) as usize + plus as usize;
                    let (index, count) = (get!(index), self.machine.word(list + 8));
                    if index as u64 >= count as u64 {
                        stop!("index {index} of {count}");
                    }
                    set!(to, self.machine.word(list) + index * stride as i64);
                }
                Step::Within { to, at, index, stride, count } => {
                    let index = get!(index);
                    if index as u64 >= count as u64 {
                        stop!("index {index} of {count}");
                    }
                    set!(to, get!(at) + index * stride as i64);
                }
                Step::Allocate { to, size } => {
                    room!();
                    set!(to, self.machine.allocate(size as usize) as i64)
                }
                Step::Reserve { to, size } => {
                    room!();
                    let size = get!(size) as usize;
                    set!(to, self.machine.allocate(size) as i64);
                }
                Step::Fresh { to, count, stride } => {
                    room!();
                    let at = match count {
                        0 => 0,
                        _ => self.machine.allocate((count * stride) as usize),
                    };
                    set!(to, at as i64);
                    set!(to + 8, count as i64);
                    set!(to + 16, count as i64);
                }
                Step::Text { to, text } => {
                    let (at, size) = self.machine.texts[text as usize];
                    set!(to, at as i64);
                    set!(to + 8, size as i64);
                }
                Step::Join { to, from, count } => {
                    room!();
                    let pieces = |i: u32| fp + (from + i * 16) as usize;
                    let sizes = (0..count).map(|i| self.machine.word(pieces(i) + 8) as usize);
                    let size: usize = sizes.sum();
                    let start = self.machine.allocate(size + 8) + 8;
                    let mut at = start;
                    for i in 0..count {
                        let (from, size) =
                            (self.machine.word(pieces(i)), self.machine.word(pieces(i) + 8));
                        self.machine.copy(from as usize, at, size as usize);
                        at += size as usize;
                    }
                    set!(to, start as i64);
                    set!(to + 8, size as i64);
                }
                Step::Transfer { from, to, size } => {
                    self.machine.copy(get!(from) as usize, get!(to) as usize, get!(size) as usize);
                }
                Step::Exchange { at, to, new, old, adds } => {
                    let at = get!(at) as usize;
                    let found = self.machine.word(at);
                    let new = get!(new);
                    if adds {
                        self.machine.put(at, found.wrapping_add(new));
                    } else if found == get!(old) {
                        self.machine.put(at, new);
                    }
                    set!(to, found);
                }
                Step::DeepCopy { to, at, ty } => {
                    room!();
                    self.machine.now = Some((pc, fp));
                    let from = get!(at) as usize;
                    self.copy(ty, from, fp + to as usize);
                }
                Step::Equal { to, a, b, ty } => {
                    self.machine.now = Some((pc, fp));
                    let same = self.equal(ty, get!(a) as usize, get!(b) as usize);
                    set!(to, same as i64);
                }
                Step::EqualText { to, a, b } => {
                    let same = self.machine.bytes(get!(a) as usize, 1)
                        == self.machine.bytes(get!(b) as usize, 1);
                    set!(to, same as i64);
                }
                Step::Hash { to, at, ty } => {
                    self.machine.now = Some((pc, fp));
                    let hash = self.hash(ty, get!(at) as usize);
                    set!(to, hash);
                }
                Step::Lanes { how, to, from } => {
                    self.machine.lanes(how, fp + to as usize, fp + from as usize);
                }
                Step::Global { to, id } => {
                    self.machine.now = Some((pc, fp));
                    let at = self.global_at(id as usize);
                    // The next time the address stands here itself.
                    self.machine.steps[pc] =
                        Step::Wide { to, low: at as u32, high: (at >> 32) as u32 };
                    continue;
                }
                Step::Jump { by } => jump!(by, true),
                Step::JumpTrue { a, by } => jump!(by, get!(a) != 0),
                Step::JumpFalse { a, by } => jump!(by, get!(a) == 0),
                Step::JumpLess { a, b, by } => jump!(by, get!(a) < get!(b)),
                Step::JumpAtLeast { a, b, by } => jump!(by, get!(a) >= get!(b)),
                Step::JumpSame { a, b, by } => jump!(by, get!(a) == get!(b)),
                Step::JumpDiffers { a, b, by } => jump!(by, get!(a) != get!(b)),
                Step::JumpLessNumber { a, value, by } => jump!(by, get!(a) < value as i64),
                Step::JumpAtLeastNumber { a, value, by } => jump!(by, get!(a) >= value as i64),
                Step::JumpSameNumber { a, value, by } => jump!(by, get!(a) == value as i64),
                Step::JumpDiffersNumber { a, value, by } => jump!(by, get!(a) != value as i64),
                Step::Switch { a, table } => {
                    jump!(self.machine.tables[table as usize][get!(a) as usize], true)
                }
                Step::Call { window, function } => call!(window, function),
                Step::CallValue { window, value } => {
                    let function = get!(value);
                    set!(window, get!(value + 8));
                    call!(window, function)
                }
                Step::CallAny { window, at, site } => {
                    let of = Ty(self.machine.word(get!(at) as usize + 8) as u32);
                    self.machine.now = Some((pc, fp));
                    let function = self.method(site, of);
                    call!(window, function)
                }
                Step::Return => {
                    if self.machine.frames.len() == depth {
                        return;
                    }
                    let (back, frame) = self.machine.frames.pop().expect("somebody called");
                    pc = back as usize;
                    fp = frame;
                    continue;
                }
                Step::System { to, from } => {
                    let all: [i64; 7] = std::array::from_fn(|i| get!(from + i as u32 * 8));
                    self.machine.now = Some((pc, fp));
                    // A program is started as Linux does it with `vfork`: this one goes on as the
                    // child, and when the other program runs it is back here as the parent.
                    if all[0] == CLONE {
                        self.machine.parent = Some((pc, fp, self.machine.frames.len(), to));
                        set!(to, 0);
                        pc += 1;
                        continue;
                    }
                    let parent = self.machine.parent;
                    let out = match parent {
                        Some(_) if all[0] == EXIT => -1,
                        _ => self.machine.system(all),
                    };
                    match parent {
                        Some((step, frame, calls, to))
                            if all[0] == EXIT || (all[0] == EXECVE && out == 0) =>
                        {
                            self.machine.parent = None;
                            self.machine.frames.truncate(calls);
                            (pc, fp) = (step, frame);
                            set!(to, self.machine.system.child());
                        }
                        _ => set!(to, out),
                    }
                }
                Step::Trace => {
                    self.machine.now = Some((pc, fp));
                    self.machine.trace();
                }
                Step::Never => stop!("a way that nobody can take"),
            }
            pc += 1;
        }
    }
}

/// An operator on two numbers of one type.
fn arith(op: Op, of: Scalar, a: i64, b: i64) -> Result<i64, &'static str> {
    if of.is_float() {
        let (x, y) = (of.real(a), of.real(b));
        // A 32 bit float is worked out with 64 bits and cut, which gives the same for these.
        return Ok(match op {
            Op::Add => of.float(x + y),
            Op::Sub => of.float(x - y),
            Op::Mul => of.float(x * y),
            Op::Div => of.float(x / y),
            Op::Less => (x < y) as i64,
            Op::More => (x > y) as i64,
            Op::AtMost => (x <= y) as i64,
            Op::AtLeast => (x >= y) as i64,
            Op::Same => (x == y) as i64,
            Op::Differs => (x != y) as i64,
            _ => return Err("an operator that floats do not have"),
        });
    }
    let (x, y) = (of.wide(a), of.wide(b));
    let out = match op {
        Op::Add => x + y,
        Op::Sub => x - y,
        Op::Mul => x * y,
        Op::Div | Op::Rem if y == 0 => return Err("a division by zero"),
        Op::Div => x / y,
        Op::Rem => x % y,
        Op::AddWraps => return Ok(of.cut(a.wrapping_add(b))),
        Op::SubWraps => return Ok(of.cut(a.wrapping_sub(b))),
        Op::MulWraps => return Ok(of.cut(a.wrapping_mul(b))),
        Op::Less => (x < y) as i128,
        Op::More => (x > y) as i128,
        Op::AtMost => (x <= y) as i128,
        Op::AtLeast => (x >= y) as i128,
        Op::Same => (x == y) as i128,
        Op::Differs => (x != y) as i128,
    };
    if op.compares() || of.has(out) { Ok(out as i64) } else { Err("an integer overflow") }
}

fn convert(from: Scalar, into: Scalar, checked: bool, value: i64) -> Option<i64> {
    match (from.is_float(), into.is_float()) {
        (true, true) => Some(into.float(from.real(value))),
        // One rounding, as the machine does it.
        (false, true) if into == Scalar::F32 => Some((from.wide(value) as f32).to_bits() as i64),
        (false, true) => Some(into.float(from.wide(value) as f64)),
        (true, false) => {
            let real = from.real(value).trunc();
            let whole = real as i128;
            (real.is_finite() && into.has(whole)).then_some(whole as i64)
        }
        (false, false) => {
            let value = from.wide(value);
            (!checked || into.has(value)).then_some(into.cut(value as i64))
        }
    }
}
