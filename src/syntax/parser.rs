//! What the parts of the parser share: the tokens, and items between brackets.

use super::lexer::{Lexer, Sign, Token, Word};
use super::name::Name;
use super::source::{self, At};
use super::tree::{E, Kind, Member, Node};
use crate::refuse;

pub struct Parser {
    pub tokens: Vec<Token>,
    pub i: usize,
    /// In the head of an `if` or a loop, where a `{` begins the body.
    pub head: bool,
    /// The path of the file, which `use "path"` starts from.
    pub path: String,
}

impl Parser {
    /// All definitions of a file, without its tests.
    pub fn file(path: &str, text: Vec<u8>) -> Vec<&'static Member> {
        let (base, text) = source::add(path, text);
        let tokens = Lexer::read(base, text);
        let mut parser = Parser { tokens, i: 0, head: false, path: path.into() };
        let mut out = Vec::new();
        parser.lines();
        while parser.now() != Sign::End {
            parser.item(&mut out);
            if parser.now() != Sign::End && !parser.eat(",") && parser.now() != Sign::Line {
                refuse!(parser.at(), "{:?} behind a definition", parser.now());
            }
            parser.lines();
        }
        out
    }

    pub fn now(&self) -> Sign {
        self.tokens[self.i].sign
    }

    pub fn ahead(&self, by: usize) -> Sign {
        self.tokens.get(self.i + by).map_or(Sign::End, |token| token.sign)
    }

    pub fn at(&self) -> At {
        self.tokens[self.i].at
    }

    pub fn next(&mut self) -> Sign {
        self.i += 1;
        self.tokens[self.i - 1].sign
    }

    pub fn is(&self, mark: &'static str) -> bool {
        self.now() == Sign::Mark(mark)
    }

    pub fn eat(&mut self, mark: &'static str) -> bool {
        let found = self.is(mark);
        self.i += usize::from(found);
        found
    }

    pub fn eat_word(&mut self, word: Word) -> bool {
        let found = self.now() == Sign::Word(word);
        self.i += usize::from(found);
        found
    }

    pub fn need(&mut self, mark: &'static str) {
        if !self.eat(mark) {
            refuse!(self.at(), "{:?} where `{mark}` is expected", self.now());
        }
    }

    pub fn small(&mut self) -> Name {
        match self.next() {
            Sign::Small(name) => name,
            other => refuse!(self.tokens[self.i - 1].at, "{other:?} where a name is expected"),
        }
    }

    pub fn big(&mut self) -> Name {
        match self.next() {
            Sign::Big(name) => name,
            other => refuse!(self.tokens[self.i - 1].at, "{other:?} where a type is expected"),
        }
    }

    pub fn lines(&mut self) {
        while self.now() == Sign::Line {
            self.i += 1;
        }
    }

    /// Items between brackets, separated by lines or commas. The first bracket is read already.
    pub fn many<T>(&mut self, shut: &'static str, one: impl Fn(&mut Parser) -> T) -> Vec<T> {
        let mut out = Vec::new();
        let head = std::mem::replace(&mut self.head, false);
        self.lines();
        while !self.eat(shut) {
            out.push(one(self));
            if self.is(shut) {
                continue;
            }
            if self.now() != Sign::Line {
                self.need(",");
            }
            self.lines();
            if self.eat(",") {
                self.lines();
            }
        }
        self.head = head;
        out
    }

    pub fn node(&self, kind: Kind, at: At) -> E {
        Box::leak(Box::new(Node { kind, at }))
    }
}
