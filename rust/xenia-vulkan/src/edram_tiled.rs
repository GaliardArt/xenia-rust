//! Xenos 32-bit color EDRAM tile addressing and restricted resolve planning.
//! The 80x16 sample tiles occupy 5120 bytes, with 2048 periodically addressed
//! tiles. Only the exact 1x MSAA RGBA8 color-format subset is implemented.
//! This builds a CPU-side representation from *verified* Vulkan readback, not
//! an emulation of physical EDRAM residency or PM4 completion.

use crate::guest_color_target::{
    GuestColorResolveError, GuestColorSurface, PixelSample, StagedGuestColorResolve,
    stage_guest_color_resolve, validate_guest_color_surface,
};

pub const RB_SURFACE_INFO: usize = 0x2000;
pub const RB_COLOR_INFO: usize = 0x2001;
pub const EDRAM_TILE_WIDTH: u32 = 80;
pub const EDRAM_TILE_HEIGHT: u32 = 16;
pub const EDRAM_TILE_COUNT: u32 = 2048;
pub const EDRAM_TILE_BYTES: u32 = EDRAM_TILE_WIDTH * EDRAM_TILE_HEIGHT * 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EdramColorError {
    MissingRegister,
    InvalidSurfacePitch,
    UnsupportedMsaa,
    UnsupportedFormat,
    UnsupportedExponentBias,
    InvalidExtent,
    AliasingTiles,
    Readback(GuestColorResolveError),
    MissingSample,
    PixelMismatch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EdramColorTarget {
    pub base_tile: u32,
    pub pitch_pixels: u32,
    pub pitch_tiles: u32,
    pub format: u8,
}

/// Decode actual Xenos RB_SURFACE_INFO/RB_COLOR_INFO register bitfields.
/// color_base_bit_11 is ignored by the physical 11-bit periodic addressing.
/// RB_COLOR[1-3]_INFO and additional RTs are not implemented here.
pub fn decode_edram_color_target(registers: &[u32]) -> Result<EdramColorTarget, EdramColorError> {
    let surface = *registers
        .get(RB_SURFACE_INFO)
        .ok_or(EdramColorError::MissingRegister)?;
    let color = *registers
        .get(RB_COLOR_INFO)
        .ok_or(EdramColorError::MissingRegister)?;
    let mut pitch = surface & 0x3fff;
    let msaa = (surface >> 16) & 3;
    if pitch == 0 {
        return Err(EdramColorError::InvalidSurfacePitch);
    }
    // EXPERIMENT: with the lenient launcher flag MSAA is approximated as 1x (one sample per
    // pixel at the surface's own size); the EDRAM image stays internally consistent.
    if msaa != 0 && !crate::gpu_draw_bridge::lenient_approximations() {
        return Err(EdramColorError::UnsupportedMsaa);
    }
    // 4x MSAA stores two samples per pixel horizontally, so the pitch in samples doubles; the
    // lenient 1x approximation then covers the same sample grid (e.g. 640 -> 1280 wide).
    if msaa == 2 {
        pitch *= 2;
    }
    let mut format = ((color >> 16) & 0xf) as u8;
    // k_8_8_8_8 only; reject gamma, 64bpp, packed formats and others. EXPERIMENT: with the
    // lenient launcher flag the other 32-bit-per-pixel formats (gamma 8888, 2_10_10_10 and its
    // float variants) are approximated as plain 8888 of the same size: the picture is only
    // approximately right, but the EDRAM layout and the resolve stay consistent.
    if format != 0 {
        if crate::gpu_draw_bridge::lenient_approximations() && matches!(format, 1 | 2 | 3 | 8) {
            format = 0;
        } else {
            return Err(EdramColorError::UnsupportedFormat);
        }
    }
    // signed 6-bit exponent bias; any nonzero needs component conversion.
    if ((color >> 20) & 0x3f) != 0 {
        return Err(EdramColorError::UnsupportedExponentBias);
    }
    Ok(EdramColorTarget {
        base_tile: color & 0x7ff,
        pitch_pixels: pitch,
        pitch_tiles: pitch.div_ceil(EDRAM_TILE_WIDTH),
        format,
    })
}

impl EdramColorTarget {
    /// Byte position of one 32-bit RGBA8 color sample in periodic 10MiB EDRAM.
    /// The 1x MSAA, 32bpp tile layout is row-major within a 80x16 sample tile.
    pub fn sample_offset(&self, x: u32, y: u32) -> Result<u32, EdramColorError> {
        if x >= self.pitch_pixels {
            return Err(EdramColorError::InvalidExtent);
        }
        let tile_x = x / EDRAM_TILE_WIDTH;
        let tile_y = y / EDRAM_TILE_HEIGHT;
        let tile = (u64::from(self.base_tile)
            + u64::from(tile_y) * u64::from(self.pitch_tiles)
            + u64::from(tile_x))
            % u64::from(EDRAM_TILE_COUNT);
        let intra = (y % EDRAM_TILE_HEIGHT) * EDRAM_TILE_WIDTH + x % EDRAM_TILE_WIDTH;
        Ok(tile as u32 * EDRAM_TILE_BYTES + intra * 4)
    }
}

/// Preflight the complete visible render target before recording Vulkan work.
/// Restricting the visible rectangle to unique 80x16 tiles prevents the
/// periodic 2048-tile EDRAM address space from aliasing unrelated pixels.
/// This is a conservative 1x RGBA8 subset, not arbitrary Xenos tiling.
pub fn validate_edram_target_extent(
    registers: &[u32],
    width: u32,
    height: u32,
) -> Result<EdramColorTarget, EdramColorError> {
    let target = decode_edram_color_target(registers)?;
    if width == 0 || height == 0 || width > target.pitch_pixels {
        return Err(EdramColorError::InvalidExtent);
    }
    let cols = width.div_ceil(EDRAM_TILE_WIDTH);
    let rows = height.div_ceil(EDRAM_TILE_HEIGHT);
    let total_tiles = u64::from(cols) * u64::from(rows);
    if total_tiles > u64::from(EDRAM_TILE_COUNT) {
        return Err(EdramColorError::AliasingTiles);
    }
    let mut occupied = std::collections::BTreeSet::new();
    for tile_y in 0..rows {
        for tile_x in 0..cols {
            let index = (u64::from(target.base_tile)
                + u64::from(tile_y) * u64::from(target.pitch_tiles)
                + u64::from(tile_x))
                % u64::from(EDRAM_TILE_COUNT);
            if !occupied.insert(index as u32) {
                return Err(EdramColorError::AliasingTiles);
            }
        }
    }
    Ok(target)
}

const SAMPLES_PER_TILE: usize = (EDRAM_TILE_WIDTH * EDRAM_TILE_HEIGHT) as usize;

#[derive(Clone, PartialEq, Eq)]
struct SampleTile {
    values: Box<[[u8; 4]; SAMPLES_PER_TILE]>,
    present: [u64; SAMPLES_PER_TILE.div_ceil(64)],
    count: u32,
}

impl SampleTile {
    fn new() -> Self {
        Self {
            values: Box::new([[0; 4]; SAMPLES_PER_TILE]),
            present: [0; SAMPLES_PER_TILE.div_ceil(64)],
            count: 0,
        }
    }
}

/// Sparse EDRAM sample storage keyed by byte offset (a multiple of 4), one lazily allocated
/// block per 80x16 tile. A drop-in for the `BTreeMap<u32, [u8; 4]>` it replaces: the tree made a
/// 1280x720 frame cost millions of node operations.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct SampleMap {
    tiles: Vec<Option<SampleTile>>,
    len: usize,
}

impl std::fmt::Debug for SampleMap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "SampleMap({} samples)", self.len)
    }
}

impl SampleMap {
    pub fn new() -> Self {
        Self::default()
    }

    fn split(offset: u32) -> (usize, usize) {
        (
            (offset / EDRAM_TILE_BYTES) as usize,
            ((offset % EDRAM_TILE_BYTES) / 4) as usize,
        )
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn get(&self, offset: &u32) -> Option<&[u8; 4]> {
        let (tile, index) = Self::split(*offset);
        let tile = self.tiles.get(tile)?.as_ref()?;
        (tile.present[index / 64] >> (index % 64) & 1 != 0).then(|| &tile.values[index])
    }

    pub fn contains_key(&self, offset: &u32) -> bool {
        self.get(offset).is_some()
    }

    /// Stores a sample and returns the one it replaced, like `BTreeMap::insert`.
    pub fn insert(&mut self, offset: u32, value: [u8; 4]) -> Option<[u8; 4]> {
        let (tile, index) = Self::split(offset);
        if self.tiles.len() <= tile {
            self.tiles.resize_with(tile + 1, || None);
        }
        let block = self.tiles[tile].get_or_insert_with(SampleTile::new);
        let bit = 1_u64 << (index % 64);
        let was_present = block.present[index / 64] & bit != 0;
        let old = was_present.then(|| block.values[index]);
        block.values[index] = value;
        block.present[index / 64] |= bit;
        if !was_present {
            block.count += 1;
            self.len += 1;
        }
        old
    }

    /// Merges `other` into `self`; its samples replace equal offsets.
    pub fn extend(&mut self, other: SampleMap) {
        for (tile_index, tile) in other.tiles.iter().enumerate() {
            let Some(tile) = tile else { continue };
            for index in 0..SAMPLES_PER_TILE {
                if tile.present[index / 64] >> (index % 64) & 1 != 0 {
                    self.insert(
                        tile_index as u32 * EDRAM_TILE_BYTES + index as u32 * 4,
                        tile.values[index],
                    );
                }
            }
        }
    }
}

impl std::ops::Index<&u32> for SampleMap {
    type Output = [u8; 4];

    fn index(&self, offset: &u32) -> &[u8; 4] {
        self.get(offset).expect("sample present")
    }
}

/// A sparse, fully bounded EDRAM tile image staged from RGBA8 readback.
/// Entries have EDRAM byte offsets, not guest physical addresses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EdramTileImage {
    pub target: EdramColorTarget,
    pub width: u32,
    pub height: u32,
    pub samples: SampleMap,
}

pub fn stage_edram_tile_image(
    target: EdramColorTarget,
    width: u32,
    height: u32,
    pixels: &[u8],
) -> Result<EdramTileImage, EdramColorError> {
    if width == 0 || height == 0 || width > target.pitch_pixels {
        return Err(EdramColorError::InvalidExtent);
    }
    let byte_len = u64::from(width) * u64::from(height) * 4;
    if byte_len != pixels.len() as u64 {
        return Err(EdramColorError::InvalidExtent);
    }
    // A wrapped tile that aliases an earlier pixel makes this source
    // representation ambiguous: reject rather than silently overwrite.
    let mut samples = SampleMap::new();
    for y in 0..height {
        for x in 0..width {
            let offset = target.sample_offset(x, y)?;
            let index = (u64::from(y) * u64::from(width) + u64::from(x)) as usize * 4;
            let rgba: [u8; 4] = pixels[index..index + 4].try_into().expect("four bytes");
            if samples.insert(offset, rgba).is_some() {
                return Err(EdramColorError::AliasingTiles);
            }
        }
    }
    Ok(EdramTileImage {
        target,
        width,
        height,
        samples,
    })
}

/// Copy supported tile samples to a verified *linear* guest memory write plan.
/// This function writes neither guest memory nor the PM4 completion state.
pub fn resolve_edram_tiles_to_guest(
    image: &EdramTileImage,
    destination: GuestColorSurface,
    proof: [PixelSample; 2],
) -> Result<StagedGuestColorResolve, EdramColorError> {
    validate_guest_color_surface(destination).map_err(EdramColorError::Readback)?;
    if image.width != destination.width || image.height != destination.height {
        return Err(EdramColorError::InvalidExtent);
    }
    let mut rgba = Vec::with_capacity(image.samples.len() * 4);
    for y in 0..image.height {
        for x in 0..image.width {
            let offset = image.target.sample_offset(x, y)?;
            let value = image
                .samples
                .get(&offset)
                .ok_or(EdramColorError::MissingSample)?;
            rgba.extend_from_slice(value);
        }
    }
    stage_guest_color_resolve(destination, &rgba, proof).map_err(EdramColorError::Readback)
}

/// Cross-check the tile resolve against an independently verified linear
/// readback before exposing the write plan to diagnostics.
pub fn stage_verified_edram_color_resolve(
    registers: &[u32],
    source_rgba: &[u8],
    destination: GuestColorSurface,
    proof: [PixelSample; 2],
) -> Result<StagedGuestColorResolve, EdramColorError> {
    let reference = stage_guest_color_resolve(destination, source_rgba, proof)
        .map_err(EdramColorError::Readback)?;
    let target = validate_edram_target_extent(registers, destination.width, destination.height)?;
    let tile_image =
        stage_edram_tile_image(target, destination.width, destination.height, source_rgba)?;
    let resolved = resolve_edram_tiles_to_guest(&tile_image, destination, proof)?;
    if reference.writes != resolved.writes {
        return Err(EdramColorError::PixelMismatch);
    }
    Ok(resolved)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::guest_color_target::GuestColorLayout;

    fn regs(pitch: u32, color: u32) -> Vec<u32> {
        let mut r = vec![0; RB_COLOR_INFO + 1];
        r[RB_SURFACE_INFO] = pitch;
        r[RB_COLOR_INFO] = color;
        r
    }

    fn destination() -> GuestColorSurface {
        GuestColorSurface {
            physical_base: 0x1000,
            width: 2,
            height: 2,
            pitch_bytes: 16,
            layout: GuestColorLayout::LinearRgba8,
        }
    }
    fn pixels() -> [u8; 16] {
        [
            0, 0, 0, 255, 255, 255, 255, 255, 10, 20, 30, 255, 50, 60, 70, 255,
        ]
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

    #[test]
    fn decodes_real_bitfields_and_tile_pitch() {
        let target = decode_edram_color_target(&regs(161, 2047 | (1 << 11))).unwrap();
        assert_eq!(target.pitch_pixels, 161);
        assert_eq!(target.pitch_tiles, 3);
        assert_eq!(target.base_tile, 2047);
        assert_eq!(target.sample_offset(0, 0), Ok(2047 * EDRAM_TILE_BYTES));
        assert_eq!(target.sample_offset(80, 0), Ok(0));
        assert_eq!(target.sample_offset(160, 0), Ok(EDRAM_TILE_BYTES));
        assert_eq!(target.sample_offset(0, 16), Ok(2 * EDRAM_TILE_BYTES));
        assert_eq!(target.sample_offset(80, 16), Ok(3 * EDRAM_TILE_BYTES));
        assert_eq!(
            target.sample_offset(161, 0),
            Err(EdramColorError::InvalidExtent)
        );
    }

    #[test]
    fn preflight_accepts_wraparound_with_unique_tiles_and_validates_extent() {
        let registers = regs(160, 2047);
        let target = validate_edram_target_extent(&registers, 160, 16).unwrap();
        assert_eq!(target.sample_offset(0, 0), Ok(2047 * EDRAM_TILE_BYTES));
        assert_eq!(target.sample_offset(80, 0), Ok(0));
        assert_eq!(
            validate_edram_target_extent(&registers, 161, 16),
            Err(EdramColorError::InvalidExtent)
        );
        assert_eq!(
            validate_edram_target_extent(&registers, 0, 16),
            Err(EdramColorError::InvalidExtent)
        );
    }

    #[test]
    fn preflight_blocks_repeated_tiles_before_allocating_or_reading_pixels() {
        assert_eq!(
            validate_edram_target_extent(&regs(80, 0), 80, 16 * (EDRAM_TILE_COUNT + 1)),
            Err(EdramColorError::AliasingTiles)
        );
        // Pitch of 3 tiles: 2048 tiles is not divisible by 3, so an
        // intermediate row can wrap and hit another visible tile even
        // when the visible tile count is less than the capacity.
        assert_eq!(
            validate_edram_target_extent(&regs(240, 0), 160, 16 * 684),
            Err(EdramColorError::AliasingTiles)
        );
        assert_eq!(
            validate_edram_target_extent(&regs(80 | (1 << 16), 0), 80, 16),
            Err(EdramColorError::UnsupportedMsaa)
        );
    }

    #[test]
    fn roundtrip_tiled_samples_to_pitched_guest_surface() {
        let target = decode_edram_color_target(&regs(80, 10)).unwrap();
        let tiled = stage_edram_tile_image(target, 2, 2, &pixels()).unwrap();
        assert_eq!(tiled.samples.len(), 4);
        assert_eq!(tiled.samples[&(10 * EDRAM_TILE_BYTES)], [0, 0, 0, 255]);
        assert_eq!(
            tiled.samples[&(10 * EDRAM_TILE_BYTES + 320)],
            [10, 20, 30, 255]
        );
        let result = resolve_edram_tiles_to_guest(&tiled, destination(), proof()).unwrap();
        assert_eq!(result.writes[0].value, 0x0000_00ff);
        assert_eq!(result.writes[2].physical_address, 0x1010);
        assert_eq!(result.writes[2].value, 0x0a14_1eff);
        assert_eq!(
            stage_verified_edram_color_resolve(&regs(80, 10), &pixels(), destination(), proof())
                .unwrap()
                .writes,
            result.writes
        );
    }

    #[test]
    fn rejects_msaa_formats_bias_missing_registers_and_overlapping_tiles() {
        assert_eq!(
            decode_edram_color_target(&regs(80 | (1 << 16), 0)),
            Err(EdramColorError::UnsupportedMsaa)
        );
        assert_eq!(
            decode_edram_color_target(&regs(80, 1 << 16)),
            Err(EdramColorError::UnsupportedFormat)
        );
        assert_eq!(
            decode_edram_color_target(&regs(80, 1 << 20)),
            Err(EdramColorError::UnsupportedExponentBias)
        );
        assert_eq!(
            decode_edram_color_target(&regs(0, 0)),
            Err(EdramColorError::InvalidSurfacePitch)
        );
        assert_eq!(
            decode_edram_color_target(&[]),
            Err(EdramColorError::MissingRegister)
        );
        let target = decode_edram_color_target(&regs(80, 0)).unwrap();
        let huge = vec![0; 80 * 16 * (EDRAM_TILE_COUNT as usize + 1) * 4];
        // More than 2048 tile rows necessarily aliases periodic EDRAM.
        assert_eq!(
            stage_edram_tile_image(target, 80, 16 * (EDRAM_TILE_COUNT + 1), &huge),
            Err(EdramColorError::AliasingTiles)
        );
    }

    #[test]
    fn rejects_corrupted_readback_and_incompatible_guest_layout() {
        let mut corrupted = pixels();
        corrupted[4] ^= 1;
        assert_eq!(
            stage_verified_edram_color_resolve(&regs(80, 10), &corrupted, destination(), proof()),
            Err(EdramColorError::Readback(
                GuestColorResolveError::PixelMismatch
            ))
        );
        assert_eq!(
            stage_verified_edram_color_resolve(
                &regs(80, 10),
                &pixels(),
                GuestColorSurface {
                    layout: GuestColorLayout::EdRamTiled,
                    ..destination()
                },
                proof()
            ),
            Err(EdramColorError::Readback(
                GuestColorResolveError::UnsupportedEdRamLayout
            ))
        );
        assert_eq!(
            stage_edram_tile_image(
                decode_edram_color_target(&regs(1, 0)).unwrap(),
                2,
                2,
                &pixels(),
            ),
            Err(EdramColorError::InvalidExtent)
        );
    }
}
