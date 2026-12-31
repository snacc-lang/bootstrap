//! Types.

use super::lexer::{Sign, Word};
use super::name::Name;
use super::parser::Parser;
use super::tree::{E, Item, Kind, Receiver, TypeParameter, Variant};
use crate::refuse;

impl Parser {
    /// Values behind an `@` in front of something.
    pub fn attributes(&mut self) -> Vec<E> {
        let mut out = Vec::new();
        while self.eat("@") {
            out.push(self.prefix());
            self.lines();
        }
        out
    }

    /// A type. `own` allows the `self` of an interface.
    pub fn kind(&mut self, own: bool) -> E {
        let at = self.at();
        let mut attributes = self.attributes();
        let first = self.single(own);
        if self.eat("->") {
            let Kind::TupleType(items) = &first.kind else {
                refuse!(at, "a function type without brackets")
            };
            let parameters = items.iter().map(|item| item.value).collect();
            let gives = self.kind(false);
            return self.node(Kind::Arrow(parameters, gives), at);
        }
        if !self.is("|") {
            return match &first.kind {
                Kind::TupleType(items) if items.len() == 1 && items[0].name.is_none() => {
                    items[0].value
                }
                _ => first,
            };
        }
        let mut variants = Vec::new();
        let mut one = first;
        loop {
            let Kind::NamedType(path, items) = &one.kind else {
                refuse!(at, "a variant that is no name")
            };
            variants.push(Variant { name: path[0], items: items.clone(), attributes });
            if !self.eat("|") {
                return self.node(Kind::Enum(variants), at);
            }
            self.lines();
            attributes = self.attributes();
            one = self.single(false);
        }
    }

    fn single(&mut self, own: bool) -> E {
        let at = self.at();
        let is_self = |p: &Parser| own && p.now() == Sign::Small(Name::new("self"));
        if is_self(self) {
            self.i += 1;
            return self.node(Kind::SelfType(Receiver::Takes), at);
        }
        if self.eat("&") {
            let changes = self.eat_word(Word::Mut);
            if is_self(self) {
                self.i += 1;
                let how = if changes { Receiver::Changes } else { Receiver::Reads };
                return self.node(Kind::SelfType(how), at);
            }
            let of = self.single(false);
            return self.node(Kind::ReferenceType(changes, of), at);
        }
        if self.reckons() {
            return self.sum();
        }
        if self.eat_word(Word::Any) {
            let of = self.single(false);
            return self.node(Kind::AnyType(of), at);
        }
        if self.eat("_") {
            return self.node(Kind::Blank, at);
        }
        if self.is("(") {
            let items = self.type_items(own);
            return self.node(Kind::TupleType(items), at);
        }
        let path = self.path(true);
        let items = if self.is("(") { self.type_items(false) } else { Vec::new() };
        self.node(Kind::NamedType(path, items), at)
    }

    /// Whether a value stands here, a number or one that is worked out: `Mod(7)`, `w * h`.
    fn reckons(&self) -> bool {
        let mut at = 0;
        while self.ahead(at) == Sign::Mark("(") {
            at += 1;
        }
        let opened = at;
        match self.ahead(at) {
            Sign::Number(_) | Sign::Huge(_) | Sign::Mark("-") => return true,
            Sign::Small(_) => at += 1,
            _ => return false,
        }
        while self.ahead(at) == Sign::Mark(".") && matches!(self.ahead(at + 1), Sign::Small(_)) {
            at += 2;
        }
        if self.ahead(at) == Sign::Mark("(") {
            at = self.behind(at);
        }
        let first = at;
        while self.ahead(at) == Sign::Mark(")") && at - first < opened {
            at += 1;
        }
        self.ahead(at).op().is_some_and(|op| !op.compares())
    }

    /// What follows the bracket that opens there.
    pub fn behind(&self, mut at: usize) -> usize {
        let mut deep = 0;
        loop {
            match self.ahead(at) {
                Sign::Mark("(") => deep += 1,
                Sign::Mark(")") => deep -= 1,
                Sign::End => return at,
                _ => {}
            }
            at += 1;
            if deep == 0 {
                return at;
            }
        }
    }

    fn type_items(&mut self, own: bool) -> Vec<Item> {
        self.need("(");
        self.many(")", |p| {
            let attributes = p.attributes();
            // Who may see a field was checked by whoever wrote it.
            p.eat_word(Word::Priv);
            let mut name = None;
            if let (Sign::Small(word), Sign::Mark(":")) = (p.now(), p.ahead(1)) {
                name = Some(word);
                p.i += 2;
            }
            let value = p.kind(own);
            let preset = p.eat("=").then(|| p.expression());
            Item { name, value, attributes, preset }
        })
    }

    /// What stands in brackets behind the name of a definition.
    pub fn type_parameters(&mut self) -> Vec<TypeParameter> {
        if !self.eat("(") {
            return Vec::new();
        }
        self.many(")", |p| {
            let (mut bounds, mut value) = (Vec::new(), None);
            let name = match p.next() {
                Sign::Small(name) => {
                    p.need(":");
                    value = Some(p.kind(false));
                    name
                }
                Sign::Big(name) => {
                    if p.eat(":") {
                        bounds.push(p.single(false));
                        while p.eat("+") {
                            bounds.push(p.single(false));
                        }
                    }
                    name
                }
                other => refuse!(p.at(), "{other:?} as a type parameter"),
            };
            let preset = p.eat("=").then(|| p.kind(false));
            TypeParameter { name, bounds, value, preset }
        })
    }
}
