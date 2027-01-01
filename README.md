# bootstrap

Checks that the [snacc](https://github.com/snacc-lang/snacc) compiler is what its source says.

snacc is written in snacc, so it takes a compiler to build the compiler, and the first one comes as a binary. Such a binary can carry something into every compiler that it builds, without a trace in the source: [Thompson, 1984](https://dl.acm.org/doi/10.1145/358198.358210). The answer is a second way to the same place: [Wheeler](https://dwheeler.com/trusting-trust/).

This is that second way: an interpreter for snacc in Rust, with no dependencies, no `unsafe` and nothing in it that snacc made. It runs the compiler from its source, and the compiler builds itself.

```sh
cargo build --release
target/release/bootstrap verify path/to/snacc
```

```
first:  the interpreter runs the compiler, which builds its own source
second: the first one builds the same source
third:  `./build` starts from the one that release/first.sh names

The compiler that `./build` makes is byte for byte the one that the interpreter makes
from the same source: 7849595 bytes.
```

It takes about two minutes and 7 GB of memory, on Linux on x86_64 or aarch64. It fetches the released compiler that `./build` starts from. Exit code 1 means that they differ, and 2 that there is no answer.

A binary from elsewhere, such as a release, is checked with `verify path/to/snacc path/to/binary`, and one for another machine with its target behind that: `aarch64-linux`. The source has to be the one it was built from.

## What this proves
**The compiler that `./build` makes has nothing in it that its source does not have.** Whatever the released compiler does that it started from, it did not get into this binary.

`first` and `second` are made in a new directory that has `compiler/`, `library/` and `packages/` and nothing else, without any environment variables, so no other snacc can be found there. The released compiler is fetched and run after that, in a directory of its own, when `second` is already in memory. It still runs as you, on your machine. If you do not want that, build snacc elsewhere and check the binary with the second form, which never starts it.

## What it does not prove
- **That the source is good.** Somebody has to read it, this one too.
- **That the released compiler is good.** It says something about what that one made from this source, and nothing about what it would make from another one. So it is worth doing for every release.
- **That your tools are.** It trusts `rustc`, the kernel, the processor, and for the released compiler `sh` and `curl`. A backdoor in `rustc` would have to know this program and snacc. Another version of `rustc` or another machine makes that less likely still.
- **That the interpreter is right about all of snacc.** It knows what the compiler uses and refuses what it does not know. A mistake in it shows up as a difference, and cannot make two different binaries equal.

One thing runs as machine code before the compiler is done. The compiler works out slow constants by writing a small program and running it. Here the interpreted compiler wrote that program from the source, so it is as good as `first`: `execute` in [src/machine/system.rs](src/machine/system.rs) runs only what was written to memory by the program itself, and stops at a file.

## Reading it
Start with [DESIGN.md](DESIGN.md), which also lists every function of the library that is replaced here. Then in this order:

| Files | What they do |
|---|---|
| [src/verify.rs](src/verify.rs), [src/start.rs](src/start.rs) | the check, and how a program starts |
| [src/machine/step.rs](src/machine/step.rs), [run.rs](src/machine/run.rs) | the steps that a body becomes, and the loop that runs them |
| [src/machine/system.rs](src/machine/system.rs) | everything that goes in and out: read this one with care |
| [src/world.rs](src/world.rs) | constants, and the border to the library |
| [src/syntax/tree.rs](src/syntax/tree.rs) | what a file is once it is read. The rest of `src/syntax/` is the lexer and the parser |
| [src/program.rs](src/program.rs), [src/types.rs](src/types.rs) | files and their names, and types |
| [src/check/](src/check/mod.rs) | finds the type of everything: `values.rs` and `calls.rs` are the heart |
| [src/lower/](src/lower/mod.rs) | turns typed bodies into steps |
| [src/layout.rs](src/layout.rs), [structure.rs](src/machine/structure.rs), [lanes.rs](src/machine/lanes.rs) | values in memory, comparing and copying them, and lanes |

The rules come from the [documentation of the language](https://github.com/snacc-lang/snacc/tree/main/docs/language) and from reading the compiler.

## License

[The Unlicense](LICENSE), like snacc.
