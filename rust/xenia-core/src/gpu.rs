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

/// Decoded packet metadata; decoding alone never executes GPU commands or
/// signals a fence. This is shared by the diagnostic and future processor.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GpuPm4PacketKind {
    RegisterWrite { base_index: u16, repeated: bool },
    TwoRegisters { first_index: u16, second_index: u16 },
    Nop,
    Command { opcode: u8, predicated: bool },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GpuPm4Packet {
    pub offset_dwords: usize,
    pub header: u32,
    pub payload_dwords: usize,
    pub kind: GpuPm4PacketKind,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GpuPm4DecodeError {
    TruncatedPacket {
        offset_dwords: usize,
        payload_dwords: usize,
        remaining_dwords: usize,
    },
}

/// A GPU command must not be silently skipped when its behavior is unknown.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GpuCommandBlocker {
    InvalidWritePointer(u32),
    InvalidPhysicalAddress(u32),
    IncompletePacket { read_index: u32, header: u32 },
    InvalidRegister(u32),
    UnsupportedPacket { read_index: u32, header: u32 },
    InvalidShaderPayload { read_index: u32, header: u32 },
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct GpuCommandProgress {
    pub read_index: u32,
    pub packets_executed: u64,
    pub stalled: Option<GpuCommandBlocker>,
    pub micro_engine_words: usize,
    pub last_invalidation_mask: Option<u32>,
    pub vertex_shader_dwords: usize,
    pub pixel_shader_dwords: usize,
}

#[derive(Default)]
struct GpuCommandEngine {
    progress: GpuCommandProgress,
    micro_engine_data: Vec<u32>,
    active_vertex_shader: Vec<u32>,
    active_pixel_shader: Vec<u32>,
}

impl GpuPm4Packet {
    fn from_header(header: u32, offset_dwords: usize) -> Self {
        let kind = match header >> 30 {
            0 => GpuPm4PacketKind::RegisterWrite {
                base_index: (header & 0x7FFF) as u16,
                repeated: header & 0x8000 != 0,
            },
            1 => GpuPm4PacketKind::TwoRegisters {
                first_index: (header & 0x7FF) as u16,
                second_index: ((header >> 11) & 0x7FF) as u16,
            },
            2 => GpuPm4PacketKind::Nop,
            _ => GpuPm4PacketKind::Command {
                opcode: ((header >> 8) & 0x7F) as u8,
                predicated: header & 1 != 0,
            },
        };
        let payload_dwords = match kind {
            GpuPm4PacketKind::Nop => 0,
            GpuPm4PacketKind::TwoRegisters { .. } => 2,
            _ => (((header >> 16) & 0x3FFF) + 1) as usize,
        };
        Self {
            offset_dwords,
            header,
            payload_dwords,
            kind,
        }
    }
}

/// Parse a fully submitted PM4 packet sequence with bounds checks. Both type
/// 0 and type 3 encode payload length as count-minus-one; type 1 always has
/// two payload dwords, while type 2 is a single-dword NOP.
pub fn decode_pm4_packets(words: &[u32]) -> Result<Vec<GpuPm4Packet>, GpuPm4DecodeError> {
    let mut packets = Vec::new();
    let mut cursor = 0_usize;
    while cursor < words.len() {
        let packet = GpuPm4Packet::from_header(words[cursor], cursor);
        let payload_dwords = packet.payload_dwords;
        let remaining_dwords = words.len() - cursor - 1;
        if payload_dwords > remaining_dwords {
            return Err(GpuPm4DecodeError::TruncatedPacket {
                offset_dwords: cursor,
                payload_dwords,
                remaining_dwords,
            });
        }
        packets.push(packet);
        cursor += payload_dwords + 1;
    }
    Ok(packets)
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
    command_engine: Arc<Mutex<GpuCommandEngine>>,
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
        *self.command_engine.lock().expect("GPU processor poisoned") = GpuCommandEngine::default();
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

    /// The first backend-neutral PM4 execution slice. Accept only operations
    /// with modeled effects. Shader uploads, synchronization, DMA and rendering
    /// commands remain blocked; this never advances RPTR past an unknown packet
    /// or signals a fence for work that was not performed.
    pub fn execute_known_pm4_prefix<R, W>(
        &self,
        write_index: u32,
        mut read_physical: R,
        mut write_physical: W,
    ) -> GpuCommandProgress
    where
        R: FnMut(u32) -> Option<u32>,
        W: FnMut(u32, u32) -> bool,
    {
        let snapshot = self.snapshot();
        let Some(ring) = snapshot.ring else {
            return self.command_progress();
        };
        let total_dwords = ring.size_bytes / 4;
        let mut engine = self.command_engine.lock().expect("GPU processor poisoned");
        engine.progress.stalled = None;
        if write_index >= total_dwords {
            engine.progress.stalled = Some(GpuCommandBlocker::InvalidWritePointer(write_index));
            return engine.progress.clone();
        }
        // One submission may traverse at most one ring, including wraparound.
        let mut budget = total_dwords;
        while engine.progress.read_index != write_index && budget > 0 {
            let index = engine.progress.read_index;
            let physical = ring.physical_base.checked_add(index * 4);
            let Some(physical) = physical else {
                engine.progress.stalled = Some(GpuCommandBlocker::InvalidPhysicalAddress(index));
                break;
            };
            let Some(header) = read_physical(physical) else {
                engine.progress.stalled = Some(GpuCommandBlocker::InvalidPhysicalAddress(physical));
                break;
            };
            let packet = GpuPm4Packet::from_header(header, index as usize);
            let total_packet_dwords = packet.payload_dwords as u32 + 1;
            let available = if write_index > index {
                write_index - index
            } else {
                total_dwords - index
            };
            if total_packet_dwords > available || total_packet_dwords > budget {
                engine.progress.stalled = Some(GpuCommandBlocker::IncompletePacket {
                    read_index: index,
                    header,
                });
                break;
            }
            let mut arguments = Vec::with_capacity(packet.payload_dwords);
            let mut read_failed = None;
            for offset in 1..total_packet_dwords {
                let at = ring.physical_base.checked_add((index + offset) * 4);
                let value = at.and_then(&mut read_physical);
                match (at, value) {
                    (Some(_), Some(word)) => arguments.push(word),
                    (Some(at), None) => {
                        read_failed = Some(at);
                        break;
                    }
                    (None, _) => {
                        read_failed = Some(index + offset);
                        break;
                    }
                }
            }
            if let Some(at) = read_failed {
                engine.progress.stalled = Some(GpuCommandBlocker::InvalidPhysicalAddress(at));
                break;
            }
            match packet.kind {
                GpuPm4PacketKind::Nop => {}
                GpuPm4PacketKind::RegisterWrite {
                    base_index,
                    repeated,
                } => {
                    let base_index = base_index as usize;
                    let register_count = (XENON_GPU_MMIO_SIZE / 4) as usize;
                    if base_index >= register_count
                        || (!repeated && base_index + arguments.len() > register_count)
                    {
                        engine.progress.stalled =
                            Some(GpuCommandBlocker::InvalidRegister(base_index as u32));
                        break;
                    }
                    let mut registers = self.registers.lock().expect("GPU registers poisoned");
                    if registers.is_empty() {
                        registers.resize(register_count, 0);
                    }
                    for (i, value) in arguments.iter().copied().enumerate() {
                        registers[base_index + if repeated { 0 } else { i }] = value;
                    }
                }
                GpuPm4PacketKind::TwoRegisters {
                    first_index,
                    second_index,
                } => {
                    let mut registers = self.registers.lock().expect("GPU registers poisoned");
                    if registers.is_empty() {
                        registers.resize((XENON_GPU_MMIO_SIZE / 4) as usize, 0);
                    }
                    registers[first_index as usize] = arguments[0];
                    registers[second_index as usize] = arguments[1];
                }
                GpuPm4PacketKind::Command {
                    opcode: 0x48,
                    predicated: false,
                } => {
                    // Match Canary's ME_INIT: store its exact micro-engine
                    // initialization words, without pretending to draw.
                    engine.micro_engine_data = arguments;
                    engine.progress.micro_engine_words = engine.micro_engine_data.len();
                }
                GpuPm4PacketKind::Command {
                    opcode: 0x21,
                    predicated: false,
                } if arguments.len() == 3 => {
                    // Canary REG_RMW: bits 31/30 select AND/OR operands
                    // from GPU registers rather than immediate constants.
                    let rmw_info = arguments[0];
                    let and_mask = arguments[1];
                    let or_mask = arguments[2];
                    let destination = (rmw_info & 0x1FFF) as usize;
                    let mut registers = self.registers.lock().expect("GPU registers poisoned");
                    if registers.is_empty() {
                        registers.resize((XENON_GPU_MMIO_SIZE / 4) as usize, 0);
                    }
                    let lhs = if rmw_info & 0x8000_0000 != 0 {
                        registers[(and_mask & 0x1FFF) as usize]
                    } else {
                        and_mask
                    };
                    let rhs = if rmw_info & 0x4000_0000 != 0 {
                        registers[(or_mask & 0x1FFF) as usize]
                    } else {
                        or_mask
                    };
                    registers[destination] = (registers[destination] & lhs) | rhs;
                }
                GpuPm4PacketKind::Command {
                    opcode: 0x2B,
                    predicated: false,
                } if arguments.len() >= 2 => {
                    // Match Canary's IM_LOAD_IMMEDIATE: the first payload
                    // dword selects vertex (0) or pixel (1), the second
                    // contains start in its high half and instruction count
                    // in its low half. Retain raw microcode; the shader
                    // translator and rasterizer are separate future stages.
                    let shader_type = arguments[0];
                    let start = arguments[1] >> 16;
                    let size = (arguments[1] & 0xFFFF) as usize;
                    if start != 0
                        || size == 0
                        || size != arguments.len() - 2
                        || shader_type > 1
                    {
                        engine.progress.stalled =
                            Some(GpuCommandBlocker::InvalidShaderPayload {
                                read_index: index,
                                header,
                            });
                        break;
                    }
                    let code = arguments[2..].to_vec();
                    if shader_type == 0 {
                        engine.active_vertex_shader = code;
                        engine.progress.vertex_shader_dwords = size;
                    } else {
                        engine.active_pixel_shader = code;
                        engine.progress.pixel_shader_dwords = size;
                    }
                }
                GpuPm4PacketKind::Command {
                    opcode: 0x3B,
                    predicated: false,
                } if arguments.len() == 1 => {
                    // Canary's INVALIDATE_STATE currently consumes a
                    // selective state-invalidation mask without backend
                    // side effects. Preserve the mask for the later renderer.
                    engine.progress.last_invalidation_mask = Some(arguments[0]);
                }
                GpuPm4PacketKind::Command {
                    opcode: 0x10,
                    predicated: false,
                } => {
                    // Type-3 NOP explicitly has no effects.
                }
                _ => {
                    engine.progress.stalled = Some(GpuCommandBlocker::UnsupportedPacket {
                        read_index: index,
                        header,
                    });
                    break;
                }
            }
            engine.progress.read_index = (index + total_packet_dwords) % total_dwords;
            engine.progress.packets_executed += 1;
            budget -= total_packet_dwords;
            if let Some(writeback) = snapshot.writeback {
                if !write_physical(writeback.physical_address, engine.progress.read_index) {
                    engine.progress.stalled = Some(GpuCommandBlocker::InvalidPhysicalAddress(
                        writeback.physical_address,
                    ));
                    break;
                }
            }
        }
        engine.progress.clone()
    }

    pub fn command_progress(&self) -> GpuCommandProgress {
        self.command_engine
            .lock()
            .expect("GPU processor poisoned")
            .progress
            .clone()
    }

    pub fn snapshot(&self) -> GuestGpuSnapshot {
        self.inner.lock().expect("guest GPU state poisoned").clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pm4_executor_updates_read_pointer_but_never_skips_unknown_shader_packets() {
        use std::cell::RefCell;
        let gpu = GuestGpuState::default();
        gpu.initialize_ring(0, 12).unwrap();
        gpu.enable_read_pointer_writeback(0x10000, 6).unwrap();
        let mut ring = vec![0xC011_4800];
        ring.extend([0_u32; 18]);
        ring.extend([0x0000_0800, 0x1234_5678, 0x8000_0000]);
        ring.extend([0xC000_3B00, 0, 0xC000_2B00, 0]);
        let physical_writes = RefCell::new(Vec::new());
        let progress = gpu.execute_known_pm4_prefix(
            ring.len() as u32,
            |address| ring.get((address / 4) as usize).copied(),
            |address, value| {
                physical_writes.borrow_mut().push((address, value));
                true
            },
        );
        assert_eq!(progress.read_index, 24);
        assert_eq!(progress.packets_executed, 4);
        assert_eq!(progress.last_invalidation_mask, Some(0));
        assert_eq!(progress.micro_engine_words, 18);
        assert_eq!(
            progress.stalled,
            Some(GpuCommandBlocker::UnsupportedPacket {
                read_index: 24,
                header: 0xC000_2B00,
            })
        );
        assert_eq!(
            gpu.read_mmio_bytes(XENON_GPU_MMIO_BASE + 0x800 * 4, 4),
            Ok(vec![0x12, 0x34, 0x56, 0x78])
        );
        assert_eq!(physical_writes.borrow().last(), Some(&(0x10000, 24)));
        // Retrying cannot jump over the unsupported command or fake a fence.
        let again = gpu.execute_known_pm4_prefix(
            ring.len() as u32,
            |address| ring.get((address / 4) as usize).copied(),
            |_, _| true,
        );
        assert_eq!(again.read_index, 24);
        assert_eq!(again.packets_executed, 4);
    }

    #[test]
    fn pm4_im_load_immediate_keeps_real_microcode_without_rendering() {
        let gpu = GuestGpuState::default();
        gpu.initialize_ring(0, 12).unwrap();
        let words = [
            0xC003_2B00,
            0,
            2,
            0xDEAD_BEEF,
            0xABCD_0123,
            0xC002_2B00,
            1,
            1,
            0x1020_3040,
        ];
        let progress = gpu.execute_known_pm4_prefix(
            words.len() as u32,
            |address| words.get((address / 4) as usize).copied(),
            |_, _| true,
        );
        assert_eq!(progress.read_index, words.len() as u32);
        assert_eq!(progress.packets_executed, 2);
        assert_eq!(progress.vertex_shader_dwords, 2);
        assert_eq!(progress.pixel_shader_dwords, 1);
        assert_eq!(progress.stalled, None);
        let state = gpu.command_engine.lock().unwrap();
        assert_eq!(state.active_vertex_shader, [0xDEAD_BEEF, 0xABCD_0123]);
        assert_eq!(state.active_pixel_shader, [0x1020_3040]);
    }

    #[test]
    fn pm4_rejects_invalid_shader_upload_without_advancing() {
        let gpu = GuestGpuState::default();
        gpu.initialize_ring(0, 12).unwrap();
        let words = [0xC002_2B00, 2, 1, 0xABCD_0123];
        let progress = gpu.execute_known_pm4_prefix(
            words.len() as u32,
            |address| words.get((address / 4) as usize).copied(),
            |_, _| true,
        );
        assert_eq!(progress.read_index, 0);
        assert_eq!(progress.packets_executed, 0);
        assert_eq!(
            progress.stalled,
            Some(GpuCommandBlocker::InvalidShaderPayload {
                read_index: 0,
                header: words[0],
            })
        );
        assert_eq!(progress.vertex_shader_dwords, 0);
        assert_eq!(progress.pixel_shader_dwords, 0);
    }

    #[test]
    fn pm4_reg_rmw_uses_canary_register_and_immediate_operand_selection() {
        let gpu = GuestGpuState::default();
        gpu.initialize_ring(0, 12).unwrap();
        for (index, value) in [(0x800_u32, 0xF0F0_u32), (0x801, 0x0FF0), (0x802, 0x1001)] {
            gpu.write_mmio_bytes(XENON_GPU_MMIO_BASE + index * 4, &value.to_be_bytes())
                .unwrap();
        }
        let words = [
            0xC002_2100,
            0xC000_0800,
            0x801,
            0x802,
            0xC002_2100,
            0x800,
            0xFFFF,
            0x0F00,
        ];
        let progress = gpu.execute_known_pm4_prefix(
            words.len() as u32,
            |address| words.get((address / 4) as usize).copied(),
            |_, _| true,
        );
        assert_eq!(progress.read_index, words.len() as u32);
        assert_eq!(progress.packets_executed, 2);
        assert_eq!(progress.stalled, None);
        assert_eq!(
            gpu.read_mmio_bytes(XENON_GPU_MMIO_BASE + 0x800 * 4, 4),
            Ok(0x1FF1_u32.to_be_bytes().to_vec())
        );
    }

    #[test]
    fn pm4_decoder_identifies_real_xsdk_packets_without_executing_them() {
        // The first packet of the real homebrew ring is an 18-word ME_INIT.
        let mut words = vec![0xC011_4800];
        words.extend([0_u32; 18]);
        // A two-register type-0 write, type-2 NOP, event fence write,
        // and the indirect buffer packet observed in XSDK.
        words.extend([
            0x0001_0800,
            0x1234_5678,
            0x9ABC_DEF0,
            0x8000_0000,
            0xC002_5800,
            3,
            0x0001_0022,
            1,
            0xC001_3F00,
            0x0002_0000,
            0x70,
        ]);
        let packets = decode_pm4_packets(&words).unwrap();
        assert_eq!(packets.len(), 5);
        assert_eq!(packets[0].payload_dwords, 18);
        assert_eq!(
            packets[0].kind,
            GpuPm4PacketKind::Command {
                opcode: 0x48,
                predicated: false,
            }
        );
        assert_eq!(packets[1].offset_dwords, 19);
        assert_eq!(
            packets[1].kind,
            GpuPm4PacketKind::RegisterWrite {
                base_index: 0x800,
                repeated: false,
            }
        );
        assert_eq!(packets[2].kind, GpuPm4PacketKind::Nop);
        assert_eq!(
            packets[3].kind,
            GpuPm4PacketKind::Command {
                opcode: 0x58,
                predicated: false,
            }
        );
        assert_eq!(packets[3].payload_dwords, 3);
        assert_eq!(
            packets[4].kind,
            GpuPm4PacketKind::Command {
                opcode: 0x3F,
                predicated: false,
            }
        );
    }

    #[test]
    fn pm4_decoder_rejects_partial_packets_without_skipping() {
        assert_eq!(
            decode_pm4_packets(&[0xC002_5800, 3, 0x0001_0022]),
            Err(GpuPm4DecodeError::TruncatedPacket {
                offset_dwords: 0,
                payload_dwords: 3,
                remaining_dwords: 2,
            })
        );
        let packets = decode_pm4_packets(&[0x4000_0001, 11, 22]).unwrap();
        assert_eq!(
            packets[0].kind,
            GpuPm4PacketKind::TwoRegisters {
                first_index: 1,
                second_index: 0,
            }
        );
        assert_eq!(packets[0].payload_dwords, 2);
        assert_eq!(decode_pm4_packets(&[]), Ok(Vec::new()));
    }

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
