//! Blocks and their lines, conditions and loops.

use crate::check::numbers::is_literal;
use crate::check::patterns::How;
use crate::refuse;
use crate::syntax::name::Name;
use crate::syntax::source::At;
use crate::syntax::tree::{E, Kind, Op};
use crate::typed::{K, X};
use crate::types::{INT, NEVER, Ty, Type, UNIT};
use crate::world::World;

/// A line of a block. The ways out of it stand in front of what comes after them.
enum Line {
    Does(X),
    /// `cond => value`. The value is missing while it waits for the type of the others.
    Arm(X, Option<X>),
    /// `pattern := value else => other`
    Unless(X, Option<X>),
    Ends(Option<X>),
}

impl World {
    /// A condition. The names that it binds stay in the current scope.
    pub fn condition(&mut self, e: E) -> X {
        match e.kind {
            Kind::And(a, b) => {
                let a = self.condition(a);
                match self.constant_truth(&a) {
                    Some(false) => a,
                    Some(true) => self.condition(b),
                    None => {
                        let b = self.condition(b);
                        X::new(K::All(vec![a, b]), self.truth, e.at)
                    }
                }
            }
            Kind::FitsType(of, pattern) => {
                let holds = self.learn(of, pattern);
                self.known(holds, e.at)
            }
            Kind::Fits(value, pattern) => {
                let mut tests = Vec::new();
                let (x, how) = self.looks(value, &mut tests);
                self.bind(pattern, x, how, &mut tests);
                X::new(K::All(tests), self.truth, e.at)
            }
            // An `@` in front decides while compiling.
            Kind::Early(of) => {
                let x = self.early(of, Some(self.truth));
                let K::Global(global) = x.kind else { unreachable!() };
                let truth = self.number_at(global) != 0;
                self.known(truth, e.at)
            }
            _ => {
                let x = self.look(e, Some(self.truth));
                self.follow(x)
            }
        }
    }

    /// A condition whose names nobody sees behind it.
    pub fn closed(&mut self, e: E) -> X {
        let mark = self.enter();
        let x = self.condition(e);
        self.leave(mark);
        x
    }

    pub fn block(&mut self, lines: &'static [E], want: Option<Ty>, at: At) -> X {
        let mark = self.enter();
        let out = want.unwrap_or_else(|| self.types.open());
        let unit = want.is_some() && self.types.plain(out) == UNIT;
        let mut typed = Vec::new();
        let mut late: Vec<E> = Vec::new();
        let (mut ended, mut gives, mut arms) = (false, false, false);
        for (i, line) in lines.iter().enumerate() {
            if ended {
                break;
            }
            gives = false;
            match &line.kind {
                Kind::Arm(cond, value) => {
                    let inner = self.enter();
                    let cond = self.condition(cond);
                    let known = self.constant_truth(&cond);
                    if known == Some(false) {
                        self.leave(inner);
                        continue;
                    }
                    let x = self.way_out(value, out, unit, &mut late);
                    self.leave(inner);
                    arms |= x.as_ref().is_none_or(|x| !self.is_never(x.ty));
                    if known == Some(true) {
                        ended = true;
                        typed.push(Line::Ends(x));
                    } else {
                        typed.push(Line::Arm(cond, x));
                    }
                }
                Kind::Define { left, of, value, otherwise } => {
                    let x = match of {
                        Some(of) => {
                            let ty = self.read_type(of);
                            self.read(value, Some(ty))
                        }
                        None => self.taken(value),
                    };
                    if let Some(other) = otherwise {
                        let inner = self.enter();
                        let other = self.way_out(other, out, unit, &mut late);
                        self.leave(inner);
                        arms |= other.as_ref().is_none_or(|x| !self.is_never(x.ty));
                        let mut tests = Vec::new();
                        self.take_apart(left, x, &mut tests);
                        typed.push(Line::Unless(X::new(K::All(tests), self.truth, line.at), other));
                        continue;
                    }
                    typed.push(Line::Does(self.define(left, x, line.at)));
                }
                Kind::Variable(..)
                | Kind::Change(..)
                | Kind::If(..)
                | Kind::Loop(..)
                | Kind::Each(..) => {
                    let x = self.line(line);
                    ended = self.is_never(x.ty);
                    typed.push(if ended { Line::Ends(Some(x)) } else { Line::Does(x) });
                }
                _ if i + 1 == lines.len() && !unit => {
                    gives = true;
                    let x = self.waits(line, out, &mut late);
                    ended = x.as_ref().is_some_and(|x| self.is_never(x.ty));
                    typed.push(Line::Ends(x));
                }
                _ => {
                    gives = true;
                    let x = self.read(line, None);
                    if self.types.is_open(x.ty) {
                        self.types.unite(x.ty, UNIT);
                    }
                    ended = self.is_never(x.ty);
                    typed.push(if ended { Line::Ends(Some(x)) } else { Line::Does(x) });
                }
            }
        }
        self.settle_late(&late, out);
        let mut late = late.into_iter();
        for line in &mut typed {
            if let Line::Arm(_, x @ None) | Line::Unless(_, x @ None) | Line::Ends(x @ None) = line
            {
                *x = Some(self.read(late.next().expect("one each"), Some(out)));
            }
        }
        if !ended && !gives && self.types.is_open(out) {
            self.types.unite(out, UNIT);
        }
        self.leave(mark);
        let ty = if ended && !arms { NEVER } else { out };
        self.fold(typed, ty, at)
    }

    /// The value of a way out of the block, or nothing when it waits for the others.
    fn way_out(&mut self, value: E, out: Ty, unit: bool, late: &mut Vec<E>) -> Option<X> {
        if unit { Some(self.read(value, None)) } else { self.waits(value, out, late) }
    }

    fn waits(&mut self, value: E, out: Ty, late: &mut Vec<E>) -> Option<X> {
        if self.types.is_open(out) && is_literal(value) {
            late.push(value);
            return None;
        }
        Some(self.read(value, Some(out)))
    }

    /// Puts what comes behind a way out into the other side of its choice.
    fn fold(&mut self, lines: Vec<Line>, ty: Ty, at: At) -> X {
        let nothing = X::new(K::Nothing, UNIT, at);
        let mut out = nothing;
        let mut does: Vec<X> = Vec::new();
        let close = |does: &mut Vec<X>, out: X| {
            if does.is_empty() {
                return out;
            }
            does.reverse();
            let ty = out.ty;
            X::new(K::Block(std::mem::take(does), out.of()), ty, at)
        };
        for line in lines.into_iter().rev() {
            match line {
                Line::Does(x) => does.push(x),
                Line::Ends(x) => out = x.expect("nothing waits any more"),
                Line::Arm(cond, value) => {
                    let rest = close(&mut does, out);
                    let value = value.expect("nothing waits any more");
                    out = X::new(K::Choose(vec![(cond, value)], Some(rest.of())), ty, at);
                }
                Line::Unless(cond, other) => {
                    let rest = close(&mut does, out);
                    let other = other.expect("nothing waits any more");
                    out = X::new(K::Choose(vec![(cond, rest)], Some(other.of())), ty, at);
                }
            }
        }
        let out = close(&mut does, out);
        X { ty, ..X::new(K::Block(Vec::new(), out.of()), ty, at) }
    }

    /// Takes a value apart that a definition has.
    fn take_apart(&mut self, left: E, x: X, out: &mut Vec<X>) {
        let how = if self.is_reference(x.ty) { How::Kept } else { How::Taken };
        let (set, held) = self.let_(x);
        out.push(set);
        self.bind(left, held, how, out);
    }

    fn define(&mut self, left: E, x: X, at: At) -> X {
        match left.kind {
            Kind::Bind(name) => {
                let id = self.local(Some(name), x.ty);
                X::new(K::Let(id, x.of()), UNIT, at)
            }
            Kind::Blank => {
                let nothing = X::new(K::Nothing, UNIT, at);
                X::new(K::Block(vec![x], nothing.of()), UNIT, at)
            }
            _ => {
                let mut tests = Vec::new();
                self.take_apart(left, x, &mut tests);
                let nothing = X::new(K::Nothing, UNIT, at);
                X::new(K::Block(tests, nothing.of()), UNIT, at)
            }
        }
    }

    /// A line that has no value.
    fn line(&mut self, e: E) -> X {
        let at = e.at;
        match &e.kind {
            Kind::Variable(name, of, value) => {
                let x = match of {
                    Some(of) => {
                        let ty = self.read_type(of);
                        self.read(value, Some(ty))
                    }
                    None => self.taken(value),
                };
                let id = self.local(Some(*name), x.ty);
                X::new(K::Let(id, x.of()), UNIT, at)
            }
            Kind::Change(place, value) => {
                let mut to = self.place(place);
                while let Type::Ref(true, _) = self.types.see(to.ty) {
                    to = self.deref(to);
                }
                let x = self.read(value, Some(to.ty));
                X::new(K::Set(to.of(), x.of()), UNIT, at)
            }
            Kind::If(cond, body, other) => self.branch(cond, body, *other, at),
            Kind::Loop(cond, body) => {
                let mark = self.enter();
                self.body.loops.push(false);
                let cond = cond.map(|cond| self.condition(cond));
                let body = self.read(body, Some(UNIT));
                let leaves = self.body.loops.pop().expect("it was pushed above");
                self.leave(mark);
                let ty = if cond.is_none() && !leaves { NEVER } else { UNIT };
                let body = match cond {
                    Some(cond) => {
                        let leave = X::new(K::Break, NEVER, at);
                        X::new(K::Choose(vec![(cond, body)], Some(leave.of())), UNIT, at)
                    }
                    None => body,
                };
                X::new(K::Loop { body: body.of(), next: None }, ty, at)
            }
            Kind::Each(left, over, body) => match self.rounds(over) {
                Some(all) => self.each_part(left, all, body, at),
                None => self.each(left, over, body, at),
            },
            _ => unreachable!("the caller saw what it is"),
        }
    }

    fn branch(&mut self, cond: E, body: E, other: Option<E>, at: At) -> X {
        let mark = self.enter();
        let cond = self.condition(cond);
        let known = self.constant_truth(&cond);
        let first = (known != Some(false)).then(|| self.read(body, Some(UNIT)));
        self.leave(mark);
        let second = match other {
            Some(other) if known != Some(true) => match &other.kind {
                Kind::If(cond, body, other) => self.branch(cond, body, *other, at),
                _ => self.read(other, Some(UNIT)),
            },
            _ => X::new(K::Nothing, UNIT, at),
        };
        let Some(first) = first else { return second };
        if known == Some(true) {
            return first;
        }
        let ty = if self.is_never(first.ty) && self.is_never(second.ty) { NEVER } else { UNIT };
        X::new(K::Choose(vec![(cond, first)], Some(second.of())), ty, at)
    }

    // Loops.

    /// `for left in over { body }`, with a name of its own for what the next round looks at.
    fn each(&mut self, left: E, over: E, body: E, at: At) -> X {
        let mark = self.enter();
        let out = if let Kind::Range(from, to, closed) = over.kind {
            let from = self.look_number(from);
            let to = self.look_number(to);
            self.each_number(left, from, to, closed, body, at)
        } else {
            self.each_item(left, over, body, at)
        };
        self.leave(mark);
        out
    }

    fn look_number(&mut self, e: E) -> X {
        self.read(e, Some(INT))
    }

    fn each_number(&mut self, left: E, from: X, to: X, closed: bool, body: E, at: At) -> X {
        let (first, now) = self.let_(from);
        let (end, end_at) = self.let_(to);
        let op = if closed { Op::AtMost } else { Op::Less };
        let cond = X::new(K::Compare(op, now.clone().of(), end_at.of()), self.truth, at);
        self.repeat(vec![first, end], cond, now.clone(), now, left, How::Taken, body, at)
    }

    /// The loop that counts `now` up while `cond` holds, with `item` for the pattern on the left.
    #[allow(clippy::too_many_arguments)]
    fn repeat(
        &mut self,
        mut before: Vec<X>,
        cond: X,
        now: X,
        item: X,
        left: E,
        how: How,
        body: E,
        at: At,
    ) -> X {
        self.body.loops.push(false);
        let mut lines = Vec::new();
        self.bind(left, item, how, &mut lines);
        lines.push(self.read(body, Some(UNIT)));
        self.body.loops.pop();
        let nothing = |at| X::new(K::Nothing, UNIT, at);
        let body = X::new(K::Block(lines, nothing(at).of()), UNIT, at);
        let leave = X::new(K::Break, NEVER, at);
        let body = X::new(K::Choose(vec![(cond, body)], Some(leave.of())), UNIT, at);
        let one = self.written(1, INT, at);
        // The last number of a type has none behind it, and the test still ends the loop.
        let more = X::new(K::Arith(Op::AddWraps, now.clone().of(), one.of()), INT, at);
        let next = X::new(K::Set(now.of(), more.of()), UNIT, at);
        before.push(X::new(K::Loop { body: body.of(), next: Some(next.of()) }, UNIT, at));
        X::new(K::Block(before, nothing(at).of()), UNIT, at)
    }

    fn each_item(&mut self, left: E, over: E, body: E, at: At) -> X {
        let (inner, changes) = match over.kind {
            Kind::Borrow(true, of) => (of, true),
            Kind::Borrow(false, of) if self.is_place(of) => (of, false),
            _ => (over, false),
        };
        let lent = !std::ptr::eq(inner, over);
        let mut before = Vec::new();
        // What the loop goes through, and whether its items stay where they are.
        let (x, stays) = if lent || self.is_place(over) {
            let x = self.place(inner);
            let behind = lent || self.is_reference(x.ty) || self.viewed(x.ty).is_some();
            let x = self.follow(x);
            if self.item_of(x.ty).is_none() && !self.is_str(x.ty) && !behind {
                // A copy of what is stepped through belongs to the loop.
                let (set, held) = self.let_(x);
                before.push(set);
                (held, false)
            } else {
                let x = self.address(x, true);
                let (set, held) = self.let_(x);
                before.push(set);
                (self.deref(held), true)
            }
        } else {
            let x = self.read(over, None);
            let stays = self.is_reference(x.ty) || self.viewed(x.ty).is_some();
            let (set, held) = self.let_(x);
            before.push(set);
            (self.follow(held), stays)
        };
        if matches!(self.types.see(x.ty), Type::Named(decl, _) if decl == self.range) {
            return self.each_range(left, x, before, body, at);
        }
        let item = if self.is_str(x.ty) { Some(crate::types::BYTE) } else { self.item_of(x.ty) };
        let Some(item) = item else { return self.each_next(left, x, before, body, at) };
        let zero = self.written(0, INT, at);
        let (first, now) = self.let_(zero);
        before.push(first);
        let len = self.len_of(x.clone(), at);
        let cond = X::new(K::Compare(Op::Less, now.clone().of(), len.of()), self.truth, at);
        let part = X::new(K::Index(x.of(), now.clone().of()), item, at);
        let how = match (changes, stays) {
            (true, _) => How::Changed,
            (_, true) => How::Kept,
            _ => How::Taken,
        };
        self.repeat(before, cond, now, part, left, how, body, at)
    }

    fn len_of(&mut self, x: X, at: At) -> X {
        if let Type::Named(decl, all) = self.types.see(x.ty)
            && decl == self.program.built.array
        {
            let Type::Value(count) = self.types.see(all[1]) else {
                refuse!(at, "a loop over an array of unknown length")
            };
            return self.written(count, INT, at);
        }
        let address = self.address(x, false);
        X::new(K::Native(Name::new("len"), vec![address]), INT, at)
    }

    /// A range is no iterator itself: its `walk` is.
    fn each_range(&mut self, left: E, x: X, mut before: Vec<X>, body: E, at: At) -> X {
        let ty = x.ty;
        let Some(mut callee) = self.member(ty, Name::new("walk")) else {
            refuse!(at, "a loop over {}", self.show(ty))
        };
        let (_, gives) = self.signature(&mut callee);
        let own = self.address(x, false);
        let (set, walk) = self.let_(X::new(K::Call(callee, vec![(0, own)]), gives, at));
        before.push(set);
        self.each_next(left, walk, before, body, at)
    }

    /// Goes through what has a `next`.
    fn each_next(&mut self, left: E, x: X, mut before: Vec<X>, body: E, at: At) -> X {
        let ty = x.ty;
        let Some(mut callee) = self.member(ty, Name::new("next")) else {
            refuse!(at, "a loop over {}", self.show(ty))
        };
        let (_, gives) = self.signature(&mut callee);
        let own = self.address(x, true);
        let next = X::new(K::Call(callee, vec![(0, own)]), gives, at);
        self.body.loops.push(false);
        let (set, held) = self.let_(next);
        let Type::Named(_, all) = self.types.see(gives) else {
            refuse!(at, "a `next` without an `Option`")
        };
        let is = X::new(K::Is(held.clone().of(), vec![0]), self.truth, at);
        let part = X::new(K::Part(held.of(), 0, 0), all[0], at);
        let mut lines = Vec::new();
        let how = if self.is_reference(all[0]) { How::Kept } else { How::Taken };
        self.bind(left, part, how, &mut lines);
        lines.push(self.read(body, Some(UNIT)));
        self.body.loops.pop();
        let nothing = X::new(K::Nothing, UNIT, at);
        let body = X::new(K::Block(lines, nothing.clone().of()), UNIT, at);
        let leave = X::new(K::Break, NEVER, at);
        let test = X::new(K::All(vec![set, is]), self.truth, at);
        let body = X::new(K::Choose(vec![(test, body)], Some(leave.of())), UNIT, at);
        before.push(X::new(K::Loop { body: body.of(), next: None }, UNIT, at));
        X::new(K::Block(before, nothing.of()), UNIT, at)
    }
}
