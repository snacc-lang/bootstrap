# Design

The interpreter runs one program: the snacc compiler. It assumes that the source is right, and it refuses what it does not know with the file and the line.

## From source to steps
- A file becomes a tree: `docs/language/syntax.md` in snacc has the grammar.
- A body is typed when it is called for the first time with certain type arguments. So every type is known, and there is no check of generic code, of bounds or of borrows.
- Unknown types exist only inside one body: `[]`, `None`, `Map.new()`. They are united there, and the body is lowered once all of it is typed.
- A literal takes the type that is wanted or that of the other side, else `int`, `u8` or `f64`.
- What a call gives is united with what is wanted before its arguments are read, then the arguments from left to right. An interface as the type of a parameter is a type parameter without a name.
- `T is`, `T.variants` and `v.fields` are settled while a body is typed: one arm stays, loops unroll.
- A typed body becomes a list of small steps on slots of a frame.
- Constants and `@` run in the same machine, when somebody asks for them first.

## Memory
- One array of bytes holds everything, and an address is an index into it. Rust checks each access.
- Nothing is freed. So no `drop` runs, and nobody counts the owners of a string or an `Rc`.
- `str` is an address and a length, a list has its room too, `any I` is an address and a type, a function value is a function and the frame it was made in.

## The border
These are not run from the source of the library. None of them can choose what is written.

| Of the library | Here | Why it changes nothing |
|---|---|---|
| `alloc`, `free`, `remap` | the next free bytes, nothing, "did not grow" | no address gets into a binary, or two runs of the real compiler would differ |
| `transfer`, joining strings | a copy of bytes | that is what they are defined as |
| `drop` and freeing | never happens | it gives back memory, files and children. Were it to do more somewhere, something would be missing from the binary, and the check says so |
| `copy()`, `==` | loops in Rust over the type | a type with an `==` of its own has it called |
| `hash` | another function | maps keep the order in which keys came, so it only says where one is looked for |
| `Rc.swap` | always finds one owner | it only gives `None` while another owner is left, and the compiler ends with a panic then |
| `trace` | the calls of this machine | only a panic prints it |
| lanes (SIMD) | plain loops | they are defined lane by lane, the same for every machine |
| AES and SHA instructions | said to be missing | the library then computes the same without them |
| threads | `raw.threaded()` is False | the library then does the work in order. The real compiler gives the same bytes on one core |
| the clock in memory of the kernel | not there | the library then asks with a system call |
| system calls | the list below | they carry bytes. Any other one ends the run with its number: a program that is told "not known" can take a way that is a thousand times longer |
| random bytes | a counter from the process id | a build uses them for the name of a file that it renames in the end |
| start of the program | `src/start.rs` | lays out the arguments as Linux does |

The system calls, all in `src/machine/system.rs`:

| Calls | Here |
|---|---|
| `openat`, `openat2`, `read`, `pread64`, `write`, `lseek`, `close`, `statx`, `getdents`, `getcwd`, `mkdirat`, `unlinkat`, `renameat`, `fchmod` | the same of the Rust library. A file is read whole when it is opened. These bring in the source and write the result |
| `clock_gettime` | the real clock: for the times that are shown |
| `getrandom` | see above |
| `sched_getaffinity` | one core |
| `clone`, `execve`, `wait4`, `dup3`, `memfd_create`, `pidfd_open`, `ppoll` | run the program that works out a constant, to its end. It has to be one that was just written to memory |
| `getpid`, `getppid` | the number of this process |
| `prctl`, `setpgid`, `fcntl`, `rt_sigaction`, `rt_sigprocmask`, `close_range` | nothing, and they say that it went well. They limit a child or guard against signals |
| `ioctl` | "not known": whatever it asks about is no terminal |
| `exit_group` | ends |

Where values stand in memory is up to each compiler: `src/layout.rs`. The library asks for sizes, and relies only on what is said there.
