//! Types as numbers. Each type is there once, so two are the same when their numbers are. A type
//! that is not known yet is a variable, and `unite` finds out what it stands for.

use std::collections::HashMap;

use crate::program::DeclId;
use crate::syntax::name::Name;

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct Ty(pub u32);

/// An integer type: `bits` and whether it goes below 0.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Int {
    pub bits: u8,
    pub signed: bool,
}

pub const I64: Int = Int { bits: 64, signed: true };
pub const U8: Int = Int { bits: 8, signed: false };
pub const U64: Int = Int { bits: 64, signed: false };

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Type {
    Int(Int),
    /// A float of 32 or 64 bits.
    Float(u8),
    Str,
    Never,
    Named(DeclId, &'static [Ty]),
    /// Nobody is there for a part without a name.
    Tuple(&'static [(Option<Name>, Ty)]),
    Ref(bool, Ty),
    Function(&'static [Ty], Ty),
    Any(DeclId, &'static [Ty]),
    /// A number where a type parameter is a value, or the number of a variant.
    Value(i64),
    /// The type parameter of the body that is typed, with what it stands for. Generic code treats
    /// a value of it as one that moves, also when it is a number.
    Param(Name, Ty),
    Var(u32),
}

pub const INT: Ty = Ty(0);
pub const BYTE: Ty = Ty(1);
pub const FLOAT: Ty = Ty(2);
pub const STR: Ty = Ty(3);
pub const UNIT: Ty = Ty(4);
pub const NEVER: Ty = Ty(5);
pub const WORD: Ty = Ty(6);

#[derive(Default)]
pub struct Types {
    all: Vec<Type>,
    numbers: HashMap<Type, Ty>,
    /// What each variable stands for.
    vars: Vec<Option<Ty>>,
    /// The variables that were settled, so that an attempt can be taken back.
    trail: Vec<u32>,
    /// What a `T is` around the current line said about type parameters.
    pub learned: Vec<(Name, Ty)>,
}

impl Types {
    pub fn new() -> Types {
        let mut out = Types::default();
        for one in [
            Type::Int(I64),
            Type::Int(U8),
            Type::Float(64),
            Type::Str,
            Type::Tuple(&[]),
            Type::Never,
            Type::Int(U64),
        ] {
            out.make(one);
        }
        out
    }

    pub fn make(&mut self, one: Type) -> Ty {
        if let Some(&number) = self.numbers.get(&one) {
            return number;
        }
        let number = Ty(self.all.len() as u32);
        self.all.push(one);
        self.numbers.insert(one, number);
        number
    }

    pub fn named(&mut self, of: DeclId, arguments: Vec<Ty>) -> Ty {
        self.make(Type::Named(of, arguments.leak()))
    }

    pub fn reference(&mut self, changes: bool, of: Ty) -> Ty {
        self.make(Type::Ref(changes, of))
    }

    pub fn open(&mut self) -> Ty {
        self.vars.push(None);
        self.make(Type::Var(self.vars.len() as u32 - 1))
    }

    /// The type behind a variable, as far as it is known.
    pub fn plain(&self, mut of: Ty) -> Ty {
        while let Type::Var(var) = self.all[of.0 as usize] {
            match self.vars[var as usize] {
                Some(next) => of = next,
                None => break,
            }
        }
        of
    }

    /// What a type is made of, behind variables and type parameters.
    pub fn see(&self, of: Ty) -> Type {
        let mut now = self.plain(of);
        while let Type::Param(name, stands) = self.all[now.0 as usize] {
            let learned = self.learned.iter().rev().find(|(one, _)| *one == name);
            now = self.plain(learned.map_or(stands, |(_, it)| *it));
        }
        self.all[now.0 as usize]
    }

    /// The type parameter that this is, unless a test said what it stands for.
    pub fn rigid(&self, of: Ty) -> bool {
        match self.all[self.plain(of).0 as usize] {
            Type::Param(name, _) => match self.learned.iter().rev().find(|(one, _)| *one == name) {
                Some((_, it)) => self.rigid(*it),
                None => true,
            },
            _ => false,
        }
    }

    /// Notes what a test said about a type parameter.
    pub fn learn(&mut self, of: Ty, is: Ty) {
        if let Type::Param(name, _) = self.all[self.plain(of).0 as usize] {
            self.learned.push((name, is));
        }
    }

    pub fn is_open(&self, of: Ty) -> bool {
        matches!(self.all[self.plain(of).0 as usize], Type::Var(_))
    }

    /// The type with each part replaced by `by`.
    fn map(&mut self, of: Ty, by: &mut impl FnMut(&mut Types, Ty) -> Ty) -> Ty {
        let each = |types: &mut Types, all: &[Ty], by: &mut dyn FnMut(&mut Types, Ty) -> Ty| {
            all.iter().map(|&one| by(types, one)).collect::<Vec<_>>()
        };
        let one = match self.all[of.0 as usize] {
            Type::Named(name, all) if !all.is_empty() => {
                Type::Named(name, each(self, all, by).leak())
            }
            Type::Any(name, all) if !all.is_empty() => Type::Any(name, each(self, all, by).leak()),
            Type::Tuple(all) if !all.is_empty() => {
                let all: Vec<_> = all.iter().map(|&(name, one)| (name, by(self, one))).collect();
                Type::Tuple(all.leak())
            }
            Type::Ref(changes, one) => Type::Ref(changes, by(self, one)),
            Type::Function(all, gives) => {
                let all = each(self, all, by);
                Type::Function(all.leak(), by(self, gives))
            }
            _ => return of,
        };
        self.make(one)
    }

    /// The type as everybody outside of this body knows it: without variables and parameters.
    pub fn bare(&mut self, of: Ty) -> Ty {
        let now = self.plain(of);
        match self.all[now.0 as usize] {
            Type::Param(_, stands) => self.bare(stands),
            _ => self.map(now, &mut |types, one| types.bare(one)),
        }
    }

    pub fn has_open(&self, of: Ty) -> bool {
        match self.see(of) {
            Type::Var(_) => true,
            Type::Named(_, all) | Type::Any(_, all) => all.iter().any(|&one| self.has_open(one)),
            Type::Tuple(all) => all.iter().any(|&(_, one)| self.has_open(one)),
            Type::Ref(_, one) => self.has_open(one),
            Type::Function(all, gives) => {
                all.iter().any(|&one| self.has_open(one)) || self.has_open(gives)
            }
            _ => false,
        }
    }

    /// Makes two types one, or says that they never are, and then nothing is left of the attempt.
    pub fn unite(&mut self, one: Ty, other: Ty) -> bool {
        let mark = self.trail.len();
        let fine = self.join(one, other);
        if !fine {
            self.back(mark);
        }
        fine
    }

    /// Whether `unite` would do, without doing it.
    pub fn could(&mut self, one: Ty, other: Ty) -> bool {
        let mark = self.trail.len();
        let fine = self.join(one, other);
        self.back(mark);
        fine
    }

    fn back(&mut self, mark: usize) {
        for var in self.trail.drain(mark..) {
            self.vars[var as usize] = None;
        }
    }

    fn join(&mut self, one: Ty, other: Ty) -> bool {
        let (one, other) = (self.plain(one), self.plain(other));
        if one == other {
            return true;
        }
        for (var, to) in [(one, other), (other, one)] {
            if let Type::Var(var) = self.all[var.0 as usize] {
                self.vars[var as usize] = Some(to);
                self.trail.push(var);
                return true;
            }
        }
        let every = |types: &mut Types, a: &[Ty], b: &[Ty]| {
            a.len() == b.len() && a.iter().zip(b).all(|(&a, &b)| types.join(a, b))
        };
        match (self.see(one), self.see(other)) {
            (Type::Named(a, all), Type::Named(b, others))
            | (Type::Any(a, all), Type::Any(b, others)) => a == b && every(self, all, others),
            (Type::Tuple(all), Type::Tuple(others)) => {
                // A part without a name goes where one with a name is wanted.
                let same = |a: Option<Name>, b: Option<Name>| a == b || a.is_none() || b.is_none();
                all.len() == others.len()
                    && all.iter().zip(others).all(|(a, b)| same(a.0, b.0) && self.join(a.1, b.1))
            }
            (Type::Ref(a, of), Type::Ref(b, to)) => a == b && self.join(of, to),
            (Type::Function(all, gives), Type::Function(others, to)) => {
                every(self, all, others) && self.join(gives, to)
            }
            (a, b) => a == b,
        }
    }
}

impl Int {
    pub fn goes_into(self, other: Int) -> bool {
        if self.signed == other.signed {
            return self.bits <= other.bits;
        }
        !self.signed && self.bits < other.bits
    }

    /// Whether the number with these 64 bits, read as this type, is one of it.
    pub fn has(self, value: i128) -> bool {
        let (least, most) = self.limits();
        value >= least && value <= most
    }

    pub fn limits(self) -> (i128, i128) {
        if self.signed {
            (-(1 << (self.bits - 1)), (1 << (self.bits - 1)) - 1)
        } else {
            (0, (1 << self.bits) - 1)
        }
    }
}
