//! Numbers. A literal takes the type that is wanted, and an operand is widened before the work and
//! not after it.

use crate::check::Known;
use crate::refuse;
use crate::syntax::source::At;
use crate::syntax::tree::{E, Item, Kind, Op};
use crate::typed::{K, X};
use crate::types::{BYTE, FLOAT, INT, Int, Ty, Type, U8, WORD};
use crate::world::World;

/// The ways out of a block or a match, when each of them gives a value.
fn chosen(e: E) -> Vec<E> {
    match &e.kind {
        Kind::Block(lines) => {
            let mut out = Vec::new();
            for (i, line) in lines.iter().enumerate() {
                match line.kind {
                    Kind::Arm(_, value) => out.push(value),
                    _ if i + 1 == lines.len() && !out.is_empty() => out.push(line),
                    _ if lines.len() == 1 => return chosen(line),
                    _ => return Vec::new(),
                }
            }
            out
        }
        Kind::Match(_, arms) | Kind::MatchType(_, arms) => {
            arms.iter().map(|arm| arm.value).collect()
        }
        _ => Vec::new(),
    }
}

pub fn is_literal(e: E) -> bool {
    match &e.kind {
        Kind::Number(_) | Kind::Huge(_) | Kind::Float(_) => true,
        Kind::Neg(of) => is_literal(of),
        Kind::Operator(op, a, b) => !op.compares() && is_literal(a) && is_literal(b),
        _ => {
            let all = chosen(e);
            !all.is_empty() && all.into_iter().all(is_literal)
        }
    }
}

pub fn has_point(e: E) -> bool {
    match &e.kind {
        Kind::Float(_) => true,
        Kind::Neg(of) => has_point(of),
        Kind::Operator(_, a, b) => has_point(a) || has_point(b),
        _ => chosen(e).into_iter().any(has_point),
    }
}

/// Whether every number that is written there is one of this type.
fn fit(e: E, int: Int) -> bool {
    match &e.kind {
        Kind::Number(value) => int.has(*value as i128),
        Kind::Huge(_) => int.bits == 64 && !int.signed,
        Kind::Float(_) => false,
        Kind::Neg(of) => int.signed && fit(of, int),
        Kind::Operator(_, a, b) => fit(a, int) && fit(b, int),
        _ => chosen(e).into_iter().all(|one| fit(one, int)),
    }
}

/// Whether a typed value is still a number as it is written.
fn is_written(x: &X) -> bool {
    match &x.kind {
        K::Number { written, .. } => *written,
        K::Float(_) => true,
        K::Neg(of) => is_written(of),
        K::Arith(_, a, b) => is_written(a) && is_written(b),
        _ => false,
    }
}

impl World {
    /// Whether a number goes into another type by itself.
    pub fn goes(&self, have: Ty, want: Ty, e: E) -> bool {
        match (self.types.see(have), self.types.see(want)) {
            (Type::Float(one), Type::Float(other)) => one <= other || is_literal(e),
            (Type::Int(_), Type::Float(_)) => is_literal(e),
            (Type::Int(one), Type::Int(other)) => {
                one.goes_into(other) || is_literal(e) && fit(e, other)
            }
            _ => false,
        }
    }

    /// The same value as another type of number: a sum is worked out in that type.
    pub fn become_(&mut self, x: X, to: Ty) -> X {
        if self.types.see(x.ty) == self.types.see(to) {
            return X { ty: to, ..x };
        }
        let wrote = is_written(&x);
        let float = matches!(self.types.see(to), Type::Float(_));
        let kind = match x.kind {
            K::Number { value, written: true } if float => K::Float(value as f64),
            K::Number { value, written: true } => K::Number { value, written: true },
            K::Float(value) => K::Float(value),
            K::Neg(of) => K::Neg(self.become_(*of, to).of()),
            K::Arith(op, a, b) if !op.wraps() || wrote => {
                K::Arith(op, self.become_(*a, to).of(), self.become_(*b, to).of())
            }
            kind => K::Convert { of: X { kind, ..x }.of(), checked: false },
        };
        X { kind, ty: to, at: x.at }
    }

    /// The type that two sides of an operator meet in.
    fn together(&mut self, a: E, b: E, first: Ty, second: Ty) -> Ty {
        if self.types.see(first) == self.types.see(second) {
            return first;
        }
        if is_literal(b) && self.goes(second, first, b) {
            return first;
        }
        if is_literal(a) && self.goes(first, second, a) || self.goes(first, second, a) {
            return second;
        }
        if self.goes(second, first, b) {
            return first;
        }
        if is_literal(a) || is_literal(b) {
            return INT;
        }
        refuse!(a.at, "{} and {} in one operator", self.show(first), self.show(second))
    }

    pub fn operate(&mut self, at: At, op: Op, a: E, b: E, x: X) -> X {
        let mut y = self.look(b, None);
        y = self.follow(y);
        if !self.is_number(y.ty) {
            y = self.agree(b, y, x.ty);
        }
        let ty = self.together(a, b, x.ty, y.ty);
        let (x, y) = (self.agree(a, x, ty).of(), self.agree(b, y, ty).of());
        if op.compares() {
            return X::new(K::Compare(op, x, y), self.truth, at);
        }
        X::new(K::Arith(op, x, y), ty, at)
    }

    pub fn negate(&mut self, at: At, a: E, x: X, want: Option<Ty>) -> X {
        let ty = match want {
            Some(want) if self.is_number(want) && self.goes(x.ty, want, a) => want,
            _ => x.ty,
        };
        let x = self.agree(a, x, ty);
        X::new(K::Neg(x.of()), ty, at)
    }

    /// `u8(n)`, which panics when the number does not fit.
    pub fn convert(&mut self, at: At, to: Ty, items: &'static [Item]) -> X {
        let [Item { value, .. }] = items else { refuse!(at, "a conversion of more than one value") };
        let x = self.look(value, None);
        let mut x = self.follow(x);
        let both = |world: &World| {
            matches!((world.types.see(x.ty), world.types.see(to)), (Type::Int(_), Type::Int(_)))
        };
        if is_literal(value) && (self.goes(x.ty, to, value) || both(self)) {
            x = self.become_(x, to);
        }
        X::new(K::Convert { of: x.of(), checked: true }, to, at)
    }

    pub fn written(&self, value: i64, ty: Ty, at: At) -> X {
        X::new(K::Number { value, written: true }, ty, at)
    }

    /// The number that an expression is by itself, if it is one.
    pub fn number(&self, e: E) -> Option<X> {
        Some(match e.kind {
            Kind::Number(value) => self.written(value, INT, e.at),
            Kind::Huge(value) => self.written(value, WORD, e.at),
            Kind::Float(value) => X::new(K::Float(value), FLOAT, e.at),
            Kind::Character(value) => {
                X::new(K::Number { value: value as i64, written: false }, BYTE, e.at)
            }
            Kind::Name(name) if self.find(name).is_none() => {
                let Type::Value(value) = self.types.see(self.param(name)?) else { return None };
                self.written(value, INT, e.at)
            }
            _ => return None,
        })
    }

    pub fn is_byte(&self, of: Ty) -> bool {
        self.types.see(of) == Type::Int(U8)
    }

    pub fn is_known(&self, e: E) -> Option<Known> {
        match e.kind {
            Kind::Name(name) => {
                self.find(name).filter(|known| !matches!(known, Known::Local(_)))
            }
            _ => None,
        }
    }
}
