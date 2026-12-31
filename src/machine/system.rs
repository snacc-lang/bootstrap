//! What the system does for a program: the few calls that the compiler makes, over the standard
//! library of Rust. They carry bytes and times, and decide nothing.

use std::collections::BTreeMap;
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime};

use super::Machine;

#[cfg(target_arch = "x86_64")]
mod numbers {
    /// The number of this machine in an ELF file.
    pub const ELF: i64 = 62;
    pub const DIRECTORY: i64 = 0x10000;
    pub const READ: i64 = 0;
    pub const WRITE: i64 = 1;
    pub const CLOSE: i64 = 3;
    pub const LSEEK: i64 = 8;
    pub const GETCWD: i64 = 79;
    pub const FCHMOD: i64 = 91;
    pub const AFFINITY: i64 = 204;
    pub const GETDENTS: i64 = 217;
    pub const CLOCK: i64 = 228;
    pub const EXIT: i64 = 231;
    pub const OPENAT: i64 = 257;
    pub const MKDIRAT: i64 = 258;
    pub const UNLINKAT: i64 = 263;
    pub const RENAMEAT: i64 = 264;
    pub const RANDOM: i64 = 318;
    pub const MEMFD: i64 = 319;
    pub const STATX: i64 = 332;
}

#[cfg(target_arch = "aarch64")]
mod numbers {
    pub const ELF: i64 = 183;
    pub const DIRECTORY: i64 = 0x4000;
    pub const READ: i64 = 63;
    pub const WRITE: i64 = 64;
    pub const CLOSE: i64 = 57;
    pub const LSEEK: i64 = 62;
    pub const GETCWD: i64 = 17;
    pub const FCHMOD: i64 = 52;
    pub const AFFINITY: i64 = 123;
    pub const GETDENTS: i64 = 61;
    pub const CLOCK: i64 = 113;
    pub const EXIT: i64 = 94;
    pub const OPENAT: i64 = 56;
    pub const MKDIRAT: i64 = 34;
    pub const UNLINKAT: i64 = 35;
    pub const RENAMEAT: i64 = 38;
    pub const RANDOM: i64 = 278;
    pub const MEMFD: i64 = 279;
    pub const STATX: i64 = 291;
}

pub use numbers::ELF;
use numbers::*;

const OPENAT2: i64 = 437;
/// The descriptor that stands for the working directory.
const HERE: i64 = -100;
const NO_FOLLOW: i64 = 256;
const EMPTY_PATH: i64 = 4096;
const PATH_ONLY: i64 = 0x200000;

const NOT_THERE: i64 = -2;
const NO_FILE: i64 = -9;
const NOT_KNOWN: i64 = -38;

/// An open file. What is read is read at once, so that nothing stays open.
enum Open {
    Bytes { path: PathBuf, bytes: Vec<u8>, at: usize },
    File { path: PathBuf, file: File },
    Dir { path: PathBuf, listed: bool },
}

pub struct System {
    files: BTreeMap<i64, Open>,
    began: Instant,
    /// For a program that asks for chance, which the compiler does for the names of files.
    chance: u64,
}

impl Default for System {
    fn default() -> System {
        System { files: BTreeMap::new(), began: Instant::now(), chance: std::process::id() as u64 }
    }
}

impl Open {
    fn path(&self) -> &Path {
        match self {
            Open::Bytes { path, .. } | Open::File { path, .. } | Open::Dir { path, .. } => path,
        }
    }
}

fn failed(error: std::io::Error) -> i64 {
    -(error.raw_os_error().unwrap_or(5) as i64)
}

fn done(result: std::io::Result<()>) -> i64 {
    result.map_or_else(failed, |()| 0)
}

impl Machine {
    /// Does one call, with its number first. Gives a negative number for an error, as Linux does.
    pub fn system(&mut self, all: [i64; 7]) -> i64 {
        let [call, a, b, c, d, e, _] = all;
        match call {
            READ => self.fill(a, b as usize, c as usize),
            WRITE => self.write_out(a, b as usize, c as usize),
            CLOSE => self.system.files.remove(&a).map_or(NO_FILE, |_| 0),
            LSEEK => self.seek(a, b, c),
            FCHMOD => match self.system.files.get(&a) {
                Some(open) => {
                    done(fs::set_permissions(open.path(), fs::Permissions::from_mode(b as u32)))
                }
                None => NO_FILE,
            },
            GETCWD => match std::env::current_dir() {
                Ok(path) => self.lay(a as usize, path.as_os_str().as_encoded_bytes()),
                Err(error) => failed(error),
            },
            // One core.
            AFFINITY => {
                self.put(c as usize, 1);
                8
            }
            CLOCK => {
                let since = if a == 0 {
                    SystemTime::UNIX_EPOCH.elapsed().unwrap_or_default()
                } else {
                    self.system.began.elapsed()
                };
                self.put(b as usize, since.as_secs() as i64);
                self.put(b as usize + 8, since.subsec_nanos() as i64);
                0
            }
            RANDOM => {
                for i in 0..b as usize {
                    let next = self.system.chance.wrapping_mul(0x5851F42D4C957F2D);
                    self.system.chance = next.wrapping_add(0x14057B7EF767814F);
                    self.memory[a as usize + i] = (self.system.chance >> 56) as u8;
                }
                b
            }
            EXIT => std::process::exit(a as i32),
            OPENAT => self.open(a, b, c, d),
            OPENAT2 => {
                let how = c as usize;
                self.open(a, b, self.word(how), self.word(how + 8))
            }
            MKDIRAT => self.on_path(a, b, |path| fs::create_dir(path)),
            UNLINKAT if c == 512 => self.on_path(a, b, |path| fs::remove_dir(path)),
            UNLINKAT => self.on_path(a, b, |path| fs::remove_file(path)),
            RENAMEAT => match (self.path(a, b), self.path(c, d)) {
                (Some(from), Some(to)) => done(fs::rename(from, to)),
                _ => NO_FILE,
            },
            STATX => self.status(a, b, c, e as usize),
            GETDENTS => self.list(a, b as usize, c as usize),
            MEMFD => NOT_KNOWN,
            // Everything else is a question that a program can go on without.
            _ => NOT_KNOWN,
        }
    }

    /// The bytes up to a 0.
    fn name(&self, at: usize) -> PathBuf {
        let bytes: Vec<u8> = self.memory[at..].iter().copied().take_while(|&c| c != 0).collect();
        String::from_utf8_lossy(&bytes).into_owned().into()
    }

    fn path(&self, dir: i64, name: i64) -> Option<PathBuf> {
        let name = self.name(name as usize);
        match self.system.files.get(&dir) {
            Some(open) => Some(open.path().join(name)),
            None => (dir == HERE || name.is_absolute()).then_some(name),
        }
    }

    fn on_path(&self, dir: i64, name: i64, act: impl FnOnce(&Path) -> std::io::Result<()>) -> i64 {
        self.path(dir, name).map_or(NO_FILE, |path| done(act(&path)))
    }

    fn lay(&mut self, at: usize, bytes: &[u8]) -> i64 {
        self.memory[at..at + bytes.len()].copy_from_slice(bytes);
        self.memory[at + bytes.len()] = 0;
        bytes.len() as i64 + 1
    }

    fn open(&mut self, dir: i64, name: i64, how: i64, mode: i64) -> i64 {
        let Some(path) = self.path(dir, name) else { return NO_FILE };
        let open = if how & 3 != 0 {
            let file = OpenOptions::new()
                .write(true)
                .append(how & 0x400 != 0)
                .truncate(how & 0x200 != 0)
                .create(how & 0x40 != 0)
                .create_new(how & 0xC0 == 0xC0)
                .mode(mode as u32)
                .open(&path);
            match file {
                Ok(file) => Open::File { path, file },
                Err(error) => return failed(error),
            }
        } else {
            let found = match fs::metadata(&path) {
                Ok(found) => found,
                Err(error) => return failed(error),
            };
            if !found.is_dir() && how & DIRECTORY != 0 {
                return -20;
            }
            if found.is_dir() || how & PATH_ONLY != 0 {
                Open::Dir { path, listed: false }
            } else {
                match fs::read(&path) {
                    Ok(bytes) => Open::Bytes { path, bytes, at: 0 },
                    Err(error) => return failed(error),
                }
            }
        };
        let number = self.system.files.keys().next_back().map_or(3, |last| last + 1);
        self.system.files.insert(number, open);
        number
    }

    fn fill(&mut self, file: i64, to: usize, most: usize) -> i64 {
        let into = &mut self.memory[to..to + most];
        match self.system.files.get_mut(&file) {
            Some(Open::Bytes { bytes, at, .. }) => {
                let count = most.min(bytes.len() - *at);
                into[..count].copy_from_slice(&bytes[*at..*at + count]);
                *at += count;
                count as i64
            }
            None if file == 0 => std::io::stdin().read(into).map_or_else(failed, |n| n as i64),
            Some(Open::Dir { .. }) => -21,
            _ => NO_FILE,
        }
    }

    fn write_out(&mut self, file: i64, from: usize, size: usize) -> i64 {
        let bytes = &self.memory[from..from + size];
        let result = match (file, self.system.files.get_mut(&file)) {
            (_, Some(Open::File { file, .. })) => file.write_all(bytes),
            (1, None) => {
                let mut out = std::io::stdout();
                out.write_all(bytes).and_then(|()| out.flush())
            }
            (2, None) => std::io::stderr().write_all(bytes),
            _ => return NO_FILE,
        };
        result.map_or_else(failed, |()| size as i64)
    }

    fn seek(&mut self, file: i64, by: i64, from: i64) -> i64 {
        match self.system.files.get_mut(&file) {
            Some(Open::Bytes { bytes, at, .. }) => {
                *at = if from == 2 { bytes.len() } else { by as usize };
                *at as i64
            }
            Some(Open::File { file, .. }) => {
                let to = if from == 2 { SeekFrom::End(by) } else { SeekFrom::Start(by as u64) };
                file.seek(to).map_or_else(failed, |at| at as i64)
            }
            _ => NO_FILE,
        }
    }

    /// Lays out a `struct statx`.
    fn status(&mut self, dir: i64, name: i64, how: i64, to: usize) -> i64 {
        let found: std::io::Result<Metadata> = if how & EMPTY_PATH != 0 {
            match self.system.files.get(&dir) {
                Some(open) => fs::metadata(open.path()),
                None => return NO_FILE,
            }
        } else {
            match self.path(dir, name) {
                Some(path) if how & NO_FOLLOW != 0 => fs::symlink_metadata(path),
                Some(path) => fs::metadata(path),
                None => return NO_FILE,
            }
        };
        let found = match found {
            Ok(found) => found,
            Err(error) if error.kind() == ErrorKind::NotFound => return NOT_THERE,
            Err(error) => return failed(error),
        };
        self.memory[to..to + 256].fill(0);
        self.write(to, 4, 0x7FF);
        self.write(to + 16, 4, found.nlink() as i64);
        self.write(to + 28, 2, found.mode() as i64);
        self.put(to + 32, found.ino() as i64);
        self.put(to + 40, found.size() as i64);
        self.put(to + 48, found.blocks() as i64);
        for (at, seconds, rest) in [
            (64, found.atime(), found.atime_nsec()),
            (96, found.ctime(), found.ctime_nsec()),
            (112, found.mtime(), found.mtime_nsec()),
        ] {
            self.put(to + at, seconds);
            self.write(to + at + 8, 4, rest);
        }
        self.put(to + 136, found.dev() as i64);
        0
    }

    /// Lays out the names in a directory. All of them fit at once, or this is not supported.
    fn list(&mut self, dir: i64, to: usize, most: usize) -> i64 {
        let Some(Open::Dir { path, listed }) = self.system.files.get_mut(&dir) else {
            return NO_FILE;
        };
        if std::mem::replace(listed, true) {
            return 0;
        }
        let all = match fs::read_dir(path) {
            Ok(all) => all,
            Err(error) => return failed(error),
        };
        let mut at = to;
        for one in all.flatten() {
            let name = one.file_name();
            let name = name.as_encoded_bytes();
            let size = (19 + name.len() + 1).div_ceil(8) * 8;
            if at + size > to + most {
                self.stop("a directory with so many names");
            }
            let kind = one.file_type().map_or(0, |kind| {
                if kind.is_dir() {
                    4
                } else if kind.is_symlink() {
                    10
                } else {
                    8
                }
            });
            self.write(at + 16, 2, size as i64);
            self.write(at + 18, 1, kind);
            self.lay(at + 19, name);
            at += size;
        }
        (at - to) as i64
    }
}
