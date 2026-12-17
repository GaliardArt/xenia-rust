//! PM4 color-copy destination safety checks for diagnostic physical writeback.
//!
//! Even a synchronized Vulkan readback must not overwrite the live ring,
//! RPTR writeback, or fence storage before a guest draw has been accepted.
//! No check in this module grants PM4 completion or proves EDRAM residency.

use crate::edram_persistence::{PersistentEdramError, decode_copy_destination};
use crate::guest_color_target::GuestColorSurface;
use xenia_core::gpu::GuestGpuSnapshot;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GuestPm4TargetError {
    MissingRing,
    InvalidRing,
    InvalidWriteback,
    InvalidCopyDestination(PersistentEdramError),
    RingOverlap,
    ReadPointerOverlap,
    FenceOverlap,
    RingWritebackOverlap,
}

fn intersects(a_start: u64, a_end: u64, b_start: u64, b_end: u64) -> bool {
    a_start < b_end && b_start < a_end
}

/// Validate the *visible* pixel bytes of every row, not merely the outer
/// padded pitch. All arithmetic uses u64 to avoid 32-bit wraparound.
pub fn validate_guest_pm4_copy_target(
    registers: &[u32],
    width: u32,
    height: u32,
    snapshot: &GuestGpuSnapshot,
) -> Result<GuestColorSurface, GuestPm4TargetError> {
    let surface = decode_copy_destination(registers, width, height)
        .map_err(GuestPm4TargetError::InvalidCopyDestination)?;
    let ring = snapshot.ring.ok_or(GuestPm4TargetError::MissingRing)?;
    let ring_start = u64::from(ring.physical_base);
    let ring_end = ring_start + u64::from(ring.size_bytes);
    if !(12..=24).contains(&ring.size_log2)
        || ring.size_bytes != (1_u32 << (u32::from(ring.size_log2) + 3))
        || ring_start & (u64::from(ring.size_bytes) - 1) != 0
        || ring_end > 0x2000_0000
    {
        return Err(GuestPm4TargetError::InvalidRing);
    }
    let writeback = snapshot.writeback.map(|wb| {
        let rp = u64::from(wb.physical_address);
        (rp, rp + 4, rp + 0x20, rp + 0x24)
    });
    if let Some((rp, rp_end, _, fence_end)) = writeback {
        if !(1..=19).contains(&snapshot.writeback.unwrap().block_size_log2)
            || rp & 3 != 0
            || fence_end > 0x2000_0000
            || rp_end > 0x2000_0000
        {
            return Err(GuestPm4TargetError::InvalidWriteback);
        }
        if intersects(ring_start, ring_end, rp, rp_end)
            || intersects(ring_start, ring_end, rp + 0x20, fence_end)
        {
            return Err(GuestPm4TargetError::RingWritebackOverlap);
        }
    }
    for y in 0..height {
        let row_start =
            u64::from(surface.physical_base) + u64::from(y) * u64::from(surface.pitch_bytes);
        let row_end = row_start + u64::from(width) * 4;
        if intersects(row_start, row_end, ring_start, ring_end) {
            return Err(GuestPm4TargetError::RingOverlap);
        }
        if let Some((rp, rp_end, fence, fence_end)) = writeback {
            if intersects(row_start, row_end, rp, rp_end) {
                return Err(GuestPm4TargetError::ReadPointerOverlap);
            }
            if intersects(row_start, row_end, fence, fence_end) {
                return Err(GuestPm4TargetError::FenceOverlap);
            }
        }
    }
    Ok(surface)
}

#[cfg(test)]
mod tests {
    use super::*;
    use xenia_core::gpu::{GpuRingConfig, GpuWritebackConfig};

    fn regs(base: u32, pitch: u32, height: u32) -> Vec<u32> {
        let mut r = vec![0; crate::edram_persistence::RB_COPY_DEST_INFO + 1];
        r[crate::edram_persistence::RB_COPY_DEST_BASE] = base / 4096;
        r[crate::edram_persistence::RB_COPY_DEST_PITCH] = pitch | (height << 16);
        r[crate::edram_persistence::RB_COPY_DEST_INFO] = 6 << 7;
        r
    }

    fn snapshot() -> GuestGpuSnapshot {
        GuestGpuSnapshot {
            ring: Some(GpuRingConfig {
                physical_base: 0x10000,
                size_bytes: 0x8000,
                size_log2: 12,
            }),
            writeback: Some(GpuWritebackConfig {
                physical_address: 0x20000,
                block_size_log2: 6,
                update_frequency_dwords: 16,
            }),
            interrupt: None,
            command_processor_owner: Default::default(),
        }
    }

    #[test]
    fn safe_color_copy_destination_can_be_checked_before_any_submission() {
        let dest =
            validate_guest_pm4_copy_target(&regs(0x30000, 80, 16), 32, 16, &snapshot()).unwrap();
        assert_eq!(dest.physical_base, 0x30000);
        assert_eq!(dest.pitch_bytes, 320);
        assert_eq!(dest.width, 32);
    }

    #[test]
    fn validates_argb_swap_resolve_surface_without_changing_extent() {
        let mut registers = regs(0x30000, 80, 16);
        registers[crate::edram_persistence::RB_COPY_DEST_INFO] |= 1 << 24;
        let surface = validate_guest_pm4_copy_target(&registers, 32, 16, &snapshot()).unwrap();
        assert_eq!(
            surface.layout,
            crate::guest_color_target::GuestColorLayout::LinearArgb8
        );
        assert_eq!(
            (surface.width, surface.height, surface.pitch_bytes),
            (32, 16, 320)
        );
    }

    #[test]
    fn rejects_live_ring_and_rptr_or_fence_writeback_aliases() {
        assert_eq!(
            validate_guest_pm4_copy_target(&regs(0x10000, 80, 16), 32, 16, &snapshot(),),
            Err(GuestPm4TargetError::RingOverlap)
        );
        assert_eq!(
            validate_guest_pm4_copy_target(&regs(0x20000, 80, 16), 32, 16, &snapshot(),),
            Err(GuestPm4TargetError::ReadPointerOverlap)
        );
        // The fence can intersect without RPTR intersecting: put its
        // address inside a later visible row of a padded color copy.
        let mut state = snapshot();
        state.writeback = Some(GpuWritebackConfig {
            physical_address: 0x20000 - 0x20,
            block_size_log2: 6,
            update_frequency_dwords: 16,
        });
        assert_eq!(
            validate_guest_pm4_copy_target(&regs(0x20000, 80, 16), 32, 16, &state,),
            Err(GuestPm4TargetError::FenceOverlap)
        );
    }

    #[test]
    fn rejects_malformed_ring_geometry_before_accepting_guest_color_copy() {
        let mut state = snapshot();
        state.ring.as_mut().unwrap().physical_base += 1;
        assert_eq!(
            validate_guest_pm4_copy_target(&regs(0x30000, 80, 16), 32, 16, &state),
            Err(GuestPm4TargetError::InvalidRing)
        );
        state = snapshot();
        state.ring.as_mut().unwrap().size_bytes = 0x6000;
        assert_eq!(
            validate_guest_pm4_copy_target(&regs(0x30000, 80, 16), 32, 16, &state),
            Err(GuestPm4TargetError::InvalidRing)
        );
    }

    #[test]
    fn rejects_inconsistent_ring_geometry_and_overlapping_writeback_storage() {
        let mut state = snapshot();
        state.ring.as_mut().unwrap().size_log2 = 13;
        assert_eq!(
            validate_guest_pm4_copy_target(&regs(0x30000, 80, 16), 32, 16, &state),
            Err(GuestPm4TargetError::InvalidRing)
        );
        state = snapshot();
        state.ring.as_mut().unwrap().physical_base = 0x11000;
        assert_eq!(
            validate_guest_pm4_copy_target(&regs(0x30000, 80, 16), 32, 16, &state),
            Err(GuestPm4TargetError::InvalidRing)
        );
        state = snapshot();
        state.writeback.as_mut().unwrap().physical_address = 0x10000;
        assert_eq!(
            validate_guest_pm4_copy_target(&regs(0x30000, 80, 16), 32, 16, &state),
            Err(GuestPm4TargetError::RingWritebackOverlap)
        );
        state.writeback.as_mut().unwrap().physical_address = 0x0ffe0;
        assert_eq!(
            validate_guest_pm4_copy_target(&regs(0x30000, 80, 16), 32, 16, &state),
            Err(GuestPm4TargetError::RingWritebackOverlap)
        );
        state = snapshot();
        state.writeback.as_mut().unwrap().block_size_log2 = 0;
        assert_eq!(
            validate_guest_pm4_copy_target(&regs(0x30000, 80, 16), 32, 16, &state),
            Err(GuestPm4TargetError::InvalidWriteback)
        );
        assert!(
            validate_guest_pm4_copy_target(&regs(0x30000, 80, 16), 32, 16, &snapshot()).is_ok()
        );
    }

    #[test]
    fn rejects_missing_ring_invalid_ranges_and_bad_copy_modes() {
        let mut state = snapshot();
        state.ring = None;
        assert_eq!(
            validate_guest_pm4_copy_target(&regs(0x30000, 80, 16), 32, 16, &state,),
            Err(GuestPm4TargetError::MissingRing)
        );
        state = snapshot();
        state.ring.as_mut().unwrap().physical_base = 0x1fff_f000;
        assert_eq!(
            validate_guest_pm4_copy_target(&regs(0x30000, 80, 16), 32, 16, &state,),
            Err(GuestPm4TargetError::InvalidRing)
        );
        state = snapshot();
        state.writeback.as_mut().unwrap().physical_address = 0x1fff_fff0;
        assert_eq!(
            validate_guest_pm4_copy_target(&regs(0x30000, 80, 16), 32, 16, &state,),
            Err(GuestPm4TargetError::InvalidWriteback)
        );
        let mut bad = regs(0x30000, 80, 16);
        bad[crate::edram_persistence::RB_COPY_DEST_INFO] |= 1;
        assert!(matches!(
            validate_guest_pm4_copy_target(&bad, 32, 16, &snapshot()),
            Err(GuestPm4TargetError::InvalidCopyDestination(_))
        ));
    }
}
