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

/// A quick hash of all of `bytes`, to notice changes.
pub fn content_hash(bytes: &[u8]) -> u64 {
    let word = |at: usize| u64::from_le_bytes(bytes[at..at + 8].try_into().expect("eight bytes"));
    content_hash_with(bytes.len(), word, |at| bytes[at])
}

/// [`content_hash`] of `length` bytes that `word` reads eight at a time, from the position it is
/// given, and `byte` singly. They may be changing meanwhile: that gives some other hash.
#[inline]
pub fn content_hash_with(
    length: usize,
    word: impl Fn(usize) -> u64,
    byte: impl Fn(usize) -> u8,
) -> u64 {
    const FACTORS: [u64; 4] = [
        0x9E37_79B9_7F4A_7C15,
        0xC2B2_AE3D_27D4_EB4F,
        0x1656_67B1_9E37_79F9,
        0xD6E8_FEB8_6659_FD93,
    ];
    let mix =
        |hash: u64, word: u64, factor: u64| (hash ^ word).wrapping_mul(factor).rotate_left(29);
    let mut lanes = FACTORS;
    let blocks = length / 32;
    for block in 0..blocks {
        for (index, (lane, factor)) in lanes.iter_mut().zip(FACTORS).enumerate() {
            *lane = mix(*lane, word(block * 32 + index * 8), factor);
        }
    }
    let mut at = blocks * 32;
    let mut hash = length as u64 ^ 0xCBF2_9CE4_8422_2325;
    while at + 8 <= length {
        hash = mix(hash, word(at), FACTORS[0]);
        at += 8;
    }
    while at < length {
        hash = (hash ^ u64::from(byte(at))).wrapping_mul(0x0000_0100_0000_01B3);
        at += 1;
    }
    lanes.into_iter().fold(hash, |hash, lane| {
        (hash ^ lane).wrapping_mul(FACTORS[0]).rotate_left(31)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_byte_counts_in_a_content_hash() {
        let bytes: Vec<u8> = (0..77).collect();
        let whole = content_hash(&bytes);
        for at in 0..bytes.len() {
            let mut changed = bytes.clone();
            changed[at] ^= 0x10;
            assert_ne!(content_hash(&changed), whole, "byte {at}");
            assert_ne!(content_hash(&bytes[..at]), whole);
        }
    }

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
