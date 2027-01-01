//! Calls: which function is meant, what its type parameters are, and which argument goes where.

use crate::program::{Block, DeclId, FileId, Shape};
use crate::refuse;
use crate::syntax::name::Name;
use crate::syntax::source::At;
use crate::syntax::tree::{E, Item, Kind, Receiver, TypeParameter};
use crate::typed::{Callee, K, X};
use crate::types::{BYTE, FLOAT, INT, NEVER, STR, Ty, Type, UNIT, WORD};
use crate::world::World;

/// A parameter or a field for which an argument is looked for.
struct Slot {
    name: Option<Name>,
    ty: Ty,
    preset: Option<E>,
}

impl World {
    pub fn call(&mut self, e: E, of: E, items: &'static [Item], want: Option<Ty>) -> X {
        let at = e.at;
        if let Some(to) = self.type_named(of)
            && self.is_number(to)
        {
            return self.convert(at, to, items);
        }
        match of.kind {
            Kind::Capital(name) => {
                if name.text() == "Rc" && self.program.is_cores(self.body.file, name) {
                    let x = self.read(items[0].value, None);
                    let ty = self.types.named(self.program.built.rc, vec![x.ty]);
                    return X::new(K::Rc(x.of()), ty, at);
                }
                return self.make(self.body.file, None, name, Some(items), want, at);
            }
            Kind::Field(base, name) => {
                if let Some(x) = self.ask(base, name, items, at) {
                    return x;
                }
                if let Some(x) = self.call_part(base, name, items, want, at) {
                    return x;
                }
            }
            _ => {}
        }
        let function = self.look(of, None);
        self.call_value(function, items, want, at)
    }

    /// Calls what stands behind a dot, when that is no plain value.
    fn call_part(
        &mut self,
        base: E,
        name: Name,
        items: &'static [Item],
        want: Option<Ty>,
        at: At,
    ) -> Option<X> {
        if let Some(file) = self.module_named(base) {
            if name.is_big() {
                return Some(self.make(file, None, name, Some(items), want, at));
            }
            let (file, member) = self.value_named(file, name)?;
            let callee = self.callee(file, member)?;
            return Some(self.call_function(callee, items, want, at));
        }
        if self.is_machine(base) {
            return Some(self.native(name, items, want, at));
        }
        let of = match base.kind {
            Kind::Inferred => want.map(|want| self.types.see(want)).map(|want| match want {
                Type::Ref(_, of) => of,
                _ => self.types.make(want),
            }),
            _ => self.type_named(base),
        };
        let Some(of) = of else { return Some(self.dot(base, name, items, at)) };
        if name.is_big() {
            let decl = self.decl_of(of);
            return Some(self.make(self.body.file, decl, name, Some(items), want, at));
        }
        // A type that is left out only says which one, and its arguments follow from the call.
        let of = match self.types.see(of) {
            Type::Named(decl, all) if matches!(base.kind, Kind::Inferred) => {
                let all = all.iter().map(|_| self.types.open()).collect();
                self.types.named(decl, all)
            }
            _ => of,
        };
        let Some(callee) = self.member(of, name) else {
            refuse!(at, "the function {name} of {}", self.show(of))
        };
        Some(self.call_function(callee, items, want, at))
    }

    pub fn call_function(
        &mut self,
        mut callee: Callee,
        items: &'static [Item],
        want: Option<Ty>,
        at: At,
    ) -> X {
        let (parameters, gives) = self.signature(&mut callee);
        self.expect(gives, want);
        let slots = self.slots(&callee, &parameters, 0);
        let arguments = self.pass(slots, items, callee.file, &callee.params, 0, at);
        self.settle(&callee);
        X::new(K::Call(callee, arguments), gives, at)
    }

    fn slots(&self, callee: &Callee, parameters: &[Ty], from: usize) -> Vec<Slot> {
        let all = callee.function.parameters.iter().zip(parameters).skip(from);
        all.map(|(one, &ty)| Slot { name: Some(one.name), ty, preset: one.preset }).collect()
    }

    fn call_value(&mut self, function: X, items: &'static [Item], want: Option<Ty>, at: At) -> X {
        let function = self.follow(function);
        if let K::Function(callee) = function.kind {
            return self.call_function(callee, items, want, at);
        }
        let Type::Function(parameters, gives) = self.types.see(function.ty) else {
            refuse!(at, "a call of {}", self.show(function.ty))
        };
        self.expect(gives, want);
        let slots = parameters.iter().map(|&ty| Slot { name: None, ty, preset: None }).collect();
        let arguments = self.pass(slots, items, self.body.file, &[], 0, at);
        X::new(K::CallValue(function.of(), arguments), gives, at)
    }

    /// Unites what a call gives with what is wanted, unless a reference or an `any` could still
    /// turn one into the other.
    fn expect(&mut self, gives: Ty, want: Option<Ty>) {
        let Some(want) = want else { return };
        if self.types.has_open(want) || self.has_any(want) {
            return;
        }
        match self.types.see(gives) {
            Type::Var(_) if self.is_reference(want) => {}
            Type::Never | Type::Ref(..) | Type::Any(..) => {}
            _ => {
                self.types.unite(gives, want);
            }
        }
    }

    fn has_any(&self, of: Ty) -> bool {
        match self.types.see(of) {
            Type::Any(..) => true,
            Type::Named(_, all) => all.iter().any(|&one| self.has_any(one)),
            Type::Tuple(all) => all.iter().any(|&(_, one)| self.has_any(one)),
            Type::Ref(_, one) => self.has_any(one),
            Type::Function(all, gives) => {
                all.iter().any(|&one| self.has_any(one)) || self.has_any(gives)
            }
            _ => false,
        }
    }

    /// Reads the arguments in their order, and what is left out as its file says. Gives each with
    /// the number of its parameter, counted on from `first`.
    fn pass(
        &mut self,
        slots: Vec<Slot>,
        items: &'static [Item],
        file: FileId,
        params: &[(Name, Ty)],
        first: usize,
        at: At,
    ) -> Vec<(usize, X)> {
        let mut out = Vec::new();
        let mut given = vec![false; slots.len()];
        for (i, item) in items.iter().enumerate() {
            let slot = match item.name {
                Some(name) => slots.iter().position(|slot| slot.name == Some(name)),
                None => (i < slots.len()).then_some(i),
            };
            let Some(slot) = slot else { refuse!(at, "an argument that has no parameter") };
            given[slot] = true;
            out.push((first + slot, self.read(item.value, Some(slots[slot].ty))));
        }
        for (i, slot) in slots.iter().enumerate() {
            if given[i] {
                continue;
            }
            let Some(preset) = slot.preset else {
                refuse!(at, "a call without its argument {:?}", slot.name)
            };
            let params = params.to_vec();
            out.push((first + i, self.preset(file, params, preset, slot.ty)));
        }
        out
    }

    /// The value of a parameter or a field that is left out.
    pub fn preset(&mut self, file: FileId, params: Vec<(Name, Ty)>, e: E, ty: Ty) -> X {
        self.apart(file, params, |world| world.read(e, Some(ty)))
    }

    /// Finds the type parameters that only a bound says: `T` of `I: Source(T)`.
    fn settle(&mut self, callee: &Callee) {
        let own = callee.block.map_or(&[][..], |block: &'static Block| block.of);
        let all: Vec<&'static TypeParameter> = own.iter().chain(callee.of).collect();
        for one in all {
            for bound in &one.bounds {
                let Kind::NamedType(_, items) = &bound.kind else { continue };
                if items.is_empty() {
                    continue;
                }
                let (_, ty) =
                    callee.params.iter().find(|(name, _)| *name == one.name).expect("own");
                if !self.types.is_open(*ty) {
                    self.fit_bound(callee, *ty, bound);
                }
            }
        }
    }

    fn fit_bound(&mut self, callee: &Callee, ty: Ty, bound: E) {
        let params = callee.params.clone();
        let (face, arguments) = self.apart(callee.file, params, |world| world.face(bound));
        let one = &self.program.decls[face];
        let Shape::Interface(all) = one.shape else { return };
        let file = one.file;
        let mut params: Vec<_> = one.of.iter().map(|one| one.name).zip(arguments).collect();
        params.push((Name::new("Self"), ty));
        for &(name, of) in all {
            let Some(mut member) = self.member(ty, name) else { continue };
            let (have, gives) = self.signature(&mut member);
            let (asked, wish) = self.apart(file, params.clone(), |world| world.face_type(of, ty));
            for (a, b) in have.into_iter().zip(asked) {
                self.types.unite(a, b);
            }
            self.types.unite(gives, wish);
        }
    }

    /// The parameters of a function of an interface, `self` as `own`, and what it gives.
    fn face_type(&mut self, of: E, own: Ty) -> (Vec<Ty>, Ty) {
        let Kind::Arrow(parameters, gives) = &of.kind else {
            refuse!(of.at, "an interface with something else than functions")
        };
        let mut out = Vec::new();
        for one in parameters {
            out.push(match one.kind {
                Kind::SelfType(Receiver::Takes) => own,
                Kind::SelfType(how) => self.types.reference(how == Receiver::Changes, own),
                _ => self.read_type(one),
            });
        }
        (out, self.read_type(gives))
    }

    // Methods.

    fn dot(&mut self, base: E, name: Name, items: &'static [Item], at: At) -> X {
        let x = self.place(base);
        let x = self.follow(x);
        if name.text() == "copy" && items.is_empty() {
            let ty = x.ty;
            return X::new(K::Copy(x.of()), ty, at);
        }
        let x = match self.part_of(x, name, at) {
            Ok(part) => return self.call_value(part, items, None, at),
            Err(x) => x,
        };
        if let Type::Any(face, arguments) = self.types.see(x.ty) {
            return self.call_any(x, face, arguments, name, items, at);
        }
        let ty = x.ty;
        let mut callee = match self.member(ty, name) {
            Some(callee) => callee,
            None if name.text() == "str" => return self.str_of(x),
            None => refuse!(at, "the function {name} of {}", self.show(ty)),
        };
        let (parameters, gives) = self.signature(&mut callee);
        let slots = self.slots(&callee, &parameters, 1);
        let mut arguments = self.pass(slots, items, callee.file, &callee.params, 1, at);
        let own = match self.types.see(parameters[0]) {
            Type::Ref(changes, _) => self.address(x, changes),
            _ => x,
        };
        arguments.insert(0, (0, own));
        self.settle(&callee);
        X::new(K::Call(callee, arguments), gives, at)
    }

    fn call_any(
        &mut self,
        x: X,
        face: DeclId,
        arguments: &[Ty],
        name: Name,
        items: &'static [Item],
        at: At,
    ) -> X {
        let one = &self.program.decls[face];
        let Shape::Interface(all) = one.shape else { unreachable!() };
        let Some(&(_, of)) = all.iter().find(|(one, _)| *one == name) else {
            return self.str_of(x);
        };
        let params = one.of.iter().map(|one| one.name).zip(arguments.iter().copied()).collect();
        let (file, own) = (one.file, x.ty);
        let (parameters, gives) = self.apart(file, params, |world| world.face_type(of, own));
        let slots = parameters[1..].iter().map(|&ty| Slot { name: None, ty, preset: None });
        let arguments = self.pass(slots.collect(), items, file, &[], 1, at);
        let x = self.address(x, true);
        X::new(K::CallAny(x.of(), name, arguments), gives, at)
    }

    // Records and variants.

    /// The record that is wanted, when this file can write its fields without its name.
    pub fn record_wanted(&self, want: Option<Ty>) -> Option<DeclId> {
        let Type::Named(decl, _) = self.types.see(want?) else { return None };
        matches!(self.program.decls[decl].shape, Shape::Record(_)).then_some(decl)
    }

    pub fn make_wanted(&mut self, want: Ty, items: &'static [Item], at: At) -> X {
        let Type::Named(decl, _) = self.types.see(want) else { unreachable!() };
        let name = self.program.decls[decl].name;
        self.make(self.body.file, Some(decl), name, Some(items), Some(want), at)
    }

    /// `[..]` for a record whose only field is a list or an array.
    pub fn make_row(&mut self, want: Ty, items: &'static [E], at: At) -> X {
        let row = self.node(Kind::Items(items.to_vec()), at);
        let item = Item { name: None, value: row, attributes: Vec::new(), preset: None };
        self.make_wanted(want, vec![item].leak(), at)
    }

    fn node(&self, kind: Kind, at: At) -> E {
        Box::leak(Box::new(crate::syntax::tree::Node { kind, at }))
    }

    /// A value of a record or a variant. `of` is the type when it is known, and without `items`
    /// nothing stands behind the name.
    pub fn make(
        &mut self,
        file: FileId,
        of: Option<DeclId>,
        name: Name,
        items: Option<&'static [Item]>,
        want: Option<Ty>,
        at: At,
    ) -> X {
        let owner = match of {
            Some(decl) => self.variant(decl, name).map(|number| (self.real(decl), number)),
            None => self.owner(file, name),
        };
        let owner = owner.or_else(|| match self.types.see(want?) {
            Type::Named(decl, _) => self.variant(decl, name).map(|number| (decl, number)),
            _ => None,
        });
        let Some((decl, number)) = owner else { refuse!(at, "the type or variant {name}") };
        let one = &self.program.decls[decl];
        let (home, of) = (one.file, one.of);
        let unknown = self.fresh(of);
        let ty = self.types.named(decl, unknown.iter().map(|one| one.1).collect());
        let cases = self.cases(ty);
        let slots = cases[number].fields.iter().map(|field| Slot {
            name: field.0,
            ty: field.1,
            preset: field.2.and_then(|item| item.preset),
        });
        let slots: Vec<Slot> = slots.collect();
        let Some(items) = items else {
            if slots.is_empty() && !matches!(self.program.decls[decl].shape, Shape::Record(_)) {
                return X::new(K::Make(number, Vec::new()), ty, at);
            }
            return self.maker(ty, number, slots, at);
        };
        // A second name of a type may have filled in its parameters.
        if let Some(crate::program::Entry::Type(alias)) = self.program.entry(file, name)
            && matches!(self.program.decls[alias].shape, Shape::Alias(_))
            && self.program.decls[alias].of.is_empty()
            && self.real(alias) == decl
        {
            let known = self.fill(alias, Vec::new(), at);
            self.types.unite(ty, known);
        }
        if let Some(want) = want
            && let Type::Named(other, all) = self.types.see(want)
            && other == decl
        {
            for (one, &other) in unknown.iter().zip(all) {
                self.types.unite(one.1, other);
            }
        }
        let parts = self.pass(slots, items, home, &unknown, 0, at);
        X::new(K::Make(number, parts), ty, at)
    }

    /// A variant or a record where a function is wanted: the one that makes it.
    fn maker(&mut self, ty: Ty, number: usize, slots: Vec<Slot>, at: At) -> X {
        let mark = self.enter();
        let outer = self.enter_function();
        let (mut parameters, mut parts, mut kinds) = (Vec::new(), Vec::new(), Vec::new());
        for (i, slot) in slots.iter().enumerate() {
            let id = self.local(None, slot.ty);
            parameters.push(id);
            kinds.push(slot.ty);
            parts.push((i, X::new(K::Local(id), slot.ty, at)));
        }
        let frame = std::mem::replace(&mut self.body.frame, outer);
        self.leave(mark);
        let body = X::new(K::Make(number, parts), ty, at);
        let whole = self.types.make(Type::Function(kinds.leak(), ty));
        let lambda = crate::typed::Lambda { parameters, body, gives: ty, frame };
        X::new(K::Lambda(lambda.into()), whole, at)
    }

    // Behind a dot without a call.

    pub fn field(&mut self, e: E, of: E, name: Name, want: Option<Ty>) -> X {
        if let Some(x) = self.asked_value(of, name, e.at) {
            return x;
        }
        if let Some(file) = self.module_named(of) {
            if name.is_big() {
                return self.make(file, None, name, None, want, e.at);
            }
            return self.named(file, name, e.at);
        }
        let ty = match of.kind {
            Kind::Inferred => want.map(|want| match self.types.see(want) {
                Type::Ref(_, of) => of,
                _ => want,
            }),
            _ => self.type_named(of),
        };
        let Some(ty) = ty else { return self.place(e) };
        if name.is_big() {
            let decl = self.decl_of(ty);
            return self.make(self.body.file, decl, name, None, want, e.at);
        }
        match self.member(ty, name) {
            Some(callee) => self.function_value(callee, e.at),
            None => refuse!(e.at, "the function {name} of {}", self.show(ty)),
        }
    }

    // What the machine gives: `raw` and `bits`.

    fn native(&mut self, name: Name, items: &'static [Item], want: Option<Ty>, at: At) -> X {
        let (parameters, gives) = self.native_type(name, at);
        self.expect(gives, want);
        let slots = parameters.iter().map(|&ty| Slot { name: None, ty, preset: None }).collect();
        let arguments = self.pass(slots, items, self.body.file, &[], 0, at);
        X::new(K::Native(name, arguments.into_iter().map(|one| one.1).collect()), gives, at)
    }

    fn native_type(&mut self, name: Name, at: At) -> (Vec<Ty>, Ty) {
        let item = self.types.open();
        if name.text().contains("lanes_") || name.text().contains("reduce_") {
            return self.lanes_type(name.text(), item);
        }
        let lent = self.types.reference(false, item);
        let number = |world: &mut World| world.body.counts.push(item);
        let truth = self.truth;
        match name.text() {
            "and" | "or" | "xor" => {
                number(self);
                (vec![item, item], item)
            }
            "shl" | "shr" => {
                number(self);
                (vec![item, INT], item)
            }
            "not" => {
                number(self);
                (vec![item], item)
            }
            "truncate" | "fits" => {
                number(self);
                let other = self.types.open();
                self.body.counts.push(other);
                if name.text() == "fits" {
                    return (vec![item, other], truth);
                }
                (vec![item], other)
            }
            "trunc" => (vec![FLOAT], INT),
            "sqrt" => (vec![FLOAT], FLOAT),
            "tag" | "hash" | "address" | "size_of" => (vec![lent], INT),
            "owns" => (vec![lent], truth),
            "equal" => (vec![lent, lent], truth),
            "drop" => (vec![lent], UNIT),
            "isolated" => (vec![lent], UNIT),
            "read" => (vec![lent], item),
            "leading" | "trailing" => (vec![WORD], INT),
            "high" => (vec![WORD, WORD], WORD),
            "word" => (vec![INT], INT),
            "byte" => (vec![INT], BYTE),
            "put" => (vec![INT, INT], UNIT),
            "write" | "back" => (vec![INT, item], UNIT),
            "point" => (vec![INT], self.types.reference(true, item)),
            "copy" => (vec![INT, INT, INT], UNIT),
            "text" => (vec![INT, INT], STR),
            "splat" => (vec![item], self.lanes_of(item)),
            "blank" => (Vec::new(), item),
            // Where it begins and how many there are, as a view of a `str` or a list.
            "view" => (vec![INT, INT], item),
            "system" => (vec![INT; 7], INT),
            "foreign" => (vec![INT; 3], INT),
            "fetch_add" => (vec![INT, INT], INT),
            "compare_swap" => (vec![INT, INT, INT], INT),
            "heap" | "base" | "limit" | "machine" | "frame" | "block_size" | "stack_size" => {
                (Vec::new(), INT)
            }
            "threaded" | "linked" | "has_aes" | "has_sha" => (Vec::new(), truth),
            _ => refuse!(at, "{name} of the machine"),
        }
    }

    /// So many lanes of a type, however many that are.
    fn lanes_of(&mut self, item: Ty) -> Ty {
        let count = self.types.open();
        self.types.named(self.program.built.array, vec![item, count])
    }

    fn lanes_type(&mut self, name: &str, item: Ty) -> (Vec<Ty>, Ty) {
        let all = self.lanes_of(item);
        let list = self.list(item);
        match name {
            "lanes_load" => (vec![self.types.reference(false, list), INT], all),
            "lanes_store" => (vec![all, self.types.reference(true, list), INT], UNIT),
            "lanes_swizzle" => {
                let which = self.lanes_of(BYTE);
                let Type::Named(_, parts) = self.types.see(which) else { unreachable!() };
                (vec![all, which], self.types.named(self.program.built.array, vec![item, parts[1]]))
            }
            "lanes_shl" | "lanes_shr" => (vec![all, INT], all),
            "lanes_cast" => {
                let other = self.types.open();
                let Type::Named(_, parts) = self.types.see(all) else { unreachable!() };
                let gives = vec![other, parts[1]];
                (vec![all], self.types.named(self.program.built.array, gives))
            }
            "lanes_bits" => {
                let other = self.types.open();
                (vec![all], self.lanes_of(other))
            }
            _ if name.starts_with("reduce_") => (vec![all], item),
            _ => (vec![all, all], all),
        }
    }

    // `?`

    pub fn attempt(&mut self, e: E, of: E, want: Option<Ty>) -> X {
        let at = e.at;
        let gives = self.body.gives.expect("a `?` stands in a function");
        let x = match (want, self.types.see(gives)) {
            (Some(want), Type::Named(decl, _)) if matches!(of.kind, Kind::Call(..)) => {
                // What is wanted of the value says what the call has to give.
                let wish =
                    if decl == self.option { vec![want] } else { vec![want, self.types.open()] };
                let wish = self.types.named(decl, wish);
                let x = self.compute(of, Some(wish));
                self.agreed(of, x, None)
            }
            _ => self.read(of, None),
        };
        let x = self.follow(x);
        let Type::Named(decl, all) = self.types.see(x.ty) else {
            refuse!(at, "`?` behind {}", self.show(x.ty))
        };
        let id = self.local(None, x.ty);
        let held = X::new(K::Local(id), x.ty, at);
        let set = X::new(K::Let(id, x.of()), UNIT, at);
        let failed = if decl == self.option {
            let none = self.types.open();
            let none = self.option(none);
            let none = X::new(K::Make(1, Vec::new()), none, at);
            self.agree(e, none, gives)
        } else {
            let (value, error) = (self.types.open(), self.types.open());
            let result = self.types.named(self.result, vec![value, error]);
            self.types.unite(gives, result);
            let part = X::new(K::Part(held.clone().of(), 1, 0), all[1], at);
            let part = self.agree(e, part, error);
            X::new(K::Make(1, vec![(0, part)]), gives, at)
        };
        let is = X::new(K::Is(held.clone().of(), vec![1]), self.truth, at);
        let leaves = X::new(K::Return(Some(failed.of())), NEVER, at);
        let nothing = X::new(K::Nothing, UNIT, at);
        let test = X::new(K::Choose(vec![(is, leaves)], Some(nothing.of())), UNIT, at);
        let part = X::new(K::Part(held.of(), 0, 0), all[0], at);
        X::new(K::Block(vec![set, test], part.of()), all[0], at)
    }
}
