const WORDS: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BitVectorSlice {
    bits: [u64; WORDS]
}

impl BitVectorSlice {
    pub const CAPACITY: usize = 64 * WORDS;

    pub fn new() -> BitVectorSlice {
        BitVectorSlice { bits: [0; WORDS] }
    }

    pub fn new_all(limit: usize) -> BitVectorSlice {
        let mut result = BitVectorSlice::new();
        result.all(limit);
        result
    }

    pub fn from_vec(indices: Vec<usize>) -> BitVectorSlice {
        let mut result = BitVectorSlice::new();

        for index in indices {
            result.add(index);
        }

        result
    }

    pub fn add(&mut self, index: usize) {
        self.bits[index / 64] |= 1u64 << (index % 64);
    }

    pub fn remove(&mut self, index: usize) {
        self.bits[index / 64] &= !(1u64 << (index % 64));
    }

    pub fn contains(&self, index: usize) -> bool {
        (self.bits[index / 64] & (1u64 << (index % 64))) != 0
    }

    pub fn clear(&mut self) {
        self.bits = [0; WORDS];
    }

    pub fn all(&mut self, limit: usize) {
        assert!(limit <= Self::CAPACITY);
        self.clear();
        self.bits[..limit / 64].fill(!0u64);
        if limit % 64 != 0 {
            self.bits[limit / 64] = (1u64 << (limit % 64)) - 1;
        }
    }

    pub fn not(&mut self, limit: usize) {
        let mut result = Self::new_all(limit);
        result.except_with(self);
        *self = result;
    }

    pub fn count(&self) -> u32 {
        self.bits.iter().map(|bits| bits.count_ones()).sum()
    }

    pub fn iter(&self) -> BitVectorSliceIterator {
        BitVectorSliceIterator { bits: self.bits, word: 0 }
    }

    pub fn union_with(&mut self, other: &BitVectorSlice) {
        for i in 0..WORDS { self.bits[i] |= other.bits[i]; }
    }

    pub fn intersect_with(&mut self, other: &BitVectorSlice) {
        for i in 0..WORDS { self.bits[i] &= other.bits[i]; }
    }

    pub fn except_with(&mut self, other: &BitVectorSlice) {
        for i in 0..WORDS { self.bits[i] &= !other.bits[i]; }
    }
}

pub struct BitVectorSliceIterator {
    bits: [u64; WORDS],
    word: usize
}

impl Iterator for BitVectorSliceIterator {
    type Item = usize;

    fn next(&mut self) -> Option<Self::Item> {
        while self.word < WORDS {
            let bits = &mut self.bits[self.word];
            if *bits != 0 {
                let index = bits.trailing_zeros();
                *bits &= *bits - 1;
                return Some(self.word * 64 + index as usize);
            }
            self.word += 1;
        }
        None
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multiple_words() {
        for limit in [0, 63, 64, 65, 128, 193, BitVectorSlice::CAPACITY] {
            let mut slice = BitVectorSlice::new_all(limit);
            assert_eq!(slice.iter().collect::<Vec<_>>(), (0..limit).collect::<Vec<_>>());
            slice.not(limit);
            assert_eq!(slice.count(), 0);
        }

        let mut slice = BitVectorSlice::from_vec(vec![0, 63, 64, 255]);
        slice.remove(64);
        assert!(slice.contains(255));
        assert_eq!(slice.iter().collect::<Vec<_>>(), vec![0, 63, 255]);
    }

    #[test]
    fn bit_vector_slice_basics() {
        // Slice starts empty
        let mut slice = BitVectorSlice::new();
        assert_eq!(slice.count(), 0);
        assert_eq!(format!("{:?}", slice.iter().collect::<Vec<_>>()), "[]");

        // Verify add, count, iterator
        slice.add(4);
        assert_eq!(slice.count(), 1);
        assert_eq!(format!("{:?}", slice.iter().collect::<Vec<_>>()), "[4]");

        // Add more, verify contains
        slice.add(8);
        slice.add(10);
        assert_eq!(slice.count(), 3);
        assert_eq!(slice.contains(10), true);
        assert_eq!(slice.contains(8), true);
        assert_eq!(slice.contains(2), false);
        assert_eq!(format!("{:?}", slice.iter().collect::<Vec<_>>()), "[4, 8, 10]");

        // Remove, verify does not contain, iterator
        slice.remove(10);
        assert_eq!(slice.count(), 2);
        assert_eq!(slice.contains(10), false);
        assert_eq!(format!("{:?}", slice.iter().collect::<Vec<_>>()), "[4, 8]");
        slice.add(10);

        let slice2 = BitVectorSlice::from_vec(vec![4, 8, 9]);

        // Test AND
        let mut result = slice;
        result.intersect_with(&slice2);
        assert_eq!(format!("{:?}", result.iter().collect::<Vec<_>>()), "[4, 8]");

        // Test OR
        result = slice;
        result.union_with(&slice2);
        assert_eq!(format!("{:?}", result.iter().collect::<Vec<_>>()), "[4, 8, 9, 10]");

        // Test AND NOT
        result = slice;
        result.except_with(&slice2);
        assert_eq!(format!("{:?}", result.iter().collect::<Vec<_>>()), "[10]");

        // Test Clear
        result.clear();
        assert_eq!(result.count(), 0);
        assert_eq!(format!("{:?}", result.iter().collect::<Vec<_>>()), "[]");

        // Test All
        result.all(9);
        assert_eq!(result.count(), 9);
        assert_eq!(format!("{:?}", result.iter().collect::<Vec<_>>()), "[0, 1, 2, 3, 4, 5, 6, 7, 8]");
        result.all(64);
        assert_eq!(result.count(), 64);

        // Test Not
        slice.clear();
        slice.add(2);
        slice.add(3);
        slice.not(6);
        assert_eq!(slice.count(), 4);
        assert_eq!(format!("{:?}", slice.iter().collect::<Vec<_>>()), "[0, 1, 4, 5]");

        // Test new_all
        slice = BitVectorSlice::new_all(6);
        assert_eq!(slice.count(), 6);
        assert_eq!(format!("{:?}", slice.iter().collect::<Vec<_>>()), "[0, 1, 2, 3, 4, 5]");
    }
}