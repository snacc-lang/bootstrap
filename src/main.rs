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

/// Bodies are typed by functions that call themselves, one for each level of the source.
const STACK: usize = 1 << 30;

const USAGE: &str = "\
bootstrap verify <snacc> [<binary> [<target>]]
    Whether a binary of the compiler is what the source in this directory gives.
    Without one it is bin/snacc there.
bootstrap run <program.sn> <library> [<argument>..]
    Runs a program.";

fn main() {
    let all: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = all.iter().map(|one| one.as_str()).collect();
    let code = match words[..] {
        ["verify", source, ref rest @ ..] if rest.len() < 3 => {
            let source = Path::new(source);
            let own = source.join("bin/snacc");
            let binary = rest.first().map_or(&*own, |path| Path::new(path));
            match verify::verify(source, binary, rest.get(1).copied()) {
                Ok(same) => i32::from(!same),
                Err(error) => {
                    eprintln!("bootstrap: {error}");
                    2
                }
            }
        }
        ["run", ..] if all.len() > 2 => run(all),
        _ => {
            eprintln!("{USAGE}");
            2
        }
    };
    std::process::exit(code)
}

fn run(all: Vec<String>) -> i32 {
    let run = move || start::start(Path::new(&all[1]), Path::new(&all[2]), &all[3..]);
    let thread = std::thread::Builder::new().stack_size(STACK).spawn(run).expect("a thread");
    thread.join().unwrap_or(101)
}
