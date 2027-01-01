//! How values stand in memory. The library asks for sizes and relies on two things only: a number
//! never crosses a word, and a record is whole words. So this need not be what the compiler does.

use std::rc::Rc;

use crate::types::{Ty, Type};
use crate::world::World;

/// A number that stands in one slot of a frame.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Scalar {
    I8,
    I16,
    I32,
    I64,
    U8,
    U16,
    U32,
    U64,
    F32,
    F64,
}

pub enum Form {
    Scalar,
    Text,
    List(Ty),
    Array(Ty, usize),
    /// An address, and the type of what stands there.
    Any,
    /// A function, and the frame that it was made in.
    Function,
    Rc(Ty),
    Ref(Ty),
    /// Each variant with its parts and where they stand. `tag` bytes in front say which it is.
    Cases {
        tag: u32,
        cases: Vec<Vec<(Ty, u32)>>,
    },
}

pub struct Layout {
    pub size: u32,
    align: u32,
    /// What the value is when it is one number: also a reference, and a variant without parts.
    pub scalar: Option<Scalar>,
    pub form: Form,
}

impl Scalar {
    pub fn size(self) -> u32 {
        match self {
            Scalar::I8 | Scalar::U8 => 1,
            Scalar::I16 | Scalar::U16 => 2,
            Scalar::I32 | Scalar::U32 | Scalar::F32 => 4,
            Scalar::I64 | Scalar::U64 | Scalar::F64 => 8,
        }
    }

    pub fn is_float(self) -> bool {
        matches!(self, Scalar::F32 | Scalar::F64)
    }

    pub fn is_signed(self) -> bool {
        matches!(self, Scalar::I8 | Scalar::I16 | Scalar::I32 | Scalar::I64)
    }

    /// The low bits of a word as a number of this type, as it stands in a slot.
    pub fn cut(self, value: i64) -> i64 {
        match self {
            Scalar::I8 => value as i8 as i64,
            Scalar::I16 => value as i16 as i64,
            Scalar::I32 => value as i32 as i64,
            Scalar::U8 => value as u8 as i64,
            Scalar::U16 => value as u16 as i64,
            Scalar::U32 | Scalar::F32 => value as u32 as i64,
            Scalar::I64 | Scalar::U64 | Scalar::F64 => value,
        }
    }

    /// The number in a slot as one that is wide enough for all types.
    pub fn wide(self, value: i64) -> i128 {
        if self == Scalar::U64 { value as u64 as i128 } else { value as i128 }
    }

    /// Whether the number is one of this type.
    pub fn has(self, value: i128) -> bool {
        self.wide(self.cut(value as i64)) == value
    }

    /// The float in a slot.
    pub fn real(self, value: i64) -> f64 {
        if self == Scalar::F32 {
            f32::from_bits(value as u32) as f64
        } else {
            f64::from_bits(value as u64)
        }
    }

    /// A float for a slot.
    pub fn float(self, value: f64) -> i64 {
        if self == Scalar::F32 { (value as f32).to_bits() as i64 } else { value.to_bits() as i64 }
    }
}

impl World {
    pub fn layout(&mut self, of: Ty) -> Rc<Layout> {
        if let Some(Some(known)) = self.layouts.get(of.0 as usize) {
            return known.clone();
        }
        let asked = of;
        let of = self.types.bare(of);
        if of != asked {
            // One with variables in it can still become another type.
            return self.layout(of);
        }
        let word = |form| (8, Some(Scalar::I64), form);
        let (size, scalar, form) = match self.types.see(of) {
            Type::Int(int) => {
                let scalar = match (int.bits, int.signed) {
                    (8, true) => Scalar::I8,
                    (16, true) => Scalar::I16,
                    (32, true) => Scalar::I32,
                    (_, true) => Scalar::I64,
                    (8, false) => Scalar::U8,
                    (16, false) => Scalar::U16,
                    (32, false) => Scalar::U32,
                    (_, false) => Scalar::U64,
                };
                (scalar.size(), Some(scalar), Form::Scalar)
            }
            Type::Float(32) => (4, Some(Scalar::F32), Form::Scalar),
            Type::Float(_) => (8, Some(Scalar::F64), Form::Scalar),
            Type::Str => (16, None, Form::Text),
            Type::Any(..) => (16, None, Form::Any),
            Type::Function(..) => (16, None, Form::Function),
            Type::Ref(_, to) => word(Form::Ref(to)),
            Type::Named(decl, all) if decl == self.program.built.list => {
                (24, None, Form::List(all[0]))
            }
            Type::Named(decl, all) if decl == self.program.built.rc => word(Form::Rc(all[0])),
            // A view has the words of what it is a piece of.
            Type::Named(decl, all) if decl == self.program.built.view => {
                return self.layout(all[0]);
            }
            Type::Named(decl, all) if decl == self.program.built.array => {
                let Type::Value(count) = self.types.see(all[1]) else { panic!("an open array") };
                let size = self.layout(all[0]).size * count as u32;
                (size, None, Form::Array(all[0], count as usize))
            }
            Type::Named(..) | Type::Tuple(_) => self.lay(of),
            // Nothing ever stands there.
            Type::Never | Type::Var(_) => (0, None, Form::Cases { tag: 0, cases: Vec::new() }),
            Type::Value(_) | Type::Param(..) => panic!("no type of a value"),
        };
        let align = match (&form, scalar) {
            (_, Some(of)) => of.size(),
            (Form::Array(item, _), _) => self.layout(*item).align,
            _ => 8,
        };
        let out = Rc::new(Layout { size, align, scalar, form });
        if self.layouts.len() <= of.0 as usize {
            self.layouts.resize(of.0 as usize + 1, None);
        }
        self.layouts[of.0 as usize] = Some(out.clone());
        out
    }

    fn lay(&mut self, of: Ty) -> (u32, Option<Scalar>, Form) {
        let all = self.cases(of);
        let tag = match all.len() {
            0 | 1 => 0,
            2..=256 => 1,
            _ => 2,
        };
        let mut cases = Vec::new();
        let mut size: u32 = tag;
        for case in all.iter() {
            let kinds: Vec<Ty> = case.fields.iter().map(|field| self.types.bare(field.1)).collect();
            let mut parts: Vec<(Ty, u32)> = kinds.iter().map(|&ty| (ty, 0)).collect();
            // The small ones first, where they share a word with the number of the variant.
            let mut order: Vec<usize> = (0..parts.len()).collect();
            order.sort_by_key(|&i| self.layout(kinds[i]).align);
            let mut at: u32 = tag;
            for i in order {
                let layout = self.layout(kinds[i]);
                at = at.next_multiple_of(layout.align);
                parts[i].1 = at;
                at += layout.size;
            }
            size = size.max(at);
            cases.push(parts);
        }
        let scalar = match (size == tag, tag) {
            (true, 1) => Some(Scalar::U8),
            (true, 2) => Some(Scalar::U16),
            _ => None,
        };
        if scalar.is_none() {
            size = size.next_multiple_of(8);
        }
        (size, scalar, Form::Cases { tag, cases })
    }
}
