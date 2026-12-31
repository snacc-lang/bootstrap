//! Splits a file into tokens. New lines matter: one ends an item, unless the line before or the
//! line after cannot stand alone.

use super::name::Name;
use super::source::At;
use super::tree::Op;
use crate::refuse;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sign {
    Small(Name),
    Big(Name),
    Number(i64),
    Huge(i64),
    Float(f64),
    Character(u8),
    /// A string is `Quote`, pieces with the blocks between them, and `Unquote`.
    Quote,
    Piece(&'static [u8]),
    Unquote,
    Line,
    End,
    Word(Word),
    Mark(&'static str),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Word {
    Mut,
    If,
    Else,
    For,
    While,
    Break,
    Continue,
    Return,
    Is,
    In,
    And,
    Or,
    Not,
    Use,
    Interface,
    Any,
    Test,
    Pub,
    Priv,
}

const WORDS: [(&str, Word); 19] = [
    ("mut", Word::Mut),
    ("if", Word::If),
    ("else", Word::Else),
    ("for", Word::For),
    ("while", Word::While),
    ("break", Word::Break),
    ("continue", Word::Continue),
    ("return", Word::Return),
    ("is", Word::Is),
    ("in", Word::In),
    ("and", Word::And),
    ("or", Word::Or),
    ("not", Word::Not),
    ("use", Word::Use),
    ("interface", Word::Interface),
    ("any", Word::Any),
    ("test", Word::Test),
    ("pub", Word::Pub),
    ("priv", Word::Priv),
];

/// `..` in front of a `)`: all other parts, and no range.
pub const OTHERS: &str = "..)";

/// The first that fits is read, so the longer ones stand before what they begin with.
const MARKS: [&str; 41] = [
    "(", ")", ",", "..=", "..", ".", "{", "}", "==", "=>", "=", ":=", ":", "->", "-%=", "-%", "-=",
    "-", "+%=", "+%", "+=", "+", "[", "]", "&", "!=", "<=", "<", ">=", ">", "|", "*%=", "*%", "*=",
    "*", "/=", "/", "%=", "%", "?", "@",
];

impl Word {
    pub fn text(self) -> &'static str {
        WORDS.iter().find(|(_, word)| *word == self).expect("all are listed").0
    }
}

impl Sign {
    pub fn op(self) -> Option<Op> {
        let Sign::Mark(mark) = self else { return None };
        Some(match mark {
            "+" => Op::Add,
            "-" => Op::Sub,
            "*" => Op::Mul,
            "/" => Op::Div,
            "%" => Op::Rem,
            "+%" => Op::AddWraps,
            "-%" => Op::SubWraps,
            "*%" => Op::MulWraps,
            "<" => Op::Less,
            ">" => Op::More,
            "<=" => Op::AtMost,
            ">=" => Op::AtLeast,
            "==" => Op::Same,
            "!=" => Op::Differs,
            _ => return None,
        })
    }

    /// The operator of `+=` and its like.
    pub fn work(self) -> Option<Op> {
        let Sign::Mark(mark) = self else { return None };
        if matches!(mark, "==" | "!=" | "<=" | ">=") {
            return None;
        }
        Sign::Mark(mark.strip_suffix('=')?).op()
    }

    /// Whether a type can define this operator.
    pub fn is_operator(self) -> bool {
        self.op().is_some_and(|op| {
            !matches!(op, Op::More | Op::AtMost | Op::AtLeast | Op::Differs)
        })
    }

    /// Whether no line begins with this, so that the line before goes on. A `-`, a `&` and a
    /// bracket can.
    fn continues(self) -> bool {
        match self {
            Sign::Word(word) => {
                matches!(word, Word::Else | Word::And | Word::Or | Word::Is | Word::In)
            }
            Sign::Mark(mark) => !matches!(
                mark,
                "(" | ")" | "[" | "]" | "{" | "}" | "," | "-" | "&" | "@" | "_" | OTHERS
            ),
            _ => false,
        }
    }

    /// Whether a line that ends in this goes on.
    fn goes_on(self) -> bool {
        match self {
            Sign::Word(word) => !matches!(
                word,
                Word::Break | Word::Continue | Word::Return | Word::Pub | Word::Priv
            ),
            Sign::Mark(mark) => !matches!(mark, ")" | "]" | "}" | "?" | OTHERS | "_"),
            Sign::Line => true,
            _ => false,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Token {
    pub sign: Sign,
    pub at: At,
}

pub struct Lexer {
    text: &'static [u8],
    base: At,
    i: usize,
    tokens: Vec<Token>,
}

fn in_word(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

impl Lexer {
    pub fn read(base: At, text: &'static [u8]) -> Vec<Token> {
        let mut lexer = Lexer { text, base, i: 0, tokens: Vec::new() };
        while lexer.i < text.len() {
            lexer.token();
        }
        lexer.add(Sign::End, text.len());
        lexer.tokens
    }

    fn see(&self, ahead: usize) -> u8 {
        self.text.get(self.i + ahead).copied().unwrap_or(0)
    }

    fn at(&self) -> At {
        self.base + self.i as At
    }

    fn add(&mut self, sign: Sign, from: usize) {
        let line = self.tokens.last().is_some_and(|last| last.sign == Sign::Line);
        if line && sign.continues() && !self.begins(sign) {
            self.tokens.pop();
        }
        self.tokens.push(Token { sign, at: self.base + from as At });
    }

    /// `.Variant` begins an item where `.method` goes on, and `+ :=` defines something.
    fn begins(&self, sign: Sign) -> bool {
        if sign == Sign::Mark(".") {
            return self.see(0).is_ascii_uppercase();
        }
        let names = sign.is_operator()
            || matches!(sign, Sign::Word(Word::And | Word::Or | Word::Is | Word::In));
        names && self.text[self.i..].iter().find(|&&c| c != b' ') == Some(&b':')
    }

    fn token(&mut self) {
        let from = self.i;
        match self.see(0) {
            b'\n' => {
                if self.tokens.last().is_some_and(|last| !last.sign.goes_on()) {
                    self.add(Sign::Line, from);
                }
                self.i += 1;
            }
            b' ' | b'\t' | b'\r' => self.i += 1,
            b'/' if self.see(1) == b'/' => {
                while self.i < self.text.len() && self.see(0) != b'\n' {
                    self.i += 1;
                }
            }
            b'0'..=b'9' => self.number(),
            b'\'' => {
                self.i += 1;
                let value = if self.see(0) == b'\\' { self.escape() } else { self.next() };
                if self.next() != b'\'' {
                    refuse!(self.at(), "a character of more than one byte");
                }
                self.add(Sign::Character(value), from);
            }
            b'"' => self.quote(),
            c if in_word(c) => self.word(),
            _ => self.mark(),
        }
    }

    fn next(&mut self) -> u8 {
        self.i += 1;
        self.text.get(self.i - 1).copied().unwrap_or(0)
    }

    fn word(&mut self) {
        let from = self.i;
        while in_word(self.see(0)) {
            self.i += 1;
        }
        if self.see(0) == b'!' && self.see(1) != b'=' {
            self.i += 1;
        }
        let text = std::str::from_utf8(&self.text[from..self.i]).expect("letters are ASCII");
        let name = Name::new(text);
        let sign = match WORDS.iter().find(|(word, _)| *word == text) {
            Some((_, word)) => Sign::Word(*word),
            None if text == "_" => Sign::Mark("_"),
            None if name.is_big() => Sign::Big(name),
            None => Sign::Small(name),
        };
        self.add(sign, from);
    }

    fn mark(&mut self) {
        let from = self.i;
        let rest = &self.text[from..];
        let Some(mut mark) = MARKS.into_iter().find(|mark| rest.starts_with(mark.as_bytes()))
        else {
            refuse!(self.at(), "the byte {}", self.see(0))
        };
        self.i += mark.len();
        let closes = |c: &&u8| !matches!(c, b' ' | b'\n');
        if mark == ".." && self.text[self.i..].iter().find(closes) == Some(&b')') {
            mark = OTHERS;
        }
        self.add(Sign::Mark(mark), from);
    }

    fn number(&mut self) {
        let from = self.i;
        let base = match (self.see(0), self.see(1)) {
            (b'0', b'x') => 16,
            (b'0', b'b') => 2,
            _ => 10,
        };
        let mut float = false;
        if base == 10 {
            self.digits();
            if self.see(0) == b'.' && self.see(1).is_ascii_digit() {
                float = true;
                self.i += 1;
                self.digits();
            }
            let sign = usize::from(matches!(self.see(1), b'+' | b'-'));
            if self.see(0) == b'e' && self.see(1 + sign).is_ascii_digit() {
                float = true;
                self.i += 1 + sign;
                self.digits();
            }
        } else {
            self.i += 2;
            while in_word(self.see(0)) {
                self.i += 1;
            }
        }
        let text: String =
            self.text[from..self.i].iter().filter(|&&c| c != b'_').map(|&c| c as char).collect();
        let sign = if float {
            text.parse().ok().map(Sign::Float)
        } else {
            let digits = if base == 10 { &text } else { &text[2..] };
            u64::from_str_radix(digits, base).ok().map(|value| match value as i64 {
                value @ 0.. => Sign::Number(value),
                value => Sign::Huge(value),
            })
        };
        let Some(sign) = sign else { refuse!(self.at(), "the number {text}") };
        self.add(sign, from);
    }

    fn digits(&mut self) {
        while self.see(0).is_ascii_digit() || self.see(0) == b'_' {
            self.i += 1;
        }
    }

    fn escape(&mut self) -> u8 {
        self.i += 1;
        match self.next() {
            b'n' => b'\n',
            b'r' => b'\r',
            b't' => b'\t',
            b'x' => {
                let digit = |c: u8| (c as char).to_digit(16);
                let (Some(high), Some(low)) = (digit(self.see(0)), digit(self.see(1))) else {
                    refuse!(self.at(), "`\\x` without two digits")
                };
                self.i += 2;
                (high * 16 + low) as u8
            }
            c @ (b'"' | b'\'' | b'\\' | b'{' | b'}') => c,
            c => refuse!(self.at(), "the escape {}", c as char),
        }
    }

    fn quote(&mut self) {
        self.add(Sign::Quote, self.i);
        self.i += 1;
        let mut piece = Vec::new();
        loop {
            let from = self.i;
            match self.see(0) {
                b'"' => break,
                b'\\' => piece.push(self.escape()),
                b'{' => {
                    self.add(Sign::Piece(std::mem::take(&mut piece).leak()), from);
                    self.inside();
                }
                b'\n' | 0 => refuse!(self.at(), "a string that does not end"),
                c => {
                    piece.push(c);
                    self.i += 1;
                }
            }
        }
        self.add(Sign::Piece(piece.leak()), self.i);
        self.add(Sign::Unquote, self.i);
        self.i += 1;
    }

    /// The block between two pieces of a string.
    fn inside(&mut self) {
        let mut depth = 0;
        loop {
            let count = self.tokens.len();
            self.token();
            if self.tokens.len() == count {
                continue;
            }
            match self.tokens.last().map(|last| last.sign) {
                Some(Sign::Mark("{")) => depth += 1,
                Some(Sign::Mark("}")) => depth -= 1,
                _ => {}
            }
            if depth == 0 {
                return;
            }
        }
    }
}
