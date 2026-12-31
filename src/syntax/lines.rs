//! Blocks, their lines, and patterns.

use super::lexer::{OTHERS, Sign, Word};
use super::name::Name;
use super::parser::Parser;
use super::source::At;
use super::tree::{E, Item, Kind};
use crate::refuse;

impl Parser {
    pub fn block(&mut self) -> E {
        let at = self.at();
        self.need("{");
        let all = self.many("}", Parser::line);
        self.node(Kind::Block(all), at)
    }

    fn line(&mut self) -> E {
        let at = self.at();
        if self.eat_word(Word::Mut) {
            let name = self.small();
            let of = self.eat(":").then(|| self.kind(false));
            self.need(if of.is_some() { "=" } else { ":=" });
            let value = self.expression();
            return self.node(Kind::Variable(name, of, value), at);
        }
        match self.now() {
            Sign::Word(Word::If) => return self.branch(),
            Sign::Word(Word::For) => {
                self.i += 1;
                return self.each(at);
            }
            Sign::Word(Word::While) => {
                self.i += 1;
                let cond = (!self.is("{")).then(|| self.condition());
                let body = self.block();
                return self.node(Kind::Loop(cond, body), at);
            }
            _ => {}
        }
        let left = self.expression();
        if self.eat("=>") {
            let value = self.outcome();
            return self.node(Kind::Arm(left, value), at);
        }
        if self.changes() {
            return self.change(left);
        }
        let of = self.eat(":").then(|| self.kind(false));
        if of.is_none() && !self.is(":=") {
            return left;
        }
        self.i += 1;
        let left = self.left(left);
        let value = self.expression();
        let otherwise = self.eat_word(Word::Else).then(|| {
            self.need("=>");
            self.expression()
        });
        self.node(Kind::Define { left, of, value, otherwise }, at)
    }

    /// `for x in xs { ... }`, behind the `for`.
    pub fn each(&mut self, at: At) -> E {
        let named = self.condition();
        let left = self.left(named);
        if !self.eat_word(Word::In) {
            refuse!(self.at(), "`for` without `in`");
        }
        let over = self.condition();
        let body = self.block();
        self.node(Kind::Each(left, over, body), at)
    }

    fn condition(&mut self) -> E {
        self.head = true;
        let out = self.expression();
        self.head = false;
        out
    }

    fn branch(&mut self) -> E {
        let at = self.at();
        self.i += 1;
        let cond = self.condition();
        let body = self.block();
        let other = self.eat_word(Word::Else).then(|| {
            if self.now() == Sign::Word(Word::If) { self.branch() } else { self.block() }
        });
        self.node(Kind::If(cond, body, other), at)
    }

    /// What stands behind `=>`: a value, or a line that has none.
    pub fn outcome(&mut self) -> E {
        let at = self.at();
        if matches!(self.now(), Sign::Word(Word::If | Word::For | Word::While)) {
            let line = self.line();
            return self.node(Kind::Block(vec![line]), at);
        }
        let value = self.expression();
        if !self.changes() {
            return value;
        }
        let line = self.change(value);
        self.node(Kind::Block(vec![line]), at)
    }

    fn changes(&self) -> bool {
        self.is("=") || self.now().work().is_some()
    }

    /// `place += value` is `place = place + value`, and what says which place that is runs once.
    fn change(&mut self, place: E) -> E {
        let at = self.at();
        let work = self.next().work();
        if let Kind::Blank = place.kind {
            let value = self.expression();
            return self.node(Kind::Define { left: place, of: None, value, otherwise: None }, at);
        }
        let mut before = Vec::new();
        let to = self.alone(place, work.is_some(), &mut before);
        let mut value = self.expression();
        if let Some(op) = work {
            value = self.node(Kind::Operator(op, to, value), at);
        }
        let changed = self.node(Kind::Change(to, value), at);
        if before.is_empty() {
            return changed;
        }
        before.push(changed);
        self.node(Kind::Block(before), at)
    }

    /// The place with a name for the call that it begins with, and with `twice` for every index
    /// that may do something.
    fn alone(&mut self, e: E, twice: bool, before: &mut Vec<E>) -> E {
        let kind = match e.kind {
            Kind::Field(of, name) => Kind::Field(self.alone(of, twice, before), name),
            Kind::Picked(of, by) => Kind::Picked(self.alone(of, twice, before), by),
            Kind::Index(of, which) => {
                let of = self.alone(of, twice, before);
                let still = !twice || is_still(which);
                Kind::Index(of, if still { which } else { self.named(which, before) })
            }
            Kind::Call(..) => return self.named(e, before),
            _ => return e,
        };
        self.node(kind, e.at)
    }

    fn named(&mut self, value: E, before: &mut Vec<E>) -> E {
        // No name that somebody writes has a space.
        let name = Name::new(&format!("the value at {}", value.at));
        let left = self.node(Kind::Bind(name), value.at);
        let define = Kind::Define { left, of: None, value, otherwise: None };
        before.push(self.node(define, value.at));
        self.node(Kind::Name(name), value.at)
    }

    /// An expression that turned out to be the left side of a definition.
    fn left(&mut self, e: E) -> E {
        let kind = match &e.kind {
            Kind::Blank | Kind::Others => return e,
            Kind::Name(name) => Kind::Bind(*name),
            Kind::Number(_) | Kind::Huge(_) | Kind::Character(_) => Kind::Literal(e),
            Kind::Tuple(items) => Kind::Tuple(self.left_items(items)),
            Kind::Call(of, items) => Kind::Shape {
                path: path(of),
                items: self.left_items(items),
                bare: false,
            },
            _ => Kind::Shape { path: path(e), items: Vec::new(), bare: true },
        };
        self.node(kind, e.at)
    }

    fn left_items(&mut self, items: &[Item]) -> Vec<Item> {
        items.iter().map(|one| Item { value: self.left(one.value), ..one.clone() }).collect()
    }

    // Patterns.

    pub fn pattern(&mut self) -> E {
        let at = self.at();
        let first = self.one_pattern();
        if !self.is("|") {
            return first;
        }
        let mut ways = vec![first];
        while self.eat("|") {
            ways.push(self.one_pattern());
        }
        self.node(Kind::Ways(ways), at)
    }

    fn one_pattern(&mut self) -> E {
        let at = self.at();
        match self.now() {
            Sign::Mark("_") => {
                self.i += 1;
                self.node(Kind::Blank, at)
            }
            Sign::Small(name) if self.ahead(1) != Sign::Mark(".") => {
                self.i += 1;
                self.node(Kind::Bind(name), at)
            }
            Sign::Mark("-") | Sign::Number(_) | Sign::Huge(_) | Sign::Character(_) => {
                let first = self.prefix();
                let closed = self.is("..=");
                if self.eat("..") || self.eat("..=") {
                    let last = self.prefix();
                    return self.node(Kind::Range(first, last, closed), at);
                }
                self.node(Kind::Literal(first), at)
            }
            Sign::Quote => {
                let text = self.prefix();
                self.node(Kind::Literal(text), at)
            }
            Sign::Mark("(") => {
                let items = self.pattern_items();
                match items[..] {
                    [Item { name: None, value, .. }] if !matches!(value.kind, Kind::Others) => value,
                    _ => self.node(Kind::Tuple(items), at),
                }
            }
            Sign::Small(_) | Sign::Big(_) => {
                let path = self.path(false);
                let bare = !self.is("(");
                let items = if bare { Vec::new() } else { self.pattern_items() };
                self.node(Kind::Shape { path, items, bare }, at)
            }
            other => refuse!(at, "{other:?} where a pattern is expected"),
        }
    }

    fn pattern_items(&mut self) -> Vec<Item> {
        self.need("(");
        self.many(")", |p| {
            let at = p.at();
            let mut name = None;
            if let (Sign::Small(word), Sign::Mark("=")) = (p.now(), p.ahead(1)) {
                name = Some(word);
                p.i += 2;
            }
            let value = if p.eat(OTHERS) { p.node(Kind::Others, at) } else { p.pattern() };
            Item { name, value, attributes: Vec::new(), preset: None }
        })
    }

    /// `json.Token`, `Shape.Dot`, and for a type `int` too.
    pub fn path(&mut self, small: bool) -> Vec<Name> {
        let mut out = Vec::new();
        while let Sign::Small(name) = self.now() {
            self.i += 1;
            out.push(name);
            if !self.eat(".") {
                if !small {
                    refuse!(self.at(), "a pattern that ends in a small name");
                }
                return out;
            }
        }
        out.push(self.big());
        if self.is(".") && matches!(self.ahead(1), Sign::Big(_)) {
            self.i += 1;
            out.push(self.big());
        }
        out
    }
}

/// Whether working this out twice is the same as once.
fn is_still(e: E) -> bool {
    match e.kind {
        Kind::Name(_) | Kind::Number(_) | Kind::Character(_) => true,
        Kind::Field(of, _) | Kind::Neg(of) => is_still(of),
        Kind::Index(a, b) | Kind::Operator(_, a, b) => is_still(a) && is_still(b),
        _ => false,
    }
}

fn path(e: E) -> Vec<Name> {
    match e.kind {
        Kind::Name(name) | Kind::Capital(name) => vec![name],
        Kind::Field(of, name) => {
            let mut out = path(of);
            out.push(name);
            out
        }
        _ => refuse!(e.at, "a pattern that is no name"),
    }
}
