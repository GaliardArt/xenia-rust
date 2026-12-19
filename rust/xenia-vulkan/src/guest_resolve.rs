//! M3.6.5: the guest's resolve (EDRAM -> guest memory) with its resolve-time
//! clears, driven by the registers the guest wrote.
//!
//! The authentic XSDK resolve is `RB_MODECONTROL=6` (COPY), `RB_COPY_CONTROL`
//! with `copy_command=1` (kConvert), color clear and depth clear. Canary
//! resolves the OLD EDRAM contents to the destination, then clears. Here:
//!
//! 1. the render target's samples are read from persistent EDRAM (every sample
//!    must exist: nothing is invented);
//! 2. each pixel is converted to the destination layout (format 6 = k_8_8_8_8,
//!    component swap, big-endian dword) and addressed with the Xenos 2D tiling;
//! 3. the clear color is staged into the EDRAM range;
//! 4. the caller commits the guest writes atomically and only then installs the
//!    staged EDRAM, so a rejected write leaves EDRAM unchanged.
//!
//! The depth clear targets depth tiles that do not overlap the color range and
//! depth is never enabled by this trace; depth EDRAM is not modelled, so that
//! clear has no modelled effect (recorded as a divergence, never as success of
//! a depth operation).

use crate::edram_persistence::{
    PersistentEdramError, PersistentEdramRgba8, RB_COPY_CONTROL, decode_copy_destination_layout,
};
use crate::edram_tiled::EdramColorTarget;
use crate::guest_color_target::GuestColorSurface;
use crate::pm4_color_clear::{RB_COLOR_CLEAR, RB_COLOR_CLEAR_LO, RB_MODECONTROL};

const EDRAM_MODE_COPY: u32 = 6;
const COPY_SRC_SELECT_MASK: u32 = 0x7;
const COPY_SAMPLE_SELECT_MASK: u32 = 0x7 << 4;
const COLOR_CLEAR: u32 = 1 << 8;
const DEPTH_CLEAR: u32 = 1 << 9;
const COPY_COMMAND_SHIFT: u32 = 20;
const COPY_COMMAND_MASK: u32 = 3;
const COPY_COMMAND_CONVERT: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ResolveError {
    NotCopyMode(u32),
    UnsupportedControl(u32),
    ClearColorMismatch { color: u32, color_lo: u32 },
    Destination(PersistentEdramError),
    Source(PersistentEdramError),
    AddressOverflow,
}

/// What the guest asked the resolve to do, decoded from its registers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GuestResolvePlan {
    pub surface: GuestColorSurface,
    pub width: u32,
    pub height: u32,
    /// `RB_COLOR_CLEAR` interpreted as the EDRAM k_8_8_8_8 dword: R in the
    /// low byte, A in the high byte.
    pub clear_rgba: [u8; 4],
    /// The resolve also clears the color range (RB_COPY_CONTROL bit 8).
    pub color_clear: bool,
    pub depth_clear: bool,
}

/// Evidence of a committed resolve.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolveReport {
    pub destination_base: u32,
    pub footprint_end: u64,
    pub pixels: u64,
    pub destination_hash: u64,
    pub clear_rgba: [u8; 4],
    /// The guest also requested a depth clear; depth EDRAM is not modelled.
    pub depth_clear_unmodelled: bool,
    pub edram_generation: u64,
}

/// The computed, not yet committed, effect of a resolve.
#[derive(Clone, Debug)]
pub struct StagedResolve {
    /// Guest physical `(address, big-endian dword)` writes.
    pub writes: Vec<(u32, u32)>,
    /// EDRAM after the resolve-time clear; install only after the writes land.
    pub next_edram: PersistentEdramRgba8,
    /// FNV-1a 64 of the destination dwords in write order (evidence).
    pub destination_hash: u64,
    /// The resolved image as tightly packed RGBA8 (what the guest memory holds,
    /// before the destination swap); the presenter compares the guest frame
    /// against it.
    pub resolved_rgba: Vec<u8>,
}

pub fn decode_resolve_plan(
    registers: &[u32],
    width: u32,
    height: u32,
) -> Result<GuestResolvePlan, ResolveError> {
    let mode = registers[RB_MODECONTROL];
    if mode != EDRAM_MODE_COPY {
        return Err(ResolveError::NotCopyMode(mode));
    }
    let control = registers[RB_COPY_CONTROL];
    let command = (control >> COPY_COMMAND_SHIFT) & COPY_COMMAND_MASK;
    let known = COPY_SRC_SELECT_MASK
        | COPY_SAMPLE_SELECT_MASK
        | COLOR_CLEAR
        | DEPTH_CLEAR
        | (COPY_COMMAND_MASK << COPY_COMMAND_SHIFT);
    // RT0, sample 0, kConvert, with or without the color clear; nothing else is modelled.
    if control & !known != 0
        || control & (COPY_SRC_SELECT_MASK | COPY_SAMPLE_SELECT_MASK) != 0
        || command != COPY_COMMAND_CONVERT
    {
        return Err(ResolveError::UnsupportedControl(control));
    }
    let color_clear = control & COLOR_CLEAR != 0;
    let (color, color_lo) = (registers[RB_COLOR_CLEAR], registers[RB_COLOR_CLEAR_LO]);
    if color_clear && color != color_lo {
        return Err(ResolveError::ClearColorMismatch { color, color_lo });
    }
    let surface = decode_copy_destination_layout(registers, width, height)
        .map_err(ResolveError::Destination)?;
    Ok(GuestResolvePlan {
        surface,
        width,
        height,
        clear_rgba: if color_clear {
            color.to_le_bytes()
        } else {
            [0; 4]
        },
        color_clear,
        depth_clear: control & DEPTH_CLEAR != 0,
    })
}

impl GuestResolvePlan {
    /// Resolve the OLD EDRAM contents, then stage the clear.
    pub fn stage(
        &self,
        edram: &PersistentEdramRgba8,
        target: EdramColorTarget,
    ) -> Result<StagedResolve, ResolveError> {
        let source = edram
            .read_visible_rgba8(target, self.width, self.height)
            .map_err(ResolveError::Source)?;
        let mut writes = Vec::with_capacity(source.len() / 4);
        let mut hash = 0xcbf2_9ce4_8422_2325_u64;
        for y in 0..self.height {
            for x in 0..self.width {
                let at = (y as usize * self.width as usize + x as usize) * 4;
                let rgba: [u8; 4] = source[at..at + 4].try_into().expect("RGBA sample");
                let bytes =
                    self.surface
                        .layout
                        .memory_bytes(rgba)
                        .ok_or(ResolveError::Destination(
                            PersistentEdramError::UnsupportedCopyLayout,
                        ))?;
                let address = u32::try_from(self.surface.pixel_address(x, y))
                    .map_err(|_| ResolveError::AddressOverflow)?;
                let value = u32::from_be_bytes(bytes);
                for byte in value.to_be_bytes() {
                    hash = (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
                }
                writes.push((address, value));
            }
        }
        let next_edram = if self.color_clear {
            edram
                .staged_color_clear(target, self.width, self.height, self.clear_rgba)
                .map_err(ResolveError::Source)?
        } else {
            // A resolve without a clear leaves EDRAM exactly as it was.
            edram.clone()
        };
        Ok(StagedResolve {
            writes,
            next_edram,
            destination_hash: hash,
            resolved_rgba: source,
        })
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::edram_tiled::validate_edram_target_extent;
    use crate::guest_color_target::PixelSample;
    use crate::guest_draw_snapshot::tests::authentic_snapshot;
    use crate::guest_rt_evidence::tests::AUTHENTIC_IB;
    use std::collections::BTreeMap;

    /// The registers the guest has set when the resolve draw is issued: the
    /// captured draw state with the resolve's IB writes applied on top.
    pub(crate) fn resolve_registers() -> Vec<u32> {
        let snapshot = authentic_snapshot(&[]);
        let mut registers = snapshot.full_registers();
        for (register, dword) in &snapshot.evidence.resolve_register_writers {
            registers[*register] = AUTHENTIC_IB[*dword];
        }
        registers
    }

    /// Xenos 2D tiling of a 32-bit surface, written independently from Xenia's
    /// `TiledOffset2DOuter`/`Inner` (pixel units, `log2_bpp = 2`).
    pub(crate) fn reference_tiled_offset(x: u32, y: u32, pitch_pixels: u32) -> u32 {
        let (x, y) = (x as i64, y as i64);
        let bpp = 2;
        let outer = {
            let macro_ = ((y >> 5) * (i64::from(pitch_pixels) >> 5)) << (bpp + 7);
            let micro = ((y & 6) << 2) << bpp;
            macro_ + ((micro & !0xF) << 1) + (micro & 0xF) + ((y & 8) << (3 + bpp)) + ((y & 1) << 4)
        };
        let inner = {
            let macro_ = (x >> 5) << (bpp + 7);
            let micro = (x & 7) << bpp;
            let offset = outer + macro_ + ((micro & !0xF) << 1) + (micro & 0xF);
            ((offset & !0x1FF) << 3)
                + ((y & 16) << 7)
                + ((offset & 0x1C0) << 2)
                + (((((y & 8) >> 2) + (x >> 3)) & 3) << 6)
                + (offset & 0x3F)
        };
        inner as u32
    }

    fn gradient() -> Vec<u8> {
        let mut pixels = Vec::with_capacity(1280 * 720 * 4);
        for y in 0..720_u32 {
            for x in 0..1280_u32 {
                pixels.extend_from_slice(&[
                    (x % 251) as u8,
                    (y % 241) as u8,
                    ((x + y) % 239) as u8,
                    (x % 7 * 30 + 15) as u8,
                ]);
            }
        }
        pixels
    }

    fn seeded() -> (PersistentEdramRgba8, EdramColorTarget, Vec<u8>) {
        let registers = resolve_registers();
        let target = validate_edram_target_extent(&registers, 1280, 720).unwrap();
        let pixels = gradient();
        let proof = [
            PixelSample {
                x: 3,
                y: 4,
                rgba: pixels[(4 * 1280 + 3) * 4..][..4].try_into().unwrap(),
            },
            PixelSample {
                x: 900,
                y: 600,
                rgba: pixels[(600 * 1280 + 900) * 4..][..4].try_into().unwrap(),
            },
        ];
        let mut edram = PersistentEdramRgba8::default();
        edram
            .store_verified(target, 1280, 720, &pixels, proof)
            .unwrap();
        (edram, target, pixels)
    }

    #[test]
    fn authentic_resolve_registers_decode_to_the_expected_plan() {
        let plan = decode_resolve_plan(&resolve_registers(), 1280, 720).unwrap();
        assert_eq!(plan.surface.physical_base, 0x440000);
        assert_eq!(plan.surface.pitch_bytes, 1280 * 4);
        assert_eq!(
            plan.surface.layout,
            crate::guest_color_target::GuestColorLayout::TiledBgra8
        );
        assert_eq!(plan.clear_rgba, [0x20, 0x20, 0x20, 0xFF]);
        assert!(plan.depth_clear);
    }

    #[test]
    fn staged_resolve_matches_an_independent_cpu_reference() {
        let (edram, target, pixels) = seeded();
        let plan = decode_resolve_plan(&resolve_registers(), 1280, 720).unwrap();
        let staged = plan.stage(&edram, target).unwrap();
        assert_eq!(staged.writes.len(), 1280 * 720);

        let expected: BTreeMap<u32, u32> = (0..720_u32)
            .flat_map(|y| (0..1280_u32).map(move |x| (x, y)))
            .map(|(x, y)| {
                let at = (y as usize * 1280 + x as usize) * 4;
                let (r, g, b, a) = (pixels[at], pixels[at + 1], pixels[at + 2], pixels[at + 3]);
                // Destination: swapped component order B,G,R,A in a BE dword.
                let word = u32::from_be_bytes([b, g, r, a]);
                (0x440000 + reference_tiled_offset(x, y, 1280), word)
            })
            .collect();
        assert_eq!(expected.len(), 1280 * 720, "tiling must be a bijection");
        let actual: BTreeMap<u32, u32> = staged.writes.iter().copied().collect();
        assert_eq!(actual, expected);
        // Every write is inside the guest-derived footprint [0x440000, 0x7D8000).
        assert!(actual.keys().all(|a| (0x440000..0x7D8000).contains(a)));
        // The clear is staged but not yet visible in the original EDRAM.
        assert_eq!(edram.generation(), 1);
        assert_eq!(staged.next_edram.generation(), 2);
        let cleared = staged
            .next_edram
            .read_visible_rgba8(target, 1280, 720)
            .unwrap();
        assert!(
            cleared
                .chunks_exact(4)
                .all(|p| p == [0x20, 0x20, 0x20, 0xFF])
        );
        assert_eq!(edram.read_visible_rgba8(target, 1280, 720).unwrap(), pixels);
    }

    #[test]
    fn resolve_rejects_unsupported_or_inconsistent_register_state() {
        let base = resolve_registers();
        let with = |register: usize, value: u32| {
            let mut registers = base.clone();
            registers[register] = value;
            decode_resolve_plan(&registers, 1280, 720)
        };
        assert!(matches!(
            with(RB_MODECONTROL, 4),
            Err(ResolveError::NotCopyMode(4))
        ));
        // kConstant instead of kConvert; depth source; MSAA sample.
        assert!(matches!(
            with(RB_COPY_CONTROL, 0x0020_0300),
            Err(ResolveError::UnsupportedControl(_))
        ));
        // Without the color clear the resolve is valid and leaves EDRAM untouched.
        let no_clear = with(RB_COPY_CONTROL, 0x0010_0200).unwrap();
        assert!(!no_clear.color_clear && no_clear.clear_rgba == [0; 4]);
        assert!(matches!(
            with(RB_COPY_CONTROL, 0x0010_0304),
            Err(ResolveError::UnsupportedControl(_))
        ));
        assert!(matches!(
            with(RB_COPY_CONTROL, 0x0010_0310),
            Err(ResolveError::UnsupportedControl(_))
        ));
        assert!(matches!(
            with(RB_COLOR_CLEAR_LO, 0),
            Err(ResolveError::ClearColorMismatch { .. })
        ));
        // Destination info: wrong format, endian conversion, exponent bias.
        for info in [0x0100_0280_u32, 0x0100_0301, 0x0110_0300] {
            assert!(
                matches!(with(0x231b, info), Err(ResolveError::Destination(_))),
                "{info:#x}"
            );
        }
        // Unaligned base and a destination pitch narrower than the surface.
        assert!(matches!(
            with(0x2319, 0x440004),
            Err(ResolveError::Destination(_))
        ));
        assert!(matches!(
            with(0x231a, 0x02D0_0400),
            Err(ResolveError::Destination(_))
        ));
    }

    #[test]
    fn resolve_without_guest_written_edram_is_rejected() {
        let registers = resolve_registers();
        let target = validate_edram_target_extent(&registers, 1280, 720).unwrap();
        let plan = decode_resolve_plan(&registers, 1280, 720).unwrap();
        let empty = PersistentEdramRgba8::default();
        assert!(matches!(
            plan.stage(&empty, target),
            Err(ResolveError::Source(_))
        ));
    }
}
