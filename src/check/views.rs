//! `View(X)` is the words of a `str` or a list that it does not own: docs/language/views.md. It
//! stands where a `&X` is wanted, and a value or a `&X` stands where it is wanted.

use crate::typed::X;
use crate::types::{STR, Ty, Type};
use crate::world::World;

impl World {
    /// What a view is a piece of.
    pub fn viewed(&self, of: Ty) -> Option<Ty> {
        match self.types.see(of) {
            Type::Named(decl, all) if decl == self.program.built.view => Some(all[0]),
            _ => None,
        }
    }

    /// Whether a view stands anywhere in the type.
    pub fn has_view(&self, of: Ty) -> bool {
        match self.types.see(of) {
            Type::Named(decl, all) => {
                decl == self.program.built.view || all.iter().any(|&one| self.has_view(one))
            }
            Type::Tuple(all) => all.iter().any(|&(_, one)| self.has_view(one)),
            Type::Ref(_, one) => self.has_view(one),
            _ => false,
        }
    }

    /// The type behind references.
    fn behind(&self, mut of: Ty) -> Ty {
        while let Type::Ref(_, to) = self.types.see(of) {
            of = to;
        }
        of
    }

    /// Whether `want` is a reference to what this view is a piece of.
    pub fn lends_words(&self, have: Ty, want: Ty) -> bool {
        let Type::Ref(false, to) = self.types.see(want) else { return false };
        self.viewed(to).is_none() && self.viewed(self.behind(have)).is_some()
    }

    /// A value as the wanted type, where the two differ by a view only. Nothing is copied: the
    /// bytes of a string never change, and a list cannot change while a view of it is there.
    pub fn viewing(&mut self, x: X, want: Ty) -> Result<X, X> {
        if let Some(piece) = self.viewed(want) {
            let y = self.follow(x.clone());
            return if self.types.unite(y.ty, piece) { Ok(X { ty: want, ..y }) } else { Err(x) };
        }
        match self.types.see(want) {
            Type::Ref(false, to) => self.viewing_behind(x, to, want),
            // Only a `str` is copied without being asked for.
            Type::Str if self.viewed(self.behind(x.ty)).is_some_and(|of| self.is_str(of)) => {
                let y = self.follow(x);
                Ok(X { ty: STR, ..y })
            }
            Type::Function(taken, gives) if self.reads_views(x.ty, taken, gives) => {
                Ok(X { ty: want, ..x })
            }
            _ => Err(x),
        }
    }

    /// The same for `want`, a reference to `to`.
    fn viewing_behind(&mut self, x: X, to: Ty, want: Ty) -> Result<X, X> {
        // A `&str` where a `&View(str)` is wanted: its words are the view.
        if let Some(piece) = self.viewed(to) {
            let have = self.behind(x.ty);
            if self.viewed(have).is_some() || !self.types.unite(have, piece) {
                return Err(x);
            }
            let x = if self.is_reference(x.ty) { x } else { self.address(x, false) };
            return Ok(X { ty: want, ..x });
        }
        let Some(piece) = self.viewed(self.behind(x.ty)) else { return Err(x) };
        if !self.types.unite(piece, to) {
            return Err(x);
        }
        let y = self.follow(x);
        let y = self.address(y, false);
        Ok(X { ty: want, ..y })
    }

    /// A function that reads a `&X` reads a `&View(X)` as well, so it stands where one is wanted
    /// that is given views.
    fn reads_views(&mut self, have: Ty, taken: &[Ty], gives: Ty) -> bool {
        let Type::Function(given, back) = self.types.see(have) else { return false };
        given.len() == taken.len()
            && given.iter().zip(taken).all(|(&own, &one)| self.reads_view(own, one))
            && self.types.unite(back, gives)
    }

    fn reads_view(&mut self, own: Ty, one: Ty) -> bool {
        if let (Type::Ref(false, to), Type::Ref(false, other)) =
            (self.types.see(own), self.types.see(one))
            && let Some(piece) = self.viewed(other)
            && self.viewed(to).is_none()
        {
            return self.types.unite(to, piece);
        }
        self.types.unite(own, one)
    }
}
