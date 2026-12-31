//! Names as numbers, so that comparing two is cheap. The table is one for the whole program.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt;

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Name(u32);

#[derive(Default)]
struct Table {
    texts: Vec<&'static str>,
    numbers: HashMap<&'static str, u32>,
}

thread_local! {
    static TABLE: RefCell<Table> = RefCell::default();
}

impl Name {
    pub fn new(text: &str) -> Name {
        TABLE.with_borrow_mut(|table| {
            if let Some(&number) = table.numbers.get(text) {
                return Name(number);
            }
            let text: &'static str = String::from(text).leak();
            let number = table.texts.len() as u32;
            table.texts.push(text);
            table.numbers.insert(text, number);
            Name(number)
        })
    }

    pub fn text(self) -> &'static str {
        TABLE.with_borrow(|table| table.texts[self.0 as usize])
    }

    /// Whether this names a type or a variant.
    pub fn is_big(self) -> bool {
        self.text().trim_start_matches('_').starts_with(|c: char| c.is_ascii_uppercase())
    }
}

impl fmt::Debug for Name {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(self.text())
    }
}

impl fmt::Display for Name {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(self.text())
    }
}
