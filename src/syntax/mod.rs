//! From text to a tree, as `docs/language/syntax.md` says.

pub mod lexer;
pub mod name;
pub mod parser;
pub mod source;
pub mod tree;

mod items;
mod lines;
mod types;
mod values;
