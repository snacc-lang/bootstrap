//! The check that all of this is for: whether a binary of the compiler is what its source says.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs, io};

/// What is built, from the directory of the source.
const BUILD: [&str; 4] = ["build", "compiler", "--library", "library"];

/// Builds the compiler twice, and compares what comes out with the binary. Gives whether they are
/// the same.
pub fn verify(source: &Path, binary: &Path, target: Option<&str>) -> io::Result<bool> {
    let source = source.canonicalize()?;
    let third = fs::read(binary)?;
    let work = env::temp_dir().join(format!("bootstrap-verify-{}", std::process::id()));
    fs::create_dir_all(&work)?;
    let (first, second) = (work.join("first"), work.join("second"));

    println!("first: the interpreter runs the compiler, which builds its own source");
    let itself = env::current_exe()?;
    build(&source, &itself, &["run", "compiler/main.sn", "library"], &first, None)?;
    println!("second: the first one builds the same source");
    build(&source, &first, &[], &second, target)?;
    println!("third: {}, which is checked", binary.display());

    let same = match differ(&fs::read(&second)?, &third) {
        None => {
            println!("second and third are equal: all {} bytes", third.len());
            true
        }
        Some(at) => {
            println!("second and third DIFFER, from byte {at} on. Second stays in {}", work.display());
            return Ok(false);
        }
    };
    fs::remove_dir_all(&work)?;
    Ok(same)
}

fn build(
    source: &Path,
    program: &PathBuf,
    front: &[&str],
    out: &Path,
    target: Option<&str>,
) -> io::Result<()> {
    let mut command = Command::new(program);
    command.current_dir(source).args(front).args(BUILD).arg("--out").arg(out);
    if let Some(target) = target {
        command.args(["--target", target]);
    }
    let status = command.status()?;
    if status.success() {
        return Ok(());
    }
    Err(io::Error::other(format!("{} ended with {status}", program.display())))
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
