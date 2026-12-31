# Design

`bootstrap` runs the snacc compiler from its source, without any binary of snacc. It is there for
one check: what the compiler gives when it runs here has to build the binary that is released, byte
for byte. It is written from the documentation and from reading the compiler, and it assumes that
the source is right: it refuses only what it does not know, with the file and the line.

## Front

- The lexer and the parser follow the grammar in `docs/language/syntax.md` and give one tree per file.
- A body is typed when it is called for the first time with certain type arguments. So every type
  is known, and there is no checker for generic code, for bounds or for borrows.
- Unknown types exist only inside one body: `[]`, `None`, `Map.new()`. They are united there, and
  the body is lowered once all of it is typed.
- A literal takes the type that is wanted or that of the other side, else `int`, `u8` or `f64`.
- What a call gives is united with what is wanted before its arguments are read, then the arguments
  from left to right. An interface as the type of a parameter is a hidden type parameter.
- `T is`, `T.variants`, `v.fields` are settled while a body is typed: one arm stays, loops unroll.

## Memory

- One `Vec<u8>` holds everything, and an address is an index into it. No `unsafe`.
- Nothing is freed. The compiler with a `free` that does nothing takes 4.0 GB and gives the same
  bytes, so there is no `drop!` and no counting of references either.
- `str` is an address and a length, a list has a capacity too, `any I` is an address and a type,
  a closure is a function and the frame it was made in.

## Running

- Each typed body becomes a list of small instructions on slots of a frame.
- Constants and `@` run in the same machine, when they are asked for first.
- A constant that the compiler works out by running a program runs that program: the interpreted
  compiler wrote it, so nothing foreign comes in.

## The border

These are replaced, and nothing else. None of them can choose what is written:

| part | here | why it is safe |
|---|---|---|
| `alloc`, `free`, `map` of core | a counter that goes up | addresses are not written |
| copy, compare, hash, join | loops in Rust | the results are defined by the values |
| lanes (SIMD) | plain loops | lanes are defined as these loops |
| threads | run one after the other | the real compiler on one core gives the same bytes |
| system calls | the few that are used, over `std::fs` | they carry bytes |
| the machine and its clock | those of the host | the clock reaches only what is printed |
