//! Types a body at its first call. The rules are those of `compiler/check`, without its refusals:
//! what the wanted type decides, what is read through a reference, and what a match binds.

mod calls;
mod kinds;
mod lines;
mod names;
mod numbers;
mod patterns;
mod values;
mod views;

use std::collections::HashMap;
use std::rc::Rc;

use crate::program::{DeclId, FileId, Shape};
use crate::refuse;
use crate::syntax::name::Name;
use crate::syntax::tree::{Item, Kind, ParameterType, Receiver, TypeParameter};
use crate::typed::{Callee, Local, LocalId, Typed, X};
use crate::types::{NEVER, Ty, Type, UNIT};
use crate::world::World;

/// What a name stands for besides what files define.
#[derive(Clone, Copy)]
pub enum Known {
    Local(LocalId),
    /// The variant of a round of `for v in @T.variants`, and the field of `for f in @v.fields`.
    Variant(Ty, usize),
    Field(Ty, usize, usize),
}

/// What is known while a body is typed.
#[derive(Default)]
pub struct Body {
    pub file: FileId,
    pub params: Vec<(Name, Ty)>,
    pub scope: Vec<(Name, Known)>,
    pub locals: Vec<Local>,
    /// The function around the current line: 0 is the body itself, the others are values in it.
    pub frame: usize,
    /// The function around each of them.
    pub around: Vec<usize>,
    /// The names that the first of several ways has bound.
    pub ways: Vec<(Name, LocalId)>,
    pub gives: Option<Ty>,
    /// The loops around the current line, and whether a `break` leaves them.
    pub loops: Vec<bool>,
    /// The parameters so far whose type is an interface.
    hidden: usize,
    /// The variables that have to become a number.
    counts: Vec<Ty>,
}

/// Where a scope began.
pub struct Mark {
    scope: usize,
    params: usize,
    learned: usize,
}

/// A record, a tuple or one variant of a type.
pub struct Case {
    pub name: Option<Name>,
    pub fields: Vec<(Option<Name>, Ty, Option<&'static Item>)>,
}

/// What a type is made of was asked for before.
#[derive(Default)]
pub struct Answers {
    cases: HashMap<Ty, Rc<Vec<Case>>>,
    moves: HashMap<Ty, bool>,
}

impl World {
    pub fn show(&self, of: Ty) -> String {
        let all = |all: &[Ty]| all.iter().map(|&one| self.show(one)).collect::<Vec<_>>().join(", ");
        match self.types.see(of) {
            Type::Int(one) if one.bits == 64 && one.signed => "int".into(),
            Type::Int(one) => format!("{}{}", if one.signed { "i" } else { "u" }, one.bits),
            Type::Float(bits) => format!("f{bits}"),
            Type::Str => "str".into(),
            Type::Never => "Never".into(),
            Type::Named(decl, arguments) | Type::Any(decl, arguments) => {
                let any = matches!(self.types.see(of), Type::Any(..));
                let name = self.program.decls[decl].name;
                let front = if any { "any " } else { "" };
                match arguments {
                    [] => format!("{front}{name}"),
                    _ => format!("{front}{name}({})", all(arguments)),
                }
            }
            Type::Tuple(parts) => {
                let part = |(name, one): &(Option<Name>, Ty)| match name {
                    Some(name) => format!("{name}: {}", self.show(*one)),
                    None => self.show(*one),
                };
                format!("({})", parts.iter().map(part).collect::<Vec<_>>().join(", "))
            }
            Type::Ref(changes, one) => {
                format!("&{}{}", if changes { "mut " } else { "" }, self.show(one))
            }
            Type::Function(arguments, gives) => {
                format!("({}) -> {}", all(arguments), self.show(gives))
            }
            Type::Value(value) => value.to_string(),
            Type::Param(name, _) => name.to_string(),
            Type::Var(number) => format!("?{number}"),
        }
    }

    // Scopes.

    pub fn enter(&self) -> Mark {
        Mark {
            scope: self.body.scope.len(),
            params: self.body.params.len(),
            learned: self.types.learned.len(),
        }
    }

    pub fn leave(&mut self, mark: Mark) {
        self.body.scope.truncate(mark.scope);
        self.body.params.truncate(mark.params);
        self.types.learned.truncate(mark.learned);
    }

    /// A new local name. One without a name of its own holds what an expression needs on the way.
    pub fn local(&mut self, name: Option<Name>, ty: Ty) -> LocalId {
        let id = self.body.locals.len();
        let frame = self.body.frame;
        self.body.locals.push(Local { ty, frame });
        if let Some(name) = name {
            self.body.scope.push((name, Known::Local(id)));
        }
        id
    }

    /// Does something as the code of another file would, which sees no names of this body.
    pub fn apart<T>(
        &mut self,
        file: FileId,
        params: Vec<(Name, Ty)>,
        work: impl FnOnce(&mut World) -> T,
    ) -> T {
        let file = std::mem::replace(&mut self.body.file, file);
        let params = std::mem::replace(&mut self.body.params, params);
        let scope = std::mem::take(&mut self.body.scope);
        let hidden = std::mem::take(&mut self.body.hidden);
        let out = work(self);
        self.body.file = file;
        self.body.params = params;
        self.body.scope = scope;
        self.body.hidden = hidden;
        out
    }

    /// Does something in a body of its own.
    fn alone<T>(&mut self, body: Body, work: impl FnOnce(&mut World) -> T) -> (T, Body) {
        let before = std::mem::replace(&mut self.body, body);
        let learned = std::mem::take(&mut self.types.learned);
        let out = work(self);
        self.types.learned = learned;
        (out, std::mem::replace(&mut self.body, before))
    }

    /// Variables for type parameters.
    pub fn fresh(&mut self, of: &'static [TypeParameter]) -> Vec<(Name, Ty)> {
        let mut out = Vec::new();
        for one in of {
            let ty = self.types.open();
            if one.counts() {
                self.body.counts.push(ty);
            }
            out.push((one.name, ty));
        }
        out
    }

    /// Whether this variable has to become a number.
    pub fn is_counted(&self, of: Ty) -> bool {
        let of = self.types.plain(of);
        self.body.counts.iter().any(|&one| self.types.plain(one) == of)
    }

    /// Goes into a function value.
    pub fn enter_function(&mut self) -> usize {
        self.body.around.push(self.body.frame);
        std::mem::replace(&mut self.body.frame, self.body.around.len())
    }

    // Functions.

    /// The parameters of a function as types, `self` first, and what it gives.
    pub fn signature(&mut self, callee: &mut Callee) -> (Vec<Ty>, Ty) {
        let params = std::mem::take(&mut callee.params);
        let function = callee.function;
        let block = callee.block;
        self.apart(callee.file, params, |world| {
            if let Some(block) = block
                && !world.body.params.iter().any(|(name, _)| name.text() == "Self")
            {
                let given = world.body.params[..block.of.len()].iter().map(|one| one.1).collect();
                let own = world.fill(block.to, given, function.at);
                world.body.params.push((Name::new("Self"), own));
            }
            let mut parameters = Vec::new();
            for one in &function.parameters {
                parameters.push(match one.of {
                    ParameterType::Is(of) => world.read_type(of),
                    ParameterType::Own(how) => {
                        let own = world.param(Name::new("Self")).expect("`self` is in a block");
                        match how {
                            Receiver::Takes => own,
                            how => world.types.reference(how == Receiver::Changes, own),
                        }
                    }
                    ParameterType::Unsaid => refuse!(function.at, "a parameter without a type"),
                });
            }
            let gives = function.gives.map_or(UNIT, |of| world.read_type(of));
            callee.params = std::mem::take(&mut world.body.params);
            (parameters, gives)
        })
    }

    pub fn param(&self, name: Name) -> Option<Ty> {
        self.body.params.iter().rev().find(|(one, _)| *one == name).map(|(_, ty)| *ty)
    }

    /// Types the body of a function for certain types.
    pub fn typed(&mut self, callee: &Callee) -> Typed {
        let mut inner = callee.clone();
        inner.params.retain(|(name, _)| name.text() != "Self");
        for (name, ty) in &mut inner.params {
            let bare = self.types.bare(*ty);
            // A number that has to be one is copied like any other.
            let number = matches!(self.types.see(bare), Type::Int(_) | Type::Float(_));
            let counts = callee.bounds(*name).is_some_and(|one| one.counts());
            let value = matches!(self.types.see(bare), Type::Value(_));
            let plain = value || (number && counts);
            *ty = if plain { bare } else { self.types.make(Type::Param(*name, bare)) };
        }
        let body = Body { file: callee.file, ..Body::default() };
        let ((parameters, gives, out), body) = self.alone(body, |world| {
            let (kinds, gives) = world.signature(&mut inner);
            world.body.params = inner.params.clone();
            world.body.gives = Some(gives);
            let mut parameters = Vec::new();
            for (one, ty) in callee.function.parameters.iter().zip(kinds) {
                parameters.push(world.local(Some(one.name), ty));
            }
            let out = world.read(callee.function.body, Some(gives));
            (parameters, gives, out)
        });
        Typed { parameters, gives, body: out, locals: body.locals, around: body.around }
    }

    /// Types a value that is worked out on its own, with the names that are known while compiling.
    pub fn typed_value(
        &mut self,
        file: FileId,
        params: Vec<(Name, Ty)>,
        scope: Vec<(Name, Known)>,
        work: impl FnOnce(&mut World) -> X,
    ) -> Typed {
        let learned = self.types.learned.clone();
        let body = Body { file, params, scope, ..Body::default() };
        let (out, body) = self.alone(body, |world| {
            world.types.learned = learned;
            work(world)
        });
        Typed {
            parameters: Vec::new(),
            gives: out.ty,
            body: out,
            locals: body.locals,
            around: body.around,
        }
    }

    // What types are made of.

    /// The declaration behind a type, also of one that the language has.
    pub fn decl_of(&self, of: Ty) -> Option<DeclId> {
        match self.types.see(of) {
            Type::Named(decl, _) => Some(decl),
            Type::Never => Some(self.program.built.never),
            one => {
                let all = &self.program.built.scalars;
                all.iter().find(|(_, scalar, _)| *scalar == one).map(|(_, _, decl)| *decl)
            }
        }
    }

    /// The variants of a type. A record and a tuple are one, and nothing else has any.
    pub fn cases(&mut self, of: Ty) -> Rc<Vec<Case>> {
        let of = self.types.plain(of);
        if let Some(found) = self.answers.cases.get(&of) {
            return found.clone();
        }
        let mut out = Vec::new();
        match self.types.see(of) {
            Type::Tuple(parts) => {
                let fields = parts.iter().map(|&(name, ty)| (name, ty, None)).collect();
                out.push(Case { name: None, fields });
            }
            Type::Named(decl, arguments) => {
                let one = &self.program.decls[decl];
                let all: Vec<(Name, &'static [Item])> = match one.shape {
                    Shape::Record(items) => vec![(one.name, items)],
                    Shape::Variants(all) => {
                        all.iter().map(|one| (one.name, one.items.as_slice())).collect()
                    }
                    _ => Vec::new(),
                };
                let names = one.of.iter().map(|one| one.name);
                let params: Vec<_> = names.zip(arguments.iter().copied()).collect();
                let file = one.file;
                out = self.apart(file, params, |world| {
                    let field = |world: &mut World, item: &'static Item| {
                        (item.name, world.read_type(item.value), Some(item))
                    };
                    let case = |world: &mut World, (name, items): (Name, &'static [Item])| Case {
                        name: Some(name),
                        fields: items.iter().map(|item| field(world, item)).collect(),
                    };
                    all.into_iter().map(|one| case(world, one)).collect()
                });
            }
            _ => {}
        }
        let out = Rc::new(out);
        self.answers.cases.insert(of, out.clone());
        out
    }

    /// Whether a value of the type has one owner. All others are copied wherever one is wanted.
    pub fn moves(&mut self, of: Ty) -> bool {
        self.moves_in(of, &mut Vec::new())
    }

    fn moves_in(&mut self, of: Ty, around: &mut Vec<Ty>) -> bool {
        if self.types.rigid(of) {
            return true;
        }
        let of = self.types.plain(of);
        match self.types.see(of) {
            Type::Any(..) => true,
            Type::Tuple(parts) => parts.iter().any(|&(_, one)| self.moves_in(one, around)),
            Type::Named(decl, _) if decl == self.program.built.list => true,
            Type::Named(decl, _) if decl == self.program.built.rc => true,
            Type::Named(decl, _) if decl == self.program.built.view => false,
            Type::Named(decl, all) if decl == self.program.built.array => {
                self.moves_in(all[0], around)
            }
            Type::Named(decl, _) => {
                let closed = around.is_empty() && self.types.learned.is_empty();
                if closed && let Some(&known) = self.answers.moves.get(&of) {
                    return known;
                }
                // A type that contains itself has parts of its own somewhere.
                if around.contains(&of) || self.drops(decl) {
                    return true;
                }
                around.push(of);
                let cases = self.cases(of);
                let mut fields = cases.iter().flat_map(|case| &case.fields);
                let out = fields.any(|field| self.moves_in(field.1, around));
                around.pop();
                if closed && !self.types.has_open(of) {
                    self.answers.moves.insert(of, out);
                }
                out
            }
            _ => false,
        }
    }

    /// Whether a type has a `drop` of its own.
    pub fn drops(&self, decl: DeclId) -> bool {
        let drop = Name::new("drop");
        self.program.decls[decl].blocks.iter().any(|block| block.members.contains_key(&drop))
    }

    /// Whether values of a type are copied where one is wanted, as far as generic code knows.
    pub fn is_free(&mut self, of: Ty) -> bool {
        !self.types.is_open(of) && !self.is_reference(of) && !self.moves(of)
    }

    pub fn is_reference(&self, of: Ty) -> bool {
        matches!(self.types.see(of), Type::Ref(..))
    }

    pub fn is_number(&self, of: Ty) -> bool {
        matches!(self.types.see(of), Type::Int(_) | Type::Float(_))
    }

    pub fn is_never(&self, of: Ty) -> bool {
        self.types.plain(of) == NEVER
    }

    /// The type of the items of a list or an array.
    pub fn item_of(&self, of: Ty) -> Option<Ty> {
        match self.types.see(of) {
            Type::Named(decl, all)
                if decl == self.program.built.list || decl == self.program.built.array =>
            {
                Some(all[0])
            }
            _ => None,
        }
    }

    pub fn option(&mut self, of: Ty) -> Ty {
        self.types.named(self.option, vec![of])
    }

    pub fn list(&mut self, of: Ty) -> Ty {
        self.types.named(self.program.built.list, vec![of])
    }
}

impl TypeParameter {
    /// Whether only a number can stand here.
    fn counts(&self) -> bool {
        self.bounds.iter().any(|bound| match &bound.kind {
            Kind::NamedType(path, _) => {
                matches!(path[path.len() - 1].text(), "Integer" | "Float" | "Number")
            }
            _ => false,
        })
    }
}

impl Callee {
    fn bounds(&self, name: Name) -> Option<&'static TypeParameter> {
        let own = self.block.map_or(&[][..], |block| block.of);
        let of = self.of;
        own.iter().chain(of).find(|one| one.name == name)
    }
}
