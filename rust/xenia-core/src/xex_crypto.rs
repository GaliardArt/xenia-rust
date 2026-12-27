//! AES-128 (FIPS 197) decryption for XEX2 images: the file key is wrapped with
//! AES-128-ECB under a fixed 16-byte key and the image is AES-128-CBC with a
//! zero IV. Pure safe Rust, no tables typed by hand: the S-box is derived from
//! GF(2^8) arithmetic at compile time and checked against FIPS 197 vectors.

const fn xtime(value: u8) -> u8 {
    (value << 1) ^ if value & 0x80 != 0 { 0x1B } else { 0 }
}

const fn gf_mul(mut a: u8, mut b: u8) -> u8 {
    let mut product = 0;
    while b != 0 {
        if b & 1 != 0 {
            product ^= a;
        }
        a = xtime(a);
        b >>= 1;
    }
    product
}

const fn build_sbox() -> [u8; 256] {
    let mut sbox = [0_u8; 256];
    let mut value = 0_usize;
    while value < 256 {
        // Multiplicative inverse by exhaustive search (const, runs once).
        let mut inverse = 0_u8;
        if value != 0 {
            let mut candidate = 1_usize;
            while candidate < 256 {
                if gf_mul(value as u8, candidate as u8) == 1 {
                    inverse = candidate as u8;
                    break;
                }
                candidate += 1;
            }
        }
        let b = inverse;
        sbox[value] =
            b ^ b.rotate_left(1) ^ b.rotate_left(2) ^ b.rotate_left(3) ^ b.rotate_left(4) ^ 0x63;
        value += 1;
    }
    sbox
}

const fn invert(sbox: &[u8; 256]) -> [u8; 256] {
    let mut inverse = [0_u8; 256];
    let mut index = 0_usize;
    while index < 256 {
        inverse[sbox[index] as usize] = index as u8;
        index += 1;
    }
    inverse
}

const SBOX: [u8; 256] = build_sbox();
const INV_SBOX: [u8; 256] = invert(&SBOX);

/// AES-128 key schedule (11 round keys).
#[derive(Clone)]
pub struct Aes128 {
    round_keys: [[u8; 16]; 11],
}

impl Aes128 {
    pub fn new(key: &[u8; 16]) -> Self {
        let mut words = [[0_u8; 4]; 44];
        for (index, word) in words.iter_mut().take(4).enumerate() {
            word.copy_from_slice(&key[index * 4..index * 4 + 4]);
        }
        let mut rcon = 1_u8;
        for index in 4..44 {
            let mut temp = words[index - 1];
            if index % 4 == 0 {
                temp.rotate_left(1);
                for byte in &mut temp {
                    *byte = SBOX[*byte as usize];
                }
                temp[0] ^= rcon;
                rcon = xtime(rcon);
            }
            let earlier = words[index - 4];
            for ((word, earlier_byte), temp_byte) in words[index].iter_mut().zip(earlier).zip(temp)
            {
                *word = earlier_byte ^ temp_byte;
            }
        }
        let mut round_keys = [[0_u8; 16]; 11];
        for (round, round_key) in round_keys.iter_mut().enumerate() {
            for (column, word) in words[round * 4..round * 4 + 4].iter().enumerate() {
                round_key[column * 4..column * 4 + 4].copy_from_slice(word);
            }
        }
        Self { round_keys }
    }

    pub(crate) fn round_keys(&self) -> &[[u8; 16]] {
        &self.round_keys
    }

    pub fn decrypt_block(&self, block: &mut [u8; 16]) {
        add_round_key(block, &self.round_keys[10]);
        for round_key in self.round_keys[1..10].iter().rev() {
            inv_shift_rows(block);
            inv_sub_bytes(block);
            add_round_key(block, round_key);
            inv_mix_columns(block);
        }
        inv_shift_rows(block);
        inv_sub_bytes(block);
        add_round_key(block, &self.round_keys[0]);
    }

    pub fn encrypt_block(&self, block: &mut [u8; 16]) {
        add_round_key(block, &self.round_keys[0]);
        for round_key in &self.round_keys[1..10] {
            sub_bytes(block);
            shift_rows(block);
            mix_columns(block);
            add_round_key(block, round_key);
        }
        sub_bytes(block);
        shift_rows(block);
        add_round_key(block, &self.round_keys[10]);
    }

    /// ECB over whole 16-byte blocks; the length must be a multiple of 16.
    pub fn decrypt_ecb(&self, data: &mut [u8]) -> bool {
        if data.len() % 16 != 0 {
            return false;
        }
        for chunk in data.chunks_exact_mut(16) {
            self.decrypt_block(chunk.try_into().expect("16-byte chunk"));
        }
        true
    }

    /// CBC with a zero IV, as XEX2 images use. A trailing partial block is left
    /// untouched (the image size is not required to be a multiple of 16).
    pub fn decrypt_cbc_zero_iv(&self, data: &mut [u8]) {
        let mut previous = [0_u8; 16];
        for chunk in data.chunks_exact_mut(16) {
            let ciphertext: [u8; 16] = chunk.try_into().expect("16-byte chunk");
            let mut block = ciphertext;
            self.decrypt_block(&mut block);
            for (plain, mask) in block.iter_mut().zip(previous) {
                *plain ^= mask;
            }
            chunk.copy_from_slice(&block);
            previous = ciphertext;
        }
    }
}

fn add_round_key(block: &mut [u8; 16], key: &[u8; 16]) {
    for (byte, key_byte) in block.iter_mut().zip(key) {
        *byte ^= key_byte;
    }
}

fn sub_bytes(block: &mut [u8; 16]) {
    for byte in block {
        *byte = SBOX[*byte as usize];
    }
}

fn inv_sub_bytes(block: &mut [u8; 16]) {
    for byte in block {
        *byte = INV_SBOX[*byte as usize];
    }
}

// State is column-major: byte index = column * 4 + row.
fn shift_rows(block: &mut [u8; 16]) {
    let copy = *block;
    for column in 0..4 {
        for row in 0..4 {
            block[column * 4 + row] = copy[((column + row) % 4) * 4 + row];
        }
    }
}

fn inv_shift_rows(block: &mut [u8; 16]) {
    let copy = *block;
    for column in 0..4 {
        for row in 0..4 {
            block[((column + row) % 4) * 4 + row] = copy[column * 4 + row];
        }
    }
}

fn mix_columns(block: &mut [u8; 16]) {
    for column in block.chunks_exact_mut(4) {
        let [a, b, c, d] = [column[0], column[1], column[2], column[3]];
        column[0] = gf_mul(a, 2) ^ gf_mul(b, 3) ^ c ^ d;
        column[1] = a ^ gf_mul(b, 2) ^ gf_mul(c, 3) ^ d;
        column[2] = a ^ b ^ gf_mul(c, 2) ^ gf_mul(d, 3);
        column[3] = gf_mul(a, 3) ^ b ^ c ^ gf_mul(d, 2);
    }
}

fn inv_mix_columns(block: &mut [u8; 16]) {
    for column in block.chunks_exact_mut(4) {
        let [a, b, c, d] = [column[0], column[1], column[2], column[3]];
        column[0] = gf_mul(a, 14) ^ gf_mul(b, 11) ^ gf_mul(c, 13) ^ gf_mul(d, 9);
        column[1] = gf_mul(a, 9) ^ gf_mul(b, 14) ^ gf_mul(c, 11) ^ gf_mul(d, 13);
        column[2] = gf_mul(a, 13) ^ gf_mul(b, 9) ^ gf_mul(c, 14) ^ gf_mul(d, 11);
        column[3] = gf_mul(a, 11) ^ gf_mul(b, 13) ^ gf_mul(c, 9) ^ gf_mul(d, 14);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(text: &str) -> Vec<u8> {
        (0..text.len() / 2)
            .map(|index| u8::from_str_radix(&text[index * 2..index * 2 + 2], 16).unwrap())
            .collect()
    }

    #[test]
    fn sbox_matches_fips_197_corners() {
        assert_eq!(SBOX[0x00], 0x63);
        assert_eq!(SBOX[0x01], 0x7C);
        assert_eq!(SBOX[0x53], 0xED);
        assert_eq!(SBOX[0xFF], 0x16);
        assert_eq!(INV_SBOX[0x63], 0x00);
    }

    #[test]
    fn fips_197_appendix_c1_round_trips() {
        let key: [u8; 16] = hex("000102030405060708090a0b0c0d0e0f").try_into().unwrap();
        let plain: [u8; 16] = hex("00112233445566778899aabbccddeeff").try_into().unwrap();
        let cipher: [u8; 16] = hex("69c4e0d86a7b0430d8cdb78070b4c55a").try_into().unwrap();
        let aes = Aes128::new(&key);
        let mut block = plain;
        aes.encrypt_block(&mut block);
        assert_eq!(block, cipher);
        aes.decrypt_block(&mut block);
        assert_eq!(block, plain);
    }

    #[test]
    fn fips_197_appendix_b_example() {
        let key: [u8; 16] = hex("2b7e151628aed2a6abf7158809cf4f3c").try_into().unwrap();
        let mut block: [u8; 16] = hex("3243f6a8885a308d313198a2e0370734").try_into().unwrap();
        Aes128::new(&key).encrypt_block(&mut block);
        assert_eq!(block.to_vec(), hex("3925841d02dc09fbdc118597196a0b32"));
    }

    #[test]
    fn cbc_zero_iv_matches_an_independent_openssl_vector() {
        // printf 0123456789abcdef0123456789abcdef | openssl enc -aes-128-cbc
        //   -K 000102030405060708090a0b0c0d0e0f -iv 00000000000000000000000000000000 -nopad
        let key: [u8; 16] = hex("000102030405060708090a0b0c0d0e0f").try_into().unwrap();
        let mut data = hex(OPENSSL_CBC_CIPHERTEXT);
        let tail = [0xAA, 0xBB];
        data.extend_from_slice(&tail);
        Aes128::new(&key).decrypt_cbc_zero_iv(&mut data);
        assert_eq!(&data[..32], b"0123456789abcdef0123456789abcdef");
        assert_eq!(&data[32..], &tail, "a trailing partial block is untouched");
    }

    const OPENSSL_CBC_CIPHERTEXT: &str =
        "281567ab2f4cf0d73d3198225b8b839387131b555e85d1d6568969d251341b1e";
}
