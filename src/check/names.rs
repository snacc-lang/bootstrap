//! What names mean: types as they are written, functions of a type, variants.

use crate::check::Known;
use crate::program::{Block, CORE, DeclId, Entry, FileId, Shape};
use crate::refuse;
use crate::syntax::name::Name;
use crate::syntax::source::At;
use crate::syntax::tree::{Declared, E, Item, Kind, Member, Node, Op, TypeParameter};
use crate::typed::Callee;
use crate::types::{STR, Ty, Type};
use crate::world::World;

impl World {
    pub fn find(&self, name: Name) -> Option<Known> {
        self.body.scope.iter().rev().find(|(one, _)| *one == name).map(|(_, known)| *known)
    }

    // Types.

    pub fn read_type(&mut self, e: E) -> Ty {
        match &e.kind {
            Kind::NamedType(path, items) => self.named_type(path, items, e.at),
            Kind::TupleType(items) if items.len() == 1 && items[0].name.is_none() => {
                self.read_type(items[0].value)
            }
            Kind::TupleType(items) => {
                let parts: Vec<_> =
                    items.iter().map(|item| (item.name, self.read_type(item.value))).collect();
                self.types.make(Type::Tuple(parts.leak()))
            }
            Kind::Arrow(parameters, gives) => {
                let parameters: Vec<_> =
                    parameters.iter().map(|&one| self.read_type(one)).collect();
                let gives = self.read_type(gives);
                self.types.make(Type::Function(parameters.leak(), gives))
            }
            Kind::ReferenceType(changes, of) => {
                let of = self.read_type(of);
                self.types.reference(*changes, of)
            }
            Kind::AnyType(of) => {
                let (decl, arguments) = self.face(of);
                self.types.make(Type::Any(decl, arguments.leak()))
            }
            Kind::Blank => self.types.open(),
            other => refuse!(e.at, "the type {other:?}"),
        }
    }

    /// An interface with its type arguments.
    pub fn face(&mut self, e: E) -> (DeclId, Vec<Ty>) {
        let Kind::NamedType(path, items) = &e.kind else {
            refuse!(e.at, "an interface that is no name")
        };
        let Some((decl, _)) = self.program.declared(self.body.file, path) else {
            refuse!(e.at, "the interface {path:?}")
        };
        if let Shape::Alias(of) = self.program.decls[decl].shape {
            return self.apart(self.program.decls[decl].file, Vec::new(), |world| world.face(of));
        }
        let arguments = self.arguments(decl, items);
        (decl, arguments)
    }

    /// What stands in brackets behind a type, with the defaults of what is left out.
    fn arguments(&mut self, decl: DeclId, items: &[Item]) -> Vec<Ty> {
        let (of, file) = (self.program.decls[decl].of, self.program.decls[decl].file);
        let mut out: Vec<Ty> = Vec::new();
        for (i, one) in of.iter().enumerate() {
            let ty = if let Some(item) = items.get(i) {
                self.argument(one, item.value)
            } else if let Some(preset) = one.preset {
                let params = of.iter().map(|one| one.name).zip(out.iter().copied()).collect();
                self.apart(file, params, |world| world.argument(one, preset))
            } else {
                self.types.open()
            };
            out.push(ty);
        }
        out
    }

    fn argument(&mut self, one: &'static TypeParameter, e: E) -> Ty {
        if one.value.is_some() { self.count(e) } else { self.read_type(e) }
    }

    /// A number between types: written out, a constant, or a sum of those.
    pub fn count(&mut self, e: E) -> Ty {
        let value = match &e.kind {
            Kind::Number(value) => *value,
            Kind::Blank => return self.types.open(),
            Kind::Operator(op, a, b) => {
                let (a, b) = (self.count(a), self.count(b));
                let (Type::Value(a), Type::Value(b)) = (self.types.see(a), self.types.see(b))
                else {
                    // Another part of the type says it, or nobody does.
                    return self.types.open();
                };
                match op {
                    Op::Add => a + b,
                    Op::Sub => a - b,
                    Op::Mul => a * b,
                    Op::Div => a / b,
                    Op::Rem => a % b,
                    _ => refuse!(e.at, "{op:?} between types"),
                }
            }
            Kind::NamedType(path, _) => return self.count_named(path, e.at),
            Kind::Name(name) | Kind::Capital(name) => return self.count_named(&[*name], e.at),
            Kind::Field(of, name) => match of.kind {
                Kind::Name(module) => return self.count_named(&[module, *name], e.at),
                _ => refuse!(e.at, "a number between types"),
            },
            _ => refuse!(e.at, "a number between types"),
        };
        self.types.make(Type::Value(value))
    }

    fn count_named(&mut self, path: &[Name], at: At) -> Ty {
        if let Some(param) = self.param(path[0]) {
            return param;
        }
        let mut home = self.body.file;
        for &name in path {
            match self.program.entry(home, name) {
                Some(Entry::Module(next)) => home = next,
                Some(Entry::Value(_)) => {
                    let (file, member) = self.value_named(home, name).expect("it is there");
                    let global = self.constant(file, member);
                    let value = self.number_at(global);
                    return self.types.make(Type::Value(value));
                }
                _ => match self.owner(home, name) {
                    Some((_, number)) => return self.types.make(Type::Value(number as i64)),
                    None => break,
                },
            }
        }
        refuse!(at, "the number {path:?} between types")
    }

    fn named_type(&mut self, path: &[Name], items: &[Item], at: At) -> Ty {
        if let [name] = path
            && let Some(param) = self.param(*name)
        {
            return param;
        }
        let Some((decl, None)) = self.program.declared(self.body.file, path) else {
            refuse!(at, "the type {path:?}")
        };
        if let Shape::Interface(_) = self.program.decls[decl].shape {
            // An interface as the type of a parameter is a type parameter without a name. Its
            // number is one, so that whoever reads the parameters again finds it.
            let name = Name::new(&format!("the interface {}", self.body.hidden));
            self.body.hidden += 1;
            if let Some(param) = self.param(name) {
                return param;
            }
            let ty = self.types.open();
            self.body.params.push((name, ty));
            return ty;
        }
        let arguments = self.arguments(decl, items);
        self.fill(decl, arguments, at)
    }

    /// The type of a declaration with its type arguments.
    pub fn fill(&mut self, decl: DeclId, arguments: Vec<Ty>, at: At) -> Ty {
        let one = &self.program.decls[decl];
        match one.shape {
            Shape::Alias(of) => {
                let params = one.of.iter().map(|one| one.name).zip(arguments).collect();
                self.apart(one.file, params, |world| world.read_type(of))
            }
            Shape::BuiltIn => {
                let found = self.program.built.scalars.iter().find(|(_, _, one)| *one == decl);
                match found {
                    Some(&(_, scalar, _)) => self.types.make(scalar),
                    None if decl == self.program.built.never => crate::types::NEVER,
                    None => self.types.named(decl, arguments),
                }
            }
            Shape::Interface(_) => refuse!(at, "the interface {} as a type", one.name),
            _ => self.types.named(decl, arguments),
        }
    }

    /// The type that an expression names, with variables for its type parameters.
    pub fn type_named(&mut self, e: E) -> Option<Ty> {
        let decl = match e.kind {
            Kind::Name(name) | Kind::Capital(name) => {
                if self.find(name).is_some() {
                    return None;
                }
                if let Some(param) = self.param(name) {
                    let is_type = !matches!(self.types.see(param), Type::Value(_));
                    return is_type.then_some(param);
                }
                match self.program.entry(self.body.file, name)? {
                    Entry::Type(decl) => decl,
                    _ => return None,
                }
            }
            Kind::Field(of, name) => match self.program.entry(self.module_named(of)?, name)? {
                Entry::Type(decl) => decl,
                _ => return None,
            },
            _ => return None,
        };
        if let Shape::Interface(_) = self.program.decls[decl].shape {
            return None;
        }
        let arguments = self.fresh(self.program.decls[decl].of);
        Some(self.fill(decl, arguments.into_iter().map(|one| one.1).collect(), e.at))
    }

    pub fn module_named(&self, e: E) -> Option<FileId> {
        let Kind::Name(name) = e.kind else { return None };
        if self.find(name).is_some() || self.param(name).is_some() {
            return None;
        }
        // `core.exit` is the one of the library, also where a file has a `core` of its own.
        if name.text() == "core" {
            return Some(CORE);
        }
        match self.program.entry(self.body.file, name)? {
            Entry::Module(file) => Some(file),
            _ => None,
        }
    }

    // Values of files.

    /// The value of a file with this name. A second name for one leads to the first.
    pub fn value_named(&self, file: FileId, name: Name) -> Option<(FileId, &'static Member)> {
        let Some(Entry::Value(member)) = self.program.entry(file, name) else { return None };
        // Core lends its names to every file.
        let own = self.program.files[file].entries.contains_key(&name);
        let file = if own { file } else { CORE };
        if let Declared::Value { of: None, value } = &member.kind {
            let other = match value.kind {
                Kind::Name(other) => Some((file, other)),
                Kind::Field(Node { kind: Kind::Name(module), .. }, other) => {
                    match self.program.entry(file, *module) {
                        Some(Entry::Module(next)) => Some((next, other)),
                        _ => None,
                    }
                }
                _ => None,
            };
            if let Some((next, other)) = other
                && let Some(found) = self.value_named(next, other)
            {
                return Some(found);
            }
        }
        Some((file, member))
    }

    /// The type and the number of a variant that a file knows by this name alone.
    pub fn owner(&self, file: FileId, name: Name) -> Option<(DeclId, usize)> {
        // What a file has itself goes before what core lends to all of them.
        for file in [file, CORE] {
            if let Some(&Entry::Type(decl)) = self.program.files[file].entries.get(&name) {
                let decl = self.real(decl);
                if let Shape::Record(_) = self.program.decls[decl].shape {
                    return Some((decl, 0));
                }
            }
            for &decl in &self.program.files[file].types {
                if let Some(number) = self.variant(decl, name) {
                    return Some((self.real(decl), number));
                }
            }
        }
        None
    }

    /// The number of the variant with this name.
    pub fn variant(&self, decl: DeclId, name: Name) -> Option<usize> {
        let one = &self.program.decls[self.real(decl)];
        match one.shape {
            Shape::Variants(all) => all.iter().position(|one| one.name == name),
            Shape::Record(_) => (one.name == name).then_some(0),
            _ => None,
        }
    }

    /// The type behind second names.
    pub fn real(&self, decl: DeclId) -> DeclId {
        let one = &self.program.decls[decl];
        if let Shape::Alias(of) = one.shape
            && let Kind::NamedType(path, _) = &of.kind
            && let Some((next, None)) = self.program.declared(one.file, path)
        {
            return self.real(next);
        }
        decl
    }

    // Functions of types.

    /// The function of this name that a type has, with what its block says about the type.
    pub fn member(&mut self, of: Ty, name: Name) -> Option<Callee> {
        // A view has the functions of what it is a piece of.
        let of = self.viewed(of).unwrap_or(of);
        let decl = self.decl_of(of)?;
        let all: Vec<&'static Block> = self.program.decls[decl].blocks.clone();
        let here = self.body.file;
        let seen = |world: &World, block: &Block| {
            let home = world.program.decls[decl].file;
            block.file == here
                || block.file == home
                || block.file == CORE
                || world.program.files[here].uses.contains(&block.file)
        };
        let with: Vec<_> = all.into_iter().filter(|one| one.members.contains_key(&name)).collect();
        // What a file adds counts for the interfaces of other files too, so those come last.
        let (near, far): (Vec<_>, Vec<_>) = with.into_iter().partition(|one| seen(self, one));
        near.into_iter().chain(far).find_map(|block| self.member_in(of, name, block))
    }

    fn member_in(&mut self, of: Ty, name: Name, block: &'static Block) -> Option<Callee> {
        let mut params = self.fresh(block.of);
        let member = block.members[&name];
        let own = self.fill(block.to, params.iter().map(|one| one.1).collect(), member.at);
        if !self.types.unite(own, of) || !self.bounds_hold(block, &params) {
            return None;
        }
        let Declared::Value { value: Node { kind: Kind::Function(function), .. }, .. } =
            &member.kind
        else {
            refuse!(member.at, "a value in the block of a type")
        };
        params.push((Name::new("Self"), of));
        params.extend(self.fresh(&member.of));
        let block = Some(block);
        Some(Callee { function, file: block?.file, of: &member.of, block, params })
    }

    fn bounds_hold(&mut self, block: &'static Block, params: &[(Name, Ty)]) -> bool {
        block.of.iter().zip(params).all(|(one, &(_, ty))| {
            self.types.is_open(ty)
                || one.bounds.iter().all(|bound| {
                    let (face, _) =
                        self.apart(block.file, params.to_vec(), |world| world.face(bound));
                    self.fits(ty, face)
                })
        })
    }

    /// Whether a type has every function of an interface.
    pub fn fits(&mut self, of: Ty, face: DeclId) -> bool {
        let of = self.viewed(of).unwrap_or(of);
        let one = self.types.see(of);
        if self.program.decls[face].file == CORE {
            match self.program.decls[face].name.text() {
                "Integer" => return matches!(one, Type::Int(_)),
                "Float" => return matches!(one, Type::Float(_)),
                "Number" => return self.is_number(of),
                "Enum" => {
                    return matches!(one, Type::Named(decl, _)
                        if matches!(self.program.decls[decl].shape, Shape::Variants(_)));
                }
                "Eq" => return self.compares(of, &mut Vec::new()),
                _ => {}
            }
        }
        let Shape::Interface(all) = self.program.decls[face].shape else { return false };
        if let Type::Any(other, _) = one {
            return other == face;
        }
        all.iter().all(|&(name, _)| match (name.text(), one) {
            ("str" | "copy", _) => true,
            // Tuples have an order when their parts do.
            ("<", Type::Tuple(parts)) => parts.iter().all(|&(_, part)| self.fits(part, face)),
            _ => self.member(of, name).is_some(),
        })
    }

    /// Whether a value of the type can be a key: no function, no `any` and no float is in it.
    fn compares(&mut self, of: Ty, around: &mut Vec<Ty>) -> bool {
        let of = self.types.plain(of);
        if around.contains(&of) {
            return true;
        }
        around.push(of);
        let out = match self.types.see(of) {
            Type::Function(..) | Type::Any(..) | Type::Float(_) => false,
            Type::Ref(_, one) => self.compares(one, around),
            Type::Named(decl, all) if matches!(self.program.decls[decl].shape, Shape::BuiltIn) => {
                self.compares(all[0], around)
            }
            Type::Named(..) | Type::Tuple(_) => {
                self.member(of, Name::new("==")).is_some()
                    || self
                        .cases(of)
                        .iter()
                        .flat_map(|case| &case.fields)
                        .all(|field| self.compares(field.1, around))
            }
            _ => true,
        };
        around.pop();
        out
    }

    /// A function of core that takes one type.
    pub fn core_function(&mut self, name: &str, of: Ty) -> Callee {
        let Some((file, member)) = self.value_named(CORE, Name::new(name)) else {
            refuse!(0, "core without {name}")
        };
        let mut callee = self.callee(file, member).expect("it is a function");
        callee.params[0].1 = of;
        callee
    }

    /// A function of a file, with variables for its type parameters.
    pub fn callee(&mut self, file: FileId, member: &'static Member) -> Option<Callee> {
        let Declared::Value { value: Node { kind: Kind::Function(function), .. }, .. } =
            &member.kind
        else {
            return None;
        };
        let params = self.fresh(&member.of);
        Some(Callee { function, file, of: &member.of, block: None, params })
    }

    pub fn is_str(&self, of: Ty) -> bool {
        self.types.see(of) == self.types.see(STR)
    }
}
