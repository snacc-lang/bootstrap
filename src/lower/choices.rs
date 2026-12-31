//! Conditions as jumps, and choices between ways.

use super::places::Place;
use super::{Jumps, Lower};
use crate::layout::{Form, Scalar};
use crate::machine::step::{Slot, Step};
use crate::syntax::tree::Op;
use crate::typed::{K, X};
use crate::types::UNIT;

/// From so many ways on, a table finds the one for a variant.
const MANY: usize = 4;

fn opposite(op: Op) -> Op {
    match op {
        Op::Less => Op::AtLeast,
        Op::AtLeast => Op::Less,
        Op::More => Op::AtMost,
        Op::AtMost => Op::More,
        Op::Same => Op::Differs,
        _ => Op::Same,
    }
}

fn turned(op: Op) -> Op {
    match op {
        Op::Less => Op::More,
        Op::More => Op::Less,
        Op::AtLeast => Op::AtMost,
        Op::AtMost => Op::AtLeast,
        other => other,
    }
}

impl Lower<'_> {
    /// Jumps away when the condition is `when`, and goes on when it is not.
    pub fn jump(&mut self, x: &X, when: bool) -> Jumps {
        let before = std::mem::replace(&mut self.at, x.at);
        let top = self.top;
        let out = self.jump_here(x, when);
        self.top = top;
        self.at = before;
        out
    }

    fn jump_here(&mut self, x: &X, when: bool) -> Jumps {
        match &x.kind {
            K::Number { value, .. } => {
                if (*value != 0) == when {
                    self.emit_jump(Step::Jump { by: 0 })
                } else {
                    Vec::new()
                }
            }
            K::Not(of) => self.jump(of, !when),
            K::And(a, b) => self.both([&**a, &**b].into_iter(), when, false),
            K::Or(a, b) => self.both([&**a, &**b].into_iter(), when, true),
            K::All(all) => self.both(all.iter(), when, false),
            K::Block(lines, value) => {
                for line in lines {
                    self.effect(line);
                }
                self.jump(value, when)
            }
            K::Compare(op, a, b) => self.compare(*op, a, b, when),
            K::Same(a, b) => self.same(a, b, when),
            K::Is(of, numbers) => self.jump_variant(of, numbers, when),
            _ => {
                let a = self.slot(x);
                self.emit_jump(if when {
                    Step::JumpTrue { a, by: 0 }
                } else {
                    Step::JumpFalse { a, by: 0 }
                })
            }
        }
    }

    /// Several conditions, where the first that is `ends` says what all of them are.
    fn both<'x>(&mut self, all: impl Iterator<Item = &'x X>, when: bool, ends: bool) -> Jumps {
        let mut early = Vec::new();
        for one in all {
            if one.ty == UNIT {
                self.effect(one);
            } else {
                early.extend(self.jump(one, ends));
            }
        }
        if when == ends {
            return early;
        }
        let out = self.emit_jump(Step::Jump { by: 0 });
        self.land(early);
        out
    }

    fn compare(&mut self, op: Op, a: &X, b: &X, when: bool) -> Jumps {
        let of = self.scalar(a.ty).expect("a number");
        let ordered = !matches!(op, Op::Same | Op::Differs);
        if of.is_float() || (of == Scalar::U64 && ordered) {
            let (a, b) = self.slots(a, b);
            let to = self.room(8);
            self.emit(Step::Arith { op, of, to, a, b });
            return self.emit_jump(if when {
                Step::JumpTrue { a: to, by: 0 }
            } else {
                Step::JumpFalse { a: to, by: 0 }
            });
        }
        let op = if when { op } else { opposite(op) };
        for (one, other, op) in [(a, b, op), (b, a, turned(op))] {
            if let K::Number { value, .. } = other.kind
                && let Ok(value) = i32::try_from(value)
                && value < i32::MAX
            {
                let a = self.slot(one);
                return self.emit_jump(match op {
                    Op::Less => Step::JumpLessNumber { a, value, by: 0 },
                    Op::AtMost => Step::JumpLessNumber { a, value: value + 1, by: 0 },
                    Op::AtLeast => Step::JumpAtLeastNumber { a, value, by: 0 },
                    Op::More => Step::JumpAtLeastNumber { a, value: value + 1, by: 0 },
                    Op::Same => Step::JumpSameNumber { a, value, by: 0 },
                    _ => Step::JumpDiffersNumber { a, value, by: 0 },
                });
            }
        }
        let (a, b) = self.slots(a, b);
        self.emit_jump(match op {
            Op::Less => Step::JumpLess { a, b, by: 0 },
            Op::More => Step::JumpLess { a: b, b: a, by: 0 },
            Op::AtLeast => Step::JumpAtLeast { a, b, by: 0 },
            Op::AtMost => Step::JumpAtLeast { a: b, b: a, by: 0 },
            Op::Same => Step::JumpSame { a, b, by: 0 },
            _ => Step::JumpDiffers { a, b, by: 0 },
        })
    }

    /// Whether what stands behind two references is the same.
    fn same(&mut self, a: &X, b: &X, when: bool) -> Jumps {
        let ty = self.world.pointed(a.ty);
        let layout = self.layout(ty);
        let own = self.world.own_equal(ty).is_some();
        if let (K::Address(a), K::Address(b)) = (&a.kind, &b.kind)
            && layout.scalar.is_some_and(|of| !of.is_float())
            && !matches!(layout.form, Form::Ref(_) | Form::Rc(_))
            && !own
        {
            return self.compare(Op::Same, a, b, when);
        }
        let (first, second) = (self.room(8), self.room(8));
        self.eval(a, first);
        self.eval(b, second);
        let to = self.room(8);
        let ty = self.world.types.bare(ty);
        self.emit(match layout.form {
            Form::Text => Step::EqualText { to, a: first, b: second },
            _ => Step::Equal { to, a: first, b: second, ty },
        });
        self.emit_jump(if when {
            Step::JumpTrue { a: to, by: 0 }
        } else {
            Step::JumpFalse { a: to, by: 0 }
        })
    }

    /// The number of the variant that stands somewhere, in a slot.
    pub fn tag(&mut self, of: &X) -> Slot {
        let layout = self.layout(of.ty);
        let Form::Cases { tag, .. } = layout.form else {
            unreachable!("{} has no variants", self.world.show(of.ty))
        };
        let place = self.place(of);
        let number = match (layout.scalar, tag) {
            (Some(Scalar::U8 | Scalar::U16), _) => {
                if let Place::Slot(at) = place {
                    return at;
                }
                layout.scalar
            }
            (_, 0) => None,
            (_, 1) => Some(Scalar::U8),
            _ => Some(Scalar::U16),
        };
        let to = self.room(8);
        match (number, place) {
            (None, _) => self.number(to, 0),
            (Some(of), Place::Slot(from) | Place::Frame(from)) => {
                self.emit(Step::Unpack { of, to, from });
            }
            (Some(Scalar::U8), Place::Far(at, plus)) => {
                self.emit(Step::LoadByte { to, at, plus });
            }
            (Some(of), Place::Far(at, plus)) => {
                self.emit(Step::Load { of, to, at, plus });
            }
        }
        to
    }

    fn jump_variant(&mut self, of: &X, numbers: &[usize], when: bool) -> Jumps {
        let a = self.tag(of);
        self.jump_tag(a, numbers, when)
    }

    fn jump_tag(&mut self, a: Slot, numbers: &[usize], when: bool) -> Jumps {
        if let [number] = numbers {
            let value = *number as i32;
            return self.emit_jump(if when {
                Step::JumpSameNumber { a, value, by: 0 }
            } else {
                Step::JumpDiffersNumber { a, value, by: 0 }
            });
        }
        let mut hits = Vec::new();
        for &number in numbers {
            hits.push(self.emit(Step::JumpSameNumber { a, value: number as i32, by: 0 }));
        }
        if when {
            return hits;
        }
        let out = self.emit_jump(Step::Jump { by: 0 });
        self.land(hits);
        out
    }

    pub fn choose(&mut self, arms: &[(X, X)], other: Option<&X>, to: Slot) {
        let table = self.table(arms);
        let switch = table.as_ref().map(|(of, _)| {
            let a = self.tag(of);
            (a, self.emit(Step::Never))
        });
        let mut starts = Vec::new();
        let mut ends = Vec::new();
        for (cond, value) in arms {
            starts.push(self.steps.len());
            let fails = match (switch, first_variant(cond)) {
                // The table comes in behind the first test.
                (Some((a, _)), Some((_, numbers))) => {
                    let mut fails = self.jump_tag(a, numbers, false);
                    *starts.last_mut().expect("it was pushed above") = self.steps.len();
                    let K::All(all) = &cond.kind else { unreachable!() };
                    let top = self.top;
                    fails.extend(self.both(all[1..].iter(), false, false));
                    self.top = top;
                    fails
                }
                _ => self.jump(cond, false),
            };
            self.eval(value, to);
            if !self.world.is_never(value.ty) {
                ends.push(self.emit(Step::Jump { by: 0 }));
            }
            self.land(fails);
        }
        let end = self.steps.len();
        match other {
            Some(other) => self.eval(other, to),
            None => {
                self.emit(Step::Never);
            }
        }
        self.land(ends);
        if let (Some((_, table)), Some((a, at))) = (table, switch) {
            let ways = table.iter().map(|way| way.map_or(end, |arm| starts[arm]) - at);
            let table = self.world.machine.table(ways.map(|by| by as i32).collect());
            self.steps[at] = Step::Switch { a, table };
        }
    }

    /// The place whose variant decides, and the first arm that each variant can take.
    fn table<'x>(&mut self, arms: &'x [(X, X)]) -> Option<(&'x X, Vec<Option<usize>>)> {
        if arms.len() < MANY {
            return None;
        }
        let (place, _) = first_variant(&arms[0].0)?;
        let layout = self.layout(place.ty);
        let Form::Cases { cases, .. } = &layout.form else { return None };
        let mut table = vec![None; cases.len()];
        for (i, (cond, _)) in arms.iter().enumerate() {
            match first_variant(cond) {
                Some((of, numbers)) if of.is_like(place) => {
                    for &number in numbers {
                        table[number].get_or_insert(i);
                    }
                }
                Some(_) => return None,
                None => {
                    for way in &mut table {
                        way.get_or_insert(i);
                    }
                }
            }
        }
        Some((place, table))
    }
}

/// The variants that a condition asks for before anything else.
fn first_variant(cond: &X) -> Option<(&X, &[usize])> {
    let K::All(all) = &cond.kind else { return None };
    match &all.first()?.kind {
        K::Is(of, numbers) => Some((of, numbers)),
        _ => None,
    }
}

impl X {
    /// Whether two expressions are the same simple place.
    fn is_like(&self, other: &X) -> bool {
        match (&self.kind, &other.kind) {
            (K::Local(a), K::Local(b)) | (K::Global(a), K::Global(b)) => a == b,
            (K::Deref(a), K::Deref(b)) => a.is_like(b),
            (K::Part(a, i, j), K::Part(b, k, l)) => i == k && j == l && a.is_like(b),
            _ => false,
        }
    }
}
