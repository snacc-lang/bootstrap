//! A body after it was typed: every name is a place or a function, and what the source leaves out
//! stands here.

use std::rc::Rc;

use crate::program::{Block, FileId};
use crate::syntax::name::Name;
use crate::syntax::source::At;
use crate::syntax::tree::{E, Function, Op, TypeParameter};
use crate::types::Ty;

/// A local name of a body, by its place in `Body::locals`.
pub type LocalId = usize;
/// A value of a file, or one behind an `@`.
pub type GlobalId = usize;

/// A function with what its type parameters stand for, `Self` too.
#[derive(Clone)]
pub struct Callee {
    pub function: &'static Function,
    pub file: FileId,
    /// The type parameters of its own.
    pub of: &'static [TypeParameter],
    /// The block of a type that it stands in.
    pub block: Option<&'static Block>,
    pub params: Vec<(Name, Ty)>,
}

#[derive(Clone)]
pub struct X {
    pub kind: K,
    pub ty: Ty,
    pub at: At,
}

pub type Of = Box<X>;

pub struct Lambda {
    pub parameters: Vec<LocalId>,
    pub body: X,
    pub gives: Ty,
    pub frame: usize,
}

#[derive(Clone)]
pub enum K {
    // Values.
    Nothing,
    /// A number, or the number of a variant without parts. `written` is for a literal, which takes
    /// the type that is wanted.
    Number {
        value: i64,
        written: bool,
    },
    Float(f64),
    Text(&'static [u8]),
    Call(Callee, Vec<(usize, X)>),
    CallValue(Of, Vec<(usize, X)>),
    /// A function of an interface, on a reference to an `any`.
    CallAny(Of, Name, Vec<(usize, X)>),
    Native(Name, Vec<X>),
    /// A record, a tuple or a variant: its number, and its parts in the order they are worked out.
    Make(usize, Vec<(usize, X)>),
    Items(Vec<X>),
    Join(Vec<X>),
    Function(Callee),
    /// The attribute of the type that is wanted, which is known once the whole body is typed.
    Attribute(FileId, &'static [E]),
    Lambda(Rc<Lambda>),
    /// A value behind an `any`.
    Any(Of),
    Rc(Of),
    Copy(Of),
    /// A number as one of another type: `checked` panics when it does not fit.
    Convert {
        of: Of,
        checked: bool,
    },
    Arith(Op, Of, Of),
    Neg(Of),
    Compare(Op, Of, Of),
    /// Whether what two references point at is the same.
    Same(Of, Of),
    Not(Of),
    Or(Of, Of),
    /// Whether the value at a place is one of these variants.
    Is(Of, Vec<usize>),
    /// Whether all of these hold, one after the other. A `Let` in between always does.
    All(Vec<X>),
    Address(Of),
    // Places.
    Local(LocalId),
    Global(GlobalId),
    Deref(Of),
    Part(Of, usize, usize),
    Index(Of, Of),
    /// A value that is put into a local name, to be a place.
    Temp(LocalId, Of),
    // Lines.
    Let(LocalId, Of),
    Set(Of, Of),
    Block(Vec<X>, Of),
    /// The value behind the first condition that holds. Without another one, one of them does.
    Choose(Vec<(X, X)>, Option<Of>),
    /// Runs until a `Break`. `next` is what a `Continue` goes on with.
    Loop {
        body: Of,
        next: Option<Of>,
    },
    /// Bodies one after the other, as rounds of a loop.
    Rounds(Vec<X>),
    Break,
    Continue,
    Return(Option<Of>),
}

impl X {
    pub fn new(kind: K, ty: Ty, at: At) -> X {
        X { kind, ty, at }
    }

    pub fn of(self) -> Of {
        Box::new(self)
    }

    /// Whether this place can be looked at more than once for nothing.
    pub fn is_simple(&self) -> bool {
        match &self.kind {
            K::Local(_) | K::Global(_) => true,
            K::Deref(of) => matches!(of.kind, K::Local(_)),
            K::Part(of, ..) => of.is_simple(),
            _ => false,
        }
    }
}

/// A body with its names.
pub struct Typed {
    pub parameters: Vec<LocalId>,
    pub gives: Ty,
    pub body: X,
    /// The type of each name, and the function around it that it belongs to.
    pub locals: Vec<Local>,
    /// The function around each function value.
    pub around: Vec<usize>,
}

#[derive(Clone)]
pub struct Local {
    pub ty: Ty,
    pub frame: usize,
}
