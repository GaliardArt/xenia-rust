//! Backend-neutral guest GPU register and ring-buffer configuration.
//!
//! This models the Xbox 360 kernel's hardware-facing initialization state
//! without pretending that a GPU command processor or renderer exists.
//! Host Vulkan/D3D backends, packet decoding, shader translation and
//! synchronization are deliberately separate compatibility stages.

use std::sync::{Arc, Mutex};

pub const XENON_GPU_MMIO_BASE: u32 = 0x7FC8_0000;
pub const XENON_GPU_MMIO_SIZE: u32 = 0x1_0000;
const XENON_GPU_MMIO_END: u64 = XENON_GPU_MMIO_BASE as u64 + XENON_GPU_MMIO_SIZE as u64;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GpuConfigError {
    InvalidRingSize,
    MisalignedRingBase,
    InvalidWritebackBlock,
    InvalidMmioRange,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GpuRingConfig {
    pub physical_base: u32,
    pub size_bytes: u32,
    /// RB_BUFSZ is log2 of the number of 64-bit (8-byte) units.
    pub size_log2: u8,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GpuWritebackConfig {
    pub physical_address: u32,
    pub block_size_log2: u8,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GpuInterruptCallback {
    pub callback: u32,
    pub argument: u32,
}

#[derive(Clone, Debug, Default)]
pub struct GuestGpuSnapshot {
    pub ring: Option<GpuRingConfig>,
    pub writeback: Option<GpuWritebackConfig>,
    pub interrupt: Option<GpuInterruptCallback>,
}

#[derive(Clone, Default)]
pub struct GuestGpuState {
    inner: Arc<Mutex<GuestGpuSnapshot>>,
    // Each GPU register is 32-bit, represented in the guest's native
    // big-endian byte ordering. This is the register-bank foundation:
    // command processor side effects and rendering remain unimplemented.
    registers: Arc<Mutex<Vec<u32>>>,
}

impl GuestGpuState {
    /// Intersects the 64-KiB GPU MMIO aperture, including invalid accesses
    /// that straddle either boundary. Callers must reject a partial access.
    pub fn intersects_mmio(address: u32, length: usize) -> bool {
        if length == 0 {
            return false;
        }
        let start = u64::from(address);
        let end = start.saturating_add(length as u64);
        start < XENON_GPU_MMIO_END && end > u64::from(XENON_GPU_MMIO_BASE)
    }

    fn check_mmio(address: u32, length: usize) -> Result<usize, GpuConfigError> {
        let start = u64::from(address);
        let end = start
            .checked_add(length as u64)
            .ok_or(GpuConfigError::InvalidMmioRange)?;
        if start < u64::from(XENON_GPU_MMIO_BASE) || end > XENON_GPU_MMIO_END {
            return Err(GpuConfigError::InvalidMmioRange);
        }
        Ok((address - XENON_GPU_MMIO_BASE) as usize)
    }

    pub fn read_mmio_bytes(&self, address: u32, length: usize) -> Result<Vec<u8>, GpuConfigError> {
        let offset = Self::check_mmio(address, length)?;
        let registers = self.registers.lock().expect("GPU registers poisoned");
        let mut bytes = Vec::with_capacity(length);
        for relative in offset..offset + length {
            let word = registers.get(relative / 4).copied().unwrap_or(0);
            let shift = 8 * (3 - (relative & 3));
            bytes.push((word >> shift) as u8);
        }
        Ok(bytes)
    }

    pub fn write_mmio_bytes(&self, address: u32, bytes: &[u8]) -> Result<(), GpuConfigError> {
        let offset = Self::check_mmio(address, bytes.len())?;
        let mut registers = self.registers.lock().expect("GPU registers poisoned");
        if registers.is_empty() {
            registers.resize((XENON_GPU_MMIO_SIZE / 4) as usize, 0);
        }
        for (index, byte) in bytes.iter().enumerate() {
            let relative = offset + index;
            let shift = 8 * (3 - (relative & 3));
            let word = &mut registers[relative / 4];
            *word = (*word & !(0xFF_u32 << shift)) | (u32::from(*byte) << shift);
        }
        Ok(())
    }

    /// VdInitializeRingBuffer receives a *physical* byte address and an
    /// exponent. Real ring contents still require a GPU command processor.
    pub fn initialize_ring(
        &self,
        physical_base: u32,
        size_log2: u32,
    ) -> Result<(), GpuConfigError> {
        if !(12..=24).contains(&size_log2) {
            return Err(GpuConfigError::InvalidRingSize);
        }
        // Match Canary CommandProcessor::InitializeRingBuffer:
        // primary_buffer_size_ = 1 << (size_log2 + 3). The exponent is
        // in 8-byte units, not bytes. XSDK's log2=12 means 32 KiB.
        let size_bytes = 1_u32 << (size_log2 + 3);
        if physical_base & (size_bytes - 1) != 0 {
            return Err(GpuConfigError::MisalignedRingBase);
        }
        self.inner.lock().expect("guest GPU state poisoned").ring = Some(GpuRingConfig {
            physical_base,
            size_bytes,
            size_log2: size_log2 as u8,
        });
        Ok(())
    }

    /// Model read-pointer writeback registration, not packet execution.
    pub fn enable_read_pointer_writeback(
        &self,
        physical_address: u32,
        block_size_log2: u32,
    ) -> Result<(), GpuConfigError> {
        if !(1..=19).contains(&block_size_log2) {
            return Err(GpuConfigError::InvalidWritebackBlock);
        }
        self.inner
            .lock()
            .expect("guest GPU state poisoned")
            .writeback = Some(GpuWritebackConfig {
            physical_address,
            block_size_log2: block_size_log2 as u8,
        });
        Ok(())
    }

    pub fn set_interrupt_callback(&self, callback: u32, argument: u32) {
        self.inner
            .lock()
            .expect("guest GPU state poisoned")
            .interrupt = Some(GpuInterruptCallback { callback, argument });
    }

    pub fn snapshot(&self) -> GuestGpuSnapshot {
        self.inner.lock().expect("guest GPU state poisoned").clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mmio_register_bank_is_big_endian_and_zero_initialized() {
        let gpu = GuestGpuState::default();
        assert!(GuestGpuState::intersects_mmio(0x7FC8_07D4, 4));
        assert_eq!(gpu.read_mmio_bytes(0x7FC8_07D4, 4), Ok(vec![0; 4]));
        gpu.write_mmio_bytes(0x7FC8_07D4, &[0x12, 0x34, 0x56, 0x78])
            .unwrap();
        assert_eq!(
            gpu.read_mmio_bytes(0x7FC8_07D4, 4),
            Ok(vec![0x12, 0x34, 0x56, 0x78])
        );
        gpu.write_mmio_bytes(0x7FC8_07D5, &[0xAA, 0xBB]).unwrap();
        assert_eq!(
            gpu.read_mmio_bytes(0x7FC8_07D4, 4),
            Ok(vec![0x12, 0xAA, 0xBB, 0x78])
        );
        assert!(!GuestGpuState::intersects_mmio(0x8200_0000, 4));
        assert_eq!(
            gpu.read_mmio_bytes(0x7FC8_FFFF, 4),
            Err(GpuConfigError::InvalidMmioRange)
        );
    }

    #[test]
    fn video_ring_configuration_keeps_physical_pointer_and_size() {
        let gpu = GuestGpuState::default();
        gpu.initialize_ring(0, 12).unwrap();
        gpu.enable_read_pointer_writeback(0x10000, 6).unwrap();
        gpu.set_interrupt_callback(0x8234_8000, 0xAABB_CCDD);
        assert_eq!(
            gpu.snapshot().ring,
            Some(GpuRingConfig {
                physical_base: 0,
                size_bytes: 32768,
                size_log2: 12,
            })
        );
        assert_eq!(
            gpu.snapshot().writeback,
            Some(GpuWritebackConfig {
                physical_address: 0x10000,
                block_size_log2: 6,
            })
        );
        assert_eq!(
            gpu.snapshot().interrupt,
            Some(GpuInterruptCallback {
                callback: 0x8234_8000,
                argument: 0xAABB_CCDD,
            })
        );
    }

    #[test]
    fn video_rejects_invalid_rings_without_updating_state() {
        let gpu = GuestGpuState::default();
        assert_eq!(
            gpu.initialize_ring(0, 0),
            Err(GpuConfigError::InvalidRingSize)
        );
        assert_eq!(
            gpu.initialize_ring(0x100, 12),
            Err(GpuConfigError::MisalignedRingBase)
        );
        // Aligned under the old incorrect 4-KiB interpretation, but not
        // under Xenon's actual 32-KiB ring for log2=12.
        assert_eq!(
            gpu.initialize_ring(0x2000, 12),
            Err(GpuConfigError::MisalignedRingBase)
        );
        assert!(gpu.snapshot().ring.is_none());
    }
}
