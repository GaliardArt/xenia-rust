//! Backend-neutral guest GPU register and ring-buffer configuration.
//!
//! This models the Xbox 360 kernel's hardware-facing initialization state
//! without pretending that a GPU command processor or renderer exists.
//! Host Vulkan/D3D backends, packet decoding, shader translation and
//! synchronization are deliberately separate compatibility stages.

use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GpuConfigError {
    InvalidRingSize,
    MisalignedRingBase,
    InvalidWritebackBlock,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GpuRingConfig {
    pub physical_base: u32,
    pub size_bytes: u32,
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
}

impl GuestGpuState {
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
        let size_bytes = 1_u32 << size_log2;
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
    fn video_ring_configuration_keeps_physical_pointer_and_size() {
        let gpu = GuestGpuState::default();
        gpu.initialize_ring(0, 12).unwrap();
        gpu.enable_read_pointer_writeback(0x10000, 6).unwrap();
        gpu.set_interrupt_callback(0x8234_8000, 0xAABB_CCDD);
        assert_eq!(
            gpu.snapshot().ring,
            Some(GpuRingConfig {
                physical_base: 0,
                size_bytes: 4096,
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
        assert!(gpu.snapshot().ring.is_none());
    }
}
