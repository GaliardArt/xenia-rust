//! Hash maps for small keys the emulator itself makes up (thread ids, handles, cache keys).
//! The standard hasher resists chosen keys, which these tables do not need, and costs several
//! percent of a frame in the paths that run per system call and per draw.

use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};

pub type FastMap<K, V> = HashMap<K, V, BuildHasherDefault<FastHasher>>;
pub type FastSet<K> = HashSet<K, BuildHasherDefault<FastHasher>>;

/// Multiply and rotate, one word at a time.
#[derive(Clone, Copy, Default)]
pub struct FastHasher(u64);

impl FastHasher {
    fn add(&mut self, word: u64) {
        self.0 = (self.0.rotate_left(5) ^ word).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }
}

impl Hasher for FastHasher {
    fn finish(&self) -> u64 {
        // The tables use both ends of the hash; the product leaves its low bits weak.
        self.0 ^ self.0 >> 32
    }

    fn write(&mut self, bytes: &[u8]) {
        let mut chunks = bytes.chunks_exact(8);
        for chunk in &mut chunks {
            self.add(u64::from_le_bytes(chunk.try_into().expect("eight bytes")));
        }
        let rest = chunks.remainder();
        if !rest.is_empty() {
            let mut last = [0; 8];
            last[..rest.len()].copy_from_slice(rest);
            self.add(u64::from_le_bytes(last));
        }
    }

    fn write_u8(&mut self, value: u8) {
        self.add(u64::from(value));
    }

    fn write_u16(&mut self, value: u16) {
        self.add(u64::from(value));
    }

    fn write_u32(&mut self, value: u32) {
        self.add(u64::from(value));
    }

    fn write_u64(&mut self, value: u64) {
        self.add(value);
    }

    fn write_usize(&mut self, value: usize) {
        self.add(value as u64);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aligned_keys_spread_over_both_ends_of_the_hash() {
        let hash = |value: u32| {
            let mut hasher = FastHasher::default();
            hasher.write_u32(value);
            hasher.finish()
        };
        let low: FastSet<u64> = (0..1024).map(|key| hash(key << 12) & 0x3FF).collect();
        let high: FastSet<u64> = (0..1024).map(|key| hash(key << 12) >> 57).collect();
        assert!(low.len() > 400, "{} buckets", low.len());
        assert!(high.len() > 100, "{} tags", high.len());
    }
}
