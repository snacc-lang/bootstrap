//! Definitions, of a file or of a type.

use super::lexer::{Sign, Word};
use super::name::Name;
use super::parser::Parser;
use super::source::At;
use super::tree::{Declared, E, Kind, Member, NEGATIVE, TypeParameter};
use crate::refuse;

impl Parser {
    /// One definition of a file. A `use` can be several, and a test is left out.
    pub fn item(&mut self, out: &mut Vec<&'static Member>) {
        let attributes = self.marks();
        // `pub(module)` alone on the first line is about the file.
        if matches!(self.now(), Sign::Line | Sign::End) {
            return;
        }
        let at = self.at();
        if self.eat_word(Word::Use) {
            return self.using(&[], None, at, out);
        }
        if self.eat_word(Word::Test) {
            self.prefix();
            self.block();
            return;
        }
        let uses = self.ahead(1) == Sign::Mark(":=")
            && self.ahead(2) == Sign::Word(Word::Use)
            && self.ahead(3) != Sign::Quote;
        if uses {
            let name = self.small();
            self.i += 2;
            return self.using(&[], Some(name), at, out);
        }
        out.push(match self.now() {
            Sign::Big(name) => {
                self.i += 1;
                let of = self.type_parameters();
                if self.is("{") {
                    self.adds(vec![name], of, at)
                } else {
                    self.need(":=");
                    self.typed(name, of, attributes, at)
                }
            }
            Sign::Small(_) if self.ahead(1) == Sign::Mark(".") => {
                let path = self.path(true);
                let of = self.type_parameters();
                self.adds(path, of, at)
            }
            _ => {
                let name = self.small();
                self.valued(name, attributes, at)
            }
        });
    }

    /// Attributes, and who may see the definition, which was checked by whoever wrote it.
    fn marks(&mut self) -> Vec<E> {
        let out = self.attributes();
        if self.eat_word(Word::Pub) && self.is("(") {
            self.i = self.i + self.behind(0);
        }
        out
    }

    /// `use json.reader`, `use std.(fs, maps.Map)` and `old := use other.reader`.
    fn using(
        &mut self,
        front: &[Name],
        name: Option<Name>,
        at: At,
        out: &mut Vec<&'static Member>,
    ) {
        let mut path = front.to_vec();
        loop {
            if self.eat("(") {
                self.lines();
                while !self.eat(")") {
                    self.using(&path, None, at, out);
                    self.eat(",");
                    self.lines();
                }
                return;
            }
            path.push(match self.next() {
                Sign::Small(name) | Sign::Big(name) => name,
                other => refuse!(self.at(), "{other:?} in the path of a module"),
            });
            if !self.eat(".") {
                break;
            }
        }
        let name = name.unwrap_or(path[path.len() - 1]);
        out.push(member(name, Vec::new(), Vec::new(), Declared::Use { path }, at));
    }

    fn adds(&mut self, path: Vec<Name>, of: Vec<TypeParameter>, at: At) -> &'static Member {
        let members = self.members();
        member(path[path.len() - 1], of, Vec::new(), Declared::Adds { path, members }, at)
    }

    fn members(&mut self) -> Vec<&'static Member> {
        self.need("{");
        self.many("}", |p| {
            let attributes = p.marks();
            let at = p.at();
            let name = p.member_name();
            p.valued(name, attributes, at)
        })
    }

    /// The name of a function of a type: a word of the language, or an operator.
    fn member_name(&mut self) -> Name {
        match self.next() {
            Sign::Small(name) => name,
            Sign::Word(word) => Name::new(word.text()),
            Sign::Mark("-") if self.ahead(1) == Sign::Mark("(") && self.has_one() => {
                Name::new(NEGATIVE)
            }
            sign @ Sign::Mark(mark) if sign.is_operator() => Name::new(mark),
            other => refuse!(self.at(), "{other:?} as the name of a function"),
        }
    }

    /// Whether only one value stands in the brackets behind `- :=`.
    fn has_one(&self) -> bool {
        let mut at = 2;
        while !matches!(self.ahead(at), Sign::Mark("," | ")") | Sign::End) {
            at += 1;
        }
        self.ahead(at) == Sign::Mark(")")
    }

    /// What stands behind the `:=` of a type.
    fn typed(
        &mut self,
        name: Name,
        of: Vec<TypeParameter>,
        attributes: Vec<E>,
        at: At,
    ) -> &'static Member {
        if self.eat_word(Word::Interface) {
            self.need("{");
            let faces = self.many("}", |p| {
                p.attributes();
                let name = p.member_name();
                p.need(":");
                (name, p.kind(true))
            });
            return member(name, of, attributes, Declared::Interface(faces), at);
        }
        self.eat_word(Word::Priv);
        let kind = self.kind(false);
        let members = if self.is("{") { self.members() } else { Vec::new() };
        member(name, of, attributes, Declared::Type { of: kind, members }, at)
    }

    /// A value or a function, or more functions for a type with a small name.
    fn valued(&mut self, name: Name, attributes: Vec<E>, at: At) -> &'static Member {
        let params = self.type_parameters();
        if self.is("{") {
            return self.adds(vec![name], params, at);
        }
        let of = self.eat(":").then(|| self.kind(false));
        if of.is_some_and(|of| matches!(of.kind, Kind::Arrow(..))) && !self.is("=") {
            // A function of a C library, which nothing here can call.
            let value = self.node(Kind::Blank, at);
            return member(name, params, attributes, Declared::Value { of, value }, at);
        }
        self.need(if of.is_some() { "=" } else { ":=" });
        // `bool := False | True`: a capital name and a bar.
        if of.is_none() && matches!(self.now(), Sign::Big(_)) {
            let after = if self.ahead(1) == Sign::Mark("(") { self.behind(1) } else { 1 };
            if self.ahead(after) == Sign::Mark("|") {
                return self.typed(name, params, attributes, at);
            }
        }
        let value = self.expression();
        member(name, params, attributes, Declared::Value { of, value }, at)
    }
}

fn member(
    name: Name,
    of: Vec<TypeParameter>,
    attributes: Vec<E>,
    kind: Declared,
    at: At,
) -> &'static Member {
    Box::leak(Box::new(Member { name, of, attributes, kind, at }))
}
