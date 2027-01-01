//! Runs the snacc compiler from its source, to check its binary: DESIGN.md.

mod check;
mod layout;
mod lower;
mod machine;
mod program;
mod start;
mod syntax;
mod typed;
mod types;
mod verify;
mod world;

use std::path::Path;

use verify::Checked;

/// Bodies are typed by functions that call themselves, one for each level of the source.
const STACK: usize = 1 << 30;

const USAGE: &str = "\
bootstrap verify <snacc>
    Whether the compiler that `./build` makes in this directory is what its source says.
bootstrap verify <snacc> <binary> [<target>]
    The same for a binary that somebody else made from this source.
bootstrap run <program.sn> <library> [<argument>..]
    Runs a program.";

fn main() {
    let all: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = all.iter().map(|one| one.as_str()).collect();
    let code = match words[..] {
        ["verify", source] => verdict(source, Checked::Built),
        ["verify", source, binary] => verdict(source, Checked::Binary(Path::new(binary), None)),
        ["verify", source, binary, target] => {
            verdict(source, Checked::Binary(Path::new(binary), Some(target)))
        }
        ["run", ..] if all.len() > 2 => run(all),
        _ => {
            eprintln!("{USAGE}");
            2
        }
    };
    std::process::exit(code)
}

fn verdict(source: &str, checked: Checked) -> i32 {
    match verify::verify(Path::new(source), checked) {
        Ok(same) => i32::from(!same),
        Err(error) => {
            eprintln!("bootstrap: {error}");
            2
        }
    }
}

fn run(all: Vec<String>) -> i32 {
    let run = move || start::start(Path::new(&all[1]), Path::new(&all[2]), &all[3..]);
    let thread = std::thread::Builder::new().stack_size(STACK).spawn(run).expect("a thread");
    thread.join().unwrap_or(101)
}
