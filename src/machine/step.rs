//! What a body is made of when it runs. Each step works on slots: places in the frame of the body,
//! counted in bytes from its start. A number fills 8 bytes there, whatever its type.

use crate::layout::Scalar;
use crate::syntax::tree::Op;
use crate::types::Ty;

pub type Slot = u32;

#[derive(Clone, Copy, Debug)]
pub enum Step {
    // Numbers.
    Number {
        to: Slot,
        value: i32,
    },
    Wide {
        to: Slot,
        low: u32,
        high: u32,
    },
    Move {
        to: Slot,
        from: Slot,
    },
    Add {
        to: Slot,
        a: Slot,
        b: Slot,
    },
    AddNumber {
        to: Slot,
        a: Slot,
        value: i32,
    },
    Sub {
        to: Slot,
        a: Slot,
        b: Slot,
    },
    Mul {
        to: Slot,
        a: Slot,
        b: Slot,
    },
    AddWraps {
        to: Slot,
        a: Slot,
        b: Slot,
    },
    SubWraps {
        to: Slot,
        a: Slot,
        b: Slot,
    },
    /// Any operator on numbers of any type.
    Arith {
        op: Op,
        of: Scalar,
        to: Slot,
        a: Slot,
        b: Slot,
    },
    Negate {
        of: Scalar,
        to: Slot,
        a: Slot,
    },
    And {
        to: Slot,
        a: Slot,
        b: Slot,
    },
    Or {
        to: Slot,
        a: Slot,
        b: Slot,
    },
    Xor {
        to: Slot,
        a: Slot,
        b: Slot,
    },
    Shl {
        bits: u8,
        to: Slot,
        a: Slot,
        b: Slot,
    },
    Shr {
        bits: u8,
        to: Slot,
        a: Slot,
        b: Slot,
    },
    /// Keeps the low bits that a type has.
    Cut {
        of: Scalar,
        to: Slot,
        from: Slot,
    },
    Convert {
        from: Scalar,
        into: Scalar,
        checked: bool,
        to: Slot,
        a: Slot,
    },
    Fits {
        from: Scalar,
        into: Scalar,
        to: Slot,
        a: Slot,
    },
    Count {
        how: Counted,
        to: Slot,
        a: Slot,
        b: Slot,
    },
    // Memory. `at` is a slot that holds an address.
    Copy {
        to: Slot,
        from: Slot,
        size: u32,
    },
    /// Reads a number that is packed in the frame, or puts it there.
    Unpack {
        of: Scalar,
        to: Slot,
        from: Slot,
    },
    Pack {
        of: Scalar,
        to: Slot,
        from: Slot,
    },
    LoadWord {
        to: Slot,
        at: Slot,
        plus: u32,
    },
    LoadByte {
        to: Slot,
        at: Slot,
        plus: u32,
    },
    Load {
        of: Scalar,
        to: Slot,
        at: Slot,
        plus: u32,
    },
    LoadMany {
        to: Slot,
        at: Slot,
        plus: u32,
        size: u32,
    },
    StoreWord {
        at: Slot,
        plus: u32,
        from: Slot,
    },
    StoreByte {
        at: Slot,
        plus: u32,
        from: Slot,
    },
    Store {
        of: Scalar,
        at: Slot,
        plus: u32,
        from: Slot,
    },
    StoreMany {
        at: Slot,
        plus: u32,
        from: Slot,
        size: u32,
    },
    Here {
        to: Slot,
        plus: u32,
    },
    /// The address of an item of the list or string in a slot, or at an address.
    Item {
        to: Slot,
        list: Slot,
        index: Slot,
        stride: u32,
    },
    ItemAt {
        to: Slot,
        at: Slot,
        index: Slot,
        stride: u32,
        plus: u16,
    },
    /// The address of an item of an array, whose own is in `at`.
    Within {
        to: Slot,
        at: Slot,
        index: Slot,
        stride: u16,
        count: u32,
    },
    Allocate {
        to: Slot,
        size: u32,
    },
    Reserve {
        to: Slot,
        size: Slot,
    },
    /// A list with room for so many items, which it has already.
    Fresh {
        to: Slot,
        count: u32,
        stride: u32,
    },
    Text {
        to: Slot,
        text: u32,
    },
    Join {
        to: Slot,
        from: Slot,
        count: u32,
    },
    Transfer {
        from: Slot,
        to: Slot,
        size: Slot,
    },
    Exchange {
        at: Slot,
        to: Slot,
        new: Slot,
        old: Slot,
        adds: bool,
    },
    // What needs to know a type.
    DeepCopy {
        to: Slot,
        at: Slot,
        ty: Ty,
    },
    Equal {
        to: Slot,
        a: Slot,
        b: Slot,
        ty: Ty,
    },
    EqualText {
        to: Slot,
        a: Slot,
        b: Slot,
    },
    Hash {
        to: Slot,
        at: Slot,
        ty: Ty,
    },
    Lanes {
        how: u32,
        to: Slot,
        from: Slot,
    },
    /// The address of a constant, which is worked out the first time.
    Global {
        to: Slot,
        id: u32,
    },
    // Ways. `by` counts from the step itself.
    Jump {
        by: i32,
    },
    JumpTrue {
        a: Slot,
        by: i32,
    },
    JumpFalse {
        a: Slot,
        by: i32,
    },
    JumpLess {
        a: Slot,
        b: Slot,
        by: i32,
    },
    JumpAtLeast {
        a: Slot,
        b: Slot,
        by: i32,
    },
    JumpSame {
        a: Slot,
        b: Slot,
        by: i32,
    },
    JumpDiffers {
        a: Slot,
        b: Slot,
        by: i32,
    },
    JumpLessNumber {
        a: Slot,
        value: i32,
        by: i32,
    },
    JumpAtLeastNumber {
        a: Slot,
        value: i32,
        by: i32,
    },
    JumpSameNumber {
        a: Slot,
        value: i32,
        by: i32,
    },
    JumpDiffersNumber {
        a: Slot,
        value: i32,
        by: i32,
    },
    /// Goes to the way that a table has for this number.
    Switch {
        a: Slot,
        table: u32,
    },
    // Calls. The frame of the callee begins at `window` of this one.
    Call {
        window: Slot,
        function: u32,
    },
    CallValue {
        window: Slot,
        value: Slot,
    },
    CallAny {
        window: Slot,
        at: Slot,
        site: u32,
    },
    Return,
    System {
        to: Slot,
        from: Slot,
    },
    /// Says who called whom.
    Trace,
    /// Two ways of a choice that nobody can take.
    Never,
}

#[derive(Clone, Copy, Debug)]
pub enum Counted {
    Leading,
    Trailing,
    High,
    Trunc,
    Sqrt,
}

impl Step {
    /// Sets where a jump goes.
    pub fn aim(&mut self, to: i32) {
        match self {
            Step::Jump { by }
            | Step::JumpTrue { by, .. }
            | Step::JumpFalse { by, .. }
            | Step::JumpLess { by, .. }
            | Step::JumpAtLeast { by, .. }
            | Step::JumpSame { by, .. }
            | Step::JumpDiffers { by, .. }
            | Step::JumpLessNumber { by, .. }
            | Step::JumpAtLeastNumber { by, .. }
            | Step::JumpSameNumber { by, .. }
            | Step::JumpDiffersNumber { by, .. } => *by = to,
            other => unreachable!("{other:?} is no jump"),
        }
    }
}
