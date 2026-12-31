//! Values and lines.

use super::places::Place;
use super::{Lower, RESULT, Round, round};
use crate::layout::{Form, Scalar};
use crate::machine::step::{Slot, Step};
use crate::program::FileId;
use crate::refuse;
use crate::syntax::tree::{E, Function, Kind, Op};
use crate::typed::{Callee, K, X};
use crate::types::{Ty, Type};
use crate::world::World;

impl Lower<'_> {
    /// The slot that has a number. A name keeps its own.
    pub fn slot(&mut self, x: &X) -> Slot {
        let scalar = self.scalar(x.ty);
        let whole = scalar.is_some_and(|of| !of.is_signed() || of.size() == 8);
        match &x.kind {
            K::Local(id) if whole && self.locals[*id].frame == self.frame => self.slots[*id],
            K::Part(..) if scalar.is_some_and(|of| of.size() == 8) => {
                let place = self.place(x);
                if let Place::Frame(at) = place {
                    return at;
                }
                let to = self.room(8);
                self.fetch(place, x.ty, to);
                to
            }
            K::Temp(_, of) => self.slot(of),
            K::Call(callee, _) if self.world.border.contains_key(&ptr(callee)) => {
                let to = self.room(8);
                self.aside(|lower| lower.eval(x, to));
                to
            }
            K::Call(..) | K::CallValue(..) | K::CallAny(..) => {
                let window = self.call(x);
                self.top = window + RESULT + 8;
                window + RESULT
            }
            _ => {
                let to = self.room(8);
                self.aside(|lower| lower.eval(x, to));
                to
            }
        }
    }

    /// Two numbers. The first is copied when the way to the second could change it.
    pub fn slots(&mut self, a: &X, b: &X) -> (Slot, Slot) {
        let mut first = self.slot(a);
        if !b.is_calm() && matches!(a.kind, K::Local(_) | K::Part(..)) {
            let to = self.room(8);
            self.emit(Step::Move { to, from: first });
            first = to;
        }
        (first, self.slot(b))
    }

    /// Works a value out into a slot that nobody reads before.
    pub fn eval(&mut self, x: &X, to: Slot) {
        let before = std::mem::replace(&mut self.at, x.at);
        let top = self.top;
        self.eval_here(x, to);
        self.top = top;
        self.at = before;
    }

    fn eval_here(&mut self, x: &X, to: Slot) {
        match &x.kind {
            K::Nothing => {}
            K::Number { value, .. } => match self.scalar(x.ty) {
                Some(of) if of.is_float() => self.number(to, of.float(*value as f64)),
                _ => self.number(to, *value),
            },
            K::Float(value) => {
                let of = self.scalar(x.ty).unwrap_or(Scalar::F64);
                self.number(to, of.float(*value));
            }
            K::Text(text) => {
                let text = self.world.machine.text(text);
                self.emit(Step::Text { to, text });
            }
            K::Call(callee, all) if let Some(&one) = self.world.border.get(&ptr(callee)) => {
                self.border(one, all, to);
            }
            K::Call(..) | K::CallValue(..) | K::CallAny(..) => {
                let window = self.call(x);
                self.fetch(Place::Slot(window + RESULT), x.ty, to);
            }
            K::Native(name, all) => self.native(name.text(), all, x, to),
            K::Make(number, parts) => self.make(*number, parts, x.ty, to),
            K::Items(items) => self.items(items, x.ty, to),
            K::Join(parts) => {
                let from = self.room(parts.len() as u32 * 16);
                for (i, part) in parts.iter().enumerate() {
                    self.eval(part, from + i as u32 * 16);
                }
                self.emit(Step::Join { to, from, count: parts.len() as u32 });
            }
            K::Function(callee) => {
                let id = self.world.function(callee);
                self.number(to, id as i64);
                self.number(to + 8, 0);
            }
            K::Attribute(file, all) => self.attribute(*file, all, x, to),
            K::Lambda(lambda) => {
                let id = self.world.machine.reserve();
                self.waiting.push((id, lambda.clone()));
                self.number(to, id as i64);
                self.emit(Step::Here { to: to + 8, plus: 0 });
            }
            K::Any(of) => {
                let size = self.size(of.ty);
                self.emit(Step::Allocate { to, size });
                self.put(of, Place::Far(to, 0));
                let ty = self.world.types.bare(of.ty);
                self.number(to + 8, ty.0 as i64);
            }
            K::Rc(of) => {
                let size = self.size(of.ty);
                self.emit(Step::Allocate { to, size: size + 8 });
                // How many own it, which stays 1: whoever asks is told that nobody else does.
                self.aside(|lower| {
                    let from = lower.room(8);
                    lower.number(from, 1);
                    lower.emit(Step::StoreWord { at: to, plus: 0, from });
                });
                self.put(of, Place::Far(to, 8));
                self.emit(Step::AddNumber { to, a: to, value: 8 });
            }
            K::Copy(of) => {
                let place = self.place(of);
                self.copied(place, x.ty, to);
            }
            K::Convert { of, checked } => {
                let (from, into) = (self.scalar(of.ty), self.scalar(x.ty));
                let (Some(from), Some(into)) = (from, into) else {
                    refuse!(x.at, "a conversion of {}", self.world.show(of.ty))
                };
                let a = self.slot(of);
                self.emit(Step::Convert { from, into, checked: *checked, to, a });
            }
            K::Arith(op, a, b) => self.arith(*op, a, b, x.ty, to),
            K::Neg(of) => {
                let a = self.slot(of);
                let of = self.scalar(x.ty).expect("a number");
                self.emit(Step::Negate { of, to, a });
            }
            K::Compare(..) | K::Same(..) | K::Not(_) | K::Or(..) | K::Is(..) | K::All(_) => {
                let fails = self.jump(x, false);
                self.number(to, 1);
                let end = self.emit_jump(Step::Jump { by: 0 });
                self.land(fails);
                self.number(to, 0);
                self.land(end);
            }
            K::Address(of) => {
                let place = self.place(of);
                self.point(place, to);
            }
            K::Local(_) | K::Global(_) | K::Deref(_) | K::Part(..) | K::Index(..) => {
                let place = self.place(x);
                let kept = is_kept(x);
                if kept && self.world.moves(x.ty) {
                    // Nothing moves out of a constant.
                    self.copied(place, x.ty, to);
                } else {
                    self.fetch(place, x.ty, to);
                }
            }
            K::Temp(_, of) => self.eval(of, to),
            K::Let(id, of) => {
                let slot = self.slots[*id];
                self.eval(of, slot);
            }
            K::Set(place, of) => self.set(place, of),
            K::Block(lines, value) => {
                for line in lines {
                    self.effect(line);
                }
                self.eval(value, to);
            }
            K::Choose(arms, other) => self.choose(arms, other.as_deref(), to),
            K::Loop { body, next } => {
                let start = self.steps.len();
                self.loops.push(Round::default());
                self.effect(body);
                let round = self.loops.pop().expect("it was pushed above");
                self.land(round.nexts);
                if let Some(next) = next {
                    self.effect(next);
                }
                self.jump_back(start);
                self.land(round.outs);
            }
            K::Rounds(bodies) => {
                let mut outs = Vec::new();
                for body in bodies {
                    self.loops.push(Round::default());
                    self.effect(body);
                    let round = self.loops.pop().expect("it was pushed above");
                    self.land(round.nexts);
                    outs.extend(round.outs);
                }
                self.land(outs);
            }
            K::Break | K::Continue => {
                let jump = self.emit(Step::Jump { by: 0 });
                let round = self.loops.last_mut().expect("it stands in a loop");
                match x.kind {
                    K::Break => round.outs.push(jump),
                    _ => round.nexts.push(jump),
                }
            }
            K::Return(value) => {
                if let Some(value) = value {
                    self.eval(value, RESULT);
                }
                self.emit(Step::Return);
            }
        }
    }

    fn copied(&mut self, place: Place, ty: Ty, to: Slot) {
        if !self.world.moves(ty) {
            return self.fetch(place, ty, to);
        }
        let at = self.room(8);
        self.point(place, at);
        let ty = self.world.types.bare(ty);
        self.emit(Step::DeepCopy { to, at, ty });
    }

    fn arith(&mut self, op: Op, a: &X, b: &X, ty: Ty, to: Slot) {
        let of = self.scalar(ty).expect("a number");
        if of == Scalar::I64
            && let K::Number { value, .. } = b.kind
            && let Ok(value) = i32::try_from(value)
            && value != i32::MIN
            && matches!(op, Op::Add | Op::Sub)
        {
            let a = self.slot(a);
            let value = if op == Op::Add { value } else { -value };
            self.emit(Step::AddNumber { to, a, value });
            return;
        }
        let (a, b) = self.slots(a, b);
        self.emit(match (of, op) {
            (Scalar::I64, Op::Add) => Step::Add { to, a, b },
            (Scalar::I64, Op::Sub) => Step::Sub { to, a, b },
            (Scalar::I64, Op::Mul) => Step::Mul { to, a, b },
            (Scalar::I64 | Scalar::U64, Op::AddWraps) => Step::AddWraps { to, a, b },
            (Scalar::I64 | Scalar::U64, Op::SubWraps) => Step::SubWraps { to, a, b },
            _ => Step::Arith { op, of, to, a, b },
        });
    }

    fn make(&mut self, number: usize, parts: &[(usize, X)], ty: Ty, to: Slot) {
        let layout = self.layout(ty);
        let Form::Cases { tag, cases } = &layout.form else {
            unreachable!("{} is not made of parts", self.world.show(ty))
        };
        if layout.scalar.is_some() {
            return self.number(to, number as i64);
        }
        for (i, part) in parts {
            self.put(part, Place::Frame(to + cases[number][*i].1));
        }
        if *tag > 0 {
            self.aside(|lower| {
                let from = lower.room(8);
                lower.number(from, number as i64);
                let of = if *tag == 1 { Scalar::U8 } else { Scalar::U16 };
                lower.emit(Step::Pack { of, to, from });
            });
        }
    }

    fn items(&mut self, items: &[X], ty: Ty, to: Slot) {
        let layout = self.layout(ty);
        let (item, base) = match layout.form {
            Form::Array(item, _) => (item, Place::Frame(to)),
            Form::List(item) => (item, Place::Far(to, 0)),
            _ => unreachable!("{} has no items", self.world.show(ty)),
        };
        let mut stride = self.size(item);
        if let Form::List(_) = layout.form {
            stride = stride.max(1);
            self.emit(Step::Fresh { to, count: items.len() as u32, stride });
        }
        for (i, one) in items.iter().enumerate() {
            let by = i as u32 * stride;
            self.put(
                one,
                match base {
                    Place::Far(at, _) => Place::Far(at, by),
                    _ => Place::Frame(to + by),
                },
            );
        }
    }

    fn set(&mut self, to: &X, of: &X) {
        let ty = to.ty;
        // A number is only written once it is there.
        if let K::Local(id) = to.kind
            && self.locals[id].frame == self.frame
            && self.scalar(ty).is_some()
        {
            let slot = self.slots[id];
            return self.eval(of, slot);
        }
        let from = if self.scalar(ty).is_some() {
            self.slot(of)
        } else {
            let size = self.size(ty);
            let from = self.room(round(size));
            self.eval(of, from);
            from
        };
        let place = self.place(to);
        self.store(place, ty, from);
    }

    /// The attribute of the wanted type, if the source has one.
    fn attribute(&mut self, file: FileId, all: &'static [E], x: &X, to: Slot) {
        let ty = x.ty;
        let Type::Named(_, arguments) = self.world.types.see(ty) else { unreachable!() };
        let found = match self.world.types.see(arguments[0]) {
            Type::Named(wanted, _) => {
                all.iter().find(|one| self.world.attribute_of(file, one) == Some(wanted))
            }
            _ => None,
        };
        let made = match found {
            None => K::Make(1, Vec::new()),
            Some(one) => {
                let want = Some(arguments[0]);
                let typed = self
                    .world
                    .typed_value(file, Vec::new(), Vec::new(), |world| world.read(one, want));
                let ty = typed.gives;
                let global = self.world.global(typed);
                K::Make(0, vec![(0, X::new(K::Global(global), ty, x.at))])
            }
        };
        self.eval(&X::new(made, ty, x.at), to);
    }
}

fn ptr(callee: &Callee) -> *const Function {
    std::ptr::from_ref(callee.function)
}

/// Whether a place is part of a constant.
fn is_kept(x: &X) -> bool {
    match &x.kind {
        K::Global(_) => true,
        K::Part(of, ..) | K::Index(of, _) => is_kept(of),
        _ => false,
    }
}

impl World {
    /// The type of an attribute, or nothing for one that only the compiler reads.
    fn attribute_of(&self, file: FileId, e: E) -> Option<usize> {
        match &e.kind {
            Kind::Call(of, _) => self.attribute_of(file, of),
            Kind::Capital(name) => self.owner(file, *name).map(|(decl, _)| decl),
            Kind::Field(of, name) => {
                let Kind::Name(module) = of.kind else { return None };
                match self.program.entry(file, module)? {
                    crate::program::Entry::Module(home) => {
                        self.owner(home, *name).map(|(decl, _)| decl)
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }
}
