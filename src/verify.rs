//! The check that all of this is for: whether a binary of the compiler is what its source says.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs, io};

/// What the source of the compiler is.
const SOURCES: [&str; 3] = ["compiler", "library", "packages"];
/// What fetches the compiler that `./build` starts from, and checks its hash.
const FETCH: &str = "release/first.sh";
/// How it is built, from the directory that has them.
const BUILD: [&str; 4] = ["build", "compiler", "--library", "library"];

/// A binary to check.
pub enum Checked<'a> {
    /// The one that `./build` makes from a released one for this machine.
    Built,
    /// One that somebody has, and the target that it is for when that is not this machine.
    Binary(&'a Path, Option<&'a str>),
}

/// Has the interpreter build the compiler, and compares it with the one to check. Gives whether
/// they are the same.
pub fn verify(source: &Path, checked: Checked) -> io::Result<bool> {
    let work = env::temp_dir().join(format!("bootstrap-verify-{}", std::process::id()));
    fs::create_dir(&work)?;
    // Nothing but the source is in here, so nothing else can come in.
    let clean = work.join("source");
    for one in SOURCES {
        copy(&source.join(one), &clean.join(one))?;
    }
    let (first, second) = (work.join("first"), work.join("second"));
    let itself = env::current_exe()?;
    println!("first:  the interpreter runs the compiler, which builds its own source");
    build(&clean, &itself, &["run", "compiler/main.sn", "library"], &first, None)?;
    println!("second: the first one builds the same source");
    build(&clean, &first, &[], &second, None)?;

    let (own, third, what) = match checked {
        Checked::Built => {
            println!("third:  `./build` starts from the one that {FETCH} names");
            let what = "The compiler that `./build` makes".to_owned();
            // The released one runs as machine code and could change files, so ours is read before.
            (fs::read(&second)?, built(source, &work.join("built"))?, what)
        }
        Checked::Binary(binary, target) => {
            println!("third:  {}, which somebody else made", binary.display());
            let made = match target {
                None => second,
                Some(target) => {
                    println!("other:  the second one builds the source for {target}");
                    let other = work.join("other");
                    build(&clean, &second, &[], &other, Some(target))?;
                    other
                }
            };
            (fs::read(&made)?, binary.to_owned(), binary.display().to_string())
        }
    };
    let third = fs::read(&third)?;
    if let Some(at) = differ(&own, &third) {
        println!(
            "\n{what} is NOT the one that the interpreter makes from the same source.\n\
             The first difference is at byte {at}. All files are still in {}.",
            work.display()
        );
        return Ok(false);
    }
    println!(
        "\n{what} is byte for byte the one that the interpreter makes from the same source: \
         {} bytes.",
        own.len()
    );
    fs::remove_dir_all(&work)?;
    Ok(true)
}

/// Runs a compiler where it finds the source and nothing else: there are no variables, so it does
/// not know of other programs either.
fn build(
    source: &Path,
    program: &Path,
    front: &[&str],
    out: &Path,
    target: Option<&str>,
) -> io::Result<()> {
    let mut command = Command::new(program);
    command.current_dir(source).env_clear().args(front).args(BUILD).arg("--out").arg(out);
    if let Some(target) = target {
        command.args(["--target", target]);
    }
    end(command)
}

/// Does what whoever builds snacc does, in a directory of its own.
fn built(source: &Path, room: &Path) -> io::Result<PathBuf> {
    for one in SOURCES.into_iter().chain(["build", FETCH]) {
        copy(&source.join(one), &room.join(one))?;
    }
    let mut command = Command::new("sh");
    command.current_dir(room).arg("build");
    end(command)?;
    Ok(room.join("bin/snacc"))
}

fn end(mut command: Command) -> io::Result<()> {
    let status = command.status()?;
    if status.success() {
        return Ok(());
    }
    Err(io::Error::other(format!("{} ended with {status}", command.get_program().display())))
}

/// Copies a file or a directory.
fn copy(from: &Path, to: &Path) -> io::Result<()> {
    if !from.is_dir() {
        fs::create_dir_all(to.parent().unwrap_or(to))?;
        return match fs::copy(from, to) {
            Ok(_) => Ok(()),
            Err(error) => Err(io::Error::other(format!("{}: {error}", from.display()))),
        };
    }
    fs::create_dir_all(to)?;
    for one in fs::read_dir(from)? {
        let name = one?.file_name();
        copy(&from.join(&name), &to.join(&name))?;
    }
    Ok(())
}

/// The first byte that is not the same in both.
fn differ(one: &[u8], other: &[u8]) -> Option<usize> {
    let shared = one.iter().zip(other).position(|(a, b)| a != b);
    shared.or((one.len() != other.len()).then_some(one.len().min(other.len())))
}

#[cfg(test)]
mod tests {
    use super::differ;

    #[test]
    fn one_changed_byte_is_found() {
        let all = vec![7; 1000];
        assert_eq!(differ(&all, &all), None);
        for at in [0, 1, 500, 999] {
            let mut other = all.clone();
            other[at] ^= 1;
            assert_eq!(differ(&all, &other), Some(at));
        }
    }

    #[test]
    fn one_that_goes_on_is_not_the_same() {
        assert_eq!(differ(&[1, 2], &[1, 2, 3]), Some(2));
        assert_eq!(differ(&[1, 2, 3], &[1, 2]), Some(2));
        assert_eq!(differ(&[], &[]), None);
    }
}
