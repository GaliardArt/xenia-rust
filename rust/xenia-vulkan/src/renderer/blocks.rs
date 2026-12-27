//! Room for images in large blocks of device memory.
//!
//! A title goes through tens of thousands of small textures in a session. With an allocation of
//! its own, each would take its share of every submission and of the driver's own tables.

use std::collections::BTreeMap;

pub const BLOCK_BYTES: u64 = 64 << 20;

/// The free ranges of one block: start and size, never adjacent to each other.
pub struct Space(BTreeMap<u64, u64>);

impl Space {
    pub fn new(size: u64) -> Self {
        Self(BTreeMap::from([(0, size)]))
    }

    /// Where `size` bytes were taken, a multiple of `alignment`.
    pub fn take(&mut self, size: u64, alignment: u64) -> Option<u64> {
        let (start, length, at) = self.0.iter().find_map(|(&start, &length)| {
            let at = start.next_multiple_of(alignment.max(1));
            (at + size <= start + length).then_some((start, length, at))
        })?;
        self.0.remove(&start);
        if at > start {
            self.0.insert(start, at - start);
        }
        let (end, taken) = (start + length, at + size);
        if end > taken {
            self.0.insert(taken, end - taken);
        }
        Some(at)
    }

    pub fn give_back(&mut self, at: u64, size: u64) {
        let (mut start, mut end) = (at, at + size);
        if let Some((&before, &length)) = self.0.range(..at).next_back()
            && before + length == at
        {
            start = before;
        }
        if let Some(length) = self.0.remove(&end) {
            end += length;
        }
        self.0.insert(start, end - start);
    }

    pub fn is_unused(&self, size: u64) -> bool {
        self.0.get(&0) == Some(&size)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_are_aligned_apart_and_merge_when_given_back() {
        let mut space = Space::new(1024);
        assert_eq!(space.take(10, 1), Some(0));
        assert_eq!(space.take(100, 64), Some(64));
        assert_eq!(space.take(50, 1), Some(10));
        assert_eq!(space.take(900, 1), None);
        assert_eq!(space.take(860, 1), Some(164));
        assert_eq!(space.take(4, 1), Some(60));
        assert_eq!(space.take(1, 1), None);
        for (at, size) in [(10, 50), (164, 860), (0, 10), (64, 100), (60, 4)] {
            assert!(!space.is_unused(1024));
            space.give_back(at, size);
        }
        assert!(space.is_unused(1024));
        assert_eq!(space.take(1024, 256), Some(0));
    }
}
