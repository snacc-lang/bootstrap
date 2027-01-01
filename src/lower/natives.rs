//! What `raw` and `bits` give: docs/language/raw.md. Most of it is one step.

use super::places::Place;
use super::{Lower, round};
use crate::layout::{Form, Scalar};
use crate::machine::lanes::Lanes;
use crate::machine::step::{Counted, Slot, Step};
use crate::refuse;
use crate::typed::{K, X};
use crate::world::Border;

impl Lower<'_> {
    pub fn native(&mut self, name: &str, all: &[X], x: &X, to: Slot) {
        if name.starts_with("lanes_") || name.starts_with("reduce_") || name == "splat" {
            return self.lanes(name, all, x, to);
        }
        match name {
            "address" => self.eval(&all[0], to),
            "point" => self.eval(&all[0], to),
            "read" => {
                let place = Place::Far(self.slot(&all[0]), 0);
                self.fetch(place, x.ty, to);
            }
            "word" => {
                let (at, plus) = self.address(&all[0]);
                self.emit(Step::LoadWord { to, at, plus });
            }
            "len" => {
                let (at, plus) = self.address(&all[0]);
                self.emit(Step::LoadWord { to, at, plus: plus + 8 });
            }
            "byte" => {
                let (at, plus) = self.address(&all[0]);
                self.emit(Step::LoadByte { to, at, plus });
            }
            "put" | "write" | "back" => {
                let (at, plus) = self.address(&all[0]);
                self.put(&all[1], Place::Far(at, plus));
            }
            "blank" => {}
            "view" => {
                self.eval(&all[0], to);
                self.eval(&all[1], to + 8);
                // A list has its room too, which is what it holds.
                if self.size(x.ty) > 16 {
                    self.emit(Step::Move { to: to + 16, from: to + 8 });
                }
            }
            "drop" | "isolated" => self.effect(&all[0]),
            "copy" => {
                let from = self.slot(&all[0]);
                let to = self.slot(&all[1]);
                let size = self.slot(&all[2]);
                self.emit(Step::Transfer { from, to, size });
            }
            "text" => {
                self.eval(&all[0], to);
                self.eval(&all[1], to + 8);
            }
            "size_of" => {
                let item = self.item_type(&all[0]);
                let size = self.size(item).max(1);
                self.number(to, size as i64);
            }
            "owns" => {
                let item = self.item_type(&all[0]);
                let owns = self.world.moves(item);
                self.number(to, owns as i64);
            }
            "tag" => {
                let of = self.world.pointed(all[0].ty);
                let whole = X::new(K::Deref(all[0].clone().of()), of, x.at);
                let from = self.tag(&whole);
                self.emit(Step::Move { to, from });
            }
            "hash" => {
                let at = self.slot(&all[0]);
                let ty = self.world.pointed(all[0].ty);
                let ty = self.world.types.bare(ty);
                self.emit(Step::Hash { to, at, ty });
            }
            "equal" => {
                let same = K::Same(all[0].clone().of(), all[1].clone().of());
                self.eval(&X::new(same, x.ty, x.at), to);
            }
            "and" | "or" | "xor" => {
                let (a, b) = self.slots(&all[0], &all[1]);
                self.emit(match name {
                    "and" => Step::And { to, a, b },
                    "or" => Step::Or { to, a, b },
                    _ => Step::Xor { to, a, b },
                });
            }
            "shl" | "shr" => {
                let of = self.scalar(x.ty).expect("a number");
                let bits = of.size() as u8 * 8;
                let (a, b) = self.slots(&all[0], &all[1]);
                self.emit(match name {
                    "shl" => Step::Shl { bits, to, a, b },
                    _ => Step::Shr { bits, to, a, b },
                });
                self.cut(of, to);
            }
            "not" => {
                let of = self.scalar(x.ty).expect("a number");
                let a = self.slot(&all[0]);
                let b = self.room(8);
                self.number(b, -1);
                self.emit(Step::Xor { to, a, b });
                self.cut(of, to);
            }
            "truncate" => {
                let from = self.slot(&all[0]);
                let of = self.scalar(x.ty).expect("a number");
                self.emit(Step::Cut { of, to, from });
            }
            "fits" => {
                let from = self.scalar(all[0].ty).expect("a number");
                let into = self.scalar(all[1].ty).expect("a number");
                let a = self.slot(&all[0]);
                self.emit(Step::Fits { from, into, to, a });
            }
            "leading" | "trailing" | "trunc" | "sqrt" | "high" => {
                let (a, b) = self.slots(&all[0], all.last().expect("one at least"));
                let how = match name {
                    "leading" => Counted::Leading,
                    "trailing" => Counted::Trailing,
                    "trunc" => Counted::Trunc,
                    "sqrt" => Counted::Sqrt,
                    _ => Counted::High,
                };
                self.emit(Step::Count { how, to, a, b });
            }
            "system" => {
                let from = self.room(7 * 8);
                for (i, one) in all.iter().enumerate() {
                    self.eval(one, from + i as u32 * 8);
                }
                self.emit(Step::System { to, from });
            }
            "fetch_add" => {
                let at = self.slot(&all[0]);
                let new = self.slot(&all[1]);
                self.emit(Step::Exchange { at, to, new, old: new, adds: true });
            }
            "compare_swap" => {
                let at = self.slot(&all[0]);
                let old = self.slot(&all[1]);
                let new = self.slot(&all[2]);
                self.emit(Step::Exchange { at, to, new, old, adds: false });
            }
            // One thread, whose block is that of the program.
            "heap" | "base" => {
                let block = self.world.machine.block();
                self.number(to, block as i64);
            }
            "block_size" => self.number(to, crate::machine::BLOCK as i64),
            "machine" => self.number(to, crate::machine::system::ELF),
            "limit" | "frame" | "stack_size" | "threaded" | "linked" | "has_aes" | "has_sha" => {
                self.number(to, 0)
            }
            // A function of C, or the clock of the kernel. There is none here, so nobody comes to it.
            "foreign" => {
                self.emit(Step::Never);
            }
            _ => refuse!(x.at, "`{name}` of the machine"),
        }
    }

    /// Does what stands for a function of core.
    pub fn border(&mut self, one: Border, all: &[(usize, X)], to: Slot) {
        let slots: Vec<Slot> = all.iter().map(|(_, x)| self.slot(x)).collect();
        match one {
            Border::Allocate => {
                self.emit(Step::Reserve { to, size: slots[0] });
            }
            Border::Free => {}
            Border::Remap => self.number(to, 0),
            Border::Transfer => {
                self.emit(Step::Transfer { from: slots[0], to: slots[1], size: slots[2] });
            }
            Border::Trace => {
                self.emit(Step::Trace);
            }
        }
    }

    fn cut(&mut self, of: Scalar, at: Slot) {
        if of.size() < 8 {
            self.emit(Step::Cut { of, to: at, from: at });
        }
    }

    /// The type of the items behind a reference to a list or an array.
    fn item_type(&mut self, of: &X) -> crate::types::Ty {
        let all = self.world.pointed(of.ty);
        match self.world.item_of(all) {
            Some(item) => item,
            None => refuse!(of.at, "items of {}", self.world.show(all)),
        }
    }

    /// All lanes at once are a loop here. The arguments stand one after the other.
    fn lanes(&mut self, name: &str, all: &[X], x: &X, to: Slot) {
        let mut starts = Vec::new();
        let mut kinds = Vec::new();
        for one in all {
            let size = self.size(one.ty);
            // Room for a whole word behind the last lane.
            starts.push(self.room(round(size) + 8));
            kinds.push(self.lane_type(one.ty));
        }
        for (one, &at) in all.iter().zip(&starts) {
            self.eval(one, at);
        }
        let gives = self.lane_type(x.ty);
        let from = starts.first().copied().unwrap_or(0);
        let Some(lanes) = Lanes::new(name, &kinds, gives, starts.iter().map(|at| at - from)) else {
            refuse!(x.at, "`{name}` of the machine")
        };
        let how = self.world.machine.keep_lanes(lanes);
        self.emit(Step::Lanes { how, to, from });
    }

    /// The type of each lane and how many there are. A number alone has none.
    fn lane_type(&mut self, of: crate::types::Ty) -> (Scalar, usize) {
        let of = self.world.pointed(of);
        let layout = self.layout(of);
        match layout.form {
            Form::Array(item, count) => (self.scalar(item).expect("lanes are numbers"), count),
            Form::List(item) => (self.scalar(item).expect("lanes are numbers"), 0),
            _ => (layout.scalar.unwrap_or(Scalar::I64), 0),
        }
    }
}
