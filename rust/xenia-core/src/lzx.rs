//! LZX decompression as used by Cabinet files and XEX2 "normal" compressed
//! images: 16-bit little-endian words read most-significant bit first, a
//! sliding window of 2^15..2^21 bytes, Huffman-coded verbatim/aligned blocks,
//! raw blocks, and the Intel E8 call-address translation.
//!
//! The decoder consumes the stream one *frame* at a time (up to 32768 output
//! bytes, input re-aligned to a 16-bit boundary after each frame) and keeps its
//! window, trees and repeat offsets across frames, as a CAB data block or a XEX
//! compressed chunk requires.

use core::fmt;

pub const FRAME_SIZE: usize = 0x8000;
const MIN_MATCH: usize = 2;
const NUM_CHARS: usize = 256;
const PRETREE_SYMBOLS: usize = 20;
const ALIGNED_SYMBOLS: usize = 8;
const SECONDARY_LENGTHS: usize = 249;
const MAX_CODE_BITS: usize = 16;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LzxError {
    InvalidWindowBits(u32),
    InputExhausted,
    BadBlockType(u32),
    BadHuffmanTable,
    BadHuffmanCode,
    BadMatch,
    OutputTooLarge,
}

impl fmt::Display for LzxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "LZX decode error: {self:?}")
    }
}

impl std::error::Error for LzxError {}

/// Canonical Huffman decoder built from code lengths (0 = unused symbol).
#[derive(Clone, Default)]
struct Huffman {
    /// Symbols ordered by (length, symbol index).
    sorted: Vec<u16>,
    /// Number of codes of each length.
    count: [u16; MAX_CODE_BITS + 1],
}

impl Huffman {
    fn build(lengths: &[u8]) -> Result<Self, LzxError> {
        let mut count = [0_u16; MAX_CODE_BITS + 1];
        for &length in lengths {
            if length as usize > MAX_CODE_BITS {
                return Err(LzxError::BadHuffmanTable);
            }
            count[length as usize] += 1;
        }
        count[0] = 0;
        let used: usize = count.iter().map(|&c| c as usize).sum();
        if used == 0 {
            // A tree with no codes is legal when its symbols never occur.
            return Ok(Self {
                sorted: Vec::new(),
                count,
            });
        }
        // Reject over-subscribed sets; an incomplete set is accepted like
        // reference decoders do, and fails only if an unassigned code is read.
        let mut left = 1_i32;
        for &c in &count[1..] {
            left = (left << 1) - i32::from(c);
            if left < 0 {
                return Err(LzxError::BadHuffmanTable);
            }
        }
        let mut offsets = [0_usize; MAX_CODE_BITS + 2];
        for length in 1..=MAX_CODE_BITS {
            offsets[length + 1] = offsets[length] + count[length] as usize;
        }
        let mut sorted = vec![0_u16; used];
        for (symbol, &length) in lengths.iter().enumerate() {
            if length != 0 {
                sorted[offsets[length as usize]] = symbol as u16;
                offsets[length as usize] += 1;
            }
        }
        Ok(Self { sorted, count })
    }

    fn decode(&self, bits: &mut BitReader<'_>) -> Result<usize, LzxError> {
        let (mut code, mut first, mut index) = (0_i32, 0_i32, 0_i32);
        for &codes_of_length in &self.count[1..] {
            code |= bits.read(1)? as i32;
            let count = i32::from(codes_of_length);
            if code - count < first {
                return Ok(self.sorted[(index + (code - first)) as usize] as usize);
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        Err(LzxError::BadHuffmanCode)
    }
}

struct BitReader<'a> {
    input: &'a [u8],
    position: usize,
    buffer: u32,
    bits: u32,
}

impl<'a> BitReader<'a> {
    fn new(input: &'a [u8]) -> Self {
        Self {
            input,
            position: 0,
            buffer: 0,
            bits: 0,
        }
    }

    fn fill(&mut self) -> Result<(), LzxError> {
        let word = self
            .input
            .get(self.position..self.position + 2)
            .ok_or(LzxError::InputExhausted)?;
        self.buffer |= u32::from(u16::from_le_bytes([word[0], word[1]])) << (16 - self.bits);
        self.position += 2;
        self.bits += 16;
        Ok(())
    }

    /// Reads up to 16 bits, most significant first.
    fn read(&mut self, count: u32) -> Result<u32, LzxError> {
        debug_assert!(count <= 16);
        if count == 0 {
            return Ok(0);
        }
        while self.bits < count {
            self.fill()?;
        }
        let value = self.buffer >> (32 - count);
        self.buffer <<= count;
        self.bits -= count;
        Ok(value)
    }

    fn read_wide(&mut self, count: u32) -> Result<u32, LzxError> {
        if count > 16 {
            let high = self.read(count - 16)?;
            Ok((high << 16) | self.read(16)?)
        } else {
            self.read(count)
        }
    }

    /// Drops the bits left in the current 16-bit word.
    fn align_word(&mut self) {
        let drop = self.bits & 15;
        self.buffer <<= drop;
        self.bits -= drop;
    }

    fn read_raw_u32(&mut self) -> Result<u32, LzxError> {
        // Called after `align_word`; any whole buffered words are un-read.
        while self.bits >= 16 {
            self.position -= 2;
            self.bits -= 16;
        }
        self.buffer = 0;
        self.bits = 0;
        let bytes = self
            .input
            .get(self.position..self.position + 4)
            .ok_or(LzxError::InputExhausted)?;
        self.position += 4;
        Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum BlockType {
    Verbatim,
    Aligned,
    Uncompressed,
}

pub struct LzxDecoder {
    window: Vec<u8>,
    window_mask: usize,
    window_position: usize,
    position_slots: usize,
    main_symbols: usize,
    position_base: Vec<u32>,
    extra_bits: Vec<u8>,
    repeat: [u32; 3],
    main_lengths: Vec<u8>,
    length_lengths: Vec<u8>,
    main_tree: Huffman,
    length_tree: Huffman,
    aligned_tree: Huffman,
    block_type: Option<BlockType>,
    block_remaining: usize,
    header_read: bool,
    intel_filesize: u32,
    intel_started: bool,
    frames_done: u32,
    stream_position: u64,
}

impl LzxDecoder {
    pub fn new(window_bits: u32) -> Result<Self, LzxError> {
        if !(15..=21).contains(&window_bits) {
            return Err(LzxError::InvalidWindowBits(window_bits));
        }
        // Slots per window size (MS-PATCH): 2^15:30, 16:32, 17:34, 18:36, 19:38, 20:42, 21:50.
        let position_slots = match window_bits {
            15 => 30,
            16 => 32,
            17 => 34,
            18 => 36,
            19 => 38,
            20 => 42,
            _ => 50,
        };
        let mut extra_bits = vec![0_u8; position_slots];
        let mut position_base = vec![0_u32; position_slots];
        let (mut base, mut extra) = (0_u32, 0_u32);
        for (slot, (slot_extra, slot_base)) in extra_bits
            .iter_mut()
            .zip(position_base.iter_mut())
            .enumerate()
        {
            *slot_extra = extra as u8;
            *slot_base = base;
            base += 1 << extra;
            if slot >= 3 && extra < 17 && slot % 2 == 1 {
                extra += 1;
            }
        }
        let main_symbols = NUM_CHARS + position_slots * 8;
        let window_size = 1_usize << window_bits;
        Ok(Self {
            window: vec![0; window_size],
            window_mask: window_size - 1,
            window_position: 0,
            position_slots,
            main_symbols,
            position_base,
            extra_bits,
            repeat: [1; 3],
            main_lengths: vec![0; main_symbols],
            length_lengths: vec![0; SECONDARY_LENGTHS],
            main_tree: Huffman::default(),
            length_tree: Huffman::default(),
            aligned_tree: Huffman::default(),
            block_type: None,
            block_remaining: 0,
            header_read: false,
            intel_filesize: 0,
            intel_started: false,
            frames_done: 0,
            stream_position: 0,
        })
    }

    /// Decodes one frame: `input` is the compressed chunk, `output_len` the
    /// number of bytes it produces (at most [`FRAME_SIZE`]).
    pub fn decode_frame(&mut self, input: &[u8], output_len: usize) -> Result<Vec<u8>, LzxError> {
        if output_len > FRAME_SIZE {
            return Err(LzxError::OutputTooLarge);
        }
        let mut bits = BitReader::new(input);
        if !self.header_read {
            self.header_read = true;
            if bits.read(1)? != 0 {
                let high = bits.read(16)?;
                let low = bits.read(16)?;
                self.intel_filesize = (high << 16) | low;
            }
        }
        let frame_start = self.window_position;
        let mut produced = 0_usize;
        while produced < output_len {
            if self.block_remaining == 0 {
                self.read_block_header(&mut bits)?;
            }
            let take = self.block_remaining.min(output_len - produced);
            match self.block_type {
                Some(BlockType::Uncompressed) => self.copy_raw(&mut bits, take)?,
                Some(kind) => self.decode_symbols(&mut bits, kind, take)?,
                None => return Err(LzxError::BadBlockType(0)),
            }
            self.block_remaining -= take;
            produced += take;
            if self.block_remaining == 0
                && self.block_type == Some(BlockType::Uncompressed)
                && take % 2 == 1
            {
                // Raw blocks are padded to a 16-bit boundary.
                bits.read_raw_padding()?;
            }
        }
        bits.align_word();
        let mut output = Vec::with_capacity(output_len);
        for index in 0..output_len {
            output.push(self.window[(frame_start + index) & self.window_mask]);
        }
        if self.intel_started
            && self.intel_filesize != 0
            && self.frames_done < 32768
            && output_len > 10
        {
            translate_e8(&mut output, self.stream_position, self.intel_filesize);
        }
        self.frames_done += 1;
        self.stream_position += output_len as u64;
        Ok(output)
    }

    fn read_block_header(&mut self, bits: &mut BitReader<'_>) -> Result<(), LzxError> {
        if self.block_type == Some(BlockType::Uncompressed) {
            // The previous raw block ended; resume on a word boundary.
            bits.align_word();
        }
        let kind = bits.read(3)?;
        let high = bits.read(16)?;
        let low = bits.read(8)?;
        self.block_remaining = ((high << 8) | low) as usize;
        match kind {
            1 | 2 => {
                if kind == 2 {
                    let mut lengths = [0_u8; ALIGNED_SYMBOLS];
                    for length in &mut lengths {
                        *length = bits.read(3)? as u8;
                    }
                    self.aligned_tree = Huffman::build(&lengths)?;
                }
                self.read_lengths(bits, 0, NUM_CHARS, true)?;
                let main_symbols = self.main_symbols;
                self.read_lengths(bits, NUM_CHARS, main_symbols, true)?;
                self.main_tree = Huffman::build(&self.main_lengths)?;
                if self.main_lengths[0xE8] != 0 {
                    self.intel_started = true;
                }
                self.read_lengths(bits, 0, SECONDARY_LENGTHS, false)?;
                self.length_tree = Huffman::build(&self.length_lengths)?;
                self.block_type = Some(if kind == 1 {
                    BlockType::Verbatim
                } else {
                    BlockType::Aligned
                });
            }
            3 => {
                self.intel_started = true;
                bits.align_word();
                for repeat in &mut self.repeat {
                    *repeat = bits.read_raw_u32()?;
                }
                self.block_type = Some(BlockType::Uncompressed);
            }
            other => return Err(LzxError::BadBlockType(other)),
        }
        Ok(())
    }

    /// Reads delta-coded code lengths for `lengths[first..last]` (main tree
    /// halves) or the whole length tree through the 20-symbol pre-tree.
    fn read_lengths(
        &mut self,
        bits: &mut BitReader<'_>,
        first: usize,
        last: usize,
        main: bool,
    ) -> Result<(), LzxError> {
        let mut pretree_lengths = [0_u8; PRETREE_SYMBOLS];
        for length in &mut pretree_lengths {
            *length = bits.read(4)? as u8;
        }
        let pretree = Huffman::build(&pretree_lengths)?;
        let lengths = if main {
            &mut self.main_lengths
        } else {
            &mut self.length_lengths
        };
        let mut index = first;
        while index < last {
            let symbol = pretree.decode(bits)?;
            let (run, value) = match symbol {
                17 => (4 + bits.read(4)? as usize, 0),
                18 => (20 + bits.read(5)? as usize, 0),
                19 => {
                    let run = 4 + bits.read(1)? as usize;
                    let coded = pretree.decode(bits)?;
                    if coded > 16 {
                        return Err(LzxError::BadHuffmanCode);
                    }
                    let previous = i32::from(lengths[index]);
                    (run, (previous - coded as i32 + 17).rem_euclid(17) as u8)
                }
                0..=16 => {
                    let previous = i32::from(lengths[index]);
                    (1, (previous - symbol as i32 + 17).rem_euclid(17) as u8)
                }
                _ => return Err(LzxError::BadHuffmanCode),
            };
            if index + run > last {
                return Err(LzxError::BadHuffmanTable);
            }
            for slot in &mut lengths[index..index + run] {
                *slot = value;
            }
            index += run;
        }
        Ok(())
    }

    fn copy_raw(&mut self, bits: &mut BitReader<'_>, count: usize) -> Result<(), LzxError> {
        // The raw bytes follow the three repeat offsets in the same word stream.
        for _ in 0..count {
            let byte = bits.read_raw_byte()?;
            self.window[self.window_position & self.window_mask] = byte;
            self.window_position = (self.window_position + 1) & self.window_mask;
        }
        Ok(())
    }

    fn decode_symbols(
        &mut self,
        bits: &mut BitReader<'_>,
        kind: BlockType,
        count: usize,
    ) -> Result<(), LzxError> {
        let mut remaining = count as isize;
        while remaining > 0 {
            let symbol = self.main_tree.decode(bits)?;
            if symbol < NUM_CHARS {
                self.window[self.window_position & self.window_mask] = symbol as u8;
                self.window_position = (self.window_position + 1) & self.window_mask;
                remaining -= 1;
                continue;
            }
            let element = symbol - NUM_CHARS;
            let mut length = element & 7;
            if length == 7 {
                length += self.length_tree.decode(bits)?;
            }
            length += MIN_MATCH;
            let slot = element >> 3;
            if slot >= self.position_slots {
                return Err(LzxError::BadMatch);
            }
            let offset = match slot {
                0 => self.repeat[0],
                1 => {
                    self.repeat.swap(0, 1);
                    self.repeat[0]
                }
                2 => {
                    self.repeat.swap(0, 2);
                    self.repeat[0]
                }
                _ => {
                    let extra = u32::from(self.extra_bits[slot]);
                    let base = self.position_base[slot] - 2;
                    let offset = if kind == BlockType::Aligned && extra >= 3 {
                        let verbatim = bits.read_wide(extra - 3)?;
                        let aligned = self.aligned_tree.decode(bits)? as u32;
                        base + (verbatim << 3) + aligned
                    } else if extra > 0 {
                        base + bits.read_wide(extra)?
                    } else {
                        1
                    };
                    self.repeat[2] = self.repeat[1];
                    self.repeat[1] = self.repeat[0];
                    self.repeat[0] = offset;
                    offset
                }
            };
            let offset = offset as usize;
            if offset == 0 || offset > self.window.len() || length as isize > remaining {
                return Err(LzxError::BadMatch);
            }
            for _ in 0..length {
                let source = self.window_position.wrapping_sub(offset) & self.window_mask;
                self.window[self.window_position & self.window_mask] = self.window[source];
                self.window_position = (self.window_position + 1) & self.window_mask;
            }
            remaining -= length as isize;
        }
        Ok(())
    }
}

impl BitReader<'_> {
    fn read_raw_byte(&mut self) -> Result<u8, LzxError> {
        let byte = *self
            .input
            .get(self.position)
            .ok_or(LzxError::InputExhausted)?;
        self.position += 1;
        Ok(byte)
    }

    fn read_raw_padding(&mut self) -> Result<(), LzxError> {
        self.input
            .get(self.position)
            .ok_or(LzxError::InputExhausted)?;
        self.position += 1;
        Ok(())
    }
}

/// Reverses the encoder's E8 (x86 CALL) relative-to-absolute translation.
fn translate_e8(frame: &mut [u8], stream_position: u64, filesize: u32) {
    let limit = frame.len() - 10;
    let mut index = 0_usize;
    while index < limit {
        if frame[index] != 0xE8 {
            index += 1;
            continue;
        }
        let current = stream_position as i64 + index as i64;
        let absolute = i32::from_le_bytes([
            frame[index + 1],
            frame[index + 2],
            frame[index + 3],
            frame[index + 4],
        ]);
        if i64::from(absolute) >= -current && i64::from(absolute) < i64::from(filesize) {
            let relative = if absolute >= 0 {
                absolute - current as i32
            } else {
                absolute + filesize as i32
            };
            frame[index + 1..index + 5].copy_from_slice(&relative.to_le_bytes());
        }
        index += 5;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Decodes the first folder of a Cabinet (LZX, window bits from the
    /// folder's compression type) into its uncompressed stream.
    fn decode_cab_folder(cab: &[u8]) -> Vec<u8> {
        let le16 = |at: usize| u16::from_le_bytes([cab[at], cab[at + 1]]) as usize;
        let le32 = |at: usize| u32::from_le_bytes(cab[at..at + 4].try_into().unwrap()) as usize;
        assert_eq!(&cab[..4], b"MSCF");
        let flags = le16(0x1E);
        let reserve_header = if flags & 4 != 0 { 4 + le16(0x24) } else { 0 };
        let folder_at = 0x24 + reserve_header;
        let data_offset = le32(folder_at);
        let data_blocks = le16(folder_at + 4);
        let compression = le16(folder_at + 6);
        assert_eq!(compression & 0xF, 3, "folder is not LZX");
        let window_bits = (compression >> 8) as u32;
        let mut decoder = LzxDecoder::new(window_bits).unwrap();
        let mut at = data_offset;
        let mut stream = Vec::new();
        for _ in 0..data_blocks {
            let compressed = le16(at + 4);
            let uncompressed = le16(at + 6);
            let chunk = &cab[at + 8..at + 8 + compressed];
            stream.extend(decoder.decode_frame(chunk, uncompressed).unwrap());
            at += 8 + compressed;
        }
        stream
    }

    /// Validation against real CABs: set XENIA_LZX_CAB to a Cabinet made with
    /// LZX and XENIA_LZX_EXPECTED to the concatenation of its files as
    /// extracted by `cabextract` (in cabinet order).
    #[test]
    fn decodes_a_real_lzx_cabinet_identically_to_cabextract() {
        let (Some(cab), Some(expected)) = (
            std::env::var_os("XENIA_LZX_CAB"),
            std::env::var_os("XENIA_LZX_EXPECTED"),
        ) else {
            eprintln!("skipped: XENIA_LZX_CAB / XENIA_LZX_EXPECTED not set");
            return;
        };
        let decoded = decode_cab_folder(&std::fs::read(cab).unwrap());
        let expected = std::fs::read(expected).unwrap();
        assert_eq!(decoded.len(), expected.len());
        assert!(
            decoded == expected,
            "decoded stream differs from cabextract"
        );
    }

    #[test]
    fn rejects_unsupported_window_sizes() {
        assert_eq!(
            LzxDecoder::new(14).err(),
            Some(LzxError::InvalidWindowBits(14))
        );
        assert_eq!(
            LzxDecoder::new(22).err(),
            Some(LzxError::InvalidWindowBits(22))
        );
    }
}
