//! Decode a genuine Xenos *resolve-time* EDRAM color-clear request.
//!
//! The write to RB_COLOR_CLEAR and the enable in RB_COPY_CONTROL are
//! configuration, not GPU completion. On Xenos the clear happens as part
//! of a COPY-mode draw/resolve over the guest vertex rectangle. This decoder
//! intentionally returns only an intent, never an authenticated RT binding,
//! EDRAM sample, memory write or permission to retire DRAW_INDX_2.

pub const RB_MODECONTROL: usize = 0x2208;
pub const RB_COPY_CONTROL: usize = 0x2318;
pub const RB_COLOR_CLEAR: usize = 0x231e;

pub const EDRAM_MODE_COPY: u32 = 6;
pub const COLOR_CLEAR_ENABLE: u32 = 1 << 8;

/// A register-derived candidate, not proof of executed geometry or clear.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GuestColorClearCandidate {
    pub raw_clear_color: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GuestColorClearDecodeError {
    MissingRegister,
    InvalidMode,
    NotCopyMode,
    UnsupportedCopyControl,
}

/// Copy mode is independent from the register writes that configure it.
/// Merely seeing a color-clear bit in regular color/depth mode is not an
/// initialization event. Reject reserved or unsupported copy-control fields
/// instead of silently treating other resolves as a whole-target clear.
pub fn decode_guest_color_clear_candidate(
    registers: &[u32],
) -> Result<Option<GuestColorClearCandidate>, GuestColorClearDecodeError> {
    let mode = *registers
        .get(RB_MODECONTROL)
        .ok_or(GuestColorClearDecodeError::MissingRegister)?;
    let control = *registers
        .get(RB_COPY_CONTROL)
        .ok_or(GuestColorClearDecodeError::MissingRegister)?;
    if mode & !7 != 0 {
        return Err(GuestColorClearDecodeError::InvalidMode);
    }
    if control & COLOR_CLEAR_ENABLE == 0 {
        return Ok(None);
    }
    if mode != EDRAM_MODE_COPY {
        return Err(GuestColorClearDecodeError::NotCopyMode);
    }
    // The first supported candidate is RT0, raw copy, sample 0, color
    // clear only. A candidate still needs independently verified geometry,
    // the old EDRAM resolve and an atomic physical/EDRAM retirement.
    if control != COLOR_CLEAR_ENABLE {
        return Err(GuestColorClearDecodeError::UnsupportedCopyControl);
    }
    let raw_clear_color = *registers
        .get(RB_COLOR_CLEAR)
        .ok_or(GuestColorClearDecodeError::MissingRegister)?;
    Ok(Some(GuestColorClearCandidate { raw_clear_color }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn registers() -> Vec<u32> {
        vec![0_u32; RB_COLOR_CLEAR + 1]
    }

    #[test]
    fn copy_mode_color_clear_is_only_an_intent() {
        let mut regs = registers();
        regs[RB_MODECONTROL] = EDRAM_MODE_COPY;
        regs[RB_COPY_CONTROL] = COLOR_CLEAR_ENABLE;
        regs[RB_COLOR_CLEAR] = 0x0000_00ff;
        assert_eq!(
            decode_guest_color_clear_candidate(&regs),
            Ok(Some(GuestColorClearCandidate {
                raw_clear_color: 0x0000_00ff,
            }))
        );
        regs[RB_COLOR_CLEAR] = 0x1122_3344;
        assert_eq!(
            decode_guest_color_clear_candidate(&regs),
            Ok(Some(GuestColorClearCandidate {
                raw_clear_color: 0x1122_3344,
            }))
        );
    }

    #[test]
    fn register_writes_and_non_copy_mode_cannot_initialize_edram() {
        let mut regs = registers();
        regs[RB_COLOR_CLEAR] = 0x0000_00ff;
        assert_eq!(decode_guest_color_clear_candidate(&regs), Ok(None));
        regs[RB_COPY_CONTROL] = COLOR_CLEAR_ENABLE;
        for mode in [0, 4, 5] {
            regs[RB_MODECONTROL] = mode;
            assert_eq!(
                decode_guest_color_clear_candidate(&regs),
                Err(GuestColorClearDecodeError::NotCopyMode)
            );
        }
        regs[RB_MODECONTROL] = EDRAM_MODE_COPY;
        regs[RB_COPY_CONTROL] = 0;
        assert_eq!(decode_guest_color_clear_candidate(&regs), Ok(None));
    }

    #[test]
    fn rejects_depth_msaa_other_targets_or_reserved_bits() {
        let mut regs = registers();
        regs[RB_MODECONTROL] = EDRAM_MODE_COPY;
        for extra in [1, 1 << 4, 1 << 9, 1 << 10, 1 << 20, 1 << 31] {
            regs[RB_COPY_CONTROL] = COLOR_CLEAR_ENABLE | extra;
            assert_eq!(
                decode_guest_color_clear_candidate(&regs),
                Err(GuestColorClearDecodeError::UnsupportedCopyControl)
            );
        }
        regs[RB_MODECONTROL] = EDRAM_MODE_COPY | (1 << 3);
        regs[RB_COPY_CONTROL] = COLOR_CLEAR_ENABLE;
        assert_eq!(
            decode_guest_color_clear_candidate(&regs),
            Err(GuestColorClearDecodeError::InvalidMode)
        );
        assert_eq!(
            decode_guest_color_clear_candidate(&regs[..RB_COPY_CONTROL]),
            Err(GuestColorClearDecodeError::MissingRegister)
        );
        regs[RB_MODECONTROL] = EDRAM_MODE_COPY;
        assert_eq!(
            decode_guest_color_clear_candidate(&regs[..RB_COLOR_CLEAR]),
            Err(GuestColorClearDecodeError::MissingRegister)
        );
    }
}
