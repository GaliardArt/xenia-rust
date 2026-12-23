//! Persistent 1x RGBA8 EDRAM sample state and conservative PM4 copy destination.
//! No guest RPTR/fence is advanced by this module. PM4's current memory API
//! lacks an atomic batch-write contract; only an explicitly transactional
//! guest-memory implementation may receive resolved words.

use crate::edram_tiled::{
    EdramColorError, EdramColorTarget, EdramTileImage, resolve_edram_tiles_to_guest,
    stage_edram_tile_image,
};
use crate::guest_color_target::{
    GuestColorLayout, GuestColorSurface, GuestColorWrite, PixelSample, StagedGuestColorResolve,
};

pub const RB_COPY_CONTROL: usize = 0x2318;
pub const RB_COPY_DEST_BASE: usize = 0x2319;
pub const RB_COPY_DEST_PITCH: usize = 0x231A;
pub const RB_COPY_DEST_INFO: usize = 0x231B;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PersistentEdramError {
    UnsupportedCopyCommand,
    UnsupportedCopyFormat,
    UnsupportedCopyEndian,
    UnsupportedCopyLayout,
    InvalidDestination,
    UnverifiedReadback,
    Edram(EdramColorError),
    AtomicWriteRejected,
    InvalidReadPointerWriteback,
}

#[derive(Clone, Debug, Default)]
pub struct PersistentEdramRgba8 {
    samples: crate::edram_tiled::SampleMap,
    generation: u64,
}

impl PersistentEdramRgba8 {
    /// Test-only stand-in for a future independently verified guest PM4
    /// EDRAM-clear command. Never compiled into production: a host diagnostic
    /// or caller-provided readback must not grant guest RT provenance.
    #[cfg(test)]
    pub(crate) fn seed_authenticated_black_clear_for_test(
        &mut self,
        target: EdramColorTarget,
        width: u32,
        height: u32,
    ) {
        let mut black = vec![0_u8; width as usize * height as usize * 4];
        for pixel in black.chunks_exact_mut(4) {
            pixel[3] = 255;
        }
        let staged = stage_edram_tile_image(target, width, height, &black).unwrap();
        self.samples = staged.samples;
        self.generation += 1;
    }

    /// Prepare an EDRAM color clear without publishing it. The caller
    /// must prove a genuine COPY-mode clear draw, commit the *previous*
    /// samples to physical memory plus RPTR atomically, then install this
    /// candidate. This method alone does not authenticate any PM4 operation.
    pub(crate) fn staged_full_black_clear(
        &self,
        target: EdramColorTarget,
        width: u32,
        height: u32,
    ) -> Result<Self, PersistentEdramError> {
        self.staged_color_clear(target, width, height, [0, 0, 0, 255])
    }

    /// Prepare a resolve-time color clear of the visible target with `rgba`.
    /// Same contract as [`Self::staged_full_black_clear`]: nothing is published
    /// until the caller commits the resolve's guest writes.
    pub(crate) fn staged_color_clear(
        &self,
        target: EdramColorTarget,
        width: u32,
        height: u32,
        rgba: [u8; 4],
    ) -> Result<Self, PersistentEdramError> {
        let size = usize::try_from(u64::from(width) * u64::from(height) * 4)
            .map_err(|_| PersistentEdramError::InvalidDestination)?;
        if size > 16 * 1024 * 1024 {
            return Err(PersistentEdramError::InvalidDestination);
        }
        let mut cleared = Vec::with_capacity(size);
        for _ in 0..size / 4 {
            cleared.extend_from_slice(&rgba);
        }
        let staged = stage_edram_tile_image(target, width, height, &cleared)
            .map_err(PersistentEdramError::Edram)?;
        let mut candidate = self.clone();
        candidate.samples.extend(staged.samples);
        candidate.generation = candidate
            .generation
            .checked_add(1)
            .ok_or(PersistentEdramError::InvalidDestination)?;
        Ok(candidate)
    }

    /// Prepare a first full guest overwrite without assuming any contents
    /// of previously uninitialized EDRAM. The caller must verify both VS
    /// coverage and EVERY Vulkan readback pixel independently, then atomically
    /// commit physical pixels + RPTR before publishing this new generation.
    pub(crate) fn staged_first_verified_overwrite(
        &self,
        target: EdramColorTarget,
        width: u32,
        height: u32,
        pixels: &[u8],
        expected: [u8; 4],
    ) -> Result<Self, PersistentEdramError> {
        if self.generation != 0
            || pixels.len() as u64 != u64::from(width) * u64::from(height) * 4
            || pixels.chunks_exact(4).any(|sample| sample != expected)
        {
            return Err(PersistentEdramError::UnverifiedReadback);
        }
        let staged = stage_edram_tile_image(target, width, height, pixels)
            .map_err(PersistentEdramError::Edram)?;
        let mut next = self.clone();
        next.samples.extend(staged.samples);
        next.generation = 1;
        Ok(next)
    }

    /// Prepare the first draw onto empty EDRAM when it wrote only part of the target: just the
    /// samples in `covered` (row-major, one flag per pixel, derived from geometry by the caller)
    /// become guest-owned; the rest stay absent instead of inheriting host clear colors.
    pub(crate) fn staged_first_verified_partial(
        &self,
        target: EdramColorTarget,
        width: u32,
        height: u32,
        pixels: &[u8],
        covered: &[bool],
    ) -> Result<Self, PersistentEdramError> {
        if self.generation != 0 {
            return Err(PersistentEdramError::UnverifiedReadback);
        }
        self.staged_merge_covered(target, width, height, pixels, covered)
    }

    /// Prepare a later draw: the samples in `covered` take the verified `pixels`; every other
    /// sample, present or absent, is left exactly as it is. The caller must have proven the
    /// covered set from geometry and every covered pixel from an independent reference.
    pub(crate) fn staged_merge_covered(
        &self,
        target: EdramColorTarget,
        width: u32,
        height: u32,
        pixels: &[u8],
        covered: &[bool],
    ) -> Result<Self, PersistentEdramError> {
        let count = width as usize * height as usize;
        if pixels.len() != count * 4
            || covered.len() != count
            || !covered.iter().any(|written| *written)
        {
            return Err(PersistentEdramError::UnverifiedReadback);
        }
        let mut next = self.clone();
        let mut written = vec![0_u64; (10 * 1024 * 1024 / 4_usize).div_ceil(64)];
        for y in 0..height {
            for x in 0..width {
                let index = y as usize * width as usize + x as usize;
                if !covered[index] {
                    continue;
                }
                let offset = target
                    .sample_offset(x, y)
                    .map_err(PersistentEdramError::Edram)?;
                let bit = (offset / 4) as usize;
                let seen = written[bit / 64] >> (bit % 64) & 1 != 0;
                written[bit / 64] |= 1 << (bit % 64);
                if seen {
                    // Two covered pixels sharing an EDRAM sample would be ambiguous.
                    return Err(PersistentEdramError::Edram(EdramColorError::AliasingTiles));
                }
                let sample: [u8; 4] = pixels[index * 4..index * 4 + 4]
                    .try_into()
                    .expect("RGBA8 pixel");
                next.samples.insert(offset, sample);
            }
        }
        next.generation = self
            .generation
            .checked_add(1)
            .ok_or(PersistentEdramError::InvalidDestination)?;
        Ok(next)
    }

    /// How many of the render target's visible samples hold guest-written data:
    /// `(present, total)`. Read-only; used to tell untouched EDRAM from a
    /// partially written range.
    pub fn coverage(
        &self,
        target: EdramColorTarget,
        width: u32,
        height: u32,
    ) -> Result<(u64, u64), PersistentEdramError> {
        let mut present = 0_u64;
        for y in 0..height {
            for x in 0..width {
                let offset = target
                    .sample_offset(x, y)
                    .map_err(PersistentEdramError::Edram)?;
                if self.samples.contains_key(&offset) {
                    present += 1;
                }
            }
        }
        Ok((present, u64::from(width) * u64::from(height)))
    }

    /// A copy in which every visible sample of `target` that was never written reads as
    /// transparent black. Hardware leaves such EDRAM undefined; this exists only for the
    /// opt-in `--lenient-edram` approximation and never touches samples that were written.
    pub fn with_unwritten_as_transparent_black(
        &self,
        target: EdramColorTarget,
        width: u32,
        height: u32,
    ) -> Result<Self, PersistentEdramError> {
        let mut filled = self.clone();
        for y in 0..height {
            for x in 0..width {
                let offset = target
                    .sample_offset(x, y)
                    .map_err(PersistentEdramError::Edram)?;
                if !filled.samples.contains_key(&offset) {
                    filled.samples.insert(offset, [0, 0, 0, 0]);
                }
            }
        }
        Ok(filled)
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn sample_at_offset(&self, offset: u32) -> Option<[u8; 4]> {
        self.samples.get(&offset).copied()
    }

    /// Materialize the exact visible guest EDRAM samples as tightly packed
    /// RGBA8 bytes for a subsequent Vulkan attachment upload. Missing or
    /// aliased tiles abort without synthesizing uninitialized guest pixels.
    /// This is a read-only snapshot; it does not advance EDRAM generation.
    pub fn read_visible_rgba8(
        &self,
        target: EdramColorTarget,
        width: u32,
        height: u32,
    ) -> Result<Vec<u8>, PersistentEdramError> {
        if width == 0 || height == 0 || width > target.pitch_pixels {
            return Err(PersistentEdramError::Edram(EdramColorError::InvalidExtent));
        }
        let capacity = usize::try_from(u64::from(width) * u64::from(height) * 4)
            .map_err(|_| PersistentEdramError::Edram(EdramColorError::InvalidExtent))?;
        let mut pixels = Vec::with_capacity(capacity);
        // One bit per 4-byte sample of the 10 MiB EDRAM detects an aliased offset.
        let mut seen = vec![0_u64; (10 * 1024 * 1024 / 4_usize).div_ceil(64)];
        for y in 0..height {
            for x in 0..width {
                let offset = target
                    .sample_offset(x, y)
                    .map_err(PersistentEdramError::Edram)?;
                let bit = (offset / 4) as usize;
                if seen[bit / 64] >> (bit % 64) & 1 != 0 {
                    return Err(PersistentEdramError::Edram(EdramColorError::AliasingTiles));
                }
                seen[bit / 64] |= 1 << (bit % 64);
                let sample = self
                    .samples
                    .get(&offset)
                    .ok_or(PersistentEdramError::Edram(EdramColorError::MissingSample))?;
                pixels.extend_from_slice(sample);
            }
        }
        Ok(pixels)
    }

    /// Stage, validate, then atomically replace the sparse persistent sample
    /// map. On malformed readback or ambiguous aliases, not one sample changes.
    pub fn store_verified(
        &mut self,
        target: EdramColorTarget,
        width: u32,
        height: u32,
        pixels: &[u8],
        proof: [PixelSample; 2],
    ) -> Result<u64, PersistentEdramError> {
        if proof[0].x == proof[1].x && proof[0].y == proof[1].y
            || (proof[0].rgba == proof[1].rgba && !crate::gpu_draw_bridge::lenient_approximations())
        {
            return Err(PersistentEdramError::UnverifiedReadback);
        }
        for sample in proof {
            if sample.x >= width || sample.y >= height {
                return Err(PersistentEdramError::UnverifiedReadback);
            }
            let at = (sample.y as usize * width as usize + sample.x as usize) * 4;
            if pixels.get(at..at + 4) != Some(sample.rgba.as_slice()) {
                return Err(PersistentEdramError::UnverifiedReadback);
            }
        }
        let staged = stage_edram_tile_image(target, width, height, pixels)
            .map_err(PersistentEdramError::Edram)?;
        let next = self
            .generation
            .checked_add(1)
            .ok_or(PersistentEdramError::InvalidDestination)?;
        let mut replacement = self.samples.clone();
        replacement.extend(staged.samples);
        self.samples = replacement;
        self.generation = next;
        Ok(next)
    }

    /// Resolve a previously stored rectangle, not the input GPU readback.
    /// Missing tiles are errors; no implicit zero-fill or invented pixels.
    pub fn resolve_persistent(
        &self,
        target: EdramColorTarget,
        destination: GuestColorSurface,
        proof: [PixelSample; 2],
    ) -> Result<StagedGuestColorResolve, PersistentEdramError> {
        let mut samples = crate::edram_tiled::SampleMap::new();
        for y in 0..destination.height {
            for x in 0..destination.width {
                let offset = target
                    .sample_offset(x, y)
                    .map_err(PersistentEdramError::Edram)?;
                let value = self
                    .samples
                    .get(&offset)
                    .ok_or(PersistentEdramError::Edram(EdramColorError::MissingSample))?;
                if samples.insert(offset, *value).is_some() {
                    return Err(PersistentEdramError::Edram(EdramColorError::AliasingTiles));
                }
            }
        }
        resolve_edram_tiles_to_guest(
            &EdramTileImage {
                target,
                width: destination.width,
                height: destination.height,
                samples,
            },
            destination,
            proof,
        )
        .map_err(PersistentEdramError::Edram)
    }

    /// Single all-or-nothing operation for an explicitly transactional guest
    /// memory backend. Both persistent EDRAM and guest memory remain unchanged
    /// if proof, copy registers, surface resolve or batch commit fails.
    /// This method is diagnostic and does not retire any PM4 packet.
    pub fn persist_resolve_and_commit<M: AtomicGuestColorMemory>(
        &mut self,
        request: GuestColorCommitRequest<'_>,
        memory: &mut M,
    ) -> Result<u64, PersistentEdramError> {
        let GuestColorCommitRequest {
            target,
            registers,
            width,
            height,
            readback,
            proof,
        } = request;
        let destination = decode_copy_destination(registers, width, height)?;
        let mut candidate = self.clone();
        let generation = candidate.store_verified(target, width, height, readback, proof)?;
        let plan = candidate.resolve_persistent(target, destination, proof)?;
        writeback_guest_resolve(&plan, memory)?;
        *self = candidate;
        Ok(generation)
    }

    /// Stage the already independently verified diagnostic resolve, then
    /// atomically publish the guest pixels and RPTR in one physical batch.
    /// The EDRAM generation is installed ONLY after the batch succeeds.
    ///
    /// This method intentionally takes the diagnostic proof contract: it is
    /// not callable as PM4 completion evidence until Vulkan provides an
    /// independently verified, guest-derived rendering result. Never invent
    /// PixelSample values from the readback itself.
    pub fn persist_resolve_and_commit_with_rptr<M: AtomicGuestColorMemory>(
        &mut self,
        request: GuestColorCommitRequest<'_>,
        memory: &mut M,
        rptr_address: u32,
        next_read_index: u32,
    ) -> Result<u64, PersistentEdramError> {
        let destination =
            decode_copy_destination(request.registers, request.width, request.height)?;
        let mut candidate = self.clone();
        let generation = candidate.store_verified(
            request.target,
            request.width,
            request.height,
            request.readback,
            request.proof,
        )?;
        let plan = candidate.resolve_persistent(request.target, destination, request.proof)?;
        writeback_guest_resolve_with_rptr(&plan, memory, rptr_address, next_read_index)?;
        *self = candidate;
        Ok(generation)
    }
}

/// Borrowed inputs for an atomic EDRAM+guest-memory diagnostic writeback.
pub struct GuestColorCommitRequest<'a> {
    pub target: EdramColorTarget,
    pub registers: &'a [u32],
    pub width: u32,
    pub height: u32,
    pub readback: &'a [u8],
    pub proof: [PixelSample; 2],
}

/// The Xenos destination base register is in 4 KiB pages. Decode the supported
/// 2D-tiled, non-array, unsigned normalized RGBA8 copy destination. Other copy
/// control combinations remain unsupported until separately implemented.
pub fn decode_copy_destination(
    registers: &[u32],
    width: u32,
    height: u32,
) -> Result<GuestColorSurface, PersistentEdramError> {
    let control = *registers
        .get(RB_COPY_CONTROL)
        .ok_or(PersistentEdramError::InvalidDestination)?;
    // Copy command must be raw resolve (0) with source RT0, sample 0,
    // no clears. All unknown / reserved control bits fail closed.
    if control != 0 {
        return Err(PersistentEdramError::UnsupportedCopyCommand);
    }
    decode_copy_destination_layout(registers, width, height)
}

/// The destination half of [`decode_copy_destination`]: base, pitch and
/// RB_COPY_DEST_INFO only. The caller owns the validation of RB_COPY_CONTROL
/// (command, source, clears).
pub fn decode_copy_destination_layout(
    registers: &[u32],
    width: u32,
    height: u32,
) -> Result<GuestColorSurface, PersistentEdramError> {
    let base = *registers
        .get(RB_COPY_DEST_BASE)
        .ok_or(PersistentEdramError::InvalidDestination)?;
    let pitch = *registers
        .get(RB_COPY_DEST_PITCH)
        .ok_or(PersistentEdramError::InvalidDestination)?;
    let info = *registers
        .get(RB_COPY_DEST_INFO)
        .ok_or(PersistentEdramError::InvalidDestination)?;
    // Format ColorFormat::k_8_8_8_8 = 6, unsigned normalized number = 0.
    // No endian conversion, array/slice, component swap or exponent bias.
    if info & 7 != 0 {
        return Err(PersistentEdramError::UnsupportedCopyEndian);
    }
    if ((info >> 7) & 63) != 6 || ((info >> 13) & 7) != 0 {
        return Err(PersistentEdramError::UnsupportedCopyFormat);
    }
    const COPY_DEST_SWAP: u32 = 1 << 24;
    if info & !((63 << 7) | COPY_DEST_SWAP) != 0 {
        return Err(PersistentEdramError::UnsupportedCopyLayout);
    }
    let pitch_pixels = pitch & 0x3fff;
    let height_pixels = (pitch >> 16) & 0x3fff;
    if width == 0 || height == 0 || pitch_pixels < width || height_pixels < height {
        return Err(PersistentEdramError::InvalidDestination);
    }
    // RB_COPY_DEST_BASE is the destination's physical byte address.
    if base & 0xFFF != 0 {
        return Err(PersistentEdramError::InvalidDestination);
    }
    let physical_base = base;
    let pitch_bytes = pitch_pixels
        .checked_mul(4)
        .ok_or(PersistentEdramError::InvalidDestination)?;
    let result = GuestColorSurface {
        physical_base,
        width,
        height,
        pitch_bytes,
        layout: if info & COPY_DEST_SWAP != 0 {
            GuestColorLayout::TiledBgra8
        } else {
            GuestColorLayout::TiledRgba8
        },
    };
    crate::guest_color_target::validate_guest_color_surface(result)
        .map_err(|_| PersistentEdramError::InvalidDestination)?;
    Ok(result)
}

/// A guest-memory implementation must either commit *all* words or commit
/// none. The existing PM4 per-word callback cannot satisfy this guarantee.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AtomicGuestWriteError {
    Rejected,
}

pub trait AtomicGuestColorMemory {
    fn commit_words_atomically(
        &mut self,
        writes: &[GuestColorWrite],
    ) -> Result<(), AtomicGuestWriteError>;
}

pub fn writeback_guest_resolve<M: AtomicGuestColorMemory>(
    resolve: &StagedGuestColorResolve,
    memory: &mut M,
) -> Result<(), PersistentEdramError> {
    writeback_guest_resolve_inner(resolve, memory, None)
}

/// Atomically publish an independently proven resolve and the next PM4 RPTR.
/// This is a *commit primitive*, not a source of evidence: callers may not
/// bypass the independent pixel proof or use diagnostic pixels to retire PM4.
pub fn writeback_guest_resolve_with_rptr<M: AtomicGuestColorMemory>(
    resolve: &StagedGuestColorResolve,
    memory: &mut M,
    rptr_address: u32,
    next_read_index: u32,
) -> Result<(), PersistentEdramError> {
    writeback_guest_resolve_inner(resolve, memory, Some((rptr_address, next_read_index)))
}

fn writeback_guest_resolve_inner<M: AtomicGuestColorMemory>(
    resolve: &StagedGuestColorResolve,
    memory: &mut M,
    rptr: Option<(u32, u32)>,
) -> Result<(), PersistentEdramError> {
    if resolve.writes.is_empty() {
        return Err(PersistentEdramError::InvalidDestination);
    }
    // Verify that the write list is ordered, covers the whole rectangle and
    // lies at exactly the expected pitches before letting memory see it.
    crate::guest_color_target::validate_guest_color_surface(resolve.surface)
        .map_err(|_| PersistentEdramError::InvalidDestination)?;
    if resolve.writes.len() != (resolve.surface.width as usize) * (resolve.surface.height as usize)
    {
        return Err(PersistentEdramError::InvalidDestination);
    }
    for (index, write) in resolve.writes.iter().enumerate() {
        let x = index as u32 % resolve.surface.width;
        let y = index as u32 / resolve.surface.width;
        let addr = resolve.surface.pixel_address(x, y);
        if u64::from(write.physical_address) != addr {
            return Err(PersistentEdramError::InvalidDestination);
        }
    }
    // A write plan is not proof by itself: recheck both independently
    // identified foreground/background samples against the exact BE words
    // that the batch will commit. Forged/stale sample proofs fail closed.
    let samples = resolve.verified_samples;
    if (samples[0].x == samples[1].x && samples[0].y == samples[1].y)
        || (samples[0].rgba == samples[1].rgba && !crate::gpu_draw_bridge::lenient_approximations())
    {
        return Err(PersistentEdramError::UnverifiedReadback);
    }
    for sample in samples {
        if sample.x >= resolve.surface.width || sample.y >= resolve.surface.height {
            return Err(PersistentEdramError::UnverifiedReadback);
        }
        let index = sample.y as usize * resolve.surface.width as usize + sample.x as usize;
        if resolve.writes[index].value.to_be_bytes() != sample.rgba {
            return Err(PersistentEdramError::UnverifiedReadback);
        }
    }
    // Stage the full batch *before* touching the memory backend. RPTR must
    // not alias any color word and must be a valid aligned guest physical
    // dword. There can be no second, fallible write after this commit.
    let mut writes = resolve.writes.clone();
    if let Some((address, value)) = rptr {
        if address & 3 != 0
            || address > 0x1fff_fffc
            || writes.iter().any(|write| write.physical_address == address)
        {
            return Err(PersistentEdramError::InvalidReadPointerWriteback);
        }
        writes.push(GuestColorWrite {
            physical_address: address,
            value,
        });
    }
    memory
        .commit_words_atomically(&writes)
        .map_err(|_| PersistentEdramError::AtomicWriteRejected)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edram_tiled::decode_edram_color_target;

    #[derive(Default)]
    struct Memory {
        words: std::collections::BTreeMap<u32, u32>,
        reject: bool,
    }
    impl AtomicGuestColorMemory for Memory {
        fn commit_words_atomically(
            &mut self,
            writes: &[GuestColorWrite],
        ) -> Result<(), AtomicGuestWriteError> {
            if self.reject {
                return Err(AtomicGuestWriteError::Rejected);
            }
            let mut next = self.words.clone();
            for write in writes {
                next.insert(write.physical_address, write.value);
            }
            self.words = next;
            Ok(())
        }
    }
    fn registers() -> Vec<u32> {
        let mut r = vec![0; RB_COPY_DEST_INFO + 1];
        r[crate::edram_tiled::RB_SURFACE_INFO] = 80;
        r[crate::edram_tiled::RB_COLOR_INFO] = 17;
        r[RB_COPY_DEST_BASE] = 0x2000;
        // Xenos 2D tiled surfaces require a pitch aligned to 32 pixels.
        r[RB_COPY_DEST_PITCH] = 32 | (2 << 16);
        r[RB_COPY_DEST_INFO] = 6 << 7;
        r
    }
    fn proof() -> [PixelSample; 2] {
        [
            PixelSample {
                x: 0,
                y: 0,
                rgba: [0, 0, 0, 255],
            },
            PixelSample {
                x: 1,
                y: 0,
                rgba: [255, 255, 255, 255],
            },
        ]
    }
    fn pixels() -> [u8; 16] {
        [
            0, 0, 0, 255, 255, 255, 255, 255, 10, 20, 30, 255, 50, 60, 70, 255,
        ]
    }

    #[test]
    fn a_partial_first_draw_owns_only_the_samples_it_wrote() {
        let registers = registers();
        let target = decode_edram_color_target(&registers).unwrap();
        // 2x2 target; only the bottom row (pixels 2 and 3) was written.
        let pixels = [
            32, 64, 96, 128, 32, 64, 96, 128, 10, 20, 30, 255, 50, 60, 70, 255,
        ];
        let covered = [false, false, true, true];
        let empty = PersistentEdramRgba8::default();
        let next = empty
            .staged_first_verified_partial(target, 2, 2, &pixels, &covered)
            .unwrap();
        assert_eq!(next.generation(), 1);
        assert_eq!(next.coverage(target, 2, 2), Ok((2, 4)));
        let offset = |x, y| target.sample_offset(x, y).unwrap();
        assert_eq!(next.sample_at_offset(offset(0, 1)), Some([10, 20, 30, 255]));
        assert_eq!(next.sample_at_offset(offset(1, 1)), Some([50, 60, 70, 255]));
        assert_eq!(
            next.sample_at_offset(offset(0, 0)),
            None,
            "the sentinel is not guest data"
        );
        // An uncovered pixel is never readable as if it were guest data.
        assert_eq!(
            next.read_visible_rgba8(target, 2, 2),
            Err(PersistentEdramError::Edram(EdramColorError::MissingSample))
        );
        // Nothing covered, a size mismatch, or non-empty EDRAM are refused.
        assert!(
            empty
                .staged_first_verified_partial(target, 2, 2, &pixels, &[false; 4])
                .is_err()
        );
        assert!(
            empty
                .staged_first_verified_partial(target, 2, 2, &pixels, &covered[..3])
                .is_err()
        );
        assert!(
            next.staged_first_verified_partial(target, 2, 2, &pixels, &covered)
                .is_err()
        );
    }

    #[test]
    fn persistent_samples_restore_exact_visible_pixels_without_mutation() {
        let mut state = PersistentEdramRgba8::default();
        let registers = registers();
        let target = decode_edram_color_target(&registers).unwrap();
        let pixels = [
            0, 0, 0, 255, 255, 255, 255, 255, 10, 20, 30, 255, 50, 60, 70, 255,
        ];
        let proof = [
            PixelSample {
                x: 0,
                y: 0,
                rgba: [0, 0, 0, 255],
            },
            PixelSample {
                x: 1,
                y: 0,
                rgba: [255, 255, 255, 255],
            },
        ];
        assert_eq!(
            state.read_visible_rgba8(target, 2, 2),
            Err(PersistentEdramError::Edram(EdramColorError::MissingSample))
        );
        state.store_verified(target, 2, 2, &pixels, proof).unwrap();
        let generation = state.generation();
        assert_eq!(state.read_visible_rgba8(target, 2, 2), Ok(pixels.to_vec()));
        assert_eq!(state.generation(), generation);
        assert_eq!(
            state.read_visible_rgba8(target, 3, 2),
            Err(PersistentEdramError::Edram(EdramColorError::MissingSample))
        );
        assert_eq!(state.generation(), generation);
    }

    #[test]
    fn persistent_tiles_survive_multiple_submissions_and_resolve_to_copy_registers() {
        let r = registers();
        let t = decode_edram_color_target(&r).unwrap();
        let mut state = PersistentEdramRgba8::default();
        assert_eq!(state.store_verified(t, 2, 2, &pixels(), proof()), Ok(1));
        assert_eq!(
            state.sample_at_offset(t.sample_offset(1, 0).unwrap()),
            Some([255, 255, 255, 255])
        );
        let dst = decode_copy_destination(&r, 2, 2).unwrap();
        assert_eq!(dst.physical_base, 0x2000);
        assert_eq!(dst.pitch_bytes, 128);
        let plan = state.resolve_persistent(t, dst, proof()).unwrap();
        let mut mem = Memory::default();
        writeback_guest_resolve(&plan, &mut mem).unwrap();
        assert_eq!(mem.words[&0x2000], 0x0000_00ff);
        assert_eq!(mem.words[&0x2004], 0xffff_ffff);
        assert_eq!(mem.words[&0x2010], 0x0a14_1eff);
        let updated = [
            1, 2, 3, 255, 255, 255, 255, 255, 10, 20, 30, 255, 50, 60, 70, 255,
        ];
        let new_proof = [
            PixelSample {
                x: 0,
                y: 0,
                rgba: [1, 2, 3, 255],
            },
            proof()[1],
        ];
        assert_eq!(state.store_verified(t, 2, 2, &updated, new_proof), Ok(2));
        assert_eq!(
            state.sample_at_offset(t.sample_offset(0, 0).unwrap()),
            Some([1, 2, 3, 255])
        );
    }

    #[test]
    fn copy_dest_swap_decodes_to_argb_guest_memory() {
        let mut r = registers();
        r[RB_COPY_DEST_INFO] |= 1 << 24;
        let surface = decode_copy_destination(&r, 2, 2).unwrap();
        assert_eq!(surface.layout, GuestColorLayout::TiledBgra8);
        let mut state = PersistentEdramRgba8::default();
        state
            .store_verified(
                decode_edram_color_target(&r).unwrap(),
                2,
                2,
                &pixels(),
                proof(),
            )
            .unwrap();
        let plan = state
            .resolve_persistent(decode_edram_color_target(&r).unwrap(), surface, proof())
            .unwrap();
        assert_eq!(plan.writes[0].value, 0x0000_00ff);
        assert_eq!(plan.writes[2].physical_address, 0x2010);
        assert_eq!(plan.writes[2].value, 0x1e14_0aff);
    }

    #[test]
    fn bad_pixels_and_aliases_roll_back_persistent_tiles() {
        let r = registers();
        let t = decode_edram_color_target(&r).unwrap();
        let mut state = PersistentEdramRgba8::default();
        state.store_verified(t, 2, 2, &pixels(), proof()).unwrap();
        let before = state.samples.clone();
        let mut corrupted = pixels();
        corrupted[4] = 0;
        assert_eq!(
            state.store_verified(t, 2, 2, &corrupted, proof()),
            Err(PersistentEdramError::UnverifiedReadback)
        );
        assert_eq!(state.generation(), 1);
        assert_eq!(state.samples, before);
        let big = vec![0; 80 * 16 * (crate::edram_tiled::EDRAM_TILE_COUNT as usize + 1) * 4];
        assert_eq!(
            state.store_verified(
                t,
                80,
                16 * (crate::edram_tiled::EDRAM_TILE_COUNT + 1),
                &big,
                proof()
            ),
            Err(PersistentEdramError::UnverifiedReadback)
        );
        assert_eq!(state.samples, before);
    }

    #[test]
    fn physical_resolve_and_rptr_commit_as_one_batch_or_not_at_all() {
        let regs = registers();
        let target = decode_edram_color_target(&regs).unwrap();
        let mut edram = PersistentEdramRgba8::default();
        let mut memory = Memory::default();
        memory.words.insert(0x10000, 0xfeed_cafe);
        let readback = pixels();
        let request = || GuestColorCommitRequest {
            target,
            registers: &regs,
            width: 2,
            height: 2,
            readback: &readback,
            proof: proof(),
        };
        // Rejection preserves *both* physical memory and EDRAM residency.
        memory.reject = true;
        assert_eq!(
            edram.persist_resolve_and_commit_with_rptr(request(), &mut memory, 0x10000, 2),
            Err(PersistentEdramError::AtomicWriteRejected)
        );
        assert_eq!(memory.words.len(), 1);
        assert_eq!(memory.words[&0x10000], 0xfeed_cafe);
        assert_eq!(edram.generation(), 0);
        memory.reject = false;
        assert_eq!(
            edram.persist_resolve_and_commit_with_rptr(request(), &mut memory, 0x10000, 2),
            Ok(1)
        );
        assert_eq!(memory.words[&0x10000], 2);
        assert_eq!(memory.words[&0x2000], 0x0000_00ff);
        assert_eq!(memory.words[&0x2004], 0xffff_ffff);
        assert_eq!(memory.words[&0x2010], 0x0a14_1eff);
        assert_eq!(edram.generation(), 1);
    }

    #[test]
    fn invalid_rptr_or_forged_proof_cannot_commit_color_or_generation() {
        let regs = registers();
        let target = decode_edram_color_target(&regs).unwrap();
        let mut edram = PersistentEdramRgba8::default();
        let mut memory = Memory::default();
        for address in [0x2000, 0x10001, 0x2000_0000] {
            assert_eq!(
                edram.persist_resolve_and_commit_with_rptr(
                    GuestColorCommitRequest {
                        target,
                        registers: &regs,
                        width: 2,
                        height: 2,
                        readback: &pixels(),
                        proof: proof(),
                    },
                    &mut memory,
                    address,
                    2,
                ),
                Err(PersistentEdramError::InvalidReadPointerWriteback)
            );
            assert_eq!(edram.generation(), 0);
            assert!(memory.words.is_empty());
        }
        let mut forged = proof();
        forged[0].rgba = [7, 7, 7, 7];
        assert_eq!(
            edram.persist_resolve_and_commit_with_rptr(
                GuestColorCommitRequest {
                    target,
                    registers: &regs,
                    width: 2,
                    height: 2,
                    readback: &pixels(),
                    proof: forged,
                },
                &mut memory,
                0x10000,
                2,
            ),
            Err(PersistentEdramError::UnverifiedReadback)
        );
        assert!(memory.words.is_empty());
        assert_eq!(edram.generation(), 0);
    }

    #[test]
    fn rejected_atomic_guest_memory_commit_does_not_write_partially() {
        let r = registers();
        let t = decode_edram_color_target(&r).unwrap();
        let mut state = PersistentEdramRgba8::default();
        state.store_verified(t, 2, 2, &pixels(), proof()).unwrap();
        let mut plan = state
            .resolve_persistent(t, decode_copy_destination(&r, 2, 2).unwrap(), proof())
            .unwrap();
        let mut mem = Memory {
            reject: true,
            ..Memory::default()
        };
        mem.words.insert(0x2000, 0x1234_5678);
        assert_eq!(
            writeback_guest_resolve(&plan, &mut mem),
            Err(PersistentEdramError::AtomicWriteRejected)
        );
        assert_eq!(mem.words.len(), 1);
        assert_eq!(mem.words[&0x2000], 0x1234_5678);
        plan.writes[1].physical_address += 4;
        mem.reject = false;
        assert_eq!(
            writeback_guest_resolve(&plan, &mut mem),
            Err(PersistentEdramError::InvalidDestination)
        );
        assert_eq!(mem.words.len(), 1);
        let mut forged = state
            .resolve_persistent(t, decode_copy_destination(&r, 2, 2).unwrap(), proof())
            .unwrap();
        forged.writes[1].value ^= 0x0100_0000;
        assert_eq!(
            writeback_guest_resolve(&forged, &mut mem),
            Err(PersistentEdramError::UnverifiedReadback)
        );
        assert_eq!(mem.words[&0x2000], 0x1234_5678);
    }

    #[test]
    fn rejects_unsupported_register_modes_and_nonresident_tiles() {
        let mut r = registers();
        r[RB_COPY_DEST_INFO] = 7 << 7;
        assert_eq!(
            decode_copy_destination(&r, 2, 2),
            Err(PersistentEdramError::UnsupportedCopyFormat)
        );
        r[RB_COPY_DEST_INFO] = (6 << 7) | 1;
        assert_eq!(
            decode_copy_destination(&r, 2, 2),
            Err(PersistentEdramError::UnsupportedCopyEndian)
        );
        r[RB_COPY_DEST_INFO] = 6 << 7;
        r[RB_COPY_CONTROL] = 1;
        assert_eq!(
            decode_copy_destination(&r, 2, 2),
            Err(PersistentEdramError::UnsupportedCopyCommand)
        );
        r[RB_COPY_CONTROL] = 0;
        r[RB_COPY_DEST_BASE] = 0x2000_0000;
        assert_eq!(
            decode_copy_destination(&r, 2, 2),
            Err(PersistentEdramError::InvalidDestination)
        );
        r[RB_COPY_DEST_BASE] = 0x2000;
        let t = decode_edram_color_target(&r).unwrap();
        assert_eq!(
            PersistentEdramRgba8::default().resolve_persistent(
                t,
                decode_copy_destination(&r, 2, 2).unwrap(),
                proof()
            ),
            Err(PersistentEdramError::Edram(EdramColorError::MissingSample))
        );
    }
    #[test]
    fn atomic_guest_rejection_rolls_back_both_state_and_memory() {
        let r = registers();
        let target = decode_edram_color_target(&r).unwrap();
        let mut state = PersistentEdramRgba8::default();
        let mut memory = Memory {
            reject: true,
            ..Memory::default()
        };
        memory.words.insert(0x2000, 0xdead_beef);
        assert_eq!(
            state.persist_resolve_and_commit(
                GuestColorCommitRequest {
                    target,
                    registers: &r,
                    width: 2,
                    height: 2,
                    readback: &pixels(),
                    proof: proof()
                },
                &mut memory
            ),
            Err(PersistentEdramError::AtomicWriteRejected)
        );
        assert_eq!(state.generation(), 0);
        assert!(state.samples.is_empty());
        assert_eq!(memory.words.len(), 1);
        assert_eq!(memory.words[&0x2000], 0xdead_beef);
        memory.reject = false;
        assert_eq!(
            state.persist_resolve_and_commit(
                GuestColorCommitRequest {
                    target,
                    registers: &r,
                    width: 2,
                    height: 2,
                    readback: &pixels(),
                    proof: proof()
                },
                &mut memory
            ),
            Ok(1)
        );
        assert_eq!(state.generation(), 1);
        assert_eq!(memory.words[&0x2000], 0x0000_00ff);
        assert_eq!(memory.words[&0x2010], 0x0a14_1eff);
    }

    #[test]
    fn invalid_copy_registers_reject_before_modifying_edram() {
        let mut registers = registers();
        let target = decode_edram_color_target(&registers).unwrap();
        let mut state = PersistentEdramRgba8::default();
        let mut memory = Memory::default();
        registers[RB_COPY_DEST_INFO] |= 1;
        assert_eq!(
            state.persist_resolve_and_commit(
                GuestColorCommitRequest {
                    target,
                    registers: &registers,
                    width: 2,
                    height: 2,
                    readback: &pixels(),
                    proof: proof()
                },
                &mut memory
            ),
            Err(PersistentEdramError::UnsupportedCopyEndian)
        );
        assert_eq!(state.generation(), 0);
        assert!(memory.words.is_empty());
    }
}
