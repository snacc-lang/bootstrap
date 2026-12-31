//! Starts a program as its own machine code would.

use std::path::Path;

use crate::program::ROOT;
use crate::refuse;
use crate::syntax::name::Name;
use crate::syntax::parser::Parser;
use crate::syntax::tree::{Declared, Kind, Node};
use crate::world::World;

/// How much memory a program can have. The system gives a page of it when it is written to.
const ROOM: usize = 8 << 30;

/// What the compiler puts around `main`. That the system can be asked is false while a constant is
/// worked out by the compiler, and here it always can.
const BEGIN: &str = "
use std.tasks.blocks
use {main}
begin := (start: int) -> int {
    blocks.program().live = True
    {end}
}
";

pub fn start(program: &Path, library: &Path, arguments: &[String]) -> i32 {
    let root = program.parent().unwrap_or(Path::new("."));
    let main = program.file_stem().unwrap_or_default().to_string_lossy();
    let mut world = World::new(root, library, ROOM);
    let home = world.program.module(ROOT, &[Name::new(&main)], 0);
    let (_, member) = world.value_named(home, Name::new("main")).expect("a program has a `main`");
    let Declared::Value { value: Node { kind: Kind::Function(main_of), .. }, .. } = &member.kind
    else {
        refuse!(member.at, "a `main` that is no function")
    };
    let end = match main_of.gives {
        None => "{main}.main(system(start)), 0",
        Some(Node { kind: Kind::NamedType(path, _), .. }) if path[0].text() == "int" => {
            "{main}.main(system(start))"
        }
        Some(_) => "exit_code({main}.main(system(start)))",
    };
    let text = BEGIN.replace("{end}", end).replace("{main}", &main);
    let file = world.program.text(Parser::file("begin", text.into_bytes()));
    world.program.settle();
    let (file, member) = world.value_named(file, Name::new("begin")).expect("it is defined above");
    let begin = world.callee(file, member).expect("it is a function");
    let begin = world.function(&begin);
    let mut words = vec![arguments.len() as i64 + 1];
    for one in [main.as_ref()].into_iter().chain(arguments.iter().map(|one| one.as_str())) {
        words.push(world.machine.lay_text(one));
    }
    words.push(0);
    for (name, value) in std::env::vars() {
        words.push(world.machine.lay_text(&format!("{name}={value}")));
    }
    // Behind the variables stands what the kernel says about itself, which is nothing here.
    words.extend([0; 4]);
    let start = world.machine.lay_words(&words);
    world.invoke(begin, &[start], 8) as i32
}
