//! Expressions: what is a place, what is read or lent, and how a value becomes what is wanted.

use crate::check::Known;
use crate::check::numbers::{has_point, is_literal};
use crate::program::CORE;
use crate::refuse;
use crate::syntax::name::Name;
use crate::syntax::source::At;
use crate::syntax::tree::{E, Function, Item, Kind, NEGATIVE, Node, Op, ParameterType};
use crate::typed::{K, Lambda, X};
use crate::types::{NEVER, STR, Ty, Type, UNIT};
use crate::world::World;

impl World {
    // Places.

    /// The constant of a file that this names.
    fn kept(&self, e: E) -> Option<(crate::program::FileId, &'static crate::syntax::tree::Member)> {
        let (file, member) = match e.kind {
            Kind::Name(name) if self.find(name).is_none() && self.param(name).is_none() => {
                self.value_named(self.body.file, name)?
            }
            Kind::Field(of, name) => self.value_named(self.module_named(of)?, name)?,
            _ => return None,
        };
        (!member.is_function()).then_some((file, member))
    }

    pub fn is_place(&mut self, e: E) -> bool {
        match e.kind {
            Kind::Name(name) => {
                matches!(self.find(name), Some(Known::Local(_))) || self.kept(e).is_some()
            }
            Kind::Field(of, _) => {
                if self.is_known(of).is_some() {
                    return false;
                }
                if self.module_named(of).is_some() {
                    return self.kept(e).is_some();
                }
                self.is_place(of)
            }
            Kind::Index(of, _) | Kind::Picked(of, _) => self.is_place(of),
            _ => false,
        }
    }

    /// Whether what stands in front of a dot is a value with parts of its own.
    pub fn is_parted(&mut self, of: E) -> bool {
        let machine = self.is_machine(of);
        self.module_named(of).is_none() && !machine && self.type_named(of).is_none()
    }

    /// Where something is. A value gets a place of its own.
    pub fn place(&mut self, e: E) -> X {
        if let Some((file, member)) = self.kept(e) {
            let global = self.constant(file, member);
            return X::new(K::Global(global), self.globals[global].ty, e.at);
        }
        match e.kind {
            Kind::Name(name) if let Some(Known::Local(id)) = self.find(name) => {
                let local = &self.body.locals[id];
                let mut ty = local.ty;
                // A name around a function is only read.
                if local.frame != self.body.frame
                    && let Type::Ref(true, of) = self.types.see(ty)
                {
                    ty = self.types.reference(false, of);
                }
                X::new(K::Local(id), ty, e.at)
            }
            Kind::Field(of, name) if self.is_known(of).is_none() && self.is_parted(of) => {
                let base = self.place(of);
                let base = self.follow(base);
                self.part_of(base, name, e.at).unwrap_or_else(|base| {
                    refuse!(e.at, "the part {name} of {}", self.show(base.ty))
                })
            }
            Kind::Index(of, which) => {
                let base = self.place(of);
                let base = self.follow(base);
                let which = self.read(which, Some(crate::types::INT));
                let ty = match self.item_of(base.ty) {
                    Some(item) => item,
                    None if self.is_str(base.ty) => crate::types::BYTE,
                    None => refuse!(e.at, "an item of {}", self.show(base.ty)),
                };
                X::new(K::Index(base.of(), which.of()), ty, e.at)
            }
            Kind::Picked(of, by) => {
                let base = self.place(of);
                let base = self.follow(base);
                let Some(Known::Field(whole, variant, field)) = self.is_known(by) else {
                    refuse!(by.at, "`.@` without a field")
                };
                let ty = self.cases(whole)[variant].fields[field].1;
                X::new(K::Part(base.of(), variant, field), ty, e.at)
            }
            _ => {
                let x = self.read(e, None);
                self.placed(x)
            }
        }
    }

    /// The value as a place, which it may be already.
    pub fn placed(&mut self, x: X) -> X {
        let is_place = matches!(
            x.kind,
            K::Local(_) | K::Global(_) | K::Deref(_) | K::Part(..) | K::Index(..) | K::Temp(..)
        );
        if is_place {
            return x;
        }
        let (ty, at) = (x.ty, x.at);
        let id = self.local(None, ty);
        X::new(K::Temp(id, x.of()), ty, at)
    }

    pub fn deref(&self, x: X) -> X {
        let Type::Ref(_, of) = self.types.see(x.ty) else { return x };
        let at = x.at;
        X::new(K::Deref(x.of()), of, at)
    }

    /// Goes through all references and views, to where the value is.
    pub fn follow(&self, x: X) -> X {
        let x = self.unlent(x);
        match self.viewed(x.ty) {
            Some(of) => self.follow(X { ty: of, ..x }),
            None => x,
        }
    }

    /// Goes through all references, up to a view.
    pub fn unlent(&self, mut x: X) -> X {
        while self.is_reference(x.ty) {
            x = self.deref(x);
        }
        x
    }

    /// The part with this name of a record or a tuple.
    pub fn part_of(&mut self, base: X, name: Name, at: At) -> Result<X, X> {
        let cases = self.cases(base.ty);
        let [case] = &cases[..] else { return Err(base) };
        match case.fields.iter().position(|field| field.0 == Some(name)) {
            Some(i) => {
                let base = self.placed(base);
                Ok(X::new(K::Part(base.of(), 0, i), case.fields[i].1, at))
            }
            None => Err(base),
        }
    }

    pub fn address(&mut self, x: X, changes: bool) -> X {
        let x = self.placed(x);
        let (ty, at) = (self.types.reference(changes, x.ty), x.at);
        X::new(K::Address(x.of()), ty, at)
    }

    // Reading.

    /// A value: it is copied or moves.
    pub fn read(&mut self, e: E, want: Option<Ty>) -> X {
        let Some(wish) = want else { return self.read_any(e, want) };
        let Type::Ref(false, to) = self.types.see(wish) else { return self.read_any(e, want) };
        let unclear = self.types.has_open(to);
        let place = self.is_place(e);
        let lends = if !unclear && self.moves(to) || unclear && !place {
            false
        } else if place {
            let p = self.place(e);
            self.is_free(p.ty)
        } else {
            makes(e)
        };
        if lends {
            let x = self.lend(e, false, e, want);
            return self.agree(e, x, wish);
        }
        if place {
            return self.use_place(e, want);
        }
        let x = self.compute(e, want);
        let can = unclear && makes(e)
            || matches!(
                e.kind,
                Kind::Call(..)
                    | Kind::Try(_)
                    | Kind::Name(_)
                    | Kind::Capital(_)
                    | Kind::Field(..)
                    | Kind::Index(..)
                    | Kind::Picked(..)
            );
        if can && !self.is_never(x.ty) && self.is_free(x.ty) {
            let x = self.agreed(e, x, None);
            let x = self.address(x, false);
            return self.agreed(e, x, want);
        }
        self.agreed(e, x, want)
    }

    fn read_any(&mut self, e: E, want: Option<Ty>) -> X {
        if self.is_place(e) {
            return self.use_place(e, want);
        }
        let x = self.compute(e, want);
        self.agreed(e, x, want)
    }

    /// Only looks at a value: a place stays what it is.
    pub fn look(&mut self, e: E, want: Option<Ty>) -> X {
        if self.is_place(e) {
            return self.place(e);
        }
        let x = self.compute(e, want);
        self.agreed(e, x, want)
    }

    fn is_read(&mut self, of: Ty) -> bool {
        matches!(self.types.see(of), Type::Ref(_, to) if self.is_free(to))
    }

    /// A value for a name that says no type. A reference to what is copied is read.
    pub fn taken(&mut self, e: E) -> X {
        let x = self.read(e, None);
        let gives = self.is_place(e) || matches!(e.kind, Kind::Call(..) | Kind::Try(_));
        let reads = matches!(self.types.see(x.ty), Type::Ref(false, _)) && self.is_read(x.ty);
        if gives && reads { self.deref(x) } else { x }
    }

    /// A part of a tuple, which is never a `&mut`.
    fn taken_part(&mut self, e: E) -> X {
        if self.is_place(e) {
            let p = self.place(e);
            if let Type::Ref(true, of) = self.types.see(p.ty)
                && self.is_free(of)
            {
                return self.read(e, Some(of));
            }
        }
        let x = self.taken(e);
        let gives = matches!(e.kind, Kind::Call(..) | Kind::Try(_));
        if gives && self.is_read(x.ty) { self.deref(x) } else { x }
    }

    /// What a call gives, as it is wanted.
    pub fn agreed(&mut self, e: E, mut x: X, want: Option<Ty>) -> X {
        if matches!(e.kind, Kind::Call(..) | Kind::Try(_)) {
            if want.is_some_and(|want| self.types.is_open(want)) && self.is_read(x.ty) {
                x = self.follow(x);
            }
            if let Some(to) = self.looked(x.ty)
                && !self.wants_look(to, want)
            {
                x = self.read_option(x, to);
            }
        }
        let Some(want) = want else { return x };
        if let Type::Ref(_, of) = self.types.see(x.ty)
            && !self.is_reference(want)
            && (!self.types.is_open(want) || self.is_counted(want))
            && !self.moves(of)
        {
            x = self.deref(x);
        }
        self.agree(e, x, want)
    }

    /// What the reference in an `Option` points at, when it is read.
    fn looked(&mut self, of: Ty) -> Option<Ty> {
        let Type::Named(decl, all) = self.types.see(of) else { return None };
        if decl != self.option {
            return None;
        }
        let Type::Ref(false, to) = self.types.see(all[0]) else { return None };
        let twice = matches!(self.types.see(to), Type::Ref(false, _));
        (twice || self.is_free(to)).then_some(to)
    }

    fn wants_look(&self, to: Ty, want: Option<Ty>) -> bool {
        let Some(want) = want else { return false };
        let Type::Named(decl, all) = self.types.see(want) else { return false };
        let Type::Ref(_, inner) = (match all {
            [one] if decl == self.option => self.types.see(*one),
            _ => return false,
        }) else {
            return false;
        };
        !self.is_reference(to) || self.is_reference(inner)
    }

    /// `Option(&T)` as `Option(T)`.
    fn read_option(&mut self, x: X, to: Ty) -> X {
        let (at, ty) = (x.at, self.option(to));
        let id = self.local(None, x.ty);
        let held = X::new(K::Local(id), x.ty, at);
        let part = X::new(K::Part(held.clone().of(), 0, 0), self.types.reference(false, to), at);
        let some = X::new(K::Make(0, vec![(0, self.deref(part))]), ty, at);
        let none = X::new(K::Make(1, Vec::new()), ty, at);
        let is = X::new(K::Is(held.of(), vec![0]), self.truth, at);
        let set = X::new(K::Let(id, x.of()), UNIT, at);
        let choice = X::new(K::Choose(vec![(is, some)], Some(none.of())), ty, at);
        X::new(K::Block(vec![set], choice.of()), ty, at)
    }

    fn use_place(&mut self, e: E, want: Option<Ty>) -> X {
        let x = self.place(e);
        let free = want.is_some_and(|want| self.types.is_open(want));
        let wants = want.is_none_or(|want| {
            self.is_reference(want) || self.types.is_open(want) && !self.is_counted(want)
        });
        if self.is_reference(x.ty) && wants && !(free && self.is_read(x.ty)) {
            return match want {
                Some(want) => self.agree(e, x, want),
                None => x,
            };
        }
        // The words of a view are what a reference to its piece points at.
        if let Some(want) = want
            && self.lends_words(x.ty, want)
        {
            return self.agree(e, x, want);
        }
        let x = self.unlent(x);
        match want {
            Some(want) => self.agree(e, x, want),
            None => x,
        }
    }

    // Making types agree.

    pub fn agree(&mut self, e: E, mut x: X, want: Ty) -> X {
        if self.is_never(x.ty) {
            return x;
        }
        if let Type::Any(face, _) = self.types.see(want) {
            let same = match self.types.see(x.ty) {
                Type::Any(other, _) => other == face,
                Type::Var(_) => true,
                _ => false,
            };
            if !same {
                let at = x.at;
                return X::new(K::Any(x.of()), want, at);
            }
        }
        if let Some((from, to)) = self.turned_error(x.ty, want) {
            return self.turn_error(e, x, want, from, to);
        }
        if let (Type::Ref(true, of), Type::Ref(false, _)) =
            (self.types.see(x.ty), self.types.see(want))
        {
            x.ty = self.types.reference(false, of);
        }
        if self.types.unite(x.ty, want) {
            x.ty = want;
            return x;
        }
        let x = match self.viewing(x, want) {
            Ok(x) => return x,
            Err(x) => x,
        };
        if self.goes(x.ty, want, e) {
            return self.become_(x, want);
        }
        refuse!(e.at, "{} where {} is wanted", self.show(x.ty), self.show(want))
    }

    /// The error of a `Result` that goes into one with an `any` for its error.
    fn turned_error(&mut self, have: Ty, want: Ty) -> Option<(Ty, Ty)> {
        let (Type::Named(a, all), Type::Named(b, others)) =
            (self.types.see(have), self.types.see(want))
        else {
            return None;
        };
        if a != self.result || b != self.result {
            return None;
        }
        let known = !matches!(self.types.see(all[1]), Type::Any(..) | Type::Var(_));
        let turns = known && matches!(self.types.see(others[1]), Type::Any(..));
        (turns && self.types.unite(all[0], others[0])).then_some((all[1], others[1]))
    }

    fn turn_error(&mut self, e: E, x: X, want: Ty, from: Ty, to: Ty) -> X {
        let at = x.at;
        let Type::Named(_, all) = self.types.see(x.ty) else { unreachable!() };
        let id = self.local(None, x.ty);
        let held = X::new(K::Local(id), x.ty, at);
        let part = |i, ty| X::new(K::Part(held.clone().of(), i, 0), ty, at);
        let fine = X::new(K::Make(0, vec![(0, part(0, all[0]))]), want, at);
        let error = self.agree(e, part(1, from), to);
        let failed = X::new(K::Make(1, vec![(0, error)]), want, at);
        let is = X::new(K::Is(held.of(), vec![0]), self.truth, at);
        let set = X::new(K::Let(id, x.of()), UNIT, at);
        let choice = X::new(K::Choose(vec![(is, fine)], Some(failed.of())), want, at);
        X::new(K::Block(vec![set], choice.of()), want, at)
    }

    // Values.

    /// Everything that is no place.
    pub fn compute(&mut self, e: E, want: Option<Ty>) -> X {
        if let Some(number) = self.number(e) {
            return number;
        }
        let at = e.at;
        match &e.kind {
            Kind::Text(text) => X::new(K::Text(text), STR, at),
            Kind::Quote(parts) => {
                let parts = parts.iter().map(|&one| self.text_of(one)).collect();
                X::new(K::Join(parts), STR, at)
            }
            Kind::Block(lines) => self.block(lines, want, at),
            Kind::Range(from, to, closed) => self.range(from, to, *closed, at),
            Kind::And(..) | Kind::Fits(..) | Kind::FitsType(..) => self.closed(e),
            Kind::Parens(of) => self.closed(of),
            Kind::Not(of) => {
                let x = self.closed(of);
                match self.constant_truth(&x) {
                    Some(known) => self.known(!known, at),
                    None => X::new(K::Not(x.of()), self.truth, at),
                }
            }
            Kind::Or(a, b) => {
                let x = self.closed(a);
                match self.constant_truth(&x) {
                    Some(true) => x,
                    Some(false) => self.closed(b),
                    None => {
                        let y = self.closed(b);
                        X::new(K::Or(x.of(), y.of()), self.truth, at)
                    }
                }
            }
            Kind::Return(value) => {
                let gives = self.body.gives.expect("a `return` stands in a function");
                let value = match value {
                    Some(value) => Some(self.read(value, Some(gives)).of()),
                    None => {
                        self.types.unite(gives, UNIT);
                        None
                    }
                };
                X::new(K::Return(value), NEVER, at)
            }
            Kind::Break => {
                *self.body.loops.last_mut().expect("a `break` stands in a loop") = true;
                X::new(K::Break, NEVER, at)
            }
            Kind::Continue => X::new(K::Continue, NEVER, at),
            Kind::Name(name) => self.named(self.body.file, *name, at),
            Kind::Capital(name) => self.make(self.body.file, None, *name, None, want, at),
            Kind::Function(function) => self.lambda(function, want, at),
            Kind::Items(items) => self.items(items, want, at),
            Kind::Tuple(items) => match self.record_wanted(want) {
                Some(_) => self.make_wanted(want.expect("it is one"), items, at),
                None => self.tuple(items, want, at),
            },
            Kind::Borrow(changes, of) => self.lend(e, *changes, of, want),
            Kind::Early(of) => self.early(of, want),
            Kind::Neg(of) => {
                let x = self.look(of, None);
                let x = self.follow(x);
                if self.is_number(x.ty) {
                    return self.negate(at, of, x, want);
                }
                self.operator_of(at, Name::new(NEGATIVE), x, None)
            }
            Kind::Operator(op, a, b) => self.operator(at, *op, a, b),
            Kind::Index(..) | Kind::Picked(..) => self.place(e),
            Kind::Field(of, name) => self.field(e, of, *name, want),
            Kind::Call(of, items) => self.call(e, of, items, want),
            Kind::Try(of) => self.attempt(e, of, want),
            Kind::Match(value, arms) => self.choose(value, arms, want, at),
            Kind::MatchType(value, arms) => self.choose_type(value, arms, want, at),
            other => refuse!(at, "{other:?} as a value"),
        }
    }

    /// `a..b` as a value: a `Range` of core.
    fn range(&mut self, from: E, to: E, closed: bool, at: At) -> X {
        let node = |kind| &*Box::leak(Box::new(Node { kind, at }));
        let item = |name: &str, value| Item {
            name: Some(Name::new(name)),
            value,
            attributes: Vec::new(),
            preset: None,
        };
        let truth = node(Kind::Capital(Name::new(if closed { "True" } else { "False" })));
        let items = vec![item("start", from), item("end", to), item("closed", truth)].leak();
        let name = self.program.decls[self.range].name;
        self.make(CORE, Some(self.range), name, Some(items), None, at)
    }

    /// A value of a file, or a function.
    pub fn named(&mut self, file: usize, name: Name, at: At) -> X {
        let Some((file, member)) = self.value_named(file, name) else {
            refuse!(at, "the name {name}")
        };
        match self.callee(file, member) {
            Some(callee) => self.function_value(callee, at),
            None => {
                let global = self.constant(file, member);
                X::new(K::Global(global), self.globals[global].ty, at)
            }
        }
    }

    pub fn function_value(&mut self, mut callee: crate::typed::Callee, at: At) -> X {
        let (parameters, gives) = self.signature(&mut callee);
        let ty = self.types.make(Type::Function(parameters.leak(), gives));
        X::new(K::Function(callee), ty, at)
    }

    fn text_of(&mut self, e: E) -> X {
        let x = self.look(e, None);
        let x = self.follow(x);
        self.str_of(x)
    }

    /// The `str()` of a value.
    pub fn str_of(&mut self, x: X) -> X {
        if self.is_str(x.ty) {
            return X { ty: STR, ..x };
        }
        let at = x.at;
        let name = Name::new("str");
        if let Type::Any(..) = self.types.see(x.ty) {
            let x = self.address(x, false);
            return X::new(K::CallAny(x.of(), name, Vec::new()), STR, at);
        }
        let ty = x.ty;
        let mut callee = match self.member(ty, name) {
            Some(callee) => callee,
            None => self.core_function("shown", ty),
        };
        self.signature(&mut callee);
        let x = self.address(x, false);
        X::new(K::Call(callee, vec![(0, x)]), STR, at)
    }

    fn lambda(&mut self, function: &'static Function, want: Option<Ty>, at: At) -> X {
        let (wanted, wish) = match want.map(|want| self.types.see(want)) {
            Some(Type::Function(parameters, gives)) => (parameters, Some(gives)),
            _ => (&[][..], None),
        };
        let gives = match (function.gives, wish) {
            (Some(of), _) => self.read_type(of),
            (None, Some(wish)) => wish,
            (None, None) => self.types.open(),
        };
        let mark = self.enter();
        let outer = self.enter_function();
        let before = self.body.gives.replace(gives);
        let loops = std::mem::take(&mut self.body.loops);
        let (mut parameters, mut kinds) = (Vec::new(), Vec::new());
        for (i, one) in function.parameters.iter().enumerate() {
            let ty = match one.of {
                ParameterType::Is(of) => self.read_type(of),
                _ => match wanted.get(i) {
                    Some(&ty) => ty,
                    None => self.types.open(),
                },
            };
            kinds.push(ty);
            parameters.push(self.local(Some(one.name), ty));
        }
        let body = self.read(function.body, Some(gives));
        let frame = std::mem::replace(&mut self.body.frame, outer);
        self.body.loops = loops;
        self.body.gives = before;
        self.leave(mark);
        let ty = self.types.make(Type::Function(kinds.leak(), gives));
        X::new(K::Lambda(Lambda { parameters, body, gives, frame }.into()), ty, at)
    }

    fn tuple(&mut self, items: &'static [Item], want: Option<Ty>, at: At) -> X {
        let wanted = match want.map(|want| self.types.see(want)) {
            Some(Type::Tuple(parts)) if parts.len() == items.len() => parts,
            _ => &[],
        };
        let (mut kinds, mut parts) = (Vec::new(), Vec::new());
        for (i, item) in items.iter().enumerate() {
            let x = match wanted.get(i) {
                Some(&(_, ty)) => {
                    let x = self.read(item.value, Some(ty));
                    kinds.push((item.name, ty));
                    x
                }
                None => {
                    let x = self.taken_part(item.value);
                    kinds.push((item.name, x.ty));
                    x
                }
            };
            parts.push((i, x));
        }
        let ty = self.types.make(Type::Tuple(kinds.leak()));
        X::new(K::Make(0, parts), ty, at)
    }

    /// `&x`. The value of a call can be a reference itself, and then this is that one.
    pub fn lend(&mut self, e: E, changes: bool, of: E, want: Option<Ty>) -> X {
        let inside = match of.kind {
            Kind::Index(..) => true,
            Kind::Field(base, _) => self.is_known(base).is_none() && self.is_parted(base),
            _ => false,
        };
        if changes || inside || self.is_place(of) {
            let x = self.place(of);
            let x = self.follow(x);
            return X { at: e.at, ..self.address(x, changes) };
        }
        let wish = match want.map(|want| (want, self.types.see(want))) {
            Some((_, Type::Ref(_, inner))) => Some(inner),
            None | Some((_, Type::Var(_))) => None,
            Some((want, _)) => (!self.moves(want)).then_some(want),
        };
        let x = self.compute(of, wish);
        let wish = if self.is_reference(x.ty) { None } else { wish };
        let x = self.agreed(of, x, wish);
        let x = self.follow(x);
        self.address(x, false)
    }

    /// The items of a list, or of an array where one is wanted.
    fn items(&mut self, items: &'static [E], want: Option<Ty>, at: At) -> X {
        if self.record_wanted(want).is_some() {
            return self.make_row(want.expect("it is one"), items, at);
        }
        let array = want.filter(|&want| {
            matches!(self.types.see(want), Type::Named(decl, _) if decl == self.program.built.array)
        });
        let item = match want {
            Some(want) if let Some(item) = self.item_of(want) => item,
            // The items of a list that is an `any` can differ, when a list of those is one too.
            Some(want) if let Type::Any(face, _) = self.types.see(want) => {
                let list = self.list(want);
                if self.fits(list, face) { want } else { self.types.open() }
            }
            _ => self.types.open(),
        };
        let mut out: Vec<Option<X>> = Vec::new();
        for one in items {
            let waits = self.types.is_open(item) && is_literal(one);
            out.push((!waits).then(|| self.read(one, Some(item))));
        }
        self.settle_late(items, item);
        let all = items.iter().zip(out).map(|(one, x)| match x {
            Some(x) => x,
            None => self.read(one, Some(item)),
        });
        let all: Vec<X> = all.collect();
        let ty = match array {
            Some(array) => {
                let count = self.types.make(Type::Value(items.len() as i64));
                let ty = self.types.named(self.program.built.array, vec![item, count]);
                self.types.unite(ty, array);
                ty
            }
            None => self.list(item),
        };
        X::new(K::Items(all), ty, at)
    }

    /// Numbers that wait for a type get `f64` when one of them has a point and nothing else says.
    pub fn settle_late(&mut self, late: &[E], ty: Ty) {
        if self.types.is_open(ty) && late.iter().any(|one| is_literal(one) && has_point(one)) {
            self.types.unite(ty, crate::types::FLOAT);
        }
    }

    // Operators.

    fn operator(&mut self, at: At, op: Op, a: E, b: E) -> X {
        let x = self.look(a, None);
        let x = self.follow(x);
        if self.is_number(x.ty) {
            return self.operate(at, op, a, b, x);
        }
        if matches!(op, Op::Same | Op::Differs) {
            // A list of views is compared with a list of strings as both stand.
            let want = (!self.has_view(x.ty)).then_some(x.ty);
            let y = self.look(b, want);
            let y = self.follow(y);
            self.types.unite(x.ty, y.ty);
            let (x, y) = (self.address(x, false), self.address(y, false));
            let same = X::new(K::Same(x.of(), y.of()), self.truth, at);
            return match op {
                Op::Same => same,
                _ => X::new(K::Not(same.of()), self.truth, at),
            };
        }
        if !op.compares() {
            let name = match op {
                Op::Add => "+",
                Op::Sub => "-",
                Op::Mul => "*",
                Op::Div => "/",
                Op::Rem => "%",
                Op::AddWraps => "+%",
                Op::SubWraps => "-%",
                _ => "*%",
            };
            return self.operator_of(at, Name::new(name), x, Some(b));
        }
        // All comparisons follow from `<`.
        let ty = x.ty;
        let y = self.look(b, Some(ty));
        let y = self.follow(y);
        let (x, y) = (self.address(x, false), self.address(y, false));
        let swaps = matches!(op, Op::More | Op::AtMost);
        let less = self.less(at, ty, x, y, swaps);
        match op {
            Op::Less | Op::More => less,
            _ => X::new(K::Not(less.of()), self.truth, at),
        }
    }

    fn less(&mut self, at: At, ty: Ty, x: X, y: X, swaps: bool) -> X {
        let (mut callee, own) = match self.member(ty, Name::new("<")) {
            Some(callee) => (callee, true),
            // `less(other, one)` of core says whether `one < other`.
            None => (self.core_function("less", ty), false),
        };
        self.signature(&mut callee);
        let first = usize::from(swaps == own);
        X::new(K::Call(callee, vec![(first, x), (1 - first, y)]), self.truth, at)
    }

    fn operator_of(&mut self, at: At, name: Name, x: X, other: Option<E>) -> X {
        let Some(mut callee) = self.member(x.ty, name) else {
            refuse!(at, "the operator {name} of {}", self.show(x.ty))
        };
        let (parameters, gives) = self.signature(&mut callee);
        let x = if self.is_reference(parameters[0]) { self.address(x, false) } else { x };
        let mut arguments = vec![(0, x)];
        if let Some(other) = other {
            let want = parameters[1];
            let y = match self.types.see(want) {
                Type::Ref(false, of) => {
                    let y = self.look(other, Some(of));
                    let y = self.follow(y);
                    self.address(y, false)
                }
                _ => self.read(other, Some(want)),
            };
            arguments.push((1, y));
        }
        X::new(K::Call(callee, arguments), gives, at)
    }

    // What is worked out while compiling.

    /// `@value`: a value of its own, that sees no names of this body.
    pub fn early(&mut self, of: E, want: Option<Ty>) -> X {
        let params = self.body.params.clone();
        let mut scope = self.body.scope.clone();
        scope.retain(|(_, known)| !matches!(known, Known::Local(_)));
        let typed = self.typed_value(self.body.file, params, scope, |world| world.read(of, want));
        let ty = typed.gives;
        let global = self.global(typed);
        X::new(K::Global(global), ty, of.at)
    }

    pub fn known(&self, truth: bool, at: At) -> X {
        X::new(K::Number { value: truth as i64, written: false }, self.truth, at)
    }

    /// The answer of a condition that is known already.
    pub fn constant_truth(&self, x: &X) -> Option<bool> {
        match x.kind {
            K::Number { value, .. } => Some(value != 0),
            _ => None,
        }
    }

    /// Whether this is `raw` or `bits`, and nothing that a file calls so.
    pub fn is_machine(&self, e: E) -> bool {
        let Kind::Name(name) = e.kind else { return false };
        matches!(name.text(), "raw" | "bits")
            && self.find(name).is_none()
            && self.program.entry(self.body.file, name).is_none()
    }
}

/// Whether an expression makes a new value, which can be lent where it stands.
fn makes(e: E) -> bool {
    match &e.kind {
        Kind::Number(_)
        | Kind::Huge(_)
        | Kind::Float(_)
        | Kind::Character(_)
        | Kind::Text(_)
        | Kind::Quote(_)
        | Kind::Neg(_)
        | Kind::Not(_)
        | Kind::And(..)
        | Kind::Or(..)
        | Kind::Fits(..)
        | Kind::FitsType(..)
        | Kind::Parens(_)
        | Kind::Operator(..)
        | Kind::Tuple(_)
        | Kind::Items(_)
        | Kind::Range(..)
        | Kind::Early(_) => true,
        Kind::Block(lines) => lines.iter().enumerate().any(|(i, line)| match line.kind {
            Kind::Arm(_, value) => makes(value),
            _ => i + 1 == lines.len() && makes(line),
        }),
        Kind::Match(_, arms) | Kind::MatchType(_, arms) => arms.iter().any(|arm| makes(arm.value)),
        _ => false,
    }
}
