//! The files of the program and what they define. A file is read when another one uses it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::refuse;
use crate::syntax::name::Name;
use crate::syntax::parser::Parser;
use crate::syntax::source::At;
use crate::syntax::tree::{Declared, E, Item, Kind, Member, Node, TypeParameter, Variant};
use crate::types::{Int, Type};

pub type FileId = usize;
pub type DeclId = usize;

/// The file that holds all of core.
pub const CORE: FileId = 0;

#[derive(Clone, Copy)]
pub enum Entry {
    Module(FileId),
    Type(DeclId),
    Value(&'static Member),
}

#[derive(Default)]
pub struct File {
    package: PackageId,
    pub entries: HashMap<Name, Entry>,
    pub uses: Vec<FileId>,
    /// The types that are named here, for their variants.
    pub types: Vec<DeclId>,
}

#[derive(Clone, Copy)]
pub enum Shape {
    /// One that the language itself has, and that core only adds functions to.
    BuiltIn,
    Alias(E),
    Record(&'static [Item]),
    Variants(&'static [Variant]),
    Interface(&'static [(Name, E)]),
}

/// Functions of a type: those of its own block, or of one elsewhere.
pub struct Block {
    pub file: FileId,
    pub of: &'static [TypeParameter],
    /// The name behind which the block stands, as `Bytes` for a `List(u8)`.
    pub to: DeclId,
    pub members: HashMap<Name, &'static Member>,
}

pub struct Decl {
    pub name: Name,
    pub file: FileId,
    pub of: &'static [TypeParameter],
    pub shape: Shape,
    pub attributes: &'static [E],
    pub blocks: Vec<&'static Block>,
}

/// The types that the language itself has.
pub struct BuiltIn {
    pub list: DeclId,
    pub array: DeclId,
    /// A piece of a `str` or a list that it does not own.
    pub view: DeclId,
    pub rc: DeclId,
    pub never: DeclId,
    pub scalars: Vec<(Name, Type, DeclId)>,
}

pub type PackageId = usize;
/// What was asked for.
pub const ROOT: PackageId = 0;

/// A directory whose files name each other from there.
struct Package {
    dir: PathBuf,
    /// The packages that it uses, by the name that it has for them.
    uses: Vec<(String, PackageId)>,
}

pub struct Program {
    pub files: Vec<File>,
    pub decls: Vec<Decl>,
    pub built: BuiltIn,
    /// The first one is `ROOT`.
    packages: Vec<Package>,
    library: PathBuf,
    /// The file of each path that was read.
    read: HashMap<PathBuf, FileId>,
    /// The blocks whose type is not looked up yet.
    adds: Vec<(FileId, &'static Member)>,
}

impl Program {
    pub fn new(root: &Path, library: &Path) -> Program {
        let mut decls: Vec<Decl> = Vec::new();
        let mut enter = |name: &str, of: &'static [TypeParameter]| {
            decls.push(Decl {
                name: Name::new(name),
                file: CORE,
                of,
                shape: Shape::BuiltIn,
                attributes: &[],
                blocks: Vec::new(),
            });
            decls.len() - 1
        };
        // The numbers of an array are a value.
        let any = |name: &str, value: bool| TypeParameter {
            name: Name::new(name),
            bounds: Vec::new(),
            value: value.then(|| &*Box::leak(Box::new(number()))),
            preset: None,
        };
        let list = enter("List", vec![any("T", false)].leak());
        let array = enter("Array", vec![any("T", false), any("n", true)].leak());
        let rc = enter("Rc", vec![any("T", false)].leak());
        let view = enter("View", vec![any("T", false)].leak());
        let never = enter("Never", &[]);
        let str = enter("str", &[]);
        let mut scalars = vec![(Name::new("str"), Type::Str, str)];
        for (name, bits, signed) in [
            ("int", 64, true),
            ("i64", 64, true),
            ("i32", 32, true),
            ("i16", 16, true),
            ("i8", 8, true),
            ("u64", 64, false),
            ("u32", 32, false),
            ("u16", 16, false),
            ("u8", 8, false),
        ] {
            scalars.push((Name::new(name), Type::Int(Int { bits, signed }), enter(name, &[])));
        }
        for (name, bits) in [("f64", 64), ("f32", 32)] {
            scalars.push((Name::new(name), Type::Float(bits), enter(name, &[])));
        }
        let built = BuiltIn { list, array, view, rc, never, scalars };
        let mut program = Program {
            files: Vec::new(),
            decls,
            built,
            packages: Vec::new(),
            library: library.into(),
            read: HashMap::new(),
            adds: Vec::new(),
        };
        program.package(root.into());
        program.core();
        program
    }

    /// Core is one module in several files, and all of it sees all of it.
    fn core(&mut self) {
        self.files.push(File::default());
        for id in 0..self.decls.len() {
            let name = self.decls[id].name;
            self.files[CORE].entries.insert(name, Entry::Type(id));
        }
        let mut paths = vec![self.library.join("core.sn")];
        let parts = std::fs::read_dir(self.library.join("core")).expect("the library has a core");
        let parts = parts.map(|one| one.expect("a readable directory").path());
        // What stands in a directory there is only for programs of tests.
        paths.extend(parts.filter(|path| path.is_file()));
        paths.sort();
        let mut all = Vec::new();
        for path in paths {
            all.extend(parse(&path));
        }
        self.enter(CORE, all);
    }

    /// A file that stands nowhere.
    pub fn text(&mut self, all: Vec<&'static Member>) -> FileId {
        let id = self.files.len();
        self.files.push(File::default());
        self.enter(id, all);
        id
    }

    /// The package in a directory, which is read when nobody asked for it before.
    fn package(&mut self, dir: PathBuf) -> PackageId {
        let dir = dir.canonicalize().unwrap_or(dir);
        if let Some(id) = self.packages.iter().position(|one| one.dir == dir) {
            return id;
        }
        let id = self.packages.len();
        // It is there before those that it uses, which can use it too.
        self.packages.push(Package { dir: dir.clone(), uses: Vec::new() });
        for (name, dir) in uses(&dir) {
            let used = self.package(dir);
            self.packages[id].uses.push((name, used));
        }
        id
    }

    /// The file of a module that a file of this package names, which is read when nobody asked for
    /// it before.
    pub fn module(&mut self, from: PackageId, path: &[Name], at: At) -> FileId {
        let mut words: Vec<&str> = path.iter().map(|name| name.text()).collect();
        // `std.os` is written once for each system.
        if words.starts_with(&["std", "os"]) {
            words.insert(2, "linux");
        }
        let mut package = from;
        let mut base = if words[0] == "std" { &self.library } else { &self.packages[from].dir };
        // Another package is named after what `package.sn` calls it, and is its own `package.sn`.
        if let Some(&(_, id)) = self.packages[from].uses.iter().find(|(name, _)| name == words[0]) {
            package = id;
            base = &self.packages[id].dir;
            words.remove(0);
            if words.is_empty() {
                words.push("package");
            }
        }
        let file = base.join(words.join("/")).with_extension("sn");
        if let Some(&id) = self.read.get(&file) {
            return id;
        }
        if !file.exists() {
            refuse!(at, "the module {}", file.display());
        }
        let id = self.files.len();
        self.read.insert(file.clone(), id);
        self.files.push(File { package, ..File::default() });
        self.enter(id, parse(&file));
        id
    }

    fn enter(&mut self, id: FileId, all: Vec<&'static Member>) {
        for one in &all {
            let shape = match &one.kind {
                Declared::Value { .. } => {
                    self.files[id].entries.insert(one.name, Entry::Value(one));
                    continue;
                }
                Declared::Adds { .. } => {
                    self.adds.push((id, one));
                    continue;
                }
                Declared::Use { .. } => continue,
                Declared::Interface(faces) => Shape::Interface(faces),
                Declared::Type { of, .. } => match &of.kind {
                    Kind::Enum(variants) => Shape::Variants(variants),
                    Kind::TupleType(items) => Shape::Record(items),
                    _ => Shape::Alias(of),
                },
            };
            let decl = self.decls.len();
            self.decls.push(Decl {
                name: one.name,
                file: id,
                of: &one.of,
                shape,
                attributes: &one.attributes,
                blocks: Vec::new(),
            });
            self.name(id, one.name, decl);
            if let Declared::Type { members, .. } = &one.kind
                && !members.is_empty()
            {
                self.block(id, &one.of, decl, decl, members);
            }
        }
        for one in all {
            let Declared::Use { path } = &one.kind else { continue };
            let Some((last, front)) = path.split_last().filter(|(last, _)| last.is_big()) else {
                let used = self.module(self.files[id].package, path, one.at);
                self.files[id].uses.push(used);
                self.files[id].entries.insert(one.name, Entry::Module(used));
                continue;
            };
            let used = self.module(self.files[id].package, front, one.at);
            self.files[id].uses.push(used);
            match self.files[used].entries.get(last) {
                Some(&Entry::Type(decl)) => self.name(id, one.name, decl),
                _ => refuse!(one.at, "the type {last} of another file"),
            }
        }
    }

    fn name(&mut self, file: FileId, name: Name, decl: DeclId) {
        self.files[file].entries.insert(name, Entry::Type(decl));
        self.files[file].types.push(decl);
    }

    fn block(
        &mut self,
        file: FileId,
        of: &'static [TypeParameter],
        to: DeclId,
        real: DeclId,
        members: &[&'static Member],
    ) {
        let members = members.iter().map(|&one| (one.name, one)).collect();
        let block = Box::leak(Box::new(Block { file, of, to, members }));
        self.decls[real].blocks.push(block);
    }

    /// Gives the blocks that were read to their types.
    pub fn settle(&mut self) {
        for (file, one) in std::mem::take(&mut self.adds) {
            let Declared::Adds { path, members } = &one.kind else { continue };
            let Some((to, _)) = self.declared(file, path) else {
                refuse!(one.at, "functions for {path:?}")
            };
            let mut real = to;
            while let Shape::Alias(other) = self.decls[real].shape {
                let Kind::NamedType(path, _) = &other.kind else { break };
                match self.declared(self.decls[real].file, path) {
                    Some((next, _)) => real = next,
                    None => break,
                }
            }
            self.block(file, &one.of, to, real, members);
        }
    }

    pub fn entry(&self, file: FileId, name: Name) -> Option<Entry> {
        let own = self.files[file].entries.get(&name);
        let found = own.or_else(|| self.files[CORE].entries.get(&name)).copied();
        found.or_else(|| (name.text() == "core").then_some(Entry::Module(CORE)))
    }

    /// Whether this name is the one of core here.
    pub fn is_cores(&self, file: FileId, name: Name) -> bool {
        file == CORE || !self.files[file].entries.contains_key(&name)
    }

    /// The type that a path names, and the variant when it goes on to one.
    pub fn declared(&self, file: FileId, path: &[Name]) -> Option<(DeclId, Option<Name>)> {
        let mut home = file;
        for (i, &name) in path.iter().enumerate() {
            match self.entry(home, name)? {
                Entry::Module(next) => home = next,
                Entry::Type(decl) => return Some((decl, path.get(i + 1).copied())),
                Entry::Value(_) => return None,
            }
        }
        None
    }
}

/// The directories in `uses` of a package. Each is known by its own name.
fn uses(root: &Path) -> Vec<(String, PathBuf)> {
    let path = root.join("package.sn");
    if !path.exists() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for one in parse(&path) {
        let Declared::Value { value: Node { kind: Kind::Items(all), .. }, .. } = &one.kind else {
            continue;
        };
        for one in all {
            let Kind::Call(Node { kind: Kind::Field(_, kind), .. }, items) = &one.kind else {
                continue;
            };
            if kind.text() == "Dir"
                && let Some(Item { value: Node { kind: Kind::Text(dir), .. }, .. }) = items.last()
            {
                let dir = root.join(String::from_utf8_lossy(dir).as_ref());
                let name = dir.file_name().unwrap_or_default().to_string_lossy().into();
                out.push((name, dir));
            }
        }
    }
    out
}

fn parse(path: &Path) -> Vec<&'static Member> {
    match std::fs::read(path) {
        Ok(text) => Parser::file(&path.to_string_lossy(), text),
        Err(error) => {
            eprintln!("{}: {error}", path.display());
            std::process::exit(2)
        }
    }
}

fn number() -> crate::syntax::tree::Node {
    crate::syntax::tree::Node { kind: Kind::NamedType(vec![Name::new("int")], Vec::new()), at: 0 }
}
