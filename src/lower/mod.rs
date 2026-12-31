//! Turns a typed body into steps. All names of a body have their slots before anything runs, and
//! what an expression needs on the way stands in a stack behind them.

mod calls;
mod choices;
mod natives;
mod places;
mod values;

use std::rc::Rc;

use crate::layout::{Layout, Scalar};
use crate::machine::step::{Slot, Step};
use crate::syntax::source::At;
use crate::typed::{Callee, K, Lambda, Local, Typed, X};
use crate::types::Ty;
use crate::world::World;

/// The frame around a function value stands in the first slot of every frame.
const AROUND: Slot = 0;
/// And what the function gives behind it.
pub const RESULT: Slot = 8;

/// Steps that jump to a place which is not known yet.
type Jumps = Vec<usize>;

pub struct Lower<'w> {
    world: &'w mut World,
    locals: Vec<Local>,
    around: Vec<usize>,
    /// Where each local name stands in its frame.
    slots: Vec<Slot>,
    frame: usize,
    top: Slot,
    /// How far the frame reaches.
    most: Slot,
    steps: Vec<Step>,
    places: Vec<At>,
    at: At,
    loops: Vec<Round>,
    /// The function values that are not lowered yet.
    waiting: Vec<(u32, Rc<Lambda>)>,
}

/// The jumps out of a loop, and those to its next round.
#[derive(Default)]
struct Round {
    outs: Jumps,
    nexts: Jumps,
}

/// The slots of a call: of its arguments, and the first one behind them.
pub struct Window {
    pub arguments: Vec<Slot>,
    pub end: Slot,
}

pub fn round(size: u32) -> u32 {
    size.div_ceil(8) * 8
}

impl World {
    pub fn window(&mut self, arguments: &[Ty], gives: Ty) -> Window {
        let mut end = RESULT + round(self.layout(gives).size);
        let mut out = Vec::new();
        for &one in arguments {
            out.push(end);
            end += round(self.layout(one).size);
        }
        Window { arguments: out, end }
    }

    /// The number of a function for certain types, which has no steps before its first call.
    pub fn function(&mut self, callee: &Callee) -> u32 {
        let params = callee.params.iter().map(|&(name, ty)| (name, self.types.bare(ty))).collect();
        let callee = Callee { params, ..callee.clone() };
        self.machine.function(callee)
    }

    /// Types and lowers a function that is called for the first time.
    pub fn prepare(&mut self, id: u32) {
        let callee = self.machine.functions[id as usize].callee.clone();
        let callee = callee.expect("a function value has its steps from the start");
        let typed = self.typed(&callee);
        self.lower(id, &typed);
    }

    pub fn lower(&mut self, id: u32, typed: &Typed) {
        let mut one = Lower {
            world: self,
            locals: typed.locals.clone(),
            around: typed.around.clone(),
            slots: vec![0; typed.locals.len()],
            frame: 0,
            top: 0,
            most: 0,
            steps: Vec::new(),
            places: Vec::new(),
            at: typed.body.at,
            loops: Vec::new(),
            waiting: Vec::new(),
        };
        one.body(id, 0, &typed.parameters, &typed.body, typed.gives);
        while let Some((id, lambda)) = one.waiting.pop() {
            one.body(id, lambda.frame, &lambda.parameters, &lambda.body, lambda.gives);
        }
    }
}

impl Lower<'_> {
    fn body(&mut self, id: u32, frame: usize, parameters: &[usize], body: &X, gives: Ty) {
        let kinds: Vec<Ty> = parameters.iter().map(|&one| self.locals[one].ty).collect();
        let window = self.world.window(&kinds, gives);
        for (&one, slot) in parameters.iter().zip(window.arguments) {
            self.slots[one] = slot;
        }
        self.top = window.end;
        for one in 0..self.locals.len() {
            if self.locals[one].frame == frame && !parameters.contains(&one) {
                self.slots[one] = self.top;
                self.top += round(self.size(self.locals[one].ty));
            }
        }
        self.frame = frame;
        self.most = self.top;
        self.eval(body, RESULT);
        self.emit(Step::Return);
        let steps = std::mem::take(&mut self.steps);
        let places = std::mem::take(&mut self.places);
        self.world.machine.add(id, steps, places, self.most);
    }

    fn emit(&mut self, step: Step) -> usize {
        self.steps.push(step);
        self.places.push(self.at);
        self.steps.len() - 1
    }

    fn emit_jump(&mut self, step: Step) -> Jumps {
        vec![self.emit(step)]
    }

    /// Lets these jumps come here.
    fn land(&mut self, jumps: Jumps) {
        for one in jumps {
            let by = (self.steps.len() - one) as i32;
            self.steps[one].aim(by);
        }
    }

    fn jump_back(&mut self, to: usize) {
        let by = to as i32 - self.steps.len() as i32;
        self.emit(Step::Jump { by });
    }

    fn layout(&mut self, of: Ty) -> Rc<Layout> {
        self.world.layout(of)
    }

    fn size(&mut self, of: Ty) -> u32 {
        self.layout(of).size
    }

    fn scalar(&mut self, of: Ty) -> Option<Scalar> {
        self.layout(of).scalar
    }

    /// Room on top, until whoever began the line takes it back.
    fn room(&mut self, size: u32) -> Slot {
        let at = self.top;
        self.top += round(size.max(8));
        self.most = self.most.max(self.top);
        at
    }

    /// Does something whose room nobody needs afterwards.
    fn aside<T>(&mut self, work: impl FnOnce(&mut Self) -> T) -> T {
        let top = self.top;
        let out = work(self);
        self.top = top;
        out
    }

    fn number(&mut self, to: Slot, value: i64) {
        match i32::try_from(value) {
            Ok(value) => self.emit(Step::Number { to, value }),
            Err(_) => {
                self.emit(Step::Wide { to, low: value as u32, high: (value >> 32) as u32 })
            }
        };
    }

    /// Does what an expression does, without its value.
    fn effect(&mut self, x: &X) {
        self.aside(|lower| {
            let size = lower.size(x.ty);
            let to = lower.room(size);
            lower.eval(x, to);
        });
    }
}

impl X {
    /// Whether this only reads names, so that it is looked at after the other arguments of a call.
    fn is_named(&self) -> bool {
        match &self.kind {
            K::Local(_) | K::Global(_) | K::Number { .. } => true,
            K::Deref(of) | K::Part(of, ..) | K::Address(of) => of.is_named(),
            K::Index(of, which) => of.is_named() && which.is_named(),
            _ => false,
        }
    }

    /// Whether this surely changes no local name.
    fn is_calm(&self) -> bool {
        match &self.kind {
            K::Number { .. } | K::Float(_) | K::Local(_) | K::Global(_) => true,
            K::Deref(of) | K::Part(of, ..) | K::Neg(of) | K::Convert { of, .. } => of.is_calm(),
            K::Index(a, b) | K::Arith(_, a, b) | K::Compare(_, a, b) => a.is_calm() && b.is_calm(),
            K::Address(of) => of.is_calm(),
            K::Native(_, all) => all.iter().all(X::is_calm),
            _ => false,
        }
    }
}
