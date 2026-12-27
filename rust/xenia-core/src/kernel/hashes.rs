//! `XeCryptSha*`: the SHA family over a state that lives in the title's memory. The layout of the
//! states is Canary's: bytes so far, chaining value, unfinished block.

use super::title_exports::{Guest, word_argument};
use super::*;

/// Fractions of the cube roots of the first 80 primes; SHA-256 uses the upper halves of 64.
const ROUND: [u64; 80] = [
    0x428a2f98d728ae22,
    0x7137449123ef65cd,
    0xb5c0fbcfec4d3b2f,
    0xe9b5dba58189dbbc,
    0x3956c25bf348b538,
    0x59f111f1b605d019,
    0x923f82a4af194f9b,
    0xab1c5ed5da6d8118,
    0xd807aa98a3030242,
    0x12835b0145706fbe,
    0x243185be4ee4b28c,
    0x550c7dc3d5ffb4e2,
    0x72be5d74f27b896f,
    0x80deb1fe3b1696b1,
    0x9bdc06a725c71235,
    0xc19bf174cf692694,
    0xe49b69c19ef14ad2,
    0xefbe4786384f25e3,
    0x0fc19dc68b8cd5b5,
    0x240ca1cc77ac9c65,
    0x2de92c6f592b0275,
    0x4a7484aa6ea6e483,
    0x5cb0a9dcbd41fbd4,
    0x76f988da831153b5,
    0x983e5152ee66dfab,
    0xa831c66d2db43210,
    0xb00327c898fb213f,
    0xbf597fc7beef0ee4,
    0xc6e00bf33da88fc2,
    0xd5a79147930aa725,
    0x06ca6351e003826f,
    0x142929670a0e6e70,
    0x27b70a8546d22ffc,
    0x2e1b21385c26c926,
    0x4d2c6dfc5ac42aed,
    0x53380d139d95b3df,
    0x650a73548baf63de,
    0x766a0abb3c77b2a8,
    0x81c2c92e47edaee6,
    0x92722c851482353b,
    0xa2bfe8a14cf10364,
    0xa81a664bbc423001,
    0xc24b8b70d0f89791,
    0xc76c51a30654be30,
    0xd192e819d6ef5218,
    0xd69906245565a910,
    0xf40e35855771202a,
    0x106aa07032bbd1b8,
    0x19a4c116b8d2d0c8,
    0x1e376c085141ab53,
    0x2748774cdf8eeb99,
    0x34b0bcb5e19b48a8,
    0x391c0cb3c5c95a63,
    0x4ed8aa4ae3418acb,
    0x5b9cca4f7763e373,
    0x682e6ff3d6b2b8a3,
    0x748f82ee5defb2fc,
    0x78a5636f43172f60,
    0x84c87814a1f0ab72,
    0x8cc702081a6439ec,
    0x90befffa23631e28,
    0xa4506cebde82bde9,
    0xbef9a3f7b2c67915,
    0xc67178f2e372532b,
    0xca273eceea26619c,
    0xd186b8c721c0c207,
    0xeada7dd6cde0eb1e,
    0xf57d4f7fee6ed178,
    0x06f067aa72176fba,
    0x0a637dc5a2c898a6,
    0x113f9804bef90dae,
    0x1b710b35131c471b,
    0x28db77f523047d84,
    0x32caab7b40c72493,
    0x3c9ebe0a15c9bebc,
    0x431d67c49c100d4c,
    0x4cc5d4becb3e42b6,
    0x597f299cfc657e2a,
    0x5fcb6fab3ad6faec,
    0x6c44198c4a475817,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Sha1,
    Sha256,
    Sha384,
    Sha512,
}

#[derive(Clone)]
pub(super) struct Hash {
    kind: Kind,
    count: u64,
    /// 32-bit words for SHA-1 and SHA-256.
    state: Vec<u64>,
    /// As long as a block; `count` says how much of it is filled.
    pending: Vec<u8>,
}

impl Hash {
    pub(super) fn new(kind: Kind) -> Self {
        let state = match kind {
            Kind::Sha1 => vec![0x67452301, 0xefcdab89, 0x98badcfe, 0x10325476, 0xc3d2e1f0],
            Kind::Sha256 => vec![
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
                0x5be0cd19,
            ],
            Kind::Sha384 => vec![
                0xcbbb9d5dc1059ed8,
                0x629a292a367cd507,
                0x9159015a3070dd17,
                0x152fecd8f70e5939,
                0x67332667ffc00b31,
                0x8eb44a8768581511,
                0xdb0c2e0d64f98fa7,
                0x47b5481dbefa4fa4,
            ],
            Kind::Sha512 => vec![
                0x6a09e667f3bcc908,
                0xbb67ae8584caa73b,
                0x3c6ef372fe94f82b,
                0xa54ff53a5f1d36f1,
                0x510e527fade682d1,
                0x9b05688c2b3e6c1f,
                0x1f83d9abfb41bd6b,
                0x5be0cd19137e2179,
            ],
        };
        Self {
            kind,
            count: 0,
            state,
            pending: vec![0; kind.block()],
        }
    }

    fn compress(&mut self, block: &[u8]) {
        let state = &mut self.state;
        match self.kind {
            Kind::Sha1 => compress_sha1(state, block),
            Kind::Sha256 => compress_sha256(state, block),
            Kind::Sha384 | Kind::Sha512 => compress_sha512(state, block),
        }
    }

    pub(super) fn update(&mut self, mut input: &[u8]) {
        let block = self.kind.block();
        let filled = (self.count % block as u64) as usize;
        self.count += input.len() as u64;
        if filled != 0 {
            let taken = input.len().min(block - filled);
            self.pending[filled..filled + taken].copy_from_slice(&input[..taken]);
            input = &input[taken..];
            if filled + taken < block {
                return;
            }
            let pending = std::mem::take(&mut self.pending);
            self.compress(&pending);
            self.pending = pending;
        }
        let mut blocks = input.chunks_exact(block);
        for block in &mut blocks {
            self.compress(block);
        }
        let rest = blocks.remainder();
        self.pending[..rest.len()].copy_from_slice(rest);
    }

    pub(super) fn digest(mut self) -> Vec<u8> {
        let block = self.kind.block();
        let bits = self.count * 8;
        let filled = (self.count % block as u64) as usize;
        // A one bit, zeros, and the length at the end of a block.
        let length = block / 8;
        let end = (filled + 1 + length).next_multiple_of(block);
        let mut padding = vec![0; end - filled];
        padding[0] = 0x80;
        let at = padding.len() - 8;
        padding[at..].copy_from_slice(&bits.to_be_bytes());
        self.update(&padding);
        let word = self.kind.word();
        let words = self.state.iter().flat_map(|value| {
            let bytes = value.to_be_bytes();
            bytes[8 - word..].to_vec()
        });
        words.take(self.kind.digest_size()).collect()
    }

    /// The state as titles keep it.
    fn encode(&self) -> Vec<u8> {
        let word = self.kind.word();
        let mut bytes = Vec::with_capacity(self.kind.state_size());
        for value in std::iter::once(&self.count).chain(&self.state) {
            bytes.extend_from_slice(&value.to_be_bytes()[8 - word..]);
        }
        bytes.extend_from_slice(&self.pending);
        bytes
    }

    fn decode(kind: Kind, bytes: &[u8]) -> Self {
        let (words, pending) = bytes.split_at(kind.state_size() - kind.block());
        let mut words = words.chunks_exact(kind.word()).map(|bytes| {
            bytes
                .iter()
                .fold(0, |value, byte| value << 8 | u64::from(*byte))
        });
        Self {
            kind,
            count: words.next().unwrap_or(0),
            state: words.collect(),
            pending: pending.to_vec(),
        }
    }
}

impl Kind {
    fn block(self) -> usize {
        self.word() * 16
    }

    fn word(self) -> usize {
        match self {
            Self::Sha1 | Self::Sha256 => 4,
            Self::Sha384 | Self::Sha512 => 8,
        }
    }

    fn digest_size(self) -> usize {
        match self {
            Self::Sha1 => 20,
            Self::Sha256 => 32,
            Self::Sha384 => 48,
            Self::Sha512 => 64,
        }
    }

    fn state_size(self) -> usize {
        let words = if self == Self::Sha1 { 5 } else { 8 };
        (1 + words) * self.word() + self.block()
    }
}

fn compress_sha1(state: &mut [u64], block: &[u8]) {
    let mut words = [0_u32; 80];
    for (word, bytes) in words.iter_mut().zip(block.chunks_exact(4)) {
        *word = u32::from_be_bytes(bytes.try_into().expect("four bytes"));
    }
    for at in 16..80 {
        words[at] =
            (words[at - 3] ^ words[at - 8] ^ words[at - 14] ^ words[at - 16]).rotate_left(1);
    }
    let [mut a, mut b, mut c, mut d, mut e]: [u32; 5] = std::array::from_fn(|at| state[at] as u32);
    for (at, word) in words.iter().enumerate() {
        let (mix, constant) = match at / 20 {
            0 => ((b & c) | (!b & d), 0x5A82_7999),
            1 => (b ^ c ^ d, 0x6ED9_EBA1),
            2 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
            _ => (b ^ c ^ d, 0xCA62_C1D6_u32),
        };
        let next = a
            .rotate_left(5)
            .wrapping_add(mix)
            .wrapping_add(e)
            .wrapping_add(constant)
            .wrapping_add(*word);
        (a, b, c, d, e) = (next, a, b.rotate_left(30), c, d);
    }
    for (total, value) in state.iter_mut().zip([a, b, c, d, e]) {
        *total = u64::from((*total as u32).wrapping_add(value));
    }
}

/// SHA-256 and SHA-512 differ in the word, the number of rounds and the distances.
macro_rules! sha2 {
    ($name:ident, $word:ty, $rounds:literal, $constant:expr,
     [$($big0:literal),+], [$($big1:literal),+], [$($small0:literal),+], [$($small1:literal),+]) => {
        fn $name(state: &mut [u64], block: &[u8]) {
            const SIZE: usize = size_of::<$word>();
            let constant: fn(usize) -> $word = $constant;
            let mut words = [0 as $word; $rounds];
            for (word, bytes) in words.iter_mut().zip(block.chunks_exact(SIZE)) {
                *word = <$word>::from_be_bytes(bytes.try_into().expect("one word"));
            }
            let small = |x: $word, [a, b, shift]: [u32; 3]| {
                x.rotate_right(a) ^ x.rotate_right(b) ^ (x >> shift)
            };
            let big = |x: $word, [a, b, c]: [u32; 3]| {
                x.rotate_right(a) ^ x.rotate_right(b) ^ x.rotate_right(c)
            };
            for at in 16..$rounds {
                words[at] = words[at - 16]
                    .wrapping_add(small(words[at - 15], [$($small0),+]))
                    .wrapping_add(words[at - 7])
                    .wrapping_add(small(words[at - 2], [$($small1),+]));
            }
            let mut v: [$word; 8] = std::array::from_fn(|at| state[at] as $word);
            for (at, word) in words.iter().enumerate() {
                let [a, b, c, d, e, f, g, h] = v;
                let first = h
                    .wrapping_add(big(e, [$($big1),+]))
                    .wrapping_add((e & f) ^ (!e & g))
                    .wrapping_add(constant(at))
                    .wrapping_add(*word);
                let second =
                    big(a, [$($big0),+]).wrapping_add((a & b) ^ (a & c) ^ (b & c));
                v = [first.wrapping_add(second), a, b, c, d.wrapping_add(first), e, f, g];
            }
            for (total, value) in state.iter_mut().zip(v) {
                *total = (*total as $word).wrapping_add(value).into();
            }
        }
    };
}

sha2!(
    compress_sha256,
    u32,
    64,
    |at| (ROUND[at] >> 32) as u32,
    [2, 13, 22],
    [6, 11, 25],
    [7, 18, 3],
    [17, 19, 10]
);
sha2!(
    compress_sha512,
    u64,
    80,
    |at| ROUND[at],
    [28, 34, 39],
    [14, 18, 41],
    [1, 8, 7],
    [19, 61, 6]
);

impl KernelRuntime {
    pub(super) fn register_hashes(&self) -> Result<(), KernelError> {
        const KERNEL: &str = "xboxkrnl.exe";
        for (kind, name) in [
            (Kind::Sha1, "XeCryptSha"),
            (Kind::Sha256, "XeCryptSha256"),
            (Kind::Sha384, "XeCryptSha384"),
            (Kind::Sha512, "XeCryptSha512"),
        ] {
            let guest = Guest(self.processes.clone());
            // (state*)
            self.bind_title_export(KERNEL, &format!("{name}Init"), move |context, args| {
                let state = Hash::new(kind).encode();
                guest.write(context.process_id, word_argument(args, 0), &state)?;
                Ok(0)
            })?;
            let guest = Guest(self.processes.clone());
            // (state*, input*, size)
            self.bind_title_export(KERNEL, &format!("{name}Update"), move |context, args| {
                let process = context.process_id;
                let [state, input, size] = std::array::from_fn(|at| word_argument(args, at));
                if size != 0 {
                    let bytes = guest.read(process, state, kind.state_size())?;
                    let mut hash = Hash::decode(kind, &bytes);
                    hash.update(&guest.read(process, input, size as usize)?);
                    guest.write(process, state, &hash.encode())?;
                }
                Ok(0)
            })?;
            let guest = Guest(self.processes.clone());
            // (state*, digest*, digest_size)
            self.bind_title_export(KERNEL, &format!("{name}Final"), move |context, args| {
                let process = context.process_id;
                let [state, output, size] = std::array::from_fn(|at| word_argument(args, at));
                let bytes = guest.read(process, state, kind.state_size())?;
                let digest = Hash::decode(kind, &bytes).digest();
                let size = (size as usize).min(digest.len());
                if output != 0 {
                    guest.write(process, output, &digest[..size])?;
                }
                Ok(0)
            })?;
            let guest = Guest(self.processes.clone());
            // (input*, size, input*, size, input*, size, digest*, digest_size)
            self.bind_title_export(KERNEL, name, move |context, args| {
                let mut hash = Hash::new(kind);
                for at in [0, 2, 4] {
                    let (address, size) = (word_argument(args, at), word_argument(args, at + 1));
                    if address != 0 && size != 0 {
                        hash.update(&guest.read(context.process_id, address, size as usize)?);
                    }
                }
                let digest = hash.digest();
                let size = (word_argument(args, 7) as usize).min(digest.len());
                guest.write(context.process_id, word_argument(args, 6), &digest[..size])?;
                Ok(0)
            })?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The digest of `message` given in two parts, with the state stored in between.
    fn digest(kind: Kind, message: &[u8], cut: usize) -> String {
        let mut hash = Hash::new(kind);
        hash.update(&message[..cut]);
        let stored = hash.encode();
        assert_eq!(stored.len(), kind.state_size());
        let mut hash = Hash::decode(kind, &stored);
        hash.update(&message[cut..]);
        let hex = |byte: &u8| format!("{byte:02x}");
        hash.digest().iter().map(hex).collect()
    }

    #[test]
    fn digests_match_the_published_vectors() {
        let long = b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq";
        for cut in 0..=3 {
            assert_eq!(
                digest(Kind::Sha1, b"abc", cut),
                "a9993e364706816aba3e25717850c26c9cd0d89d"
            );
            assert_eq!(
                digest(Kind::Sha256, b"abc", cut),
                "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
            );
            assert!(
                digest(Kind::Sha384, b"abc", cut).starts_with("cb00753f45a35e8bb5a03d699ac65007")
            );
            assert!(
                digest(Kind::Sha512, b"abc", cut).starts_with("ddaf35a193617abacc417349ae204131")
            );
        }
        assert_eq!(
            digest(Kind::Sha1, long, 9),
            "84983e441c3bd26ebaae4aa1f95129e5e54670f1"
        );
        assert_eq!(
            digest(Kind::Sha256, long, 9),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
        assert_eq!(Kind::Sha1.state_size(), 0x5C - 4);
    }

    #[test]
    fn where_the_input_is_cut_makes_no_difference() {
        let message: Vec<u8> = (0..300_u32).map(|at| at as u8).collect();
        for kind in [Kind::Sha1, Kind::Sha256, Kind::Sha384, Kind::Sha512] {
            let whole = digest(kind, &message, 0);
            for cut in [1, 63, 64, 65, 127, 128, 129, 300] {
                assert_eq!(digest(kind, &message, cut), whole, "{kind:?} at {cut}");
            }
        }
    }
}
