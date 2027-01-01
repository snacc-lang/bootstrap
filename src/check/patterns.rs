//! Patterns. A value that is taken gives its parts away, one that stays lends them, and one
//! behind `&mut` lends them to be changed.

use crate::check::{Known, numbers::is_literal};
use crate::refuse;
use crate::syntax::name::Name;
use crate::syntax::source::At;
use crate::syntax::tree::{Choice, E, Item, Kind, Op};
use crate::typed::{K, X};
use crate::types::{NEVER, Ty, Type, UNIT};
use crate::world::World;

#[derive(Clone, Copy, PartialEq)]
pub enum How {
    Taken,
    Kept,
    Changed,
}

impl World {
    pub fn let_(&mut self, x: X) -> (X, X) {
        let (ty, at) = (x.ty, x.at);
        let id = self.local(None, ty);
        (X::new(K::Let(id, x.of()), UNIT, at), X::new(K::Local(id), ty, at))
    }

    /// The place that is looked into, what has to run before, and what happens to it.
    pub fn looks(&mut self, value: E, before: &mut Vec<X>) -> (X, How) {
        let (of, changes, stays) = match value.kind {
            Kind::Borrow(changes, of) if changes || self.is_place(of) => (of, changes, true),
            _ => (value, false, self.is_place(value)),
        };
        if stays {
            let x = self.place(of);
            let x = self.unlent(x);
            return (self.held(x, before), if changes { How::Changed } else { How::Kept });
        }
        let x = self.read(value, None);
        let lends = self.is_reference(x.ty) || self.viewed(x.ty).is_some();
        let how = if lends { How::Kept } else { How::Taken };
        let x = if self.is_reference(x.ty) {
            let (set, held) = self.let_(x);
            before.push(set);
            self.unlent(held)
        } else {
            let (set, held) = self.let_(x);
            before.push(set);
            held
        };
        (x, how)
    }

    /// The same place, so that looking at it twice does nothing twice.
    fn held(&mut self, x: X, before: &mut Vec<X>) -> X {
        if x.is_simple() {
            return x;
        }
        let x = self.address(x, true);
        let (set, held) = self.let_(x);
        before.push(set);
        self.deref(held)
    }

    /// Adds what has to hold for a pattern, and the names that it binds in between.
    pub fn bind(&mut self, p: E, mut x: X, mut how: How, out: &mut Vec<X>) {
        match &p.kind {
            Kind::Blank | Kind::Others => return,
            Kind::Bind(name) => {
                let x = if self.is_reference(x.ty) || how == How::Taken {
                    x
                } else if how == How::Changed {
                    self.address(x, true)
                } else if self.moves(x.ty) {
                    self.address(x, false)
                } else {
                    x
                };
                self.bound(*name, x, out);
                return;
            }
            _ => {}
        }
        if self.is_reference(x.ty) || self.viewed(x.ty).is_some() {
            how = How::Kept;
            x = self.follow(x);
        }
        let at = p.at;
        match &p.kind {
            Kind::Literal(value) => {
                let test = match value.kind {
                    Kind::Text(_) => {
                        let text = self.read(value, None);
                        self.types.unite(x.ty, text.ty);
                        let (x, text) = (self.address(x, false), self.address(text, false));
                        X::new(K::Same(x.of(), text.of()), self.truth, at)
                    }
                    _ => self.against(Op::Same, x, value, at),
                };
                out.push(test);
            }
            Kind::Range(from, to, closed) => {
                out.push(self.against(Op::AtLeast, x.clone(), from, at));
                let op = if *closed { Op::AtMost } else { Op::Less };
                // An end that is left out can be one more than the type has.
                if !*closed && self.is_past(to, x.ty) {
                    return;
                }
                out.push(self.against(op, x, to, at));
            }
            Kind::Ways(ways) => out.push(self.ways(ways, x, how, at)),
            Kind::Tuple(items) => {
                if self.types.is_open(x.ty) {
                    let parts: Vec<_> =
                        items.iter().map(|item| (item.name, self.types.open())).collect();
                    let ty = self.types.make(Type::Tuple(parts.leak()));
                    self.types.unite(x.ty, ty);
                }
                self.bind_parts(items, x, 0, how, out);
            }
            Kind::Shape { path, items, .. } => {
                let number = self.variant_meant(path, x.ty, at);
                if self.cases(x.ty).len() > 1 {
                    out.push(X::new(K::Is(x.clone().of(), vec![number]), self.truth, at));
                }
                self.bind_parts(items, x, number, how, out);
            }
            other => refuse!(at, "the pattern {other:?}"),
        }
    }

    fn bound(&mut self, name: Name, x: X, out: &mut Vec<X>) {
        let at = x.at;
        // A way behind a `|` binds the names of the first one.
        let known = self.body.ways.iter().find(|(one, _)| *one == name).map(|(_, id)| *id);
        let id = match known {
            Some(id) => {
                self.types.unite(self.body.locals[id].ty, x.ty);
                self.body.scope.push((name, Known::Local(id)));
                id
            }
            None => self.local(Some(name), x.ty),
        };
        out.push(X::new(K::Let(id, x.of()), UNIT, at));
    }

    /// Compares a place with a number that is written.
    fn against(&mut self, op: Op, x: X, value: E, at: At) -> X {
        let Some(number) = self.number(value) else { refuse!(at, "a pattern that is no number") };
        let ty = x.ty;
        if self.types.is_open(ty) {
            self.types.unite(ty, number.ty);
        }
        let number = if is_literal(value) { self.become_(number, ty) } else { X { ty, ..number } };
        X::new(K::Compare(op, x.of(), number.of()), self.truth, at)
    }

    fn is_past(&self, to: E, ty: Ty) -> bool {
        match (&to.kind, self.types.see(ty)) {
            (Kind::Number(value), Type::Int(int)) => !int.has(*value as i128),
            _ => false,
        }
    }

    fn ways(&mut self, ways: &'static [E], x: X, how: How, at: At) -> X {
        // Variants alone are one test.
        let mut numbers = Vec::new();
        for way in ways {
            if let Kind::Shape { path, items, .. } = &way.kind
                && items.iter().all(|item| matches!(item.value.kind, Kind::Blank | Kind::Others))
                && !self.types.is_open(x.ty)
            {
                numbers.push(self.variant_meant(path, x.ty, at));
            }
        }
        if numbers.len() == ways.len() {
            return X::new(K::Is(x.of(), numbers), self.truth, at);
        }
        let outer = std::mem::take(&mut self.body.ways);
        let mut all: Option<X> = None;
        let mut names = Vec::new();
        for way in ways {
            let mark = self.body.scope.len();
            let mut tests = Vec::new();
            self.bind(way, x.clone(), how, &mut tests);
            names = self.body.scope.split_off(mark);
            for &(name, known) in &names {
                if let Known::Local(id) = known
                    && !self.body.ways.iter().any(|(one, _)| *one == name)
                {
                    self.body.ways.push((name, id));
                }
            }
            let one = X::new(K::All(tests), self.truth, at);
            all = Some(match all {
                Some(all) => X::new(K::Or(all.of(), one.of()), self.truth, at),
                None => one,
            });
        }
        self.body.ways = outer;
        self.body.scope.extend(names);
        all.expect("there are at least two")
    }

    fn bind_parts(
        &mut self,
        items: &'static [Item],
        x: X,
        number: usize,
        how: How,
        out: &mut Vec<X>,
    ) {
        let cases = self.cases(x.ty);
        let Some(case) = cases.get(number) else {
            refuse!(x.at, "a pattern with parts for {}", self.show(x.ty))
        };
        for (i, item) in items.iter().enumerate() {
            if matches!(item.value.kind, Kind::Others) {
                continue;
            }
            let place = match item.name {
                Some(name) => case.fields.iter().position(|field| field.0 == Some(name)),
                None => (i < case.fields.len()).then_some(i),
            };
            let Some(place) = place else { refuse!(x.at, "a pattern with too many parts") };
            let part = X::new(K::Part(x.clone().of(), number, place), case.fields[place].1, x.at);
            self.bind(item.value, part, how, out);
        }
    }

    /// The number of the variant that a pattern names. What is matched says the type.
    fn variant_meant(&mut self, path: &[Name], ty: Ty, at: At) -> usize {
        let name = path[path.len() - 1];
        if let Type::Named(decl, _) = self.types.see(ty)
            && let Some(number) = self.variant(decl, name)
        {
            return number;
        }
        let owner = match self.program.declared(self.body.file, path) {
            Some((decl, Some(name))) => self.variant(decl, name).map(|i| (self.real(decl), i)),
            Some((decl, None)) => Some((self.real(decl), 0)),
            None => {
                let mut home = self.body.file;
                for &one in &path[..path.len() - 1] {
                    if let Some(crate::program::Entry::Module(next)) = self.program.entry(home, one)
                    {
                        home = next;
                    }
                }
                self.owner(home, name)
            }
        };
        let Some((decl, number)) = owner else { refuse!(at, "the variant {name}") };
        let all = self.fresh(self.program.decls[decl].of).into_iter().map(|one| one.1).collect();
        let of = self.types.named(decl, all);
        if !self.types.unite(ty, of) {
            refuse!(at, "a pattern of {} for {}", self.show(of), self.show(ty));
        }
        number
    }

    /// `value is { ... }`
    pub fn choose(&mut self, value: E, arms: &'static [Choice], want: Option<Ty>, at: At) -> X {
        let mark = self.enter();
        let mut before = Vec::new();
        let (x, how) = self.looks(value, &mut before);
        let out = want.unwrap_or_else(|| self.types.open());
        let mut typed: Vec<(X, Option<X>)> = Vec::new();
        let mut late = Vec::new();
        let mut alive = false;
        for arm in arms {
            let mark = self.enter();
            let mut tests = Vec::new();
            self.bind(arm.of, x.clone(), how, &mut tests);
            if let Some(cond) = arm.cond {
                tests.push(self.condition(cond));
            }
            let test = X::new(K::All(tests), self.truth, arm.of.at);
            let waits = self.types.is_open(out) && is_literal(arm.value);
            let x = (!waits).then(|| self.read(arm.value, Some(out)));
            alive |= x.as_ref().is_none_or(|x| !self.is_never(x.ty));
            if waits {
                late.push(arm.value);
            }
            typed.push((test, x));
            self.leave(mark);
        }
        self.settle_late(&late, out);
        let mut late = late.into_iter();
        let all = typed.into_iter().map(|(test, x)| {
            let x = x.unwrap_or_else(|| self.read(late.next().expect("one each"), Some(out)));
            (test, x)
        });
        let all: Vec<(X, X)> = all.collect();
        self.leave(mark);
        let ty = if alive { out } else { NEVER };
        let choice = X::new(K::Choose(all, None), ty, at);
        X::new(K::Block(before, choice.of()), ty, at)
    }
}
