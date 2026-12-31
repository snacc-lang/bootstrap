//! What a file says. Trees are never freed, so everybody can point into them.

use super::name::Name;
use super::source::At;

pub type E = &'static Node;

#[derive(Debug)]
pub struct Node {
    pub kind: Kind,
    pub at: At,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Op {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    AddWraps,
    SubWraps,
    MulWraps,
    Less,
    More,
    AtMost,
    AtLeast,
    Same,
    Differs,
}

impl Op {
    pub fn compares(self) -> bool {
        use Op::*;
        matches!(self, Less | More | AtMost | AtLeast | Same | Differs)
    }

    /// Whether the result is cut to its type instead of checked.
    pub fn wraps(self) -> bool {
        matches!(self, Op::AddWraps | Op::SubWraps | Op::MulWraps)
    }
}

/// How `self` comes in: as it is, by `&self` or by `&mut self`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Receiver {
    Takes,
    Reads,
    Changes,
}

/// One value in brackets, perhaps with a name.
#[derive(Debug, Clone)]
pub struct Item {
    pub name: Option<Name>,
    pub value: E,
    pub attributes: Vec<E>,
    /// The value of a field or a parameter that is left out.
    pub preset: Option<E>,
}

#[derive(Debug)]
pub struct Parameter {
    pub name: Name,
    pub of: ParameterType,
    pub preset: Option<E>,
}

#[derive(Debug, Clone, Copy)]
pub enum ParameterType {
    Own(Receiver),
    Is(E),
    /// A function value leaves the type to whoever wants the function.
    Unsaid,
}

/// `of` is a type for the arms of `T is { ... }` and a pattern for those of a value.
#[derive(Debug)]
pub struct Choice {
    pub of: E,
    pub cond: Option<E>,
    pub value: E,
}

#[derive(Debug)]
pub struct Function {
    pub parameters: Vec<Parameter>,
    pub gives: Option<E>,
    pub body: E,
    pub at: At,
}

#[derive(Debug)]
pub struct Variant {
    pub name: Name,
    pub items: Vec<Item>,
    pub attributes: Vec<E>,
}

#[derive(Debug)]
pub enum Kind {
    // Values.
    Number(i64),
    /// A number that only a `u64` holds, as the `i64` with the same bits.
    Huge(i64),
    Float(f64),
    Character(u8),
    Text(&'static [u8]),
    /// A string with values in it.
    Quote(Vec<E>),
    Name(Name),
    Capital(Name),
    Blank,
    /// `..`, all other parts.
    Others,
    /// What stands in front of a dot that begins a value: the type that is wanted.
    Inferred,
    Block(Vec<E>),
    Tuple(Vec<Item>),
    Items(Vec<E>),
    Function(Function),
    Field(E, Name),
    /// `value.@field`
    Picked(E, E),
    Index(E, E),
    Call(E, Vec<Item>),
    Try(E),
    Neg(E),
    Not(E),
    Early(E),
    Borrow(bool, E),
    Operator(Op, E, E),
    Range(E, E, bool),
    And(E, E),
    Or(E, E),
    Parens(E),
    Fits(E, E),
    /// `T is Type`
    FitsType(E, E),
    Match(E, Vec<Choice>),
    MatchType(E, Vec<Choice>),
    Return(Option<E>),
    Break,
    Continue,
    // Lines.
    Variable(Name, Option<E>, E),
    Define {
        left: E,
        of: Option<E>,
        value: E,
        otherwise: Option<E>,
    },
    Change(E, E),
    If(E, E, Option<E>),
    Loop(Option<E>, E),
    Each(E, E, E),
    Arm(E, E),
    // Patterns, besides `Blank`, `Others`, `Tuple`, `Range` and `Text`.
    Bind(Name),
    Literal(E),
    Shape {
        path: Vec<Name>,
        items: Vec<Item>,
    },
    Ways(Vec<E>),
    // Types.
    NamedType(Vec<Name>, Vec<Item>),
    TupleType(Vec<Item>),
    Arrow(Vec<E>, E),
    ReferenceType(bool, E),
    AnyType(E),
    SelfType(Receiver),
    Enum(Vec<Variant>),
}

/// `T: Bound + Other = Default`, or `n: int = Default` for a value.
#[derive(Debug)]
pub struct TypeParameter {
    pub name: Name,
    pub bounds: Vec<E>,
    /// The type of a parameter that is a value.
    pub value: Option<E>,
    pub preset: Option<E>,
}

#[derive(Debug)]
pub struct Member {
    pub name: Name,
    pub of: Vec<TypeParameter>,
    pub attributes: Vec<E>,
    pub kind: Declared,
    pub at: At,
}

impl Member {
    pub fn is_function(&self) -> bool {
        matches!(&self.kind, Declared::Value { value, .. } if matches!(value.kind, Kind::Function(_)))
    }
}

#[derive(Debug)]
pub enum Declared {
    Value {
        of: Option<E>,
        value: E,
    },
    Type {
        of: E,
        members: Vec<&'static Member>,
    },
    /// The functions that a type has to have, with their types.
    Interface(Vec<(Name, E)>),
    /// More functions for a type that is defined elsewhere.
    Adds {
        path: Vec<Name>,
        members: Vec<&'static Member>,
    },
    Use {
        path: Vec<Name>,
    },
}

/// The name of a minus in front of one value, beside that of two.
pub const NEGATIVE: &str = "-x";
