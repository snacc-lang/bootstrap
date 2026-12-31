//! Calls. The arguments are worked out right where the callee finds them.

use super::Lower;
use super::places::Place;
use crate::machine::step::{Slot, Step};
use crate::typed::{K, X};
use crate::types::{Ty, Type};

impl Lower<'_> {
    /// Calls, and says where the frame of the callee was. What it gives is in there.
    pub fn call(&mut self, x: &X) -> Slot {
        match &x.kind {
            K::Call(callee, arguments) => {
                let function = self.world.function(callee);
                let count = arguments.len();
                let (window, _) = self.pass(arguments, count, x.ty);
                self.emit(Step::Call { window, function });
                window
            }
            K::CallValue(of, arguments) => {
                let value = self.room(16);
                self.eval(of, value);
                let (window, _) = self.pass(arguments, arguments.len(), x.ty);
                self.emit(Step::CallValue { window, value });
                window
            }
            K::CallAny(of, name, arguments) => {
                let at = self.slot(of);
                let (window, own) = self.pass(arguments, arguments.len() + 1, x.ty);
                let to = own.expect("the value itself");
                self.emit(Step::LoadWord { to, at, plus: 0 });
                let mut kinds: Vec<(usize, Ty)> =
                    arguments.iter().map(|(i, x)| (*i, self.world.types.bare(x.ty))).collect();
                kinds.sort_by_key(|(i, _)| *i);
                let kinds = kinds.into_iter().map(|(_, ty)| ty).collect();
                let gives = self.world.types.bare(x.ty);
                let site = self.world.machine.site(*name, kinds, gives);
                self.emit(Step::CallAny { window, at, site });
                window
            }
            _ => unreachable!("the caller saw that it is a call"),
        }
    }

    /// Puts the arguments into a new window, and says where the first of them stands. One that is
    /// not given is an address, which comes later.
    fn pass(&mut self, arguments: &[(usize, X)], count: usize, gives: Ty) -> (Slot, Option<Slot>) {
        let mut kinds = vec![crate::types::INT; count];
        for (i, x) in arguments {
            kinds[*i] = x.ty;
        }
        let layout = self.world.window(&kinds, gives);
        let window = self.room(layout.end);
        for named in [false, true] {
            for (i, x) in arguments.iter().filter(|(_, x)| x.is_named() == named) {
                self.put(x, Place::Slot(window + layout.arguments[*i]));
            }
        }
        (window, layout.arguments.first().map(|first| window + first))
    }
}

impl crate::world::World {
    /// The type behind a reference.
    pub fn pointed(&self, of: Ty) -> Ty {
        match self.types.see(of) {
            Type::Ref(_, to) => to,
            _ => of,
        }
    }
}
