//! The pieces that a program asks for. No `drop` runs here, so what nothing points at any more is
//! found by looking: every word that could be an address keeps the piece that it points into. That
//! can keep too much and never too little, since all addresses of a program are words in memory.

use std::collections::BTreeMap;

use crate::machine::bits::Bits;

/// All pieces begin at a multiple of this and are multiples of it.
const GRAIN: usize = 16;
/// So much is asked for at least between two looks.
const PATIENCE: usize = 1 << 30;

pub struct Heap {
    base: usize,
    /// The first byte behind all pieces, and how far that ever was.
    end: usize,
    high: usize,
    room: usize,
    /// Where each piece and each gap begins, so that each ends where the next one begins.
    starts: Bits,
    /// The gaps by their length in grains, with where they begin.
    gaps: BTreeMap<usize, Vec<usize>>,
    /// The bytes that were asked for since the last look, and those that it kept.
    since: usize,
    kept: usize,
}

impl Heap {
    /// The memory from `base` up to `room`, which has to hold 0.
    pub fn new(base: usize, room: usize) -> Heap {
        Heap {
            base,
            end: base,
            high: base,
            room,
            starts: Bits::new((room - base) / GRAIN),
            gaps: BTreeMap::new(),
            since: 0,
            kept: 0,
        }
    }

    fn grain(&self, at: usize) -> usize {
        (at - self.base) / GRAIN
    }

    fn place(&self, grain: usize) -> usize {
        self.base + grain * GRAIN
    }

    /// A new piece that holds 0, or nothing when there is no room.
    pub fn allocate(&mut self, memory: &mut [u8], size: usize) -> Option<usize> {
        let grains = size.max(1).div_ceil(GRAIN);
        let size = grains * GRAIN;
        self.since += size;
        let gap = self.gaps.range_mut(grains..).next().map(|(&length, all)| {
            let start = all.pop().expect("no length stays without a gap");
            (length, start, all.is_empty())
        });
        if let Some((length, start, last)) = gap {
            if last {
                self.gaps.remove(&length);
            }
            if length > grains {
                self.starts.set(start + grains);
                self.gaps.entry(length - grains).or_default().push(start + grains);
            }
            let at = self.place(start);
            memory[at..at + size].fill(0);
            return Some(at);
        }
        let at = self.end;
        if size > self.room - at {
            return None;
        }
        self.starts.set(self.grain(at));
        self.end += size;
        // What was given back at the end holds what it held.
        if at < self.high {
            memory[at..self.high.min(self.end)].fill(0);
        }
        self.high = self.high.max(self.end);
        Some(at)
    }

    /// Whether enough was asked for that a look is worth it.
    pub fn is_due(&self) -> bool {
        self.since > PATIENCE.max(self.kept)
    }

    /// Keeps the pieces that a root points into, and those that these point into.
    pub fn collect(&mut self, memory: &[u8], roots: impl IntoIterator<Item = usize>) {
        let count = self.grain(self.end);
        let mut marks = Bits::new(count.max(1));
        let mut open = Vec::new();
        for root in roots {
            self.mark(root, &mut marks, &mut open);
        }
        while let Some(start) = open.pop() {
            let to = self.starts.at_or_after(start + 1).unwrap_or(count);
            let words = &memory[self.place(start)..self.place(to)];
            for &word in words.as_chunks::<8>().0 {
                self.mark(u64::from_le_bytes(word) as usize, &mut marks, &mut open);
            }
        }
        self.sweep(&marks);
        self.since = 0;
    }

    fn mark(&self, address: usize, marks: &mut Bits, open: &mut Vec<usize>) {
        if address < self.base || address >= self.end {
            return;
        }
        let start = self.starts.at_or_before(self.grain(address)).expect("the first piece");
        if !marks.has(start) {
            marks.set(start);
            open.push(start);
        }
    }

    /// Makes one gap of what lies between the pieces that are kept.
    fn sweep(&mut self, marks: &Bits) {
        let count = self.grain(self.end);
        self.gaps.clear();
        self.kept = 0;
        let mut gap: Option<usize> = None;
        let mut next = self.starts.at_or_after(0).filter(|&start| start < count);
        while let Some(start) = next {
            next = self.starts.at_or_after(start + 1).filter(|&start| start < count);
            if !marks.has(start) {
                match gap {
                    Some(_) => self.starts.clear(start),
                    None => gap = Some(start),
                }
                continue;
            }
            self.kept += (next.unwrap_or(count) - start) * GRAIN;
            if let Some(from) = gap.take() {
                self.gaps.entry(start - from).or_default().push(from);
            }
        }
        if let Some(from) = gap {
            self.starts.clear(from);
            self.end = self.place(from);
        }
    }
}

#[cfg(test)]
mod tests;
