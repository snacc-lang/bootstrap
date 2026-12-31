//! Places: where something stands, and how it is read and written there.

use super::{AROUND, Lower, round};
use crate::layout::{Form, Scalar};
use crate::machine::step::{Slot, Step};
use crate::typed::{K, LocalId, X};
use crate::types::{STR, Ty, Type};

#[derive(Clone, Copy)]
pub enum Place {
    /// A name of this frame. A number fills its slot.
    Slot(Slot),
    /// A part of one, where numbers are packed.
    Frame(Slot),
    /// So many bytes behind the address in a slot.
    Far(Slot, u32),
}

impl Place {
    fn plus(self, by: u32) -> Place {
        match self {
            Place::Slot(at) | Place::Frame(at) => Place::Frame(at + by),
            Place::Far(at, plus) => Place::Far(at, plus + by),
        }
    }
}

impl Lower<'_> {
    pub fn place(&mut self, x: &X) -> Place {
        match &x.kind {
            K::Local(id) => self.local(*id),
            K::Global(id) => {
                let to = self.room(8);
                self.emit(Step::Global { to, id: *id as u32 });
                Place::Far(to, 0)
            }
            K::Deref(of) => {
                let (at, plus) = self.address(of);
                Place::Far(at, plus)
            }
            K::Part(of, variant, field) => {
                let place = self.place(of);
                let layout = self.layout(of.ty);
                let Form::Cases { cases, .. } = &layout.form else {
                    unreachable!("a part of {}", self.world.show(of.ty))
                };
                place.plus(cases[*variant][*field].1)
            }
            K::Index(of, which) => self.item(of, which, x.ty),
            K::Temp(id, of) => {
                let to = self.slots[*id];
                self.eval(of, to);
                Place::Slot(to)
            }
            // What comes from somewhere stands on top.
            _ => {
                let size = self.size(x.ty);
                let to = self.room(size);
                self.eval(x, to);
                Place::Slot(to)
            }
        }
    }

    fn local(&mut self, id: LocalId) -> Place {
        let slot = self.slots[id];
        let home = self.locals[id].frame;
        if home == self.frame {
            return Place::Slot(slot);
        }
        let mut at = AROUND;
        let mut frame = self.around[self.frame - 1];
        while frame != home {
            let to = self.room(8);
            self.emit(Step::LoadWord { to, at, plus: AROUND });
            at = to;
            frame = self.around[frame - 1];
        }
        Place::Far(at, slot)
    }

    /// The slot with an address, and how much further the place is.
    pub fn address(&mut self, x: &X) -> (Slot, u32) {
        if let K::Arith(op, a, b) = &x.kind
            && matches!(op, crate::syntax::tree::Op::Add | crate::syntax::tree::Op::AddWraps)
            && let K::Number { value, .. } = b.kind
            && (0..1 << 30).contains(&value)
        {
            let (at, plus) = self.address(a);
            return (at, plus + value as u32);
        }
        if let K::Address(of) = &x.kind
            && let Place::Far(at, plus) = self.place_again(of)
        {
            return (at, plus);
        }
        (self.slot(x), 0)
    }

    /// The place behind an `&`, when it is no slot of this frame.
    fn place_again(&mut self, of: &X) -> Place {
        fn is_far(lower: &Lower, x: &X) -> bool {
            match &x.kind {
                K::Local(id) => lower.locals[*id].frame != lower.frame,
                K::Global(_) | K::Deref(_) => true,
                K::Index(of, _) => {
                    !matches!(lower.world.types.see(of.ty), Type::Named(decl, _)
                        if decl == lower.world.program.built.array)
                        || is_far(lower, of)
                }
                K::Part(of, ..) => is_far(lower, of),
                _ => false,
            }
        }
        if is_far(self, of) { self.place(of) } else { Place::Slot(0) }
    }

    fn item(&mut self, of: &X, which: &X, ty: Ty) -> Place {
        let place = self.place(of);
        let layout = self.layout(of.ty);
        let stride = self.size(ty);
        if let Form::Array(_, count) = layout.form {
            if let K::Number { value, .. } = which.kind
                && (0..count as i64).contains(&value)
            {
                return place.plus(value as u32 * stride);
            }
            let at = self.room(8);
            self.point(place, at);
            let index = self.slot(which);
            let stride = stride.try_into().expect("items of an array are small");
            self.emit(Step::Within { to: at, at, index, stride, count: count as u32 });
            return Place::Far(at, 0);
        }
        let stride = if self.world.types.see(of.ty) == self.world.types.see(STR) {
            1
        } else {
            stride.max(1)
        };
        let to = self.room(8);
        let index = self.slot(which);
        self.emit(match place {
            Place::Slot(list) | Place::Frame(list) => Step::Item { to, list, index, stride },
            Place::Far(at, plus) => {
                let plus = plus.try_into().expect("lists stand near the start of a value");
                Step::ItemAt { to, at, index, stride, plus }
            }
        });
        Place::Far(to, 0)
    }

    /// Puts the address of a place into a slot.
    pub fn point(&mut self, place: Place, to: Slot) {
        self.emit(match place {
            Place::Slot(plus) | Place::Frame(plus) => Step::Here { to, plus },
            Place::Far(from, 0) => Step::Move { to, from },
            Place::Far(a, plus) => Step::AddNumber { to, a, value: plus as i32 },
        });
    }

    /// Reads what stands at a place.
    pub fn fetch(&mut self, place: Place, ty: Ty, to: Slot) {
        let size = self.size(ty);
        if size == 0 {
            return;
        }
        let Some(of) = self.scalar(ty) else {
            match place {
                Place::Slot(from) | Place::Frame(from) => {
                    if from != to {
                        self.emit(Step::Copy { to, from, size });
                    }
                }
                Place::Far(at, plus) => {
                    self.emit(Step::LoadMany { to, at, plus, size });
                }
            }
            return;
        };
        match (place, size) {
            (Place::Slot(from), _) if !of.is_signed() || size == 8 => {
                if from != to {
                    self.emit(Step::Move { to, from });
                }
            }
            (Place::Frame(from), 8) => {
                self.emit(Step::Move { to, from });
            }
            (Place::Slot(from) | Place::Frame(from), _) => {
                self.emit(Step::Unpack { of, to, from });
            }
            (Place::Far(at, plus), 8) => {
                self.emit(Step::LoadWord { to, at, plus });
            }
            (Place::Far(at, plus), 1) if of == Scalar::U8 => {
                self.emit(Step::LoadByte { to, at, plus });
            }
            (Place::Far(at, plus), _) => {
                self.emit(Step::Load { of, to, at, plus });
            }
        }
    }

    /// Writes what stands in a slot to a place.
    pub fn store(&mut self, place: Place, ty: Ty, from: Slot) {
        let size = self.size(ty);
        if size == 0 {
            return;
        }
        let scalar = self.scalar(ty);
        self.emit(match (place, scalar) {
            (Place::Slot(to), Some(_)) => Step::Move { to, from },
            (Place::Frame(to), Some(_)) if size == 8 => Step::Move { to, from },
            (Place::Frame(to), Some(of)) => Step::Pack { of, to, from },
            (Place::Slot(to) | Place::Frame(to), None) => Step::Copy { to, from, size },
            (Place::Far(at, plus), Some(_)) if size == 8 => Step::StoreWord { at, plus, from },
            (Place::Far(at, plus), Some(Scalar::U8)) => Step::StoreByte { at, plus, from },
            (Place::Far(at, plus), Some(of)) => Step::Store { of, at, plus, from },
            (Place::Far(at, plus), None) => Step::StoreMany { at, plus, from, size },
        });
    }

    /// Works a value out where it belongs, which nobody reads before.
    pub fn put(&mut self, x: &X, place: Place) {
        self.aside(|lower| {
            let size = lower.size(x.ty);
            let whole = lower.scalar(x.ty).is_none() || size == 8;
            match place {
                Place::Slot(to) => lower.eval(x, to),
                Place::Frame(to) if whole => lower.eval(x, to),
                _ if lower.scalar(x.ty).is_some() => {
                    let from = lower.slot(x);
                    lower.store(place, x.ty, from);
                }
                _ => {
                    let from = lower.room(round(size));
                    lower.eval(x, from);
                    lower.store(place, x.ty, from);
                }
            }
        });
    }
}
