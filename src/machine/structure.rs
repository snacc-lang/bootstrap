//! What follows the structure of a type: copies, comparisons and hashes.

use crate::layout::Form;
use crate::syntax::name::Name;
use crate::types::Ty;
use crate::world::World;

/// Joins two hashes. Where a map has its keys shows nowhere, so this can be any function.
fn mix(a: i64, b: i64) -> i64 {
    let all = (a ^ b).wrapping_mul(0x9E3779B97F4A7C1);
    all ^ (all as u64 >> 32) as i64
}

impl World {
    /// The `==` that a type has of its own.
    pub fn own_equal(&mut self, of: Ty) -> Option<u32> {
        let of = self.types.bare(of);
        if let Some(known) = self.machine.equals.get(&of) {
            return *known;
        }
        let found = self.own(of, "==");
        self.machine.equals.insert(of, found);
        found
    }

    fn own_hash(&mut self, of: Ty) -> Option<u32> {
        if let Some(known) = self.machine.hashes.get(&of) {
            return *known;
        }
        let found = self.own(of, "hash");
        self.machine.hashes.insert(of, found);
        found
    }

    fn own(&mut self, of: Ty, name: &str) -> Option<u32> {
        let callee = self.member(of, Name::new(name))?;
        Some(self.function(&callee))
    }

    /// Whether values of a type are the same when their bytes are.
    fn is_flat(&mut self, of: Ty) -> bool {
        let layout = self.layout(of);
        self.own_equal(of).is_none()
            && match layout.form {
                Form::Scalar => layout.scalar.is_some_and(|of| !of.is_float()),
                Form::Cases { .. } => layout.scalar.is_some(),
                _ => false,
            }
    }

    pub fn equal(&mut self, of: Ty, a: usize, b: usize) -> bool {
        if let Some(own) = self.own_equal(of) {
            return self.invoke(own, &[a as i64, b as i64], 1) as u8 != 0;
        }
        let layout = self.layout(of);
        let word = |world: &World, at: usize| world.machine.word(at) as usize;
        match &layout.form {
            Form::Text => self.machine.bytes(a, 1) == self.machine.bytes(b, 1),
            Form::List(item) => {
                let count = word(self, a + 8);
                if count != word(self, b + 8) {
                    return false;
                }
                let (a, b) = (word(self, a), word(self, b));
                self.equal_items(*item, a, b, count)
            }
            Form::Array(item, count) => self.equal_items(*item, a, b, *count),
            Form::Ref(to) | Form::Rc(to) => {
                let (a, b) = (word(self, a), word(self, b));
                self.equal(*to, a, b)
            }
            Form::Cases { tag, cases } if layout.scalar.is_none() => {
                let number = if *tag == 0 { 0 } else { self.machine.read(a, *tag) as usize };
                if *tag > 0 && self.machine.read(b, *tag) as usize != number {
                    return false;
                }
                let parts = cases.get(number).map_or(&[][..], |parts| parts);
                parts.iter().all(|&(ty, at)| self.equal(ty, a + at as usize, b + at as usize))
            }
            _ => {
                let Some(scalar) = layout.scalar else {
                    self.machine.stop(&format!("{} with `==`", self.show(of)))
                };
                let size = layout.size;
                let (a, b) = (self.machine.read(a, size), self.machine.read(b, size));
                if scalar.is_float() { scalar.real(a) == scalar.real(b) } else { a == b }
            }
        }
    }

    fn equal_items(&mut self, item: Ty, a: usize, b: usize, count: usize) -> bool {
        let stride = self.layout(item).size.max(1) as usize;
        if self.is_flat(item) {
            let size = count * stride;
            return self.machine.memory[a..a + size] == self.machine.memory[b..b + size];
        }
        (0..count).all(|i| self.equal(item, a + i * stride, b + i * stride))
    }

    pub fn hash(&mut self, of: Ty, at: usize) -> i64 {
        if let Some(own) = self.own_hash(of) {
            return self.invoke(own, &[at as i64], 8);
        }
        let layout = self.layout(of);
        let word = |world: &World, at: usize| world.machine.word(at) as usize;
        match &layout.form {
            Form::Text => {
                let bytes = self.machine.bytes(at, 1);
                let mut chunks = bytes.chunks_exact(8);
                let mut out = bytes.len() as i64;
                for chunk in &mut chunks {
                    out = mix(out, i64::from_le_bytes(chunk.try_into().expect("8 bytes")));
                }
                chunks.remainder().iter().fold(out, |out, &one| mix(out, one as i64))
            }
            Form::List(item) => {
                let count = word(self, at + 8);
                self.hash_items(*item, word(self, at), count)
            }
            Form::Array(item, count) => self.hash_items(*item, at, *count),
            Form::Ref(to) | Form::Rc(to) => self.hash(*to, word(self, at)),
            Form::Cases { tag, cases } if layout.scalar.is_none() => {
                let number = if *tag == 0 { 0 } else { self.machine.read(at, *tag) as usize };
                let mut out = number as i64;
                for &(ty, by) in cases.get(number).map_or(&[][..], |parts| parts) {
                    out = mix(out, self.hash(ty, at + by as usize));
                }
                out
            }
            _ if layout.scalar.is_some() => mix(0, self.machine.read(at, layout.size)),
            _ => self.machine.stop(&format!("the hash of {}", self.show(of))),
        }
    }

    fn hash_items(&mut self, item: Ty, at: usize, count: usize) -> i64 {
        let stride = self.layout(item).size.max(1) as usize;
        (0..count).fold(count as i64, |out, i| mix(out, self.hash(item, at + i * stride)))
    }

    /// Copies a value with all that it owns. `to` can be a slot, where a number fills a word.
    pub fn copy(&mut self, of: Ty, from: usize, to: usize) {
        let layout = self.layout(of);
        let size = layout.size as usize;
        self.machine.copy(from, to, size);
        if !self.moves(of) {
            return;
        }
        match &layout.form {
            Form::List(item) => {
                let count = self.machine.word(from + 8) as usize;
                self.machine.put(to + 16, count as i64);
                if count == 0 {
                    return self.machine.put(to, 0);
                }
                let stride = self.layout(*item).size.max(1) as usize;
                let at = self.machine.allocate(count * stride);
                let items = self.machine.word(from) as usize;
                self.machine.put(to, at as i64);
                self.copy_items(*item, items, at, count, stride);
            }
            Form::Array(item, count) => {
                let stride = self.layout(*item).size as usize;
                self.copy_items(*item, from, to, *count, stride);
            }
            Form::Any => {
                let inner = Ty(self.machine.word(from + 8) as u32);
                let size = self.layout(inner).size as usize;
                let at = self.machine.allocate(size);
                let value = self.machine.word(from) as usize;
                self.machine.put(to, at as i64);
                self.copy(inner, value, at);
            }
            Form::Cases { tag, cases } => {
                let number = if *tag == 0 { 0 } else { self.machine.read(from, *tag) as usize };
                for &(ty, by) in cases.get(number).map_or(&[][..], |parts| parts) {
                    self.copy(ty, from + by as usize, to + by as usize);
                }
            }
            // An `Rc` has one owner more, which nobody counts here.
            _ => {}
        }
    }

    fn copy_items(&mut self, item: Ty, from: usize, to: usize, count: usize, stride: usize) {
        if !self.moves(item) {
            return self.machine.copy(from, to, count * stride);
        }
        for i in 0..count {
            self.copy(item, from + i * stride, to + i * stride);
        }
    }
}
