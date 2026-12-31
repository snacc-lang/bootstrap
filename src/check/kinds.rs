//! Questions about types, which are all answered while a body is typed: `T is`, `T.variants`,
//! `v.fields`, attributes. What does not hold is not typed at all.

use crate::check::Known;
use crate::program::Shape;
use crate::refuse;
use crate::syntax::name::Name;
use crate::syntax::source::At;
use crate::syntax::tree::{Choice, Declared, E, Item, Kind, Member};
use crate::typed::{K, X};
use crate::types::{INT, STR, Ty, Type, UNIT};
use crate::world::World;

/// Who is asked for something.
enum Asked {
    Type(Ty),
    Known(Known),
}

impl World {
    // `T is`

    /// Whether the type fits a pattern. If so, the names of the pattern are known from here on.
    pub fn learn(&mut self, value: E, pattern: E) -> bool {
        let Kind::Capital(name) = value.kind else { refuse!(value.at, "`is` behind no type") };
        let Some(of) = self.param(name) else { refuse!(value.at, "`is` behind {name}") };
        if let Kind::NamedType(path, _) = &pattern.kind
            && let Some((decl, None)) = self.program.declared(self.body.file, path)
            && self.param(path[0]).is_none()
            && matches!(self.program.decls[self.real(decl)].shape, Shape::Interface(_))
        {
            return self.fits(of, self.real(decl));
        }
        let mark = self.enter();
        let mut new = Vec::new();
        self.unknown(pattern, true, &mut new);
        for &name in &new {
            let ty = self.types.open();
            self.body.params.push((name, ty));
        }
        let ty = self.read_type(pattern);
        // Nobody gets a file or a directory out of a type parameter.
        let single = self.decl_of(ty).is_some_and(|decl| self.drops(decl));
        if single || !self.types.unite(ty, of) {
            self.leave(mark);
            return false;
        }
        for name in new {
            let ty = self.param(name).expect("it was defined above");
            let ty = self.types.plain(ty);
            let value = matches!(self.types.see(ty), Type::Value(_));
            let inner = if value { ty } else { self.types.make(Type::Param(name, ty)) };
            self.body.params.push((name, inner));
        }
        if self.types.rigid(of) {
            let known = self.read_type(pattern);
            self.body.params.push((name, known));
            self.types.learn(of, known);
        }
        true
    }

    /// The names in a type that nothing here has. They stand for whatever is there.
    fn unknown(&mut self, e: E, whole: bool, out: &mut Vec<Name>) {
        match &e.kind {
            Kind::NamedType(path, items) => {
                let known = |world: &World| {
                    path.len() > 1
                        || world.param(path[0]).is_some()
                        || world.program.entry(world.body.file, path[0]).is_some()
                };
                if !whole && items.is_empty() && !known(self) && !out.contains(&path[0]) {
                    out.push(path[0]);
                }
                for item in items {
                    self.unknown(item.value, false, out);
                }
            }
            Kind::TupleType(items) => {
                for item in items {
                    self.unknown(item.value, false, out);
                }
            }
            Kind::Arrow(parameters, gives) => {
                for one in parameters.iter().chain([gives]) {
                    self.unknown(one, false, out);
                }
            }
            Kind::ReferenceType(_, of) => self.unknown(of, false, out),
            _ => {}
        }
    }

    /// `T is { ... }`: the first arm that holds is the value.
    pub fn choose_type(
        &mut self,
        value: E,
        arms: &'static [Choice],
        want: Option<Ty>,
        at: At,
    ) -> X {
        let mut arms = arms.iter();
        while let Some(arm) = arms.next() {
            let mark = self.enter();
            if matches!(arm.of.kind, Kind::Blank) || self.learn(value, arm.of) {
                let cond = arm.cond.map(|cond| self.condition(cond));
                let known = cond.as_ref().map_or(Some(true), |cond| self.constant_truth(cond));
                match known {
                    Some(true) => {
                        let out = self.read(arm.value, want);
                        self.leave(mark);
                        return out;
                    }
                    Some(false) => {}
                    None => refuse!(at, "an arm for a type with a condition"),
                }
            }
            self.leave(mark);
        }
        refuse!(at, "a type that no arm fits")
    }

    // Variants and fields.

    /// Who is asked for `name`. What a type has under that name itself goes first.
    fn asked(&mut self, e: E, name: Name) -> Option<Asked> {
        if let Some(known) = self.is_known(e) {
            return Some(Asked::Known(known));
        }
        if !matches!(name.text(), "variants" | "attr" | "name" | "drops") {
            return None;
        }
        let of = self.type_named(e)?;
        self.member(of, name).is_none().then_some(Asked::Type(of))
    }

    fn case(&mut self, of: Ty, number: usize) -> std::rc::Rc<Vec<crate::check::Case>> {
        let cases = self.cases(of);
        assert!(number < cases.len());
        cases
    }

    /// `T.name`, `v.name` and other answers that need no call.
    pub fn asked_value(&mut self, of: E, name: Name, at: At) -> Option<X> {
        let asked = self.asked(of, name)?;
        let text = |text: String| X::new(K::Text(text.into_bytes().leak()), STR, at);
        Some(match (asked, name.text()) {
            (Asked::Type(ty), "name") => {
                let ty = self.types.bare(ty);
                text(self.show(ty))
            }
            (Asked::Type(ty), "drops") => {
                let drops = self.decl_of(ty).is_some_and(|decl| self.drops(decl));
                self.known(drops, at)
            }
            (Asked::Known(Known::Variant(ty, number)), "name") => {
                let cases = self.case(ty, number);
                text(cases[number].name.map_or(String::new(), |name| name.text().into()))
            }
            (Asked::Known(Known::Field(ty, number, field)), "name") => {
                let cases = self.case(ty, number);
                text(cases[number].fields[field].0.map_or(String::new(), |name| name.text().into()))
            }
            // Whoever wrote the source could see all that is asked for here.
            (Asked::Known(Known::Variant(..)), "sealed") => self.known(false, at),
            _ => refuse!(at, "the question for {name}"),
        })
    }

    /// What a loop over `@T.variants` or `@v.fields` goes through.
    pub fn rounds(&mut self, over: E) -> Option<Vec<Known>> {
        let Kind::Early(inner) = over.kind else { return None };
        self.parts(inner)
    }

    fn parts(&mut self, e: E) -> Option<Vec<Known>> {
        let Kind::Field(of, name) = e.kind else { return None };
        match (self.asked(of, name)?, name.text()) {
            (Asked::Type(ty), "variants") => {
                Some((0..self.cases(ty).len()).map(|i| Known::Variant(ty, i)).collect())
            }
            (Asked::Known(Known::Variant(ty, number)), "fields") => {
                let cases = self.case(ty, number);
                let count = cases[number].fields.len();
                Some((0..count).map(|i| Known::Field(ty, number, i)).collect())
            }
            _ => None,
        }
    }

    /// `T.variants.len()`, `v.has(&x)`, `f.attr()` and other questions with brackets.
    pub fn ask(&mut self, base: E, name: Name, items: &'static [Item], at: At) -> Option<X> {
        if name.text() == "len"
            && let Some(all) = self.parts(base)
        {
            return Some(self.written(all.len() as i64, INT, at));
        }
        let asked = self.asked(base, name)?;
        Some(match (asked, name.text()) {
            (asked, "attr") => self.attribute(asked, at),
            (Asked::Known(Known::Field(ty, number, field)), "default") => {
                self.default(ty, number, field, at)
            }
            (Asked::Known(Known::Variant(ty, number)), "has") => {
                let wanted = self.types.reference(false, ty);
                let x = self.read(items[0].value, Some(wanted));
                if self.cases(ty).len() == 1 {
                    return Some(self.known(true, at));
                }
                let x = self.deref(x);
                X::new(K::Is(x.of(), vec![number]), self.truth, at)
            }
            (Asked::Known(Known::Variant(ty, number)), "new") => self.build(ty, number, items, at),
            _ => refuse!(at, "the question for {name}"),
        })
    }

    fn attribute(&mut self, asked: Asked, at: At) -> X {
        let (file, all): (_, &'static [E]) = match asked {
            Asked::Type(ty) => match self.types.see(ty) {
                Type::Named(decl, _) => {
                    (self.program.decls[decl].file, self.program.decls[decl].attributes)
                }
                _ => (0, &[]),
            },
            Asked::Known(Known::Variant(ty, number)) => match self.types.see(ty) {
                Type::Named(decl, _) => {
                    let one = &self.program.decls[decl];
                    match one.shape {
                        Shape::Variants(all) => (one.file, &all[number].attributes),
                        _ => (one.file, one.attributes),
                    }
                }
                _ => (0, &[]),
            },
            Asked::Known(Known::Field(ty, number, field)) => {
                let cases = self.case(ty, number);
                let file = self.decl_of(ty).map_or(0, |decl| self.program.decls[decl].file);
                (file, cases[number].fields[field].2.map_or(&[], |item| &item.attributes))
            }
            Asked::Known(Known::Local(_)) => refuse!(at, "the attribute of a value"),
        };
        let of = self.types.open();
        let ty = self.option(of);
        X::new(K::Attribute(file, all), ty, at)
    }

    /// `f.default()`: what a field gets when a call leaves it out.
    fn default(&mut self, whole: Ty, number: usize, field: usize, at: At) -> X {
        let cases = self.case(whole, number);
        let (_, of, item) = cases[number].fields[field];
        let ty = self.option(of);
        let Some(preset) = item.and_then(|item| item.preset) else {
            return X::new(K::Make(1, Vec::new()), ty, at);
        };
        let Type::Named(decl, arguments) = self.types.see(whole) else { unreachable!() };
        let one = &self.program.decls[decl];
        let params = one.of.iter().map(|one| one.name).zip(arguments.iter().copied()).collect();
        let value = self.preset(one.file, params, preset, of);
        X::new(K::Make(0, vec![(0, value)]), ty, at)
    }

    /// `v.new(for f in @v.fields { ... })`
    fn build(&mut self, ty: Ty, number: usize, items: &'static [Item], at: At) -> X {
        let Kind::Each(left, _, body) = items[0].value.kind else {
            refuse!(at, "`new` without a loop over the fields")
        };
        let cases = self.case(ty, number);
        let mut parts = Vec::new();
        for (i, field) in cases[number].fields.iter().enumerate() {
            let mark = self.enter();
            if let Kind::Bind(name) = left.kind {
                self.body.scope.push((name, Known::Field(ty, number, i)));
            }
            parts.push((i, self.read(body, Some(field.1))));
            self.leave(mark);
        }
        X::new(K::Make(number, parts), ty, at)
    }

    /// A loop over parts, written out: one round for each.
    pub fn each_part(&mut self, left: E, all: Vec<Known>, body: E, at: At) -> X {
        let mut rounds = Vec::new();
        self.body.loops.push(false);
        for one in all {
            let mark = self.enter();
            if let Kind::Bind(name) = left.kind {
                self.body.scope.push((name, one));
            }
            rounds.push(self.read(body, Some(UNIT)));
            self.leave(mark);
        }
        self.body.loops.pop();
        X::new(K::Rounds(rounds), UNIT, at)
    }
}
