//! A set of small numbers that finds the neighbour of one fast, also across long gaps.

/// One bit for each number, and one bit above for each word that is not 0.
pub struct Bits {
    words: Vec<u64>,
    some: Vec<u64>,
}

/// The bits of a word from `at` on.
fn from(word: u64, at: usize) -> u64 {
    word & (!0 << at)
}

/// The bits of a word up to and with `at`.
fn through(word: u64, at: usize) -> u64 {
    word & (!0 >> (63 - at))
}

impl Bits {
    pub fn new(count: usize) -> Bits {
        let words = count.div_ceil(64);
        Bits { words: vec![0; words], some: vec![0; words.div_ceil(64)] }
    }

    pub fn has(&self, i: usize) -> bool {
        self.words[i / 64] & (1 << (i % 64)) != 0
    }

    pub fn set(&mut self, i: usize) {
        self.words[i / 64] |= 1 << (i % 64);
        self.some[i / 4096] |= 1 << (i / 64 % 64);
    }

    pub fn clear(&mut self, i: usize) {
        self.words[i / 64] &= !(1 << (i % 64));
        if self.words[i / 64] == 0 {
            self.some[i / 4096] &= !(1 << (i / 64 % 64));
        }
    }

    /// The largest number of the set that is not above `i`.
    pub fn at_or_before(&self, i: usize) -> Option<usize> {
        let mut word = i / 64;
        let mut found = through(self.words[word], i % 64);
        if found == 0 {
            let mut high = word / 64;
            let mut some = through(self.some[high], word % 64) & !(1 << (word % 64));
            while some == 0 {
                high = high.checked_sub(1)?;
                some = self.some[high];
            }
            word = high * 64 + 63 - some.leading_zeros() as usize;
            found = self.words[word];
        }
        Some(word * 64 + 63 - found.leading_zeros() as usize)
    }

    /// The smallest number of the set that is not below `i`.
    pub fn at_or_after(&self, i: usize) -> Option<usize> {
        let mut word = i / 64;
        let mut found = from(*self.words.get(word)?, i % 64);
        if found == 0 {
            let mut high = word / 64;
            let mut some = from(self.some[high], word % 64) & !(1 << (word % 64));
            while some == 0 {
                high += 1;
                some = *self.some.get(high)?;
            }
            word = high * 64 + some.trailing_zeros() as usize;
            found = self.words[word];
        }
        Some(word * 64 + found.trailing_zeros() as usize)
    }
}

#[cfg(test)]
mod tests {
    use super::Bits;

    #[test]
    fn neighbours_are_found_across_gaps() {
        let mut bits = Bits::new(100_000);
        for i in [3, 64, 70_000] {
            bits.set(i);
        }
        assert_eq!(bits.at_or_before(2), None);
        assert_eq!(bits.at_or_before(63), Some(3));
        assert_eq!(bits.at_or_before(69_999), Some(64));
        assert_eq!(bits.at_or_before(99_999), Some(70_000));
        assert_eq!(bits.at_or_after(65), Some(70_000));
        assert_eq!(bits.at_or_after(70_001), None);
        bits.clear(64);
        assert_eq!(bits.at_or_before(69_999), Some(3));
        assert_eq!(bits.at_or_after(4), Some(70_000));
    }
}
