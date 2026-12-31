//! The files that were read. A position counts through all of them, so that one number says the
//! file and the line.

use std::cell::RefCell;

pub type At = u32;

struct File {
    path: String,
    text: &'static [u8],
    from: At,
}

thread_local! {
    static FILES: RefCell<Vec<File>> = const { RefCell::new(Vec::new()) };
}

/// Keeps a file and says where its positions begin.
pub fn add(path: &str, text: Vec<u8>) -> (At, &'static [u8]) {
    let text: &'static [u8] = text.leak();
    FILES.with_borrow_mut(|files| {
        let from = files.last().map_or(0, |last| last.from + last.text.len() as At + 1);
        files.push(File { path: path.into(), text, from });
        (from, text)
    })
}

/// `path:line` of a position.
pub fn place(at: At) -> String {
    FILES.with_borrow(|files| {
        let Some(file) = files.iter().rev().find(|file| file.from <= at) else {
            return "nowhere".into();
        };
        let before = &file.text[..((at - file.from) as usize).min(file.text.len())];
        format!("{}:{}", file.path, before.iter().filter(|&&c| c == b'\n').count() + 1)
    })
}

/// Ends the run at something that this interpreter does not know.
#[macro_export]
macro_rules! refuse {
    ($at:expr, $($words:tt)*) => {{
        eprintln!("not supported: {} at {}", format!($($words)*), $crate::syntax::source::place($at));
        std::process::exit(2)
    }};
}
