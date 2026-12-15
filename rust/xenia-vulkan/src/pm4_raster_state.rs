//! Fail-closed raster-state preflight for the narrowly implemented Vulkan
//! triangle/1x-RGBA8 path. This is NOT a translation of all Xenos GPU state
//! and does not authorize retiring a PM4 draw.
//!
//! A nonzero, unhandled render-state register must not silently inherit the
//! host pipeline's fixed defaults. All non-render bank registers (including
//! shader constants and fetch descriptors) are checked by their own modules.

/// The currently observed render-target and copy register bank occupies
/// 0x2000..0x2400. RB_SURFACE_INFO (0x2000), RB_COLOR_INFO (0x2001)
/// and RB_COPY_CONTROL through RB_COPY_DEST_INFO (0x2318..0x231b)
/// are explicitly decoded by other preflight modules.
pub const RASTER_STATE_START: usize = 0x2000;
pub const RASTER_STATE_END: usize = 0x2400;
pub const RB_COLOR_MASK: usize = 0x2104;
const VERIFIED_COLOR_REGISTERS: [usize; 7] = [
    0x2000,
    0x2001,
    RB_COLOR_MASK,
    0x2318,
    0x2319,
    0x231a,
    0x231b,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RasterStateError {
    MissingStateBank,
    UnsupportedColorTargets(u32),
    UnsupportedRegister { index: usize, value: u32 },
}

/// Xenos RB_COLOR_MASK stores four write-enable bits per color target.
/// The current Vulkan path has exactly one RGBA8 color attachment; accepting
/// nonzero masks for RT1..RT3 would silently lose guest writes.
pub fn decode_rt0_color_write_mask(registers: &[u32]) -> Result<u8, RasterStateError> {
    let raw = *registers
        .get(RB_COLOR_MASK)
        .ok_or(RasterStateError::MissingStateBank)?;
    if raw & !0xf != 0 {
        return Err(RasterStateError::UnsupportedColorTargets(raw));
    }
    Ok((raw & 0xf) as u8)
}

/// A conservative guard, not a promise that all-zero guest raster state
/// reproduces Vulkan's viewport, depth, blend and culling conventions.
/// That semantic proof is a separate gate before any successful PM4 draw.
pub fn validate_no_unhandled_raster_state(registers: &[u32]) -> Result<(), RasterStateError> {
    let bank = registers
        .get(RASTER_STATE_START..RASTER_STATE_END)
        .ok_or(RasterStateError::MissingStateBank)?;
    decode_rt0_color_write_mask(registers)?;
    for (offset, &value) in bank.iter().enumerate() {
        let index = RASTER_STATE_START + offset;
        if !VERIFIED_COLOR_REGISTERS.contains(&index) && value != 0 {
            return Err(RasterStateError::UnsupportedRegister { index, value });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permits_only_explicitly_decoded_render_target_and_copy_fields() {
        let mut registers = vec![0; RASTER_STATE_END];
        for (index, value) in
            VERIFIED_COLOR_REGISTERS
                .into_iter()
                .zip([80, 17, 0, 0x30, 32 | (32 << 16), 6 << 7])
        {
            registers[index] = value;
        }
        assert_eq!(validate_no_unhandled_raster_state(&registers), Ok(()));
        registers[0x2200] = 0x11;
        assert_eq!(
            validate_no_unhandled_raster_state(&registers),
            Err(RasterStateError::UnsupportedRegister {
                index: 0x2200,
                value: 0x11
            })
        );
        registers[0x2200] = 0;
        registers[0x23ff] = 1;
        assert_eq!(
            validate_no_unhandled_raster_state(&registers),
            Err(RasterStateError::UnsupportedRegister {
                index: 0x23ff,
                value: 1
            })
        );
    }

    #[test]
    fn decodes_each_color_channel_and_rejects_other_render_targets() {
        let mut registers = vec![0; RASTER_STATE_END];
        for raw in 0..=15 {
            registers[RB_COLOR_MASK] = raw;
            assert_eq!(decode_rt0_color_write_mask(&registers), Ok(raw as u8));
            assert_eq!(validate_no_unhandled_raster_state(&registers), Ok(()));
        }
        for raw in [0x10, 0x100, 0x1000, 0xffff_ffff] {
            registers[RB_COLOR_MASK] = raw;
            assert_eq!(
                validate_no_unhandled_raster_state(&registers),
                Err(RasterStateError::UnsupportedColorTargets(raw))
            );
        }
    }

    #[test]
    fn rejects_incomplete_register_bank_instead_of_assuming_zeroes() {
        assert_eq!(
            validate_no_unhandled_raster_state(&vec![0; RASTER_STATE_END - 1]),
            Err(RasterStateError::MissingStateBank)
        );
        assert_eq!(
            validate_no_unhandled_raster_state(&[]),
            Err(RasterStateError::MissingStateBank)
        );
    }
}
