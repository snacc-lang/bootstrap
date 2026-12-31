//! Expressions, loosest first.

use super::lexer::{OTHERS, Sign, Word};
use super::name::Name;
use super::parser::Parser;
use super::source::At;
use super::tree::{Choice, E, Function, Item, Kind, Op, Parameter, ParameterType, Receiver};
use crate::refuse;

impl Parser {
    pub fn expression(&mut self) -> E {
        let at = self.at();
        if self.eat_word(Word::Return) {
            let ends = matches!(self.now(), Sign::Line | Sign::End | Sign::Mark("," | "}" | ")" | "]"));
            let value = (!ends).then(|| self.expression());
            return self.node(Kind::Return(value), at);
        }
        if self.eat_word(Word::Break) {
            return self.node(Kind::Break, at);
        }
        if self.eat_word(Word::Continue) {
            return self.node(Kind::Continue, at);
        }
        self.either()
    }

    fn either(&mut self) -> E {
        let mut left = self.both();
        loop {
            let at = self.at();
            if self.eat_word(Word::And) {
                let right = self.both();
                left = self.node(Kind::And(left, right), at);
            } else if self.eat_word(Word::Or) {
                let right = self.both();
                left = self.node(Kind::Or(left, right), at);
            } else {
                return left;
            }
        }
    }

    fn both(&mut self) -> E {
        let at = self.at();
        if self.eat_word(Word::Not) {
            let inner = self.both();
            return self.node(Kind::Not(inner), at);
        }
        self.compare()
    }

    fn compare(&mut self) -> E {
        let left = self.range();
        let at = self.at();
        if let Some(op) = self.now().op() {
            self.i += 1;
            let right = self.range();
            return self.node(Kind::Operator(op, left, right), at);
        }
        if !self.eat_word(Word::Is) {
            return left;
        }
        // A capital name in front of `is` is a type parameter.
        let types = matches!(left.kind, Kind::Capital(_));
        if self.eat("{") {
            let arms = self.many("}", |p| p.choice(types));
            let kind = if types { Kind::MatchType(left, arms) } else { Kind::Match(left, arms) };
            return self.node(kind, at);
        }
        let of = if types { self.kind(false) } else { self.pattern() };
        self.node(if types { Kind::FitsType(left, of) } else { Kind::Fits(left, of) }, at)
    }

    fn choice(&mut self, types: bool) -> Choice {
        let of = if types && !self.is("_") { self.kind(false) } else { self.pattern() };
        let cond = self.eat_word(Word::And).then(|| self.either());
        self.need("=>");
        Choice { of, cond, value: self.outcome() }
    }

    fn range(&mut self) -> E {
        let left = self.sum();
        let at = self.at();
        let closed = self.is("..=");
        if !self.eat("..") && !self.eat("..=") {
            return left;
        }
        let right = self.sum();
        self.node(Kind::Range(left, right, closed), at)
    }

    pub fn sum(&mut self) -> E {
        let mut left = self.product();
        while matches!(self.now(), Sign::Mark("+" | "-" | "+%" | "-%")) {
            left = self.operator(left, Parser::product);
        }
        left
    }

    fn product(&mut self) -> E {
        let mut left = self.prefix();
        while matches!(self.now(), Sign::Mark("*" | "*%" | "/" | "%")) {
            left = self.operator(left, Parser::prefix);
        }
        left
    }

    fn operator(&mut self, left: E, right: fn(&mut Parser) -> E) -> E {
        let at = self.at();
        let op = self.next().op().expect("the caller saw one");
        let right = right(self);
        self.node(Kind::Operator(op, left, right), at)
    }

    pub fn prefix(&mut self) -> E {
        let at = self.at();
        if self.eat("-") {
            if let Sign::Number(value) | Sign::Huge(value) = self.now() {
                self.i += 1;
                let number = self.node(Kind::Number(value.wrapping_neg()), at);
                return self.postfix(number);
            }
            let inner = self.prefix();
            return self.node(Kind::Neg(inner), at);
        }
        if self.eat("@") {
            let inner = self.prefix();
            return self.node(Kind::Early(inner), at);
        }
        if self.eat("&") {
            let changes = self.eat_word(Word::Mut);
            let of = self.prefix();
            return self.node(Kind::Borrow(changes, of), at);
        }
        let first = self.atom();
        self.postfix(first)
    }

    fn postfix(&mut self, first: E) -> E {
        let mut e = first;
        loop {
            let at = self.at();
            let kind = if self.eat(".") {
                if self.eat("@") {
                    let by = self.at();
                    let name = self.small();
                    Kind::Picked(e, self.node(Kind::Name(name), by))
                } else {
                    Kind::Field(e, self.part())
                }
            } else if self.eat("[") {
                let which = self.expression();
                self.lines();
                self.need("]");
                Kind::Index(e, which)
            } else if self.is("(") {
                Kind::Call(e, self.values())
            } else if self.eat("?") {
                Kind::Try(e)
            } else {
                return e;
            };
            e = self.node(kind, at);
        }
    }

    /// The name behind a dot, which can be a word of the language.
    fn part(&mut self) -> Name {
        match self.next() {
            Sign::Small(name) | Sign::Big(name) => name,
            Sign::Word(word) => Name::new(word.text()),
            other => refuse!(self.at(), "{other:?} behind a dot"),
        }
    }

    fn values(&mut self) -> Vec<Item> {
        self.need("(");
        self.many(")", Parser::value_item)
    }

    fn value_item(&mut self) -> Item {
        let at = self.at();
        let mut name = None;
        let value = if self.eat_word(Word::For) {
            self.each(at)
        } else if self.eat(OTHERS) {
            self.node(Kind::Others, at)
        } else {
            if let (Sign::Small(word), Sign::Mark("=")) = (self.now(), self.ahead(1)) {
                name = Some(word);
                self.i += 2;
            }
            self.expression()
        };
        Item { name, value, attributes: Vec::new(), preset: None }
    }

    fn atom(&mut self) -> E {
        let at = self.at();
        if self.is("(") {
            if self.is_function() {
                let parameters = self.parameters();
                let gives = self.eat("->").then(|| self.kind(false));
                let body = self.block();
                let function = Function { parameters, gives, body, at };
                return self.node(Kind::Function(function), at);
            }
            return self.group();
        }
        if self.is("{") {
            return self.block();
        }
        if self.is(".") {
            return self.node(Kind::Inferred, at);
        }
        let kind = match self.next() {
            Sign::Huge(value) => Kind::Huge(value),
            Sign::Number(value) => Kind::Number(value),
            Sign::Float(value) => Kind::Float(value),
            Sign::Character(value) => Kind::Character(value),
            Sign::Small(name) => Kind::Name(name),
            Sign::Big(name) => Kind::Capital(name),
            Sign::Mark("_") => Kind::Blank,
            Sign::Mark("[") => Kind::Items(self.many("]", Parser::expression)),
            Sign::Quote => return self.quoted(at),
            Sign::Word(Word::Use) => return self.content(at),
            other => refuse!(at, "{other:?} where a value is expected"),
        };
        self.node(kind, at)
    }

    fn group(&mut self) -> E {
        let at = self.at();
        let items = self.values();
        if let [Item { name: None, value, .. }] = items[..]
            && !matches!(value.kind, Kind::Others)
        {
            // Names found in here stay in here.
            return match value.kind {
                Kind::Fits(..) | Kind::And(..) => self.node(Kind::Parens(value), at),
                _ => value,
            };
        }
        self.node(Kind::Tuple(items), at)
    }

    fn quoted(&mut self, at: At) -> E {
        let mut parts = Vec::new();
        loop {
            let from = self.at();
            match self.now() {
                Sign::Unquote => break,
                Sign::Piece(text) => {
                    self.i += 1;
                    if !text.is_empty() {
                        parts.push(self.node(Kind::Text(text), from));
                    }
                }
                _ => {
                    let block = self.block();
                    // What only names something is looked at where it is.
                    let only = match &block.kind {
                        Kind::Block(all) if all.len() == 1 => all[0],
                        _ => block,
                    };
                    let names = matches!(
                        only.kind,
                        Kind::Name(_) | Kind::Field(..) | Kind::Index(..) | Kind::Picked(..)
                    );
                    parts.push(if names { only } else { block });
                }
            }
        }
        self.i += 1;
        match parts[..] {
            [] => self.node(Kind::Text(b""), at),
            [only] if matches!(only.kind, Kind::Text(_)) => only,
            _ => self.node(Kind::Quote(parts), at),
        }
    }

    /// `use "path"` is what the file holds, and `use "path/"` a list with a tuple for each file.
    fn content(&mut self, at: At) -> E {
        let (Sign::Quote, Sign::Piece(path)) = (self.next(), self.next()) else {
            refuse!(at, "`use` of a path that is worked out")
        };
        self.i += 1;
        let path = String::from_utf8_lossy(path);
        let from = std::path::Path::new(&self.path).parent().expect("a file is in a directory");
        let whole = from.join(&*path);
        let read = |file: &std::path::Path| match std::fs::read(file) {
            Ok(text) => self.node(Kind::Text(text.leak()), at),
            Err(error) => refuse!(at, "{}: {error}", file.display()),
        };
        if !path.ends_with('/') {
            return read(&whole);
        }
        let mut files = Vec::new();
        below(&whole, "", &mut files, at);
        files.sort();
        let item = |name: &str, value| Item {
            name: Some(Name::new(name)),
            value,
            attributes: Vec::new(),
            preset: None,
        };
        let tuple = |file: String| {
            let text = item("text", read(&whole.join(&file)));
            let name = self.node(Kind::Text(file.into_bytes().leak()), at);
            self.node(Kind::Tuple(vec![item("path", name), text]), at)
        };
        self.node(Kind::Items(files.into_iter().map(tuple).collect()), at)
    }

    /// Whether the bracket here opens the parameters of a function.
    fn is_function(&self) -> bool {
        if self.ahead(1) == Sign::Mark(")") {
            return self.opens(2);
        }
        // `(x) { x + 1 }` leaves the types to whoever wants the function.
        let mut at = 1;
        while matches!(self.ahead(at), Sign::Small(_) | Sign::Mark("_")) {
            if self.ahead(at + 1) == Sign::Mark(":") {
                return true;
            }
            at = self.over(at + 1);
            if self.ahead(at) == Sign::Mark(")") {
                return self.opens(at + 1);
            }
        }
        let own = match (self.ahead(1), self.ahead(2)) {
            (Sign::Mark("&"), Sign::Word(Word::Mut)) => 3,
            (Sign::Mark("&"), _) => 2,
            _ => 1,
        };
        if self.ahead(own) != Sign::Small(Name::new("self")) {
            return false;
        }
        let at = self.over(own + 1);
        match self.ahead(at) {
            Sign::Mark(")") => self.opens(at + 1),
            Sign::Small(_) | Sign::Mark("_") => {
                at > own + 1 && self.ahead(at + 1) == Sign::Mark(":")
            }
            _ => false,
        }
    }

    fn opens(&self, by: usize) -> bool {
        self.ahead(by) == Sign::Mark("->") || self.ahead(by) == Sign::Mark("{") && !self.head
    }

    fn over(&self, mut by: usize) -> usize {
        while matches!(self.ahead(by), Sign::Mark(",") | Sign::Line) {
            by += 1;
        }
        by
    }

    fn parameters(&mut self) -> Vec<Parameter> {
        self.need("(");
        self.many(")", Parser::parameter)
    }

    fn parameter(&mut self) -> Parameter {
        let how = if !self.eat("&") {
            Receiver::Takes
        } else if self.eat_word(Word::Mut) {
            Receiver::Changes
        } else {
            Receiver::Reads
        };
        let name = if self.eat("_") { Name::new("_") } else { self.small() };
        if self.eat(":") {
            let of = self.kind(false);
            let preset = self.eat("=").then(|| self.expression());
            return Parameter { name, of: ParameterType::Is(of), preset };
        }
        let own = name.text() == "self";
        let of = if own { ParameterType::Own(how) } else { ParameterType::Unsaid };
        Parameter { name, of, preset: None }
    }
}

/// The names of all files below a directory.
fn below(root: &std::path::Path, inside: &str, out: &mut Vec<String>, at: At) {
    let Ok(all) = std::fs::read_dir(root.join(inside)) else {
        refuse!(at, "the directory {}", root.join(inside).display())
    };
    for one in all.flatten() {
        let name = format!("{inside}{}", one.file_name().to_string_lossy());
        match one.file_type() {
            Ok(kind) if kind.is_dir() => below(root, &format!("{name}/"), out, at),
            _ => out.push(name),
        }
    }
}

impl Op {
    pub fn compares(self) -> bool {
        use Op::*;
        matches!(self, Less | More | AtMost | AtLeast | Same | Differs)
    }

    pub fn wraps(self) -> bool {
        matches!(self, Op::AddWraps | Op::SubWraps | Op::MulWraps)
    }
}
