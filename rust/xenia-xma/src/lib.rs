// SPDX-License-Identifier: LGPL-2.1-or-later
//
// Ported from FFmpeg's WMA Pro decoder (libavcodec/wmaprodec.c):
// Copyright (c) 2007 Baptiste Coudurier, Benjamin Larsson, Ulion
// Copyright (c) 2008 - 2011 Sascha Sommer, Benjamin Larsson
//
// This library is free software; you can redistribute it and/or modify it under the terms of
// the GNU Lesser General Public License as published by the Free Software Foundation; either
// version 2.1 of the License, or (at your option) any later version. See LICENSE.

//! XMA frame decoder: WMA Pro restricted to what the Xbox 360's audio hardware takes, which is
//! frames of 512 samples, one or two channels, with a 15-bit length prefix.

mod tables;
mod transform;

use std::sync::OnceLock;
use transform::Transform;

pub const SAMPLES_PER_FRAME: usize = 512;
/// Bits of the length that starts every frame. The length counts itself and the trailer bit.
pub const LENGTH_BITS: u32 = 15;

const MIN_SUBFRAME: usize = 128;
const MAX_SUBFRAMES: usize = 4;
const BLOCK_SIZES: usize = 3;
const MAX_BANDS: usize = 29;

/// Most significant bit first; reads zeros past the end.
struct Bits<'a> {
    data: &'a [u8],
    position: usize,
    end: usize,
}

impl Bits<'_> {
    fn peek32(&self) -> u32 {
        let byte = self.position / 8;
        let mut window = 0_u64;
        for index in 0..5 {
            window = window << 8 | u64::from(self.data.get(byte + index).copied().unwrap_or(0));
        }
        let value = (window >> (8 - self.position % 8)) as u32;
        match self.end.saturating_sub(self.position) {
            0 => 0,
            left @ 1..=31 => value & !(u32::MAX >> left),
            _ => value,
        }
    }

    fn take(&mut self, count: u32) -> u32 {
        if count == 0 {
            return 0;
        }
        let value = self.peek32() >> (32 - count);
        self.position += count as usize;
        value
    }

    fn flag(&mut self) -> bool {
        self.take(1) != 0
    }

    /// A magnitude of 8, 16, 24 or 31 bits.
    fn large_value(&mut self) -> u32 {
        let mut count = 8;
        if self.flag() {
            count += 8;
            if self.flag() {
                count += 8;
                if self.flag() {
                    count += 7;
                }
            }
        }
        self.take(count)
    }
}

/// A prefix code given as symbols and lengths in code order.
struct Code {
    /// Left-aligned first code word, symbol and length of each entry.
    entries: Vec<(u32, u16, u8)>,
    /// For each 8-bit prefix, the entry its smallest code word belongs to.
    start: [u16; 256],
}

impl Code {
    fn new(table: &[(u16, u8)]) -> Self {
        let mut next = 0_u64;
        let entries: Vec<_> = table
            .iter()
            .map(|&(symbol, length)| {
                let entry = (next as u32, symbol, length);
                next += 1 << (32 - u32::from(length));
                entry
            })
            .collect();
        let start = std::array::from_fn(|prefix| {
            let word = (prefix as u32) << 24;
            (entries.partition_point(|entry| entry.0 <= word) - 1) as u16
        });
        Self { entries, start }
    }

    fn read(&self, bits: &mut Bits<'_>) -> usize {
        let word = bits.peek32();
        let mut index = usize::from(self.start[(word >> 24) as usize]);
        while self
            .entries
            .get(index + 1)
            .is_some_and(|next| next.0 <= word)
        {
            index += 1;
        }
        let (_, symbol, length) = self.entries[index];
        bits.position += usize::from(length);
        usize::from(symbol)
    }
}

struct Shared {
    scale: Code,
    scale_run_level: Code,
    coefficients: [Code; 2],
    vector4: Code,
    vector2: Code,
    vector1: Code,
    /// For blocks of 512, 256 and 128 samples.
    transforms: [Transform; BLOCK_SIZES],
    windows: [Vec<f32>; BLOCK_SIZES],
}

fn shared() -> &'static Shared {
    static SHARED: OnceLock<Shared> = OnceLock::new();
    SHARED.get_or_init(|| Shared {
        scale: Code::new(&tables::SCALE),
        scale_run_level: Code::new(&tables::SCALE_RUN_LEVEL),
        coefficients: [
            Code::new(&tables::COEFFICIENTS_0),
            Code::new(&tables::COEFFICIENTS_1),
        ],
        vector4: Code::new(&tables::VECTOR_4),
        vector2: Code::new(&tables::VECTOR_2),
        vector1: Code::new(&tables::VECTOR_1),
        transforms: std::array::from_fn(|index| Transform::new(SAMPLES_PER_FRAME >> index)),
        windows: std::array::from_fn(|index| {
            let length = SAMPLES_PER_FRAME >> index;
            let step = std::f64::consts::PI / (2 * length) as f64;
            (0..length)
                .map(|at| ((at as f64 + 0.5) * step).sin() as f32)
                .collect()
        }),
    })
}

#[derive(Clone)]
struct Channel {
    previous_length: usize,
    subframes: [usize; MAX_SUBFRAMES],
    subframe_count: usize,
    current: usize,
    decoded: usize,
    coded: bool,
    quantizer: i32,
    reuse_scales: bool,
    scale_step: i32,
    /// The scale factors last transmitted and the resampled ones, swapped as new ones arrive.
    saved_scales: [[i32; MAX_BANDS]; 2],
    transmitted: usize,
    /// Which of `saved_scales` this subframe uses.
    active: usize,
    /// Block size the transmitted scale factors belong to.
    scale_table: usize,
    vector_coefficients: usize,
    /// Overlap of the previous frame, this frame, and the overlap for the next one.
    out: [f32; 2 * SAMPLES_PER_FRAME],
}

/// Decoder state of one stream.
pub struct FrameDecoder {
    channels: Vec<Channel>,
    /// Scale factor bands: edges per block size.
    bands: [Vec<usize>; BLOCK_SIZES],
    /// Band of block size `[y]` that covers band `[z]` of block size `[x]`.
    resample: [[[usize; MAX_BANDS]; BLOCK_SIZES]; BLOCK_SIZES],
    explicit_vector_count: bool,
    /// The first frame after a reset only fills the overlap.
    warm: bool,
}

/// Damage in the bit stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Corrupt;

impl FrameDecoder {
    pub fn new(sample_rate: u32, stereo: bool) -> Self {
        let mut bands: [Vec<usize>; BLOCK_SIZES] = Default::default();
        for (index, edges) in bands.iter_mut().enumerate() {
            let length = SAMPLES_PER_FRAME >> index;
            edges.push(0);
            for frequency in tables::CRITICAL_FREQUENCIES {
                let edge = ((length as u32 * 2 * frequency / sample_rate + 2) & !3) as usize;
                if edge > edges[edges.len() - 1] {
                    edges.push(edge);
                }
                if edge >= length {
                    break;
                }
            }
            let last = edges.len() - 1;
            edges[last] = length;
        }
        let mut resample = [[[0; MAX_BANDS]; BLOCK_SIZES]; BLOCK_SIZES];
        for (own, table) in resample.iter_mut().enumerate() {
            for (other, table) in table.iter_mut().enumerate() {
                for (band, edge) in bands[own].windows(2).enumerate() {
                    let middle = ((edge[0] + edge[1] - 1) << own) >> 1;
                    table[band] = bands[other][1..]
                        .iter()
                        .position(|edge| edge << other >= middle)
                        .unwrap_or(0);
                }
            }
        }
        let channel = Channel {
            previous_length: SAMPLES_PER_FRAME,
            subframes: [0; MAX_SUBFRAMES],
            subframe_count: 0,
            current: 0,
            decoded: 0,
            coded: false,
            quantizer: 0,
            reuse_scales: false,
            scale_step: 1,
            saved_scales: [[0; MAX_BANDS]; 2],
            transmitted: 0,
            active: 0,
            scale_table: 0,
            vector_coefficients: 0,
            out: [0.0; 2 * SAMPLES_PER_FRAME],
        };
        Self {
            channels: vec![channel; 1 + usize::from(stereo)],
            bands,
            resample,
            explicit_vector_count: false,
            warm: false,
        }
    }

    /// Decodes the frame that starts at a bit offset, `length` bits long. Returns the samples
    /// of each channel, nominally from -1 to 1, or nothing for the first frame of a stream.
    pub fn decode(
        &mut self,
        data: &[u8],
        offset: usize,
        length: usize,
    ) -> Result<Option<Vec<[f32; SAMPLES_PER_FRAME]>>, Corrupt> {
        let bits = &mut Bits {
            data,
            position: offset,
            end: offset + length,
        };
        bits.take(LENGTH_BITS);
        self.read_tiling(bits)?;
        // Post-processing transform, ignored.
        if self.channels.len() > 1 && bits.flag() && bits.flag() {
            bits.position += 4 * self.channels.len() * self.channels.len();
        }
        // Dynamic range compression gain, ignored.
        bits.take(8);
        // Samples to trim at the start and the end, which the hardware's users do themselves.
        if bits.flag() {
            for _ in 0..2 {
                if bits.flag() {
                    bits.take(10);
                }
            }
        }
        for channel in &mut self.channels {
            channel.decoded = 0;
            channel.current = 0;
            channel.reuse_scales = false;
        }
        while self
            .channels
            .iter()
            .any(|channel| channel.decoded < SAMPLES_PER_FRAME)
        {
            self.decode_subframe(bits)?;
        }
        let samples = self
            .channels
            .iter_mut()
            .map(|channel| {
                let mut samples = [0.0; SAMPLES_PER_FRAME];
                samples.copy_from_slice(&channel.out[..SAMPLES_PER_FRAME]);
                channel.out.copy_within(
                    SAMPLES_PER_FRAME..SAMPLES_PER_FRAME + SAMPLES_PER_FRAME / 2,
                    0,
                );
                samples
            })
            .collect();
        Ok(std::mem::replace(&mut self.warm, true).then_some(samples))
    }

    /// Reads how each channel's frame is split into subframes.
    fn read_tiling(&mut self, bits: &mut Bits<'_>) -> Result<(), Corrupt> {
        for channel in &mut self.channels {
            channel.subframe_count = 0;
        }
        let mut lengths = [0_usize; 2];
        let mut contains = [false; 2];
        let mut sharing = self.channels.len();
        let mut shortest = 0;
        let fixed = bits.flag();
        while shortest < SAMPLES_PER_FRAME {
            let last = shortest == SAMPLES_PER_FRAME - MIN_SUBFRAME;
            for index in 0..self.channels.len() {
                contains[index] =
                    lengths[index] == shortest && (fixed || sharing == 1 || last || bits.flag());
            }
            let length = if last {
                MIN_SUBFRAME
            } else if bits.flag() {
                SAMPLES_PER_FRAME >> (1 + bits.take(1))
            } else {
                SAMPLES_PER_FRAME
            };
            shortest += length;
            for (index, channel) in self.channels.iter_mut().enumerate() {
                if contains[index] {
                    if channel.subframe_count == MAX_SUBFRAMES {
                        return Err(Corrupt);
                    }
                    channel.subframes[channel.subframe_count] = length;
                    channel.subframe_count += 1;
                    lengths[index] += length;
                    if lengths[index] > SAMPLES_PER_FRAME {
                        return Err(Corrupt);
                    }
                } else if lengths[index] <= shortest {
                    if lengths[index] < shortest {
                        sharing = 0;
                        shortest = lengths[index];
                    }
                    sharing += 1;
                }
            }
        }
        Ok(())
    }

    fn decode_subframe(&mut self, bits: &mut Bits<'_>) -> Result<(), Corrupt> {
        // The next block: that of the channel with the fewest decoded samples.
        let next = self
            .channels
            .iter()
            .min_by_key(|channel| channel.decoded)
            .ok_or(Corrupt)?;
        if next.current >= next.subframe_count {
            return Err(Corrupt);
        }
        let (start, length) = (next.decoded, next.subframes[next.current]);
        let mut members = Vec::with_capacity(2);
        for (index, channel) in self.channels.iter_mut().enumerate() {
            if channel.decoded == start
                && channel.current < channel.subframe_count
                && channel.subframes[channel.current] == length
            {
                channel.decoded += length;
                members.push(index);
            }
        }
        let table = (SAMPLES_PER_FRAME / length).ilog2() as usize;
        let bands = self.bands[table].len() - 1;
        let offset = start + SAMPLES_PER_FRAME / 2;

        // Extended header: fill bits.
        if bits.flag() {
            let mut fill = bits.take(2);
            if fill == 0 {
                let count = bits.take(4);
                fill = bits.take(count) + 1;
            }
            if bits.position + fill as usize > bits.end {
                return Err(Corrupt);
            }
            bits.position += fill as usize;
        }
        if bits.flag() {
            return Err(Corrupt);
        }

        // Channel transform: which bands hold sum and difference.
        let mut joint: Option<[bool; MAX_BANDS]> = None;
        if self.channels.len() > 1 {
            if bits.flag() {
                return Err(Corrupt);
            }
            if members.len() == 2 {
                if bits.flag() {
                    if bits.flag() {
                        return Err(Corrupt);
                    }
                } else if bits.flag() {
                    joint = Some([true; MAX_BANDS]);
                } else {
                    let mut enabled = [false; MAX_BANDS];
                    for band in &mut enabled[..bands] {
                        *band = bits.flag();
                    }
                    joint = Some(enabled);
                }
            }
        }

        for &index in &members {
            self.channels[index].coded = bits.flag();
        }
        let any_coded = members.iter().any(|&index| self.channels[index].coded);
        if any_coded {
            self.read_header(bits, &members, length)?;
            for &index in &members {
                self.read_scales(bits, index, table)?;
            }
        }
        for &index in &members {
            let vectors_only = self.explicit_vector_count;
            let channel = &mut self.channels[index];
            let coefficients = &mut channel.out[offset..offset + length];
            coefficients.fill(0.0);
            if channel.coded && bits.position < bits.end {
                // Damage here only loses the rest of this block.
                let _ = read_coefficients(
                    bits,
                    coefficients,
                    channel.vector_coefficients,
                    vectors_only,
                );
            }
        }
        if any_coded {
            if let Some(enabled) = joint {
                self.undo_joint(&enabled, table, offset);
            }
            for &index in &members {
                let channel = &mut self.channels[index];
                let scales = &channel.saved_scales[channel.active][..bands];
                let highest = scales.iter().copied().max().unwrap_or(0);
                for (edge, scale) in self.bands[table].windows(2).zip(scales) {
                    let exponent = channel.quantizer - (highest - scale) * channel.scale_step;
                    let factor = 10_f64.powf(f64::from(exponent) / 20.0) as f32;
                    for value in &mut channel.out[offset + edge[0]..offset + edge[1]] {
                        *value *= factor;
                    }
                }
                shared().transforms[table].apply(&mut channel.out[offset..offset + length]);
            }
        }
        for &index in &members {
            let channel = &mut self.channels[index];
            overlap(&mut channel.out, offset, channel.previous_length, length);
            channel.previous_length = length;
            channel.current += 1;
        }
        Ok(())
    }

    /// Reads the extent of the vector coded part and the quantizers.
    fn read_header(
        &mut self,
        bits: &mut Bits<'_>,
        members: &[usize],
        length: usize,
    ) -> Result<(), Corrupt> {
        self.explicit_vector_count = bits.flag();
        let count_bits = (length.div_ceil(4)).ilog2() + 1;
        for &index in members {
            let count = if self.explicit_vector_count {
                bits.take(count_bits) as usize * 4
            } else {
                length
            };
            if count > length {
                return Err(Corrupt);
            }
            self.channels[index].vector_coefficients = count;
        }
        // Six signed bits, extended in steps of 31 at either end.
        let mut step = (bits.take(6) << 26) as i32 >> 26;
        let mut quantizer = 90 + step;
        if step == -32 || step == 31 {
            let positive = step == 31;
            let mut more = 0;
            while bits.position + 5 < bits.end {
                step = bits.take(5) as i32;
                if step != 31 {
                    break;
                }
                more += 31;
            }
            more += step;
            quantizer += if positive { more } else { -more };
        }
        if let [index] = members {
            self.channels[*index].quantizer = quantizer;
        } else {
            let modifier_bits = bits.take(3);
            for &index in members {
                let modifier = if bits.flag() {
                    bits.take(modifier_bits) as i32 + 1
                } else {
                    0
                };
                self.channels[index].quantizer = quantizer + modifier;
            }
        }
        Ok(())
    }

    fn read_scales(
        &mut self,
        bits: &mut Bits<'_>,
        index: usize,
        table: usize,
    ) -> Result<(), Corrupt> {
        let bands = self.bands[table].len() - 1;
        let channel = &mut self.channels[index];
        let target = 1 - channel.transmitted;
        channel.active = target;
        if channel.reuse_scales {
            let source = channel.saved_scales[channel.transmitted];
            let map = &self.resample[table][channel.scale_table];
            for (scale, from) in channel.saved_scales[target][..bands].iter_mut().zip(map) {
                *scale = source[*from];
            }
        }
        if channel.current != 0 && !bits.flag() {
            return Ok(());
        }
        let scales = &mut channel.saved_scales[target][..bands];
        if channel.reuse_scales {
            // Run-level coded differences to the resampled factors.
            let mut band = 0;
            while band < bands {
                let (skip, value, positive) = match shared().scale_run_level.read(bits) {
                    0 => {
                        let code = bits.take(14);
                        (code >> 1 & 0x1F, code >> 6, code & 1 != 0)
                    }
                    1 => break,
                    symbol => (
                        u32::from(tables::SCALE_RL_RUN[symbol]),
                        u32::from(tables::SCALE_RL_LEVEL[symbol]),
                        bits.flag(),
                    ),
                };
                band += skip as usize;
                let value = if positive {
                    value as i32
                } else {
                    -(value as i32)
                };
                *scales.get_mut(band).ok_or(Corrupt)? += value;
                band += 1;
            }
        } else {
            channel.scale_step = bits.take(2) as i32 + 1;
            let mut value = 45 / channel.scale_step;
            for scale in scales {
                value += shared().scale.read(bits) as i32 - 60;
                *scale = value;
            }
        }
        channel.transmitted = target;
        channel.scale_table = table;
        channel.reuse_scales = true;
        Ok(())
    }

    fn undo_joint(&mut self, enabled: &[bool; MAX_BANDS], table: usize, offset: usize) {
        let [left, right] = &mut self.channels[..] else {
            return;
        };
        for (edge, enabled) in self.bands[table].windows(2).zip(enabled) {
            let range = offset + edge[0]..offset + edge[1];
            for (a, b) in left.out[range.clone()]
                .iter_mut()
                .zip(&mut right.out[range])
            {
                (*a, *b) = if *enabled {
                    (*a - *b, *a + *b)
                } else {
                    (*a * (181.0 / 128.0), *b * (181.0 / 128.0))
                };
            }
        }
    }
}

/// Reads one block's quantized coefficients: vectors of four first, then runs and levels.
fn read_coefficients(
    bits: &mut Bits<'_>,
    out: &mut [f32],
    vector_coefficients: usize,
    vectors_only: bool,
) -> Result<(), Corrupt> {
    let shared = shared();
    let second = usize::from(bits.flag());
    let (runs, levels): (&[u16], &[f32]) = if second == 1 {
        (&tables::RUNS_1, &tables::LEVELS_1)
    } else {
        (&tables::RUNS_0, &tables::LEVELS_0)
    };
    let mut position = 0;
    let mut zeros = 0;
    let mut run_mode = false;
    while (vectors_only || !run_mode) && position + 3 < vector_coefficients {
        let mut values = [0_u32; 4];
        match shared.vector4.read(bits) {
            0 => {
                for pair in values.chunks_exact_mut(2) {
                    match shared.vector2.read(bits) {
                        0 => {
                            for value in pair {
                                *value = shared.vector1.read(bits) as u32;
                                if *value as usize == tables::VECTOR_1.len() - 1 {
                                    *value = value.saturating_add(bits.large_value());
                                }
                            }
                        }
                        symbol => {
                            let symbol = symbol as u32 - 1;
                            pair[0] = symbol >> 4;
                            pair[1] = symbol & 0xF;
                        }
                    }
                }
            }
            symbol => {
                let symbol = symbol as u32 - 1;
                values = [12, 8, 4, 0].map(|shift| symbol >> shift & 0xF);
            }
        }
        for value in values {
            if value != 0 {
                let magnitude = value as f32;
                out[position] = if bits.flag() { magnitude } else { -magnitude };
                zeros = 0;
            } else {
                zeros += 1;
                run_mode |= zeros > out.len() >> 8;
            }
            position += 1;
        }
    }
    let length = out.len();
    let skip_bits = (length - 1).ilog2() + 1;
    while position < length {
        let (run, level) = match shared.coefficients[second].read(bits) {
            0 => {
                let level = bits.large_value();
                let mut run = 0;
                if bits.flag() {
                    run = if !bits.flag() {
                        bits.take(2) + 1
                    } else if bits.flag() {
                        return Err(Corrupt);
                    } else {
                        bits.take(skip_bits) + 4
                    };
                }
                (run as usize, level as f32)
            }
            // End of block.
            1 => return Ok(()),
            symbol => (usize::from(runs[symbol]), levels[symbol]),
        };
        position += run;
        let positive = bits.flag();
        // The reference wraps an overlong run around before reporting it.
        out[position & (length - 1)] = if positive { level } else { -level };
        position += 1;
    }
    Ok(())
}

/// Joins a block to what precedes it with the window of the shorter of the two.
fn overlap(out: &mut [f32], offset: usize, previous: usize, length: usize) {
    let window_length = previous.min(length);
    let half = window_length / 2;
    let window = &shared().windows[(SAMPLES_PER_FRAME / window_length).ilog2() as usize];
    let start = offset - half;
    for index in 0..half {
        let (low, high) = (start + index, start + window_length - 1 - index);
        let (a, b) = (out[low], out[high]);
        let (rising, falling) = (window[index], window[window_length - 1 - index]);
        // `b` is read from the new block, whose first half mirrors its second.
        out[low] = a * falling - b * rising;
        out[high] = a * rising + b * falling;
    }
}
