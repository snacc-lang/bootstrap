//! Everything that is there while the compiler runs.

use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;

use crate::check::{Answers, Body};
use crate::layout::Layout;
use crate::machine::Machine;
use crate::program::{CORE, DeclId, Entry, FileId, Program};
use crate::refuse;
use crate::syntax::name::Name;
use crate::syntax::source::At;
use crate::syntax::tree::{Declared, Member};
use crate::typed::{GlobalId, Typed, X};
use crate::types::{Ty, Types};

pub struct World {
    pub program: Program,
    pub types: Types,
    /// The body that is typed.
    pub body: Body,
    pub answers: Answers,
    pub layouts: HashMap<Ty, Rc<Layout>>,
    pub globals: Vec<Global>,
    /// The constants of files, by the place of their definition.
    constants: HashMap<At, GlobalId>,
    pub option: DeclId,
    pub result: DeclId,
    /// The type `bool`.
    pub truth: Ty,
    pub machine: Machine,
}

/// A value of a file, or one behind an `@`. It is worked out when somebody asks for it.
pub struct Global {
    pub ty: Ty,
    pub value: Value,
}

pub enum Value {
    Typed(Rc<Typed>),
    /// Where it stands in memory.
    At(usize),
}

impl World {
    pub fn new(root: &Path, library: &Path, room: usize) -> World {
        let program = Program::new(root, library);
        let mut types = Types::new();
        let core = |name: &str| match program.entry(CORE, Name::new(name)) {
            Some(Entry::Type(decl)) => decl,
            _ => refuse!(0, "a core without {name}"),
        };
        let (option, result, truth) = (core("Option"), core("Result"), core("bool"));
        let truth = types.named(truth, Vec::new());
        World {
            program,
            types,
            body: Body::default(),
            answers: Answers::default(),
            layouts: HashMap::new(),
            globals: Vec::new(),
            constants: HashMap::new(),
            option,
            result,
            truth,
            machine: Machine::new(room),
        }
    }

    /// The constant that a file defines.
    pub fn constant(&mut self, file: FileId, member: &'static Member) -> GlobalId {
        if let Some(&known) = self.constants.get(&member.at) {
            return known;
        }
        let Declared::Value { of, value } = &member.kind else {
            refuse!(member.at, "{} as a constant", member.name)
        };
        let typed = self.typed_value(file, Vec::new(), Vec::new(), |world| match of {
            Some(of) => {
                let ty = world.read_type(of);
                let out = world.read(value, Some(ty));
                X { ty, ..out }
            }
            None => world.taken(value),
        });
        let id = self.global(typed);
        self.constants.insert(member.at, id);
        id
    }

    pub fn global(&mut self, typed: Typed) -> GlobalId {
        self.globals.push(Global { ty: typed.gives, value: Value::Typed(typed.into()) });
        self.globals.len() - 1
    }
}
