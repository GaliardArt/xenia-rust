//! The XMA audio decoder block: 320 hardware contexts in physical memory, driven through
//! registers at 0x7FEA0000. A kick decodes at once, on the thread that wrote the register, so
//! the title always finds an idle decoder with its results in place. Follows Canary's
//! `xma_context_new.cc` and `xma_decoder.cc`.

use crate::memory::GuestAddress;
use crate::physical_memory::GPU_PHYSICAL_ALIAS_BASE;
use xenia_xma::{FrameDecoder, LENGTH_BITS, SAMPLES_PER_FRAME};

pub const REGISTER_BASE: u32 = 0x7FEA_0000;
pub const REGISTER_SIZE: u32 = 0x1_0000;
pub const CONTEXT_COUNT: usize = 320;
pub const CONTEXT_SIZE: usize = 64;

const CONTEXT_ARRAY: u32 = 0x600;
const CURRENT_CONTEXT: u32 = 0x606;
const KICK: u32 = 0x650;
const CLEAR: u32 = 0x6A0;
/// Registers per group, one bit per context.
const GROUP: u32 = (CONTEXT_COUNT / 32) as u32;

const PACKET_BYTES: usize = 2048;
const PACKET_BITS: usize = PACKET_BYTES * 8;
const HEADER_BITS: usize = 32;
const HEADER_BYTES: usize = HEADER_BITS / 8;
const DATA_BYTES: usize = PACKET_BYTES - HEADER_BYTES;
/// A first-frame offset beyond this means no frame begins in the packet.
const LAST_FRAME_START: usize = PACKET_BITS - HEADER_BITS;
const OUTPUT_BLOCK: usize = 256;
/// Output blocks (128 samples) in a frame of one channel.
const FRAME_BLOCKS: usize = SAMPLES_PER_FRAME * 2 / OUTPUT_BLOCK;
const SAMPLE_RATES: [u32; 4] = [24_000, 32_000, 44_100, 48_000];
/// `error_status` when a frame's continuation is missing.
const ERROR_INCOMPLETE: u32 = 4;

/// Guest memory by physical address. Both report whether the whole range was accessible.
pub trait PhysicalAccess {
    fn read(&self, address: u32, bytes: &mut [u8]) -> bool;
    fn write(&mut self, address: u32, bytes: &[u8]) -> bool;
}

impl PhysicalAccess for crate::address_space::GuestAddressSpace {
    fn read(&self, address: u32, bytes: &mut [u8]) -> bool {
        let address = GuestAddress(GPU_PHYSICAL_ALIAS_BASE | address & 0x1FFF_FFFF);
        match self.read_bytes_spanning(address, bytes.len()) {
            Ok(found) => {
                bytes.copy_from_slice(&found);
                true
            }
            Err(_) => false,
        }
    }

    fn write(&mut self, address: u32, bytes: &[u8]) -> bool {
        let address = GuestAddress(GPU_PHYSICAL_ALIAS_BASE | address & 0x1FFF_FFFF);
        self.write_bytes(address, bytes).is_ok()
    }
}

/// A bit field of the context block: word, lowest bit and width.
#[derive(Clone, Copy)]
pub struct Field(usize, u32, u32);

pub mod field {
    use super::Field;
    pub const LOOP_COUNT: Field = Field(0, 12, 8);
    pub const OUTPUT_BLOCK_COUNT: Field = Field(0, 22, 5);
    pub const OUTPUT_WRITE_OFFSET: Field = Field(0, 27, 5);
    pub const LOOP_SUBFRAME_END: Field = Field(1, 14, 3);
    pub const LOOP_SUBFRAME_SKIP: Field = Field(1, 17, 3);
    pub const SUBFRAME_DECODE_COUNT: Field = Field(1, 20, 4);
    pub const OUTPUT_PADDING: Field = Field(1, 24, 3);
    pub const SAMPLE_RATE: Field = Field(1, 27, 2);
    pub const IS_STEREO: Field = Field(1, 29, 1);
    pub const OUTPUT_VALID: Field = Field(1, 31, 1);
    pub const READ_OFFSET: Field = Field(2, 0, 26);
    pub const ERROR_STATUS: Field = Field(2, 26, 5);
    pub const LOOP_START: Field = Field(3, 0, 26);
    pub const LOOP_END: Field = Field(4, 0, 26);
    pub const PACKET_METADATA: Field = Field(4, 26, 5);
    pub const CURRENT_BUFFER: Field = Field(4, 31, 1);
    pub const OUTPUT_POINTER: Field = Field(7, 0, 32);
    pub const OUTPUT_READ_OFFSET: Field = Field(9, 0, 5);
    /// Of input buffers 0 and 1.
    pub const INPUT_VALID: [Field; 2] = [Field(0, 20, 1), Field(0, 21, 1)];
    pub const INPUT_PACKETS: [Field; 2] = [Field(0, 0, 12), Field(1, 0, 12)];
    pub const INPUT_POINTER: [Field; 2] = [Field(5, 0, 32), Field(6, 0, 32)];
}
use field::*;

/// The guest's view of a context, as sixteen big-endian words.
#[derive(Clone, Copy, Default)]
pub struct ContextData([u32; 16]);

impl ContextData {
    pub fn from_bytes(bytes: &[u8; CONTEXT_SIZE]) -> Self {
        let mut words = [0; 16];
        for (word, bytes) in words.iter_mut().zip(bytes.chunks_exact(4)) {
            *word = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
        }
        Self(words)
    }

    pub fn to_bytes(self) -> [u8; CONTEXT_SIZE] {
        let mut bytes = [0; CONTEXT_SIZE];
        for (bytes, word) in bytes.chunks_exact_mut(4).zip(self.0) {
            bytes.copy_from_slice(&word.to_be_bytes());
        }
        bytes
    }

    pub fn get(&self, Field(word, shift, width): Field) -> u32 {
        self.0[word] >> shift & (u32::MAX >> (32 - width))
    }

    pub fn set(&mut self, Field(word, shift, width): Field, value: u32) {
        let mask = (u32::MAX >> (32 - width)) << shift;
        self.0[word] = self.0[word] & !mask | value << shift & mask;
    }

    fn current(&self) -> usize {
        self.get(CURRENT_BUFFER) as usize
    }

    fn input_valid(&self, buffer: usize) -> bool {
        self.get(INPUT_VALID[buffer]) != 0
    }

    fn any_input(&self) -> bool {
        self.input_valid(0) || self.input_valid(1)
    }

    fn read_offset(&self) -> usize {
        self.get(READ_OFFSET) as usize
    }

    fn set_read_offset(&mut self, offset: usize) {
        self.set(READ_OFFSET, offset as u32);
    }

    /// Gives the current input buffer back to the title and turns to the other one.
    fn swap_input(&mut self) {
        let current = self.current();
        self.set(INPUT_VALID[current], 0);
        self.set(CURRENT_BUFFER, 1 - current as u32);
        self.set_read_offset(HEADER_BITS);
    }

    /// Reads a packet counted from the start of the current buffer; packets past its end are
    /// those of the other buffer.
    fn packet(&self, index: usize, memory: &dyn PhysicalAccess) -> Option<[u8; PACKET_BYTES]> {
        let (buffer, index) = self.locate(index)?;
        let mut packet = [0; PACKET_BYTES];
        let address = self.get(INPUT_POINTER[buffer]) + (index * PACKET_BYTES) as u32;
        memory.read(address, &mut packet).then_some(packet)
    }

    fn locate(&self, mut index: usize) -> Option<(usize, usize)> {
        let mut buffer = self.current();
        let count = self.get(INPUT_PACKETS[buffer]) as usize;
        if index >= count {
            buffer = 1 - buffer;
            index -= count;
        }
        let known = self.input_valid(buffer)
            && self.get(INPUT_POINTER[buffer]) != 0
            && index < self.get(INPUT_PACKETS[buffer]) as usize;
        known.then_some((buffer, index))
    }

    /// Bit offset, in its buffer, of the first frame that begins in or after a packet, or the
    /// start of the data when there is none.
    fn next_frame(&self, index: usize, memory: &dyn PhysicalAccess) -> usize {
        let Some((buffer, mut index)) = self.locate(index) else {
            return HEADER_BITS;
        };
        let count = self.get(INPUT_PACKETS[buffer]) as usize;
        while index < count {
            let mut header = [0; HEADER_BYTES];
            let address = self.get(INPUT_POINTER[buffer]) + (index * PACKET_BYTES) as u32;
            if !memory.read(address, &mut header) {
                break;
            }
            let first = first_frame(&header);
            if first <= LAST_FRAME_START {
                return index * PACKET_BITS + first;
            }
            if header[3] == 0xFF {
                break;
            }
            index += usize::from(header[3]) + 1;
        }
        HEADER_BITS
    }
}

/// Bit offset of the first frame that begins in a packet.
fn first_frame(packet: &[u8]) -> usize {
    (usize::from(packet[0] & 3) << 13 | usize::from(packet[1]) << 5 | usize::from(packet[2] >> 3))
        + HEADER_BITS
}

fn peek_length(data: &[u8], offset: usize) -> usize {
    let at = offset / 8;
    let window = (0..3).fold(0_u32, |window, index| {
        window << 8 | u32::from(data.get(at + index).copied().unwrap_or(0))
    });
    (window >> (24 - LENGTH_BITS as usize - offset % 8)) as usize & 0x7FFF
}

/// A frame's length in bits and whether it is the last to begin in its packet. The length is
/// zero when the packet ends within the length itself.
fn frame_in_packet(packet: &[u8], target: usize) -> (usize, bool) {
    let mut offset = first_frame(packet);
    let (mut count, mut found) = (0_usize, None);
    while offset < PACKET_BITS {
        if PACKET_BITS - offset < LENGTH_BITS as usize {
            if offset == target {
                found = Some((count, 0));
            }
            count += 1;
            break;
        }
        let length = peek_length(packet, offset);
        if length == 0 || length == 0x7FFF {
            break;
        }
        if offset == target {
            found = Some((count, length));
        }
        count += 1;
        offset += length;
        if offset > PACKET_BITS {
            break;
        }
        // The frame's last bit says whether another one follows.
        let last = offset - 1;
        if packet[last / 8] >> (7 - last % 8) & 1 == 0 {
            break;
        }
    }
    // XMA2 packets carry the number of frames, including one whose length is split.
    if packet[2] & 7 == 1 {
        let stated = usize::from(packet[0] >> 2);
        if stated > count {
            let (index, length) = found.unwrap_or((count, 0));
            return (length, index + 1 >= stated);
        }
    }
    let (index, length) = found.unwrap_or((0, 0));
    (length, index + 1 >= count)
}

/// What the hardware keeps between kicks.
#[derive(Default)]
struct Context {
    decoder: Option<(u32, bool, FrameDecoder)>,
    /// PCM of the current frame, and the part not yet written out.
    frame: Vec<u8>,
    blocks_left: usize,
    /// Blocks of this frame to output when it ends a loop (0: all).
    limit: usize,
    skip_at_loop_start: bool,
}

impl Context {
    fn summary(&self) -> String {
        let peak = self
            .frame
            .chunks_exact(2)
            .map(|sample| i16::from_be_bytes([sample[0], sample[1]]).unsigned_abs())
            .max();
        format!("blocks left {}, frame peak {peak:?}", self.blocks_left)
    }

    fn work(&mut self, data: &mut ContextData, memory: &mut dyn PhysicalAccess) {
        if data.get(OUTPUT_VALID) == 0 {
            return;
        }
        let capacity = data.get(OUTPUT_BLOCK_COUNT) as usize;
        if capacity == 0 {
            return;
        }
        let read = data.get(OUTPUT_READ_OFFSET) as usize % capacity;
        let mut write = data.get(OUTPUT_WRITE_OFFSET) as usize % capacity;
        // Equal offsets mean an empty ring: the title only asks when it has room.
        let mut free = (capacity + read - write - 1) % capacity + 1;
        let had_input = data.any_input();
        let consume_only = data.get(INPUT_PACKETS[0]) == 0 && data.get(INPUT_PACKETS[1]) == 0;
        if consume_only {
            if self.blocks_left == 0 {
                return;
            }
            self.output(data, memory, &mut write, &mut free);
            data.set(OUTPUT_WRITE_OFFSET, write as u32);
            if write == read {
                data.set(OUTPUT_VALID, 0);
            }
            return;
        }
        let needed =
            data.get(SUBFRAME_DECODE_COUNT).max(1) as usize + data.get(OUTPUT_PADDING) as usize;
        if needed > free {
            return;
        }
        while free >= needed {
            let (offset, buffer, pending) = (data.read_offset(), data.current(), self.blocks_left);
            self.decode(data, memory);
            self.output(data, memory, &mut write, &mut free);
            if self.blocks_left == 0 {
                let ended = !data.any_input() || data.get(ERROR_STATUS) == ERROR_INCOMPLETE;
                let stalled =
                    pending == 0 && data.read_offset() == offset && data.current() == buffer;
                if ended || stalled {
                    break;
                }
            }
        }
        if had_input {
            data.set(OUTPUT_WRITE_OFFSET, write as u32);
        } else if data.get(OUTPUT_WRITE_OFFSET) != data.get(OUTPUT_READ_OFFSET) {
            // Some titles take equal offsets as the sign of a starved decoder.
            data.set(OUTPUT_WRITE_OFFSET, data.get(OUTPUT_READ_OFFSET));
            data.set(OUTPUT_VALID, 0);
        }
        // The ring is full: the title has to hand it over again.
        if free == 0 && write == read {
            data.set(OUTPUT_VALID, 0);
        }
    }

    /// Writes the next blocks of the decoded frame into the output ring.
    fn output(
        &mut self,
        data: &ContextData,
        memory: &mut dyn PhysicalAccess,
        write: &mut usize,
        free: &mut usize,
    ) {
        if self.blocks_left == 0 {
            return;
        }
        let padding = data.get(OUTPUT_PADDING) as usize;
        let total = self.frame.len() / OUTPUT_BLOCK;
        let done = total - self.blocks_left;
        let mut count = self
            .blocks_left
            .min(data.get(SUBFRAME_DECODE_COUNT).max(1) as usize)
            .min(*free);
        if self.limit != 0 {
            if done >= self.limit {
                self.blocks_left = 0;
                self.limit = 0;
                *free = free.saturating_sub(padding);
                return;
            }
            count = count.min(self.limit - done);
        }
        let capacity = data.get(OUTPUT_BLOCK_COUNT) as usize;
        for block in done..done + count {
            let address = data.get(OUTPUT_POINTER) + (*write * OUTPUT_BLOCK) as u32;
            memory.write(address, &self.frame[block * OUTPUT_BLOCK..][..OUTPUT_BLOCK]);
            *write = (*write + 1) % capacity;
        }
        self.blocks_left -= count;
        *free -= count;
        if self.blocks_left == 0 {
            *free = free.saturating_sub(padding);
        }
    }

    /// Decodes the frame at the read offset, unless one is still being written out.
    fn decode(&mut self, data: &mut ContextData, memory: &dyn PhysicalAccess) {
        if self.blocks_left != 0 || !data.any_input() {
            return;
        }
        if !data.input_valid(data.current()) {
            data.swap_input();
        }
        let mut ends_loop = false;
        if data.get(LOOP_COUNT) != 0 {
            let edge = |field| (data.get(field) as usize).max(HEADER_BITS);
            if data.read_offset() == edge(LOOP_END) {
                ends_loop = true;
                data.set_read_offset(edge(LOOP_START));
                self.skip_at_loop_start = true;
                let count = data.get(LOOP_COUNT);
                if count != 255 {
                    data.set(LOOP_COUNT, count - 1);
                }
            }
        }
        let offset = data.read_offset().max(HEADER_BITS);
        data.set_read_offset(offset);
        let packet_count = data.get(INPUT_PACKETS[data.current()]) as usize;
        let index = offset / PACKET_BITS;
        if index >= packet_count {
            return;
        }
        let Some(packet) = data.packet(index, memory) else {
            data.set(ERROR_STATUS, ERROR_INCOMPLETE);
            return;
        };
        let skip = usize::from(packet[3]);
        if skip == 0xFF {
            // No frame begins here.
            let next = data.next_frame(index + 1, memory);
            if index + 1 >= packet_count || next == HEADER_BITS {
                data.swap_input();
            }
            data.set_read_offset(next);
            return;
        }
        // The tail of a frame whose beginning was lost.
        let at = (offset % PACKET_BITS).max(first_frame(&packet));
        if at >= PACKET_BITS {
            data.swap_input();
            return;
        }
        data.set_read_offset(index * PACKET_BITS + at);
        let next_index = index + skip + 1;
        let (mut length, last) = frame_in_packet(&packet, at);
        let mut bits = [0_u8; 2 * DATA_BYTES];
        bits[..DATA_BYTES].copy_from_slice(&packet[HEADER_BYTES..]);
        let start = at - HEADER_BITS;
        if length == 0 || length > PACKET_BITS - at {
            // The frame, or already its length, goes on in the next packet.
            let Some(next) = data.packet(next_index, memory) else {
                if length == 0 {
                    data.swap_input();
                } else {
                    data.set(ERROR_STATUS, ERROR_INCOMPLETE);
                }
                return;
            };
            bits[DATA_BYTES..].copy_from_slice(&next[HEADER_BYTES..]);
            if length == 0 {
                length = peek_length(&bits, start);
            }
            if length == 0x7FFF {
                data.set(ERROR_STATUS, ERROR_INCOMPLETE);
                return;
            }
        }
        if length <= LENGTH_BITS as usize {
            data.swap_input();
            return;
        }
        self.decode_frame(data, &bits, start, length, ends_loop);

        if !last {
            data.set_read_offset(index * PACKET_BITS + at + length);
            return;
        }
        let mut next = data.next_frame(next_index, memory);
        if next_index >= packet_count || next == HEADER_BITS {
            data.swap_input();
        }
        if next == HEADER_BITS && data.input_valid(data.current()) {
            let mut header = [0; HEADER_BYTES];
            if memory.read(data.get(INPUT_POINTER[data.current()]), &mut header) {
                next = first_frame(&header);
            }
            if next > LAST_FRAME_START {
                data.swap_input();
                return;
            }
        }
        data.set_read_offset(next);
    }

    fn decode_frame(
        &mut self,
        data: &ContextData,
        bits: &[u8],
        start: usize,
        length: usize,
        ends_loop: bool,
    ) {
        let rate = SAMPLE_RATES[data.get(SAMPLE_RATE) as usize];
        let stereo = data.get(IS_STEREO) != 0;
        let decoder = match &mut self.decoder {
            Some((known_rate, known_stereo, decoder))
                if *known_rate == rate && *known_stereo == stereo =>
            {
                decoder
            }
            slot => {
                let decoder = FrameDecoder::new(rate, stereo);
                &mut slot.insert((rate, stereo, decoder)).2
            }
        };
        let Ok(Some(channels)) = decoder.decode(bits, start, length) else {
            return;
        };
        self.frame.clear();
        for at in 0..SAMPLES_PER_FRAME {
            for channel in &channels {
                let sample = (channel[at] * 32767.0).round_ties_even() as i16;
                self.frame.extend_from_slice(&sample.to_be_bytes());
            }
        }
        let doubled = u32::from(stereo);
        self.blocks_left = FRAME_BLOCKS << doubled;
        self.limit = if ends_loop {
            (data.get(LOOP_SUBFRAME_END) as usize + 1) << doubled
        } else {
            0
        };
        if std::mem::take(&mut self.skip_at_loop_start) {
            let skip = (data.get(LOOP_SUBFRAME_SKIP) as usize) << doubled;
            if skip < self.blocks_left {
                self.blocks_left -= skip;
            }
        }
    }
}

/// `XENIA_XMA_TRACE=N` prints the first N kicks.
fn trace_limit() -> Option<u64> {
    static LIMIT: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
    *LIMIT.get_or_init(|| std::env::var("XENIA_XMA_TRACE").ok()?.parse().ok())
}

/// `XENIA_XMA_DUMP=DIRECTORY` keeps every input buffer (XMA packets, `.xma`) and what each
/// context decoded (16-bit big-endian, `.pcm`), to compare with another decoder.
fn dump_directory() -> Option<&'static std::path::Path> {
    static DIRECTORY: std::sync::OnceLock<Option<std::path::PathBuf>> = std::sync::OnceLock::new();
    DIRECTORY
        .get_or_init(|| std::env::var_os("XENIA_XMA_DUMP").map(Into::into))
        .as_deref()
}

fn dump(
    directory: &std::path::Path,
    index: usize,
    before: &ContextData,
    after: &ContextData,
    memory: &dyn PhysicalAccess,
) {
    use std::io::Write;
    let current = before.current();
    let address = before.get(INPUT_POINTER[current]);
    let name = format!(
        "{index:03}_{address:08X}_{}_{}",
        before.get(SAMPLE_RATE),
        before.get(IS_STEREO)
    );
    let packets = directory.join(format!("{name}.xma"));
    if before.input_valid(current) && !packets.exists() {
        let mut bytes = vec![0; before.get(INPUT_PACKETS[current]) as usize * PACKET_BYTES];
        if memory.read(address, &mut bytes) {
            let _ = std::fs::write(packets, bytes);
        }
    }
    let capacity = before.get(OUTPUT_BLOCK_COUNT).max(1);
    let mut block = before.get(OUTPUT_WRITE_OFFSET);
    let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(directory.join(format!("{name}.pcm")))
    else {
        return;
    };
    while block != after.get(OUTPUT_WRITE_OFFSET) {
        let mut bytes = [0; OUTPUT_BLOCK];
        memory.read(
            before.get(OUTPUT_POINTER) + block * OUTPUT_BLOCK as u32,
            &mut bytes,
        );
        let _ = file.write_all(&bytes);
        block = (block + 1) % capacity;
    }
}

/// The decoder block of a process.
pub struct XmaDecoder {
    contexts: Vec<Context>,
    allocated: Vec<bool>,
    /// Physical address of the context array; 0 until a title asks for a context.
    array: u32,
    next: u32,
    kicks: u64,
}

impl Default for XmaDecoder {
    fn default() -> Self {
        Self {
            contexts: (0..CONTEXT_COUNT).map(|_| Context::default()).collect(),
            allocated: vec![false; CONTEXT_COUNT],
            array: 0,
            next: 1,
            kicks: 0,
        }
    }
}

impl XmaDecoder {
    pub fn intersects(address: u32, length: usize) -> bool {
        let start = u64::from(address);
        start < u64::from(REGISTER_BASE + REGISTER_SIZE)
            && start + length as u64 > u64::from(REGISTER_BASE)
    }

    pub fn array(&self) -> u32 {
        self.array
    }

    pub fn set_array(&mut self, physical: u32) {
        self.array = physical;
    }

    /// Kicks that found work, for diagnostics.
    pub fn kicks(&self) -> u64 {
        self.kicks
    }

    /// Reserves a context and returns its physical address.
    pub fn allocate(&mut self) -> Option<u32> {
        let index = self.allocated.iter().position(|used| !used)?;
        self.allocated[index] = true;
        self.contexts[index] = Context::default();
        Some(self.array + (index * CONTEXT_SIZE) as u32)
    }

    pub fn index_of(&self, physical: u32) -> Option<usize> {
        let index = physical.checked_sub(self.array)? as usize / CONTEXT_SIZE;
        (self.array != 0 && index < CONTEXT_COUNT).then_some(index)
    }

    pub fn release(&mut self, index: usize) {
        self.allocated[index] = false;
        self.contexts[index] = Context::default();
    }

    /// Registers are little-endian, so a word the title stores arrives byte-swapped.
    pub fn read_register(&mut self, address: u32) -> u32 {
        match (address - REGISTER_BASE) / 4 {
            CONTEXT_ARRAY => self.array.swap_bytes(),
            CURRENT_CONTEXT => {
                // Rotates, so that nobody waits for a context to stop being the current one.
                let current = self.next;
                self.next = (current + 1) % CONTEXT_COUNT as u32;
                current.swap_bytes()
            }
            _ => 0,
        }
    }

    pub fn write_register(&mut self, address: u32, value: u32, memory: &mut dyn PhysicalAccess) {
        let register = (address - REGISTER_BASE) / 4;
        let contexts = value.swap_bytes();
        let selected = |group: u32| {
            let first = (register - group) as usize * 32;
            (0..32)
                .filter(move |bit| contexts >> bit & 1 != 0)
                .map(move |bit| first + bit)
        };
        if (KICK..KICK + GROUP).contains(&register) {
            for index in selected(KICK) {
                self.kick(index, memory);
            }
        } else if (CLEAR..CLEAR + GROUP).contains(&register) {
            for index in selected(CLEAR) {
                self.clear(index, memory);
            }
        }
        // Locking needs nothing: a kick has finished by the time the next write happens.
    }

    fn load(&self, index: usize, memory: &dyn PhysicalAccess) -> Option<ContextData> {
        let mut bytes = [0; CONTEXT_SIZE];
        let address = self.array + (index * CONTEXT_SIZE) as u32;
        (self.array != 0 && memory.read(address, &mut bytes))
            .then(|| ContextData::from_bytes(&bytes))
    }

    pub fn kick(&mut self, index: usize, memory: &mut dyn PhysicalAccess) {
        if let Some(mut data) = self.load(index, memory).filter(|_| self.allocated[index]) {
            let before = data;
            self.contexts[index].work(&mut data, memory);
            self.kicks += 1;
            if let Some(directory) = dump_directory() {
                dump(directory, index, &before, &data, memory);
            }
            if let Some(limit) = trace_limit()
                && self.kicks <= limit
            {
                eprintln!(
                    "xma: kick {} context {index}: {:08X?} -> {:08X?} {}",
                    self.kicks,
                    &before.0[..10],
                    &data.0[..10],
                    self.contexts[index].summary(),
                );
            }
            let address = self.array + (index * CONTEXT_SIZE) as u32;
            memory.write(address, &data.to_bytes());
        }
    }

    pub fn clear(&mut self, index: usize, memory: &mut dyn PhysicalAccess) {
        if let Some(mut data) = self.load(index, memory) {
            for field in INPUT_VALID {
                data.set(field, 0);
            }
            data.set(OUTPUT_VALID, 0);
            data.set_read_offset(HEADER_BITS);
            data.set(OUTPUT_READ_OFFSET, 0);
            data.set(OUTPUT_WRITE_OFFSET, 0);
            let address = self.array + (index * CONTEXT_SIZE) as u32;
            memory.write(address, &data.to_bytes());
            let context = &mut self.contexts[index];
            context.blocks_left = 0;
            context.limit = 0;
            context.skip_at_loop_start = false;
        }
    }
}
