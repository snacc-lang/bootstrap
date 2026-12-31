//! Runs the snacc compiler from its source: DESIGN.md.

mod check;
mod layout;
mod lower;
mod machine;
mod program;
mod start;
mod syntax;
mod typed;
mod types;
mod world;

use std::path::PathBuf;

/// Bodies are typed by functions that call themselves, one for each level of the source.
const STACK: usize = 1 << 30;

fn main() {
    let mut all = std::env::args().skip(1);
    let (Some(program), Some(library)) = (all.next(), all.next()) else {
        eprintln!("bootstrap <program.sn> <library> [arguments of the program]");
        std::process::exit(2)
    };
    let arguments: Vec<String> = all.collect();
    let run = move || start::start(&PathBuf::from(program), &PathBuf::from(library), &arguments);
    let thread = std::thread::Builder::new().stack_size(STACK).spawn(run).expect("a thread");
    std::process::exit(match thread.join() {
        Ok(code) => code,
        Err(_) => 101,
    });
}
