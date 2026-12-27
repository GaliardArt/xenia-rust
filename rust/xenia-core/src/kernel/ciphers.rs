//! The kernel's AES and keyed hashes. The layouts follow Canary's `xboxkrnl_crypt.cc`.

use super::hashes::{Hash, Kind};
use super::title_exports::{Guest, word_argument};
use super::*;
use crate::xex_crypto::Aes128;

const KERNEL: &str = "xboxkrnl.exe";
const BLOCK: usize = 16;

/// Titles hand back obscured keys only to the kernel that obscured them, so any secret does.
fn obscuring() -> Aes128 {
    Aes128::new(b"xenia-rust local")
}

fn block(guest: &Guest, process: u32, address: u32) -> Result<[u8; BLOCK], NtStatus> {
    let bytes = guest.read(process, address, BLOCK)?;
    Ok(bytes.try_into().expect("a block was read"))
}

fn revealed_key(guest: &Guest, process: u32, address: u32) -> Result<[u8; BLOCK], NtStatus> {
    let mut key = block(guest, process, address)?;
    obscuring().decrypt_block(&mut key);
    Ok(key)
}

/// Cipher block chaining over whole blocks; the rest of the data stays as it is.
fn chain(cipher: &Aes128, data: &mut [u8], feed: &mut [u8; BLOCK], encrypt: bool) {
    let mix = |block: &mut [u8; BLOCK], with: &[u8; BLOCK]| {
        block
            .iter_mut()
            .zip(with)
            .for_each(|(to, from)| *to ^= from);
    };
    for part in data.chunks_exact_mut(BLOCK) {
        let input: [u8; BLOCK] = (&*part).try_into().expect("a whole block");
        let mut block = input;
        if encrypt {
            mix(&mut block, feed);
            cipher.encrypt_block(&mut block);
            *feed = block;
        } else {
            cipher.decrypt_block(&mut block);
            mix(&mut block, feed);
            *feed = input;
        }
        part.copy_from_slice(&block);
    }
}

/// Like the console, only takes the first 64 bytes of a longer key.
fn keyed_hash<'a>(key: &[u8], parts: impl Iterator<Item = &'a [u8]>) -> Vec<u8> {
    let start = |mask: u8| {
        let mut pad = [mask; 64];
        pad.iter_mut().zip(key).for_each(|(to, from)| *to ^= from);
        let mut hash = Hash::new(Kind::Sha1);
        hash.update(&pad);
        hash
    };
    let mut inner = start(0x36);
    parts.for_each(|part| inner.update(part));
    let mut outer = start(0x5C);
    outer.update(&inner.digest());
    outer.digest()
}

/// The keyed hash of the three inputs (address, size) from argument `first` on.
fn keyed_hash_of_arguments(
    guest: &Guest,
    process: u32,
    key: &[u8],
    args: &[u64],
    first: usize,
) -> Result<Vec<u8>, NtStatus> {
    let mut parts = Vec::new();
    for at in [first, first + 2, first + 4] {
        let (address, size) = (word_argument(args, at), word_argument(args, at + 1));
        if address != 0 && size != 0 {
            parts.push(guest.read(process, address, size as usize)?);
        }
    }
    Ok(keyed_hash(key, parts.iter().map(Vec::as_slice)))
}

impl KernelRuntime {
    pub(super) fn register_ciphers(&self) -> Result<(), KernelError> {
        // (state*, key*). The state starts with the round keys, and those with the key itself.
        let guest = Guest(self.processes.clone());
        self.bind_title_export(KERNEL, "XeCryptAesKey", move |context, args| {
            let key = block(&guest, context.process_id, word_argument(args, 1))?;
            let schedule = Aes128::new(&key).round_keys().concat();
            guest.write(context.process_id, word_argument(args, 0), &schedule)?;
            Ok(0)
        })?;
        // (state*, input*, output*, encrypt)
        let guest = Guest(self.processes.clone());
        self.bind_title_export(KERNEL, "XeCryptAesEcb", move |context, args| {
            let process = context.process_id;
            let cipher = Aes128::new(&block(&guest, process, word_argument(args, 0))?);
            let mut data = block(&guest, process, word_argument(args, 1))?;
            if word_argument(args, 3) != 0 {
                cipher.encrypt_block(&mut data);
            } else {
                cipher.decrypt_block(&mut data);
            }
            guest.write(process, word_argument(args, 2), &data)?;
            Ok(0)
        })?;
        // (state* or obscured key*, input*, size, output*, feed*, encrypt)
        for (name, obscured) in [("XeCryptAesCbc", false), ("XeKeysAesCbcUsingKey", true)] {
            let guest = Guest(self.processes.clone());
            self.bind_title_export(KERNEL, name, move |context, args| {
                let process = context.process_id;
                let [key, input, size, output, feed, encrypt] =
                    std::array::from_fn(|at| word_argument(args, at));
                let key = if obscured {
                    revealed_key(&guest, process, key)?
                } else {
                    block(&guest, process, key)?
                };
                let size = size as usize & !(BLOCK - 1);
                if size == 0 {
                    return Ok(0);
                }
                let mut data = guest.read(process, input, size)?;
                let mut fed = block(&guest, process, feed)?;
                chain(&Aes128::new(&key), &mut data, &mut fed, encrypt != 0);
                guest.write(process, output, &data)?;
                guest.write(process, feed, &fed)?;
                Ok(0)
            })?;
        }
        // (key*, obscured*)
        let guest = Guest(self.processes.clone());
        self.bind_title_export(KERNEL, "XeKeysObscureKey", move |context, args| {
            let mut key = block(&guest, context.process_id, word_argument(args, 0))?;
            obscuring().encrypt_block(&mut key);
            guest.write(context.process_id, word_argument(args, 1), &key)?;
            Ok(0)
        })?;
        // (key*, key_size, input*, size, input*, size, input*, size, ...): the digest and its
        // size follow, on the stack.
        let guest = Guest(self.processes.clone());
        self.bind_title_export(KERNEL, "XeCryptHmacSha", move |context, args| {
            let process = context.process_id;
            let size = (word_argument(args, 1) as usize).min(64);
            let key = guest.read(process, word_argument(args, 0), size)?;
            let digest = keyed_hash_of_arguments(&guest, process, &key, args, 2)?;
            let size = (word_argument(args, 9) as usize).min(digest.len());
            guest.write(process, word_argument(args, 8), &digest[..size])?;
            Ok(0)
        })?;
        // (obscured key*, input*, size, input*, size, input*, size, digest*, digest_size)
        let guest = Guest(self.processes.clone());
        self.bind_title_export(KERNEL, "XeKeysHmacShaUsingKey", move |context, args| {
            let process = context.process_id;
            let key = revealed_key(&guest, process, word_argument(args, 0))?;
            let digest = keyed_hash_of_arguments(&guest, process, &key, args, 1)?;
            let size = (word_argument(args, 8) as usize).min(digest.len());
            guest.write(process, word_argument(args, 7), &digest[..size])?;
            Ok(0)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(hex: &str) -> Vec<u8> {
        (0..hex.len())
            .step_by(2)
            .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).unwrap())
            .collect()
    }

    #[test]
    fn chaining_matches_the_published_vectors() {
        // NIST SP 800-38A, F.2.1.
        let key = bytes("2b7e151628aed2a6abf7158809cf4f3c")
            .try_into()
            .unwrap();
        let plain = bytes("6bc1bee22e409f96e93d7e117393172aae2d8a571e03ac9c9eb76fac45af8e51");
        let secret = bytes("7649abac8119b246cee98e9b12e9197d5086cb9b507219ee95db113a917678b2");
        let start: [u8; BLOCK] = std::array::from_fn(|at| at as u8);
        let (mut data, mut feed) = (plain.clone(), start);
        chain(&Aes128::new(&key), &mut data, &mut feed, true);
        assert_eq!(data, secret);
        assert_eq!(feed, secret[BLOCK..]);
        feed = start;
        chain(&Aes128::new(&key), &mut data, &mut feed, false);
        assert_eq!(data, plain);
        assert_eq!(feed, secret[BLOCK..]);
    }

    #[test]
    fn keyed_hashes_match_the_published_vectors() {
        // RFC 2202, case 2, in two parts.
        let parts: [&[u8]; 2] = [b"what do ya want ", b"for nothing?"];
        assert_eq!(
            keyed_hash(b"Jefe", parts.into_iter()),
            bytes("effcdf6ae5eb2fa2d27416d5f184df9c259a7c79")
        );
    }
}
