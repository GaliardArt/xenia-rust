//! Minimal, deterministic PowerPC interpreter scaffolding.
//!
//! Only a deliberately small instruction subset is implemented. This is not
//! sufficient to boot an Xbox 360 title; unsupported instructions fail loudly.

use core::cmp::Ordering;

/// Diagnostic clock shared by all CPUs: `POLL_CLOCK_OFF` means `mftb` follows the instruction
/// count; any other value is returned as the time base (see `Gamepad::enable_poll_clock`).
pub static POLL_CLOCK_TICKS: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(POLL_CLOCK_OFF);
pub const POLL_CLOCK_OFF: u64 = u64::MAX;

use crate::address_space::AddressSpaceError;
use crate::memory::{GuestAddress, GuestMemoryAccess, MemoryError};

/// Decoded register operands for the Xenon VMX128 three-register format.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Vmx128RegisterFields {
    pub vd: usize,
    pub va: usize,
    pub vb: usize,
}

/// Extracts VMX128 register indices using the Xenon-specific split high bits.
///
/// VD and VB have 2 extension bits, while VA has a distinct 6th and 7th bit.
pub fn decode_vmx128_register_fields(instruction: u32) -> Vmx128RegisterFields {
    let vd_low = ((instruction >> 21) & 0x1F) as usize;
    let va_low = ((instruction >> 16) & 0x1F) as usize;
    let vb_low = ((instruction >> 11) & 0x1F) as usize;
    let vd_high = ((instruction >> 2) & 0x3) as usize;
    let va_high = ((instruction >> 5) & 0x1) as usize;
    let va_top = ((instruction >> 10) & 0x1) as usize;
    let vb_high = (instruction & 0x3) as usize;

    Vmx128RegisterFields {
        vd: vd_low | (vd_high << 5),
        va: va_low | (va_high << 5) | (va_top << 6),
        vb: vb_low | (vb_high << 5),
    }
}

#[cfg(test)]
fn round_shift_right_even(value: u32, shift: u32) -> u32 {
    if shift == 0 {
        return value;
    }
    if shift > 32 {
        return 0;
    }
    if shift == 32 {
        return u32::from(value > 0x8000_0000);
    }

    let truncated = value >> shift;
    let remainder_mask = (1_u32 << shift) - 1;
    let remainder = value & remainder_mask;
    let halfway = 1_u32 << (shift - 1);
    truncated + u32::from(remainder > halfway || (remainder == halfway && truncated & 1 != 0))
}

fn quiet_altivec_nan(value: f32) -> f32 {
    f32::from_bits(value.to_bits() | 0x0040_0000)
}

fn altivec_fp_minmax(a: f32, b: f32, maximum: bool) -> f32 {
    if a.is_nan() {
        return quiet_altivec_nan(a);
    }
    if b.is_nan() {
        return quiet_altivec_nan(b);
    }
    if a == 0.0 && b == 0.0 {
        let a_bits = a.to_bits();
        let b_bits = b.to_bits();
        return f32::from_bits(if maximum {
            a_bits & b_bits
        } else {
            a_bits | b_bits
        });
    }
    if maximum {
        if a >= b { a } else { b }
    } else if a <= b {
        a
    } else {
        b
    }
}

fn flush_vscr_nj_denormal(value: f32, vscr: u32) -> f32 {
    if vscr & (1 << 15) != 0 && value.is_subnormal() {
        f32::from_bits(value.to_bits() & 0x8000_0000)
    } else {
        value
    }
}

#[cfg(test)]
fn f32_to_f16_bits(value: f32) -> u16 {
    let bits = value.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exponent = ((bits >> 23) & 0xFF) as i32;
    let fraction = bits & 0x007F_FFFF;

    if exponent == 0xFF {
        if fraction == 0 {
            return sign | 0x7C00;
        }
        // Preserve the most significant payload bits and always quiet a NaN.
        let payload = ((fraction >> 13) as u16) | 0x0200;
        return sign | 0x7C00 | payload;
    }

    let unbiased_exponent = if exponent == 0 { -126 } else { exponent - 127 };
    let significand = if exponent == 0 {
        fraction
    } else {
        fraction | 0x0080_0000
    };

    if unbiased_exponent > 15 {
        return sign | 0x7C00;
    }

    if unbiased_exponent >= -14 {
        let half_exponent = unbiased_exponent + 15;
        let rounded_fraction = round_shift_right_even(fraction, 13);
        let (half_exponent, half_fraction) = if rounded_fraction == 0x400 {
            (half_exponent + 1, 0)
        } else {
            (half_exponent, rounded_fraction)
        };
        if half_exponent >= 31 {
            sign | 0x7C00
        } else {
            sign | ((half_exponent as u16) << 10) | (half_fraction as u16 & 0x03FF)
        }
    } else {
        // Half subnormals are integer multiples of 2^-24. Round directly
        // in that unit so ties at zero and at the normal/subnormal boundary
        // obey the same round-to-nearest, ties-to-even rule.
        let shift = (-unbiased_exponent - 1) as u32;
        let rounded = round_shift_right_even(significand, shift);
        if rounded >= 0x400 {
            sign | 0x0400
        } else {
            sign | rounded as u16
        }
    }
}
fn f32_to_f16_bits_toward_zero(value: f32) -> u16 {
    let bits = value.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exponent = ((bits >> 23) & 0xFF) as i32;
    let fraction = bits & 0x007F_FFFF;

    if exponent == 0xFF {
        if fraction == 0 {
            return sign | 0x7C00;
        }
        let payload = ((fraction >> 13) as u16) | 0x0200;
        return sign | 0x7C00 | payload;
    }

    let unbiased_exponent = if exponent == 0 { -126 } else { exponent - 127 };
    let significand = if exponent == 0 {
        fraction
    } else {
        fraction | 0x0080_0000
    };

    if unbiased_exponent > 15 {
        return sign | 0x7BFF;
    }

    if unbiased_exponent >= -14 {
        let half_exponent = (unbiased_exponent + 15) as u16;
        sign | (half_exponent << 10) | ((fraction >> 13) as u16)
    } else {
        let shift = (-unbiased_exponent - 1) as u32;
        if shift >= 32 {
            return sign;
        }
        let truncated = significand >> shift;
        if truncated >= 0x400 {
            sign | 0x0400
        } else {
            sign | truncated as u16
        }
    }
}

fn f16_bits_to_f32(bits: u16) -> f32 {
    let sign = ((bits as u32) & 0x8000) << 16;
    let exponent = ((bits >> 10) & 0x1F) as u32;
    let mantissa = (bits & 0x03FF) as u32;
    let output = match exponent {
        0 if mantissa == 0 => sign,
        0 => {
            let mut normalized = mantissa;
            let mut shift = 0;
            while normalized & 0x0400 == 0 {
                normalized <<= 1;
                shift += 1;
            }
            let exp = 127 - 15 - shift + 1;
            sign | (exp << 23) | ((normalized & 0x03FF) << 13)
        }
        31 => sign | 0x7F80_0000 | (mantissa << 13),
        _ => sign | ((exponent + 112) << 23) | (mantissa << 13),
    };
    f32::from_bits(output)
}

/// PowerPC MSR floating-point exception mode bits in Xenon's 64-bit MSR.
pub const PPC_MSR_FE0: u64 = 1 << 11;
pub const PPC_MSR_FE1: u64 = 1 << 8;
/// MSR[FP], which enables execution of scalar floating-point instructions.
pub const PPC_MSR_FP: u64 = 1 << 13;
/// Effective address of the Xenon Program Exception vector.
pub const PPC_SYSTEM_RESET_VECTOR: u32 = 0x100;
pub const PPC_MACHINE_CHECK_VECTOR: u32 = 0x200;
pub const PPC_DATA_STORAGE_VECTOR: u32 = 0x300;
pub const PPC_DATA_SEGMENT_VECTOR: u32 = 0x380;
pub const PPC_DSISR_STORE: u32 = 1 << 25;
pub const PPC_INSTRUCTION_STORAGE_VECTOR: u32 = 0x400;
pub const PPC_INSTRUCTION_SEGMENT_VECTOR: u32 = 0x480;
pub const PPC_EXTERNAL_INTERRUPT_VECTOR: u32 = 0x500;
pub const PPC_ALIGNMENT_VECTOR: u32 = 0x600;
pub const PPC_PROGRAM_EXCEPTION_VECTOR: u32 = 0x700;
pub const PPC_FP_UNAVAILABLE_VECTOR: u32 = 0x800;
pub const PPC_DECREMENTER_VECTOR: u32 = 0x900;
pub const PPC_HYPERVISOR_DECREMENTER_VECTOR: u32 = 0x980;
pub const PPC_SYSTEM_CALL_VECTOR: u32 = 0xC00;
pub const PPC_TRACE_VECTOR: u32 = 0xD00;
pub const PPC_PERFORMANCE_MONITOR_VECTOR: u32 = 0xF00;
pub const PPC_VPU_UNAVAILABLE_VECTOR: u32 = 0xF20;
pub const PPC_INSTRUCTION_ADDRESS_BREAKPOINT_VECTOR: u32 = 0x1300;
pub const PPC_MAINTENANCE_VECTOR: u32 = 0x1600;
pub const PPC_VPU_ASSIST_VECTOR: u32 = 0x1700;
pub const PPC_THERMAL_VECTOR: u32 = 0x1800;
/// Compatibility names for the Xenon VPU exception vectors.
pub const PPC_ALTIVEC_UNAVAILABLE_VECTOR: u32 = PPC_VPU_UNAVAILABLE_VECTOR;
pub const PPC_VECTOR_ASSIST_VECTOR: u32 = PPC_VPU_ASSIST_VECTOR;
pub const PPC_MSR_EE: u64 = 1 << 15;
pub const PPC_MSR_PR: u64 = 1 << 14;
pub const PPC_MSR_ME: u64 = 1 << 12;
pub const PPC_MSR_SE: u64 = 1 << 10;
pub const PPC_MSR_BE: u64 = 1 << 9;
pub const PPC_MSR_HV: u64 = 1 << 60;
pub const PPC_MSR_SF: u64 = 1 << 63;
pub const PPC_MSR_VP: u64 = 1 << 25;
pub const PPC_SPR_DECREMENTER: u16 = 22;
pub const PPC_SPR_HYPERVISOR_DECREMENTER: u16 = 310;
pub const PPC_SPR_HYPERVISOR_SRR0: u16 = 314;
pub const PPC_SPR_HYPERVISOR_SRR1: u16 = 315;
/// SRR1 bit 43: the program exception was a floating-point enabled exception.
pub const PPC_SRR1_FP_ENABLED_EXCEPTION: u64 = 1 << 20;
/// SRR1 bit 47: SRR0 identifies a subsequent instruction, not the faulting one.
pub const PPC_SRR1_IMPRECISE: u64 = 1 << 16;

#[derive(Clone, Debug, PartialEq)]
pub struct PpcState {
    /// General-purpose registers. The Xenon PPC context uses 64-bit GPR storage.
    pub gpr: [u64; 32],
    pub fpr: [f64; 32],
    /// VMX128 register file. Each vector is stored in guest byte order.
    pub vr: [[u8; 16]; 128],
    pub pc: u32,
    /// Xenon's 64-bit Machine State Register.
    pub msr: u64,
    /// Machine Status Save/Restore Register 0.
    pub srr0: u64,
    /// Machine Status Save/Restore Register 1.
    pub srr1: u64,
    /// Hypervisor Machine Status Save/Restore Registers.
    pub hsrr0: u64,
    pub hsrr1: u64,
    /// Data Address Register, populated by Data Storage exceptions.
    pub dar: u32,
    /// Data Storage Interrupt Status Register (DSISR).
    pub dsisr: u32,
    pub lr: u64,
    pub ctr: u64,
    pub xer: u64,
    pub cr: [u8; 8],
    pub fpscr: u32,
    pub vscr: u32,
}

impl Default for PpcState {
    fn default() -> Self {
        Self {
            gpr: [0; 32],
            fpr: [0.0; 32],
            vr: [[0; 16]; 128],
            pc: 0,
            msr: 0,
            srr0: 0,
            srr1: 0,
            hsrr0: 0,
            hsrr1: 0,
            dar: 0,
            dsisr: 0,
            lr: 0,
            ctr: 0,
            xer: 0,
            cr: [0; 8],
            fpscr: 0,
            vscr: 0,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PpcError {
    Memory(MemoryError),
    AddressSpace(AddressSpaceError),
    UnsupportedInstruction {
        pc: u32,
        opcode: u32,
    },
    UnsupportedBranchOption {
        pc: u32,
        bo: u8,
    },
    /// Host-visible trap for Xenon system calls (LEV=0) and Xenia import thunks (LEV=2).
    /// The caller resolves the guest PC/import and resumes execution after dispatch.
    SystemCall {
        pc: u32,
        level: u8,
    },
    /// The caller must dispatch or explicitly consume this exception before stepping again.
    PendingException(PpcException),
    /// A machine-check input arrived while MSR[ME] was clear (checkstop).
    MachineCheckCheckstop,
}

impl From<MemoryError> for PpcError {
    fn from(value: MemoryError) -> Self {
        Self::Memory(value)
    }
}

impl From<AddressSpaceError> for PpcError {
    fn from(value: AddressSpaceError) -> Self {
        Self::AddressSpace(value)
    }
}

/// Executes a small subset of PPC instructions against guest memory.
#[derive(Clone, Copy, Debug, Default)]
struct FpExceptionFlags {
    invalid: bool,
    div_zero: bool,
    overflow: bool,
    underflow: bool,
    inexact: bool,
    raise_inexact: bool,
    fraction_rounded: bool,
    /// Whether this instruction updates FPSCR[FR:FI]. Comparisons and
    /// non-rounding estimate operations preserve the previous status.
    update_rounding: bool,
    invalid_cause: u32,
}

/// Interpretation of MSR[FE0:FE1] for floating-point enabled exceptions.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PpcMemoryAccess {
    Read,
    Write,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PpcProgramExceptionCause {
    IllegalInstruction,
    PrivilegedInstruction,
    Trap,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PpcFpExceptionMode {
    Disabled,
    ImpreciseNonRecoverable,
    ImpreciseRecoverable,
    Precise,
}

/// A guest-visible floating-point exception awaiting CPU-layer handling.
///
/// `instruction_pc` identifies the instruction that first raised the event;
/// in imprecise modes it is not necessarily the architecturally saved SRR0.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PpcException {
    /// A data load/store failed at the supplied effective address.
    DataStorage {
        instruction_pc: u32,
        effective_address: u32,
        access: PpcMemoryAccess,
    },
    DataSegment {
        instruction_pc: u32,
        effective_address: u32,
    },
    /// Instruction fetch failed for the current guest PC.
    InstructionStorage {
        instruction_pc: u32,
    },
    InstructionSegment {
        instruction_pc: u32,
    },
    InstructionAddressBreakpoint {
        instruction_pc: u32,
    },
    /// A scalar memory operand violated its architectural alignment.
    Alignment {
        instruction_pc: u32,
        effective_address: u32,
        access: PpcMemoryAccess,
    },
    Program {
        instruction_pc: u32,
        cause: PpcProgramExceptionCause,
    },
    /// An FP instruction was attempted while MSR[FP] was clear.
    FloatingPointUnavailable {
        instruction_pc: u32,
    },
    SystemReset {
        next_pc: u32,
    },
    MachineCheck {
        next_pc: u32,
    },
    ExternalInterrupt {
        next_pc: u32,
    },
    DecrementerInterrupt {
        next_pc: u32,
    },
    HypervisorDecrementer {
        next_pc: u32,
    },
    Trace {
        next_pc: u32,
    },
    PerformanceMonitor {
        next_pc: u32,
    },
    Maintenance {
        next_pc: u32,
    },
    Thermal {
        next_pc: u32,
    },
    AltivecUnavailable {
        instruction_pc: u32,
    },
    VectorAssist {
        instruction_pc: u32,
    },
    FloatingPoint {
        instruction_pc: u32,
        causes: u32,
        mode: PpcFpExceptionMode,
    },
    /// Enabling FE0/FE1 while FPSCR.FEX is already set raises a
    /// program exception associated with the next instruction address.
    FloatingPointEnableTransition {
        next_pc: u32,
        causes: u32,
        mode: PpcFpExceptionMode,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct LoadReservation {
    address: u32,
    width: u8,
    observed: u64,
}

#[derive(Clone, Debug, Default)]
pub struct PpcInterpreter {
    pub state: PpcState,
    pending_exception: Option<PpcException>,
    // Held across instruction quanta for the same hardware interpreter.
    // GuestMemoryAccess is currently not a multi-core atomic reservation
    // backend, so observable-value validation is still conservative.
    load_reservation: Option<LoadReservation>,
    // Monotonic virtual time-base clock per Xenon hardware interpreter.
    // This deterministic instruction-tick baseline must be replaced by
    // shared emulated-clock ticks for full timing fidelity.
    time_base: u64,
    decrementer: u32,
    hypervisor_decrementer: u32,
    instruction_address_breakpoint: Option<u32>,
    system_reset_pending: bool,
    machine_check_pending: bool,
    external_interrupt_pending: bool,
    decrementer_interrupt_pending: bool,
    trace_pending: bool,
    performance_monitor_pending: bool,
    maintenance_pending: bool,
    thermal_pending: bool,
    last_step_was_branch: bool,
    last_step_was_rfid: bool,
    last_step_was_isync: bool,
}

/// Carry out of bit 31 of `a + b + carry_in`, using only the low words.
///
/// Xbox 360 titles run in 32-bit mode: Canary derives XER[CA] for the add/subtract-carrying
/// family from the low 32 bits (`SubDidCarry` / `AddWithCarryDidCarry` in ppc_emit_alu.cc), even
/// though the results are full 64-bit. The D3D runtime of real titles relies on this, e.g. the
/// `sub; subfic 0; subfe` idiom as an equality test on a value whose upper word is not canonical.
fn carry_out_of_low_word(a: u64, b: u64, carry_in: u64) -> bool {
    ((a as u32 as u64) + (b as u32 as u64) + carry_in) >> 32 != 0
}

impl PpcInterpreter {
    /// Decodes the four architecturally distinct MSR[FE0:FE1] modes.
    pub fn fp_exception_mode(&self) -> PpcFpExceptionMode {
        match (
            self.state.msr & PPC_MSR_FE0 != 0,
            self.state.msr & PPC_MSR_FE1 != 0,
        ) {
            (false, false) => PpcFpExceptionMode::Disabled,
            (false, true) => PpcFpExceptionMode::ImpreciseNonRecoverable,
            (true, false) => PpcFpExceptionMode::ImpreciseRecoverable,
            (true, true) => PpcFpExceptionMode::Precise,
        }
    }

    /// Requests a non-maskable system reset input.
    pub fn request_system_reset(&mut self) {
        self.system_reset_pending = true;
    }

    /// Requests a machine-check input. It is delivered only when MSR[ME] is set.
    pub fn request_machine_check(&mut self) {
        self.machine_check_pending = true;
    }

    /// Requests a performance-monitor interrupt.
    pub fn request_performance_monitor_interrupt(&mut self) {
        self.performance_monitor_pending = true;
    }

    pub fn request_maintenance_interrupt(&mut self) {
        self.maintenance_pending = true;
    }

    pub fn request_thermal_interrupt(&mut self) {
        self.thermal_pending = true;
    }

    pub fn clear_thermal_interrupt(&mut self) {
        self.thermal_pending = false;
    }

    /// Requests a trace exception at the next instruction boundary.
    pub fn request_trace_exception(&mut self) {
        self.trace_pending = true;
    }

    pub fn raise_data_segment_exception(
        &mut self,
        instruction_pc: u32,
        effective_address: u32,
    ) -> PpcException {
        let exception = PpcException::DataSegment {
            instruction_pc,
            effective_address,
        };
        self.pending_exception = Some(exception);
        exception
    }

    pub fn raise_instruction_segment_exception(&mut self, instruction_pc: u32) -> PpcException {
        let exception = PpcException::InstructionSegment { instruction_pc };
        self.pending_exception = Some(exception);
        exception
    }

    pub fn set_instruction_address_breakpoint(&mut self, address: Option<u32>) {
        self.instruction_address_breakpoint = address.map(|value| value & !3);
    }

    pub fn raise_altivec_unavailable(&mut self, instruction_pc: u32) -> PpcException {
        let exception = PpcException::AltivecUnavailable { instruction_pc };
        self.pending_exception = Some(exception);
        exception
    }

    pub fn raise_vector_assist(&mut self, instruction_pc: u32) -> PpcException {
        let exception = PpcException::VectorAssist { instruction_pc };
        self.pending_exception = Some(exception);
        exception
    }

    /// Requests a maskable external interrupt on this Xenon hardware thread.
    /// The request remains latched until MSR[EE] permits architectural delivery.
    pub fn request_external_interrupt(&mut self) {
        self.external_interrupt_pending = true;
    }

    /// Clears a previously asserted external interrupt request.
    pub fn clear_external_interrupt(&mut self) {
        self.external_interrupt_pending = false;
    }

    /// Raises a precise alignment exception for a misaligned scalar operand.
    pub fn raise_alignment_exception(
        &mut self,
        instruction_pc: u32,
        effective_address: u32,
        access: PpcMemoryAccess,
    ) -> PpcException {
        let exception = PpcException::Alignment {
            instruction_pc,
            effective_address,
            access,
        };
        self.pending_exception = Some(exception);
        exception
    }

    /// Raises a precise program exception with its architectural syndrome.
    pub fn raise_program_exception(
        &mut self,
        instruction_pc: u32,
        cause: PpcProgramExceptionCause,
    ) -> PpcException {
        let exception = PpcException::Program {
            instruction_pc,
            cause,
        };
        self.pending_exception = Some(exception);
        exception
    }

    /// Raises a precise Data Storage exception after a guest data access fails.
    pub fn raise_data_storage_exception(
        &mut self,
        instruction_pc: u32,
        effective_address: u32,
        access: PpcMemoryAccess,
    ) -> PpcException {
        let exception = PpcException::DataStorage {
            instruction_pc,
            effective_address,
            access,
        };
        self.pending_exception = Some(exception);
        exception
    }

    /// Removes the pending guest exception notification for CPU-layer handling.
    /// Ordinary floating-point events in imprecise modes are deferred until a
    /// synchronization point; FE-enable transitions are delivered immediately.
    pub fn take_pending_exception(&mut self) -> Option<PpcException> {
        self.pending_exception.take()
    }

    /// Inspects the unconsumed guest exception event.
    /// Ordinary imprecise events are held until synchronization; precise
    /// events and FE-enable transition events stop execution immediately.
    pub fn pending_exception(&self) -> Option<PpcException> {
        self.pending_exception
    }

    /// Restores a thread's deferred exception state when its saved PPC
    /// context is loaded onto a Xenon hardware thread.
    pub fn restore_pending_exception(&mut self, exception: Option<PpcException>) {
        self.pending_exception = exception;
    }

    /// Enters the Xenon Program Exception handler for the pending FP event.
    ///
    /// The saved MSR fields follow the Xenon PPU exception-entry mask. SRR1
    /// uses PowerPC's MSB-first bit numbering: bit 43 identifies an FP-enabled
    /// Program exception and bit 47 marks a subsequent saved instruction.
    /// For imprecise arithmetic events we retain the first faulting PC tracked
    /// by the interpreter; an FE-enable transition instead saves its next PC.
    pub fn enter_pending_exception(&mut self) -> Option<PpcException> {
        const SRR1_MSR_MASK: u64 = 0xFFFF_FFFF_87C0_FFFF;
        let exception = self.pending_exception.take()?;
        let machine_check_exception = matches!(exception, PpcException::MachineCheck { .. });
        let hypervisor_exception = matches!(exception, PpcException::HypervisorDecrementer { .. });
        let saved_msr = self.state.msr;
        let saved_me = if machine_check_exception {
            0
        } else {
            self.state.msr & PPC_MSR_ME
        };
        let mut program_syndrome = 0_u64;
        let (saved_pc, subsequent_instruction, fp_enabled_exception, vector) = match exception {
            PpcException::DataStorage {
                instruction_pc,
                effective_address,
                access,
            } => {
                self.state.dar = effective_address;
                self.state.dsisr = match access {
                    PpcMemoryAccess::Read => 0,
                    PpcMemoryAccess::Write => PPC_DSISR_STORE,
                };
                (instruction_pc as u64, false, false, PPC_DATA_STORAGE_VECTOR)
            }
            PpcException::DataSegment {
                instruction_pc,
                effective_address,
            } => {
                self.state.dar = effective_address;
                (instruction_pc as u64, false, false, PPC_DATA_SEGMENT_VECTOR)
            }
            PpcException::InstructionStorage { instruction_pc } => (
                instruction_pc as u64,
                false,
                false,
                PPC_INSTRUCTION_STORAGE_VECTOR,
            ),
            PpcException::InstructionSegment { instruction_pc } => (
                instruction_pc as u64,
                false,
                false,
                PPC_INSTRUCTION_SEGMENT_VECTOR,
            ),
            PpcException::InstructionAddressBreakpoint { instruction_pc } => (
                instruction_pc as u64,
                false,
                false,
                PPC_INSTRUCTION_ADDRESS_BREAKPOINT_VECTOR,
            ),
            PpcException::Alignment {
                instruction_pc,
                effective_address,
                ..
            } => {
                self.state.dar = effective_address;
                (instruction_pc as u64, false, false, PPC_ALIGNMENT_VECTOR)
            }
            PpcException::Program {
                instruction_pc,
                cause,
            } => {
                let syndrome = match cause {
                    PpcProgramExceptionCause::IllegalInstruction => 1 << 19,
                    PpcProgramExceptionCause::PrivilegedInstruction => 1 << 18,
                    PpcProgramExceptionCause::Trap => 1 << 17,
                };
                program_syndrome = syndrome;
                (
                    instruction_pc as u64,
                    false,
                    false,
                    PPC_PROGRAM_EXCEPTION_VECTOR,
                )
            }
            PpcException::SystemReset { next_pc } => {
                (next_pc as u64, false, false, PPC_SYSTEM_RESET_VECTOR)
            }
            PpcException::MachineCheck { next_pc } => {
                (next_pc as u64, false, false, PPC_MACHINE_CHECK_VECTOR)
            }
            PpcException::ExternalInterrupt { next_pc } => {
                (next_pc as u64, false, false, PPC_EXTERNAL_INTERRUPT_VECTOR)
            }
            PpcException::DecrementerInterrupt { next_pc } => {
                (next_pc as u64, false, false, PPC_DECREMENTER_VECTOR)
            }
            PpcException::HypervisorDecrementer { next_pc } => (
                next_pc as u64,
                false,
                false,
                PPC_HYPERVISOR_DECREMENTER_VECTOR,
            ),
            PpcException::Trace { next_pc } => (next_pc as u64, false, false, PPC_TRACE_VECTOR),
            PpcException::PerformanceMonitor { next_pc } => {
                (next_pc as u64, false, false, PPC_PERFORMANCE_MONITOR_VECTOR)
            }
            PpcException::Maintenance { next_pc } => {
                (next_pc as u64, false, false, PPC_MAINTENANCE_VECTOR)
            }
            PpcException::Thermal { next_pc } => (next_pc as u64, false, false, PPC_THERMAL_VECTOR),
            PpcException::AltivecUnavailable { instruction_pc } => (
                instruction_pc as u64,
                false,
                false,
                PPC_ALTIVEC_UNAVAILABLE_VECTOR,
            ),
            PpcException::VectorAssist { instruction_pc } => (
                instruction_pc as u64,
                false,
                false,
                PPC_VECTOR_ASSIST_VECTOR,
            ),
            PpcException::FloatingPointUnavailable { instruction_pc } => (
                instruction_pc as u64,
                false,
                false,
                PPC_FP_UNAVAILABLE_VECTOR,
            ),
            PpcException::FloatingPoint { instruction_pc, .. } => (
                instruction_pc as u64,
                false,
                true,
                PPC_PROGRAM_EXCEPTION_VECTOR,
            ),
            PpcException::FloatingPointEnableTransition { next_pc, .. } => {
                (next_pc as u64, true, true, PPC_PROGRAM_EXCEPTION_VECTOR)
            }
        };

        let exception_status = if subsequent_instruction {
            PPC_SRR1_IMPRECISE
        } else {
            0
        };
        let fp_enabled_status = if fp_enabled_exception {
            PPC_SRR1_FP_ENABLED_EXCEPTION
        } else {
            0
        };
        let saved_status =
            (saved_msr & SRR1_MSR_MASK) | fp_enabled_status | exception_status | program_syndrome;
        if hypervisor_exception {
            self.state.hsrr0 = saved_pc;
            self.state.hsrr1 = saved_status;
        } else {
            self.state.srr0 = saved_pc;
            self.state.srr1 = saved_status;
        }
        let hypervisor_entry = if hypervisor_exception || saved_msr & PPC_MSR_HV != 0 {
            PPC_MSR_HV
        } else {
            0
        };
        self.state.msr = PPC_MSR_SF | hypervisor_entry | saved_me;
        self.state.pc = vector;

        Some(exception)
    }

    /// Selects the highest-priority pending Xenon hardware exception.
    fn queue_enabled_interrupt(&mut self) -> Result<Option<PpcException>, PpcError> {
        if self.pending_exception.is_some() {
            return Ok(None);
        }
        let next_pc = self.state.pc;
        let exception = if self.system_reset_pending {
            self.system_reset_pending = false;
            PpcException::SystemReset { next_pc }
        } else if self.machine_check_pending {
            if self.state.msr & PPC_MSR_ME == 0 {
                return Err(PpcError::MachineCheckCheckstop);
            }
            self.machine_check_pending = false;
            PpcException::MachineCheck { next_pc }
        } else if self.trace_pending {
            self.trace_pending = false;
            PpcException::Trace { next_pc }
        } else if self.maintenance_pending && self.state.msr & PPC_MSR_EE != 0 {
            self.maintenance_pending = false;
            PpcException::Maintenance { next_pc }
        } else if self.external_interrupt_pending && self.state.msr & PPC_MSR_EE != 0 {
            // The external input is level-sensitive and remains asserted until
            // the device/controller explicitly deasserts it.
            PpcException::ExternalInterrupt { next_pc }
        } else if self.performance_monitor_pending && self.state.msr & PPC_MSR_EE != 0 {
            self.performance_monitor_pending = false;
            PpcException::PerformanceMonitor { next_pc }
        } else if self.decrementer_interrupt_pending && self.state.msr & PPC_MSR_EE != 0 {
            // DEC is level-sensitive; its handler must write a non-negative
            // value before the exception can stop being recognized.
            PpcException::DecrementerInterrupt { next_pc }
        } else if self.hypervisor_decrementer & 0x8000_0000 != 0
            && (self.state.msr & PPC_MSR_EE != 0 || self.state.msr & PPC_MSR_HV == 0)
        {
            PpcException::HypervisorDecrementer { next_pc }
        } else if self.thermal_pending && self.state.msr & PPC_MSR_EE != 0 {
            // Thermal input remains asserted until the thermal source clears.
            PpcException::Thermal { next_pc }
        } else {
            return Ok(None);
        };
        self.pending_exception = Some(exception);
        Ok(Some(exception))
    }

    /// Advances the time base (TB/TBU) by elapsed guest time that was not
    /// executed as instructions, such as a kernel sleep.
    /// The value `mftb` reads: the per-instruction time base, or in the diagnostic poll-clock mode
    /// the shared clock that only advances when the guest polls the controller.
    fn read_time_base(&self) -> u64 {
        match POLL_CLOCK_TICKS.load(std::sync::atomic::Ordering::Relaxed) {
            POLL_CLOCK_OFF => self.time_base,
            ticks => ticks,
        }
    }

    /// Sets the time base to the machine-wide guest time. Every hardware thread's `mftb` must
    /// read the same clock; per-interpreter counters made time jump (and run backwards) whenever
    /// a guest thread was rescheduled onto another hardware thread.
    pub fn set_time_base(&mut self, ticks: u64) {
        self.time_base = ticks;
    }

    pub fn time_base_value(&self) -> u64 {
        self.time_base
    }

    pub fn advance_time_base(&mut self, ticks: u64) {
        self.time_base = self.time_base.wrapping_add(ticks);
    }

    /// Advances DEC by Xenon time-base ticks. The caller supplies elapsed
    /// processor time; instruction count is deliberately not used as a clock.
    pub fn advance_decrementer(&mut self, ticks: u32) {
        let previous = self.decrementer;
        self.decrementer = previous.wrapping_sub(ticks);
        if previous & 0x8000_0000 == 0 && self.decrementer & 0x8000_0000 != 0 {
            self.decrementer_interrupt_pending = true;
        }
    }

    pub fn set_decrementer(&mut self, value: u32) {
        self.decrementer = value;
        self.decrementer_interrupt_pending = value & 0x8000_0000 != 0;
    }

    /// Requests the DEC exception independently of the current MSR[EE] state.
    /// Delivery is deferred until EE is set and an instruction boundary is reached.
    pub fn request_decrementer_interrupt(&mut self) {
        self.decrementer |= 0x8000_0000;
        self.decrementer_interrupt_pending = true;
    }

    /// Advances HDEC using elapsed time-base ticks. HDEC is a level-sensitive
    /// interrupt source and remains pending while its sign bit is set.
    pub fn advance_hypervisor_decrementer(&mut self, ticks: u32) {
        self.hypervisor_decrementer = self.hypervisor_decrementer.wrapping_sub(ticks);
    }

    pub fn set_hypervisor_decrementer(&mut self, value: u32) {
        self.hypervisor_decrementer = value;
    }

    /// Checks the alignment required by a scalar load/store and queues the
    /// architected Alignment exception instead of exposing a host memory error.
    fn trap_condition(to: u8, lhs: u64, rhs: u64, word: bool) -> bool {
        let (signed_lhs, signed_rhs, unsigned_lhs, unsigned_rhs) = if word {
            (
                lhs as u32 as i32 as i64,
                rhs as u32 as i32 as i64,
                lhs as u32 as u64,
                rhs as u32 as u64,
            )
        } else {
            (lhs as i64, rhs as i64, lhs, rhs)
        };
        // TO bits, most significant first: signed <, signed >, equal, unsigned <, unsigned >.
        (to & 0x10 != 0 && signed_lhs < signed_rhs)
            || (to & 0x08 != 0 && signed_lhs > signed_rhs)
            || (to & 0x04 != 0 && unsigned_lhs == unsigned_rhs)
            || (to & 0x02 != 0 && unsigned_lhs < unsigned_rhs)
            || (to & 0x01 != 0 && unsigned_lhs > unsigned_rhs)
    }

    fn check_fp_single_load_alignment(
        &mut self,
        instruction_pc: u32,
        effective_address: u32,
    ) -> Result<(), PpcError> {
        if effective_address & 3 != 0 && (effective_address & 0x1F) + 4 > 32 {
            self.check_data_alignment(instruction_pc, effective_address, 4, PpcMemoryAccess::Read)?;
        }
        Ok(())
    }

    fn check_fp_store_alignment(
        &mut self,
        instruction_pc: u32,
        effective_address: u32,
        width: u32,
    ) -> Result<(), PpcError> {
        if effective_address & 3 != 0 && (effective_address & 0xFFF) + width > 0x1000 {
            self.check_data_alignment(
                instruction_pc,
                effective_address,
                4,
                PpcMemoryAccess::Write,
            )?;
        }
        Ok(())
    }

    fn check_data_alignment(
        &mut self,
        instruction_pc: u32,
        effective_address: u32,
        alignment: u32,
        access: PpcMemoryAccess,
    ) -> Result<(), PpcError> {
        if effective_address & (alignment - 1) != 0 {
            let exception =
                self.raise_alignment_exception(instruction_pc, effective_address, access);
            return Err(PpcError::PendingException(exception));
        }
        Ok(())
    }

    /// Executes one instruction and automatically enters the Program Exception
    /// vector when an FP exception reaches its architectural delivery boundary.
    /// Returns the delivered exception so the host can log or inspect it.
    pub fn step_and_dispatch<M>(&mut self, memory: &mut M) -> Result<Option<PpcException>, PpcError>
    where
        M: GuestMemoryAccess,
        M::Error: Into<PpcError>,
    {
        match self.step(memory) {
            Ok(()) => Ok(None),
            Err(PpcError::PendingException(_)) => Ok(self.enter_pending_exception()),
            Err(error) => Err(error),
        }
    }

    /// Applies a full MSR write and detects the FE=00 -> FE!=00 transition
    /// that delivers an already-sticky FPSCR.FEX condition at the next PC.
    fn apply_msr_write(&mut self, value: u64, next_pc: u32) {
        let previous_mode = self.fp_exception_mode();
        self.state.msr = value;
        let mode = self.fp_exception_mode();
        self.state.pc = next_pc;
        if previous_mode == PpcFpExceptionMode::Disabled
            && mode != PpcFpExceptionMode::Disabled
            && self.state.fpscr & (1 << 30) != 0
            && self.pending_exception.is_none()
        {
            let causes = self.enabled_fpscr_exception_causes();
            if causes != 0 {
                self.pending_exception = Some(PpcException::FloatingPointEnableTransition {
                    next_pc,
                    causes,
                    mode,
                });
            }
        }
    }

    /// Returns an ordinary imprecise FP event that must be delivered before
    /// an FPSCR instruction begins. FPSCR instructions serialize prior
    /// floating-point work, including its enabled-exception handler.
    fn pending_imprecise_fp_exception(&self) -> Option<PpcException> {
        match self.pending_exception {
            Some(
                exception @ PpcException::FloatingPoint {
                    mode:
                        PpcFpExceptionMode::ImpreciseNonRecoverable
                        | PpcFpExceptionMode::ImpreciseRecoverable,
                    ..
                },
            ) => Some(exception),
            _ => None,
        }
    }

    fn branch_condition(&mut self, bo: u8, bi: usize) -> bool {
        let ignore_cr = bo & 0x10 != 0;
        let expected_cr = bo & 0x08 != 0;
        let ignore_ctr = bo & 0x04 != 0;
        let branch_if_ctr_zero = bo & 0x02 != 0;

        let condition_ok = if ignore_cr {
            true
        } else {
            let field = bi / 4;
            let bit = 1 << (3 - (bi % 4));
            (self.state.cr[field] & bit != 0) == expected_cr
        };

        let count_ok = if ignore_ctr {
            true
        } else {
            self.state.ctr = self.state.ctr.wrapping_sub(1);
            // The Xenon tests only the low 32 bits of CTR (Canary truncates it to 32 bits for the
            // zero test, ppc_emit_control.cc); titles rely on it with counts that arrive
            // zero-extended from `lwz`.
            (self.state.ctr as u32 != 0) != branch_if_ctr_zero
        };

        condition_ok && count_ok
    }

    fn packed_cr(&self) -> u32 {
        self.state
            .cr
            .iter()
            .enumerate()
            .fold(0_u32, |bits, (field, nibble)| {
                bits | (u32::from(*nibble & 0x0F) << (28 - 4 * field))
            })
    }

    fn store_cr_fields(&mut self, bits: u32, fxm: u8) {
        for (field, nibble) in self.state.cr.iter_mut().enumerate() {
            if fxm & (0x80 >> field) != 0 {
                *nibble = ((bits >> (28 - 4 * field)) & 0xF) as u8;
            }
        }
    }

    fn set_cr_field(&mut self, field: usize, ordering: Ordering) {
        let result = match ordering {
            Ordering::Less => 0b1000,
            Ordering::Greater => 0b0100,
            Ordering::Equal => 0b0010,
        };
        let summary_overflow = ((self.state.xer >> 31) & 1) as u8;
        self.state.cr[field] = result | summary_overflow;
    }

    fn update_overflow(&mut self, overflow: bool) {
        const SO: u64 = 1 << 31;
        const OV: u64 = 1 << 30;
        self.state.xer &= !OV;
        if overflow {
            self.state.xer |= OV | SO;
        }
    }

    fn set_carry(&mut self, carry: bool) {
        const CA: u64 = 1 << 29;
        self.state.xer = (self.state.xer & !CA) | ((carry as u64) << 29);
    }

    fn rotate_mask32(begin: u32, end: u32) -> u32 {
        let mut mask = 0_u32;
        let mut bit = begin;
        loop {
            mask |= 1_u32 << (31 - bit);
            if bit == end {
                break;
            }
            bit = (bit + 1) & 0x1F;
        }
        mask
    }

    fn rotate_mask64(begin: u32, end: u32) -> u64 {
        let mut mask = 0_u64;
        let mut bit = begin;
        loop {
            mask |= 1_u64 << (63 - bit);
            if bit == end {
                break;
            }
            bit = (bit + 1) & 0x3F;
        }
        mask
    }

    fn copy_fpscr_to_cr1(&mut self) {
        // PowerPC record-form floating-point instructions copy FPSCR[0:3]
        // (FX, FEX, VX, OX) into CR1; CR1 is not a sign/zero compare.
        self.state.cr[1] = ((self.state.fpscr >> 28) & 0x0F) as u8;
    }

    fn refresh_fpscr_fex(&mut self) {
        const FEX: u32 = 1 << 30;
        const VX: u32 = 1 << 29;
        const OX: u32 = 1 << 28;
        const UX: u32 = 1 << 27;
        const ZX: u32 = 1 << 26;
        const XX: u32 = 1 << 25;
        const VE: u32 = 1 << 7;
        const OE: u32 = 1 << 6;
        const UE: u32 = 1 << 5;
        const ZE: u32 = 1 << 4;
        const XE: u32 = 1 << 3;

        const VX_CAUSES: u32 = 0x01F8_0700;

        if self.state.fpscr & VX_CAUSES != 0 {
            self.state.fpscr |= VX;
        } else {
            self.state.fpscr &= !VX;
        }

        let enabled = (self.state.fpscr & VX != 0 && self.state.fpscr & VE != 0)
            || (self.state.fpscr & OX != 0 && self.state.fpscr & OE != 0)
            || (self.state.fpscr & UX != 0 && self.state.fpscr & UE != 0)
            || (self.state.fpscr & ZX != 0 && self.state.fpscr & ZE != 0)
            || (self.state.fpscr & XX != 0 && self.state.fpscr & XE != 0);
        if enabled {
            self.state.fpscr |= FEX;
        } else {
            self.state.fpscr &= !FEX;
        }
    }

    /// Checks sticky FPSCR state after an explicit FPSCR write. Unlike an
    /// arithmetic instruction, mtfs* can enable a previously recorded cause
    /// or set a cause and its enable bit in the same instruction.
    fn queue_fpscr_write_exception(&mut self, instruction_pc: u32, previous_fpscr: u32) {
        const FEX: u32 = 1 << 30;
        const VX: u32 = 1 << 29;
        const OX: u32 = 1 << 28;
        const UX: u32 = 1 << 27;
        const ZX: u32 = 1 << 26;
        const XX: u32 = 1 << 25;
        const VE: u32 = 1 << 7;
        const OE: u32 = 1 << 6;
        const UE: u32 = 1 << 5;
        const ZE: u32 = 1 << 4;
        const XE: u32 = 1 << 3;
        const VX_CAUSES: u32 = 0x01F8_0700;

        if self.state.fpscr & FEX == 0 || self.pending_exception.is_some() {
            return;
        }

        let newly_set = self.state.fpscr & !previous_fpscr;
        let mut causes = 0;

        let invalid_causes = self.state.fpscr & VX_CAUSES;
        if self.state.fpscr & VE != 0
            && (previous_fpscr & VE == 0 || newly_set & VX_CAUSES != 0)
            && invalid_causes != 0
        {
            causes |= VX | invalid_causes;
        }
        for (status, enable, cause) in [(OX, OE, OX), (UX, UE, UX), (ZX, ZE, ZX), (XX, XE, XX)] {
            if self.state.fpscr & status != 0
                && self.state.fpscr & enable != 0
                && (newly_set & status != 0 || previous_fpscr & enable == 0)
            {
                causes |= cause;
            }
        }

        let mode = self.fp_exception_mode();
        if causes != 0 && mode != PpcFpExceptionMode::Disabled {
            self.pending_exception = Some(PpcException::FloatingPoint {
                instruction_pc,
                causes,
                mode,
            });
        }
    }

    fn enabled_fpscr_exception_causes(&self) -> u32 {
        const VX: u32 = 1 << 29;
        const OX: u32 = 1 << 28;
        const UX: u32 = 1 << 27;
        const ZX: u32 = 1 << 26;
        const XX: u32 = 1 << 25;
        const VE: u32 = 1 << 7;
        const OE: u32 = 1 << 6;
        const UE: u32 = 1 << 5;
        const ZE: u32 = 1 << 4;
        const XE: u32 = 1 << 3;
        const VX_CAUSES: u32 = 0x01F8_0700;

        let fpscr = self.state.fpscr;
        let mut causes = 0;
        if fpscr & VX != 0 && fpscr & VE != 0 {
            causes |= VX | (fpscr & VX_CAUSES);
        }
        for (status, enable, cause) in [(OX, OE, OX), (UX, UE, UX), (ZX, ZE, ZX), (XX, XE, XX)] {
            if fpscr & status != 0 && fpscr & enable != 0 {
                causes |= cause;
            }
        }
        causes
    }

    fn update_fpscr_exceptions(&mut self, exceptions: FpExceptionFlags, record: bool) {
        const FX: u32 = 1 << 31;
        const VX: u32 = 1 << 29;
        const OX: u32 = 1 << 28;
        const UX: u32 = 1 << 27;
        const ZX: u32 = 1 << 26;
        const XX: u32 = 1 << 25;
        const FR: u32 = 1 << 18;
        const FI: u32 = 1 << 17;

        if exceptions.update_rounding {
            self.state.fpscr &= !(FR | FI);
            if exceptions.fraction_rounded {
                self.state.fpscr |= FR;
            }
            if exceptions.inexact {
                self.state.fpscr |= FI;
            }
        }
        let mut raised = 0;
        if exceptions.invalid {
            raised |= VX | exceptions.invalid_cause;
        }
        if exceptions.div_zero {
            raised |= ZX;
        }
        if exceptions.overflow {
            raised |= OX;
        }
        if exceptions.underflow {
            raised |= UX;
        }
        if exceptions.raise_inexact {
            raised |= XX;
        }
        if raised & !self.state.fpscr != 0 {
            self.state.fpscr |= FX;
        }
        self.state.fpscr |= raised;

        // FPSCR enable bits request a guest exception for this instruction.
        // Do not infer this solely from sticky FEX: the same cause may have
        // been recorded by an earlier instruction.
        let mut enabled_causes = 0;
        if exceptions.invalid && self.state.fpscr & (1 << 7) != 0 {
            enabled_causes |= VX | exceptions.invalid_cause;
        }
        if exceptions.div_zero && self.state.fpscr & (1 << 4) != 0 {
            enabled_causes |= ZX;
        }
        if exceptions.overflow && self.state.fpscr & (1 << 6) != 0 {
            enabled_causes |= OX;
        }
        if exceptions.underflow && self.state.fpscr & (1 << 5) != 0 {
            enabled_causes |= UX;
        }
        if exceptions.raise_inexact && self.state.fpscr & (1 << 3) != 0 {
            enabled_causes |= XX;
        }
        let fp_exception_mode = self.fp_exception_mode();
        if enabled_causes != 0
            && fp_exception_mode != PpcFpExceptionMode::Disabled
            && self.pending_exception.is_none()
        {
            self.pending_exception = Some(PpcException::FloatingPoint {
                instruction_pc: self.state.pc,
                causes: enabled_causes,
                mode: fp_exception_mode,
            });
        }

        self.refresh_fpscr_fex();
        if record {
            self.copy_fpscr_to_cr1();
        }
    }

    fn set_fprf_for_value(&mut self, value: f64) {
        self.set_fprf_for_value_precision(value, false);
    }

    fn set_fprf_for_value_precision(&mut self, value: f64, single_precision: bool) {
        const FPRF_MASK: u32 = 0x0001_F000;
        let denormal = if single_precision {
            value.abs() < f32::MIN_POSITIVE as f64
        } else {
            value.is_subnormal()
        };
        let class = if value.is_nan() {
            if Self::is_signaling_nan(value) {
                0x00
            } else {
                0x11
            }
        } else if value.is_infinite() {
            if value.is_sign_negative() { 0x09 } else { 0x05 }
        } else if value == 0.0 {
            if value.is_sign_negative() { 0x12 } else { 0x02 }
        } else if denormal {
            if value.is_sign_negative() { 0x18 } else { 0x14 }
        } else if value.is_sign_negative() {
            0x08
        } else {
            0x04
        };
        self.state.fpscr = (self.state.fpscr & !FPRF_MASK) | ((class as u32) << 12);
    }

    fn set_fprf_condition(&mut self, condition: u8) {
        // Compare instructions update the four-bit FPCC field, not the
        // separate FPRF class bit C.
        const FPCC_MASK: u32 = 0x0000_F000;
        self.state.fpscr = (self.state.fpscr & !FPCC_MASK) | (((condition as u32) & 0x0F) << 12);
    }

    fn is_signaling_nan(value: f64) -> bool {
        let bits = value.to_bits();
        (bits & 0x7FF0_0000_0000_0000) == 0x7FF0_0000_0000_0000
            && (bits & 0x000F_FFFF_FFFF_FFFF) != 0
            && (bits & 0x0008_0000_0000_0000) == 0
    }

    #[allow(clippy::too_many_arguments)]
    fn update_fpscr_for_result(
        &mut self,
        value: f64,
        operands: &[f64],
        source_signaling_nan: bool,
        operation: u32,
        inexact: bool,
        fraction_rounded: bool,
        overflow: bool,
        underflow: bool,
        single_precision: bool,
        record: bool,
    ) -> bool {
        let has_nan_operand = operands.iter().any(|operand| operand.is_nan());
        let signaling_nan = source_signaling_nan
            || operands
                .iter()
                .any(|operand| Self::is_signaling_nan(*operand));
        let mut invalid_cause = if signaling_nan { 1 << 24 } else { 0 }; // VXSNAN

        // Determine invalid-operation causes from the operands themselves.
        // This matters for fused operations where a QNaN addend must not hide
        // an independent invalid infinity-times-zero product.
        match operation {
            18 if operands.len() >= 2 && operands[0] == 0.0 && operands[1] == 0.0 => {
                invalid_cause |= 1 << 21; // VXZDZ
            }
            18 if operands.len() >= 2 && operands[0].is_infinite() && operands[1].is_infinite() => {
                invalid_cause |= 1 << 22; // VXIDI
            }
            20 if operands.len() >= 2
                && operands[0].is_infinite()
                && operands[1].is_infinite()
                && operands[0].is_sign_negative() == operands[1].is_sign_negative() =>
            {
                invalid_cause |= 1 << 23; // VXISI: infinity minus same-sign infinity
            }
            21 if operands.len() >= 2
                && operands[0].is_infinite()
                && operands[1].is_infinite()
                && operands[0].is_sign_negative() != operands[1].is_sign_negative() =>
            {
                invalid_cause |= 1 << 23; // VXISI: opposite-sign infinities added
            }
            25 if operands.len() >= 2
                && ((operands[0].is_infinite() && operands[1] == 0.0)
                    || (operands[1].is_infinite() && operands[0] == 0.0)) =>
            {
                invalid_cause |= 1 << 20; // VXIMZ
            }
            28..=31
                if operands.len() >= 3
                    && ((operands[0].is_infinite() && operands[2] == 0.0)
                        || (operands[2].is_infinite() && operands[0] == 0.0)) =>
            {
                invalid_cause |= 1 << 20; // VXIMZ
            }
            28..=31
                if operands.len() >= 3
                    && (operands[0].is_infinite() || operands[2].is_infinite())
                    && operands[1].is_infinite()
                    && ((operands[0].is_sign_negative() ^ operands[2].is_sign_negative())
                        != (operands[1].is_sign_negative() ^ matches!(operation, 28 | 30))) =>
            {
                invalid_cause |= 1 << 23; // VXISI
            }
            22 | 26 if operands.last().is_some_and(|operand| *operand < 0.0) => {
                invalid_cause |= 1 << 9; // VXSQRT
            }
            _ => {}
        }

        let invalid = signaling_nan || invalid_cause != 0 || (value.is_nan() && !has_nan_operand);
        // ZX is specific to division/reciprocal operations. A zero
        // second operand in add, subtract, multiply, or fused operations is
        // ordinary arithmetic and must not raise divide-by-zero.
        let div_zero = match operation {
            18 => {
                operands.len() >= 2
                    && operands[1] == 0.0
                    && operands[0] != 0.0
                    && operands[0].is_finite()
            }
            24 | 26 => operands.last().is_some_and(|operand| *operand == 0.0),
            _ => false,
        };
        let overflow = !div_zero
            && operands.iter().all(|operand| operand.is_finite())
            && (overflow || value.is_infinite());
        let underflow = underflow && !div_zero;
        let invalid_enabled = invalid && self.state.fpscr & (1 << 7) != 0;
        let div_zero_enabled = div_zero && self.state.fpscr & (1 << 4) != 0;
        let overflow_enabled = overflow && self.state.fpscr & (1 << 6) != 0;
        if !invalid_enabled && !div_zero_enabled {
            self.set_fprf_for_value_precision(value, single_precision);
        }
        let update_rounding = operation != 26 || invalid || div_zero || overflow || underflow;
        self.update_fpscr_exceptions(
            FpExceptionFlags {
                invalid,
                div_zero,
                overflow,
                underflow,
                inexact: if overflow && !overflow_enabled {
                    true
                } else {
                    inexact
                },
                raise_inexact: if overflow && !overflow_enabled {
                    true
                } else {
                    inexact
                },
                fraction_rounded: fraction_rounded && !(overflow && !overflow_enabled),
                update_rounding,
                invalid_cause,
            },
            record,
        );
        invalid_enabled || div_zero_enabled
    }

    fn next_up_f32(value: f32) -> f32 {
        if value.is_nan() || value == f32::INFINITY {
            return value;
        }
        if value == 0.0 {
            return f32::from_bits(1);
        }
        let bits = value.to_bits();
        f32::from_bits(if value.is_sign_positive() {
            bits + 1
        } else {
            bits - 1
        })
    }

    fn next_down_f32(value: f32) -> f32 {
        if value.is_nan() || value == f32::NEG_INFINITY {
            return value;
        }
        if value == 0.0 {
            return f32::from_bits(0x8000_0001);
        }
        let bits = value.to_bits();
        f32::from_bits(if value.is_sign_positive() {
            bits - 1
        } else {
            bits + 1
        })
    }

    fn scale_by_power_of_two(mut value: f64, mut exponent: i32) -> f64 {
        const TWO_POW_1023: f64 = f64::from_bits(0x7FE0_0000_0000_0000);
        const TWO_POW_NEG_1022: f64 = f64::from_bits(0x0010_0000_0000_0000);
        while exponent > 1023 {
            value *= TWO_POW_1023;
            exponent -= 1023;
        }
        while exponent < -1022 {
            value *= TWO_POW_NEG_1022;
            exponent += 1022;
        }
        value * 2.0_f64.powi(exponent)
    }

    fn round_to_single_significand(&self, value: f64) -> f64 {
        if value == 0.0 || !value.is_finite() {
            return value;
        }
        let exponent = value.abs().log2().floor() as i32;
        let normalized = Self::scale_by_power_of_two(value, -exponent);
        let rounded = self.round_to_single(normalized);
        Self::scale_by_power_of_two(rounded, exponent)
    }

    fn round_to_single(&self, value: f64) -> f64 {
        let nearest = value as f32;
        let nearest_as_double = nearest as f64;
        if value.is_nan() || value.is_infinite() || nearest_as_double == value {
            return nearest_as_double;
        }
        let adjusted = match self.fpscr_rounding_mode() {
            0 => nearest,
            1 if nearest_as_double > value => Self::next_down_f32(nearest),
            1 if nearest_as_double < value => Self::next_up_f32(nearest),
            2 if nearest_as_double < value => Self::next_up_f32(nearest),
            3 if nearest_as_double > value => Self::next_down_f32(nearest),
            _ => nearest,
        };
        adjusted as f64
    }

    fn extend_single_preserving_nan(value: f32) -> f64 {
        let bits = value.to_bits();
        let exponent = bits & 0x7F80_0000;
        let fraction = bits & 0x007F_FFFF;
        if exponent == 0x7F80_0000 && fraction != 0 {
            let sign = ((bits as u64) & 0x8000_0000) << 32;
            f64::from_bits(sign | 0x7FF0_0000_0000_0000 | ((fraction as u64) << 29))
        } else {
            value as f64
        }
    }

    fn narrow_single_for_store(&self, value: f64) -> f32 {
        if value.is_nan() {
            Self::narrow_single_preserving_nan(value)
        } else {
            self.round_to_single(value) as f32
        }
    }

    fn narrow_single_preserving_nan(value: f64) -> f32 {
        let bits = value.to_bits();
        let exponent = bits & 0x7FF0_0000_0000_0000;
        let fraction = bits & 0x000F_FFFF_FFFF_FFFF;
        if exponent == 0x7FF0_0000_0000_0000 && fraction != 0 {
            let sign = ((bits >> 32) as u32) & 0x8000_0000;
            let mut payload = ((fraction >> 29) as u32) & 0x007F_FFFF;
            if payload == 0 {
                payload = 1;
            }
            f32::from_bits(sign | 0x7F80_0000 | payload)
        } else {
            value as f32
        }
    }

    fn next_up_f64(value: f64) -> f64 {
        if value.is_nan() || value == f64::INFINITY {
            return value;
        }
        if value == 0.0 {
            return f64::from_bits(1);
        }
        let bits = value.to_bits();
        f64::from_bits(if value.is_sign_positive() {
            bits + 1
        } else {
            bits - 1
        })
    }

    fn next_down_f64(value: f64) -> f64 {
        if value.is_nan() || value == f64::NEG_INFINITY {
            return value;
        }
        if value == 0.0 {
            return f64::from_bits(0x8000_0000_0000_0001);
        }
        let bits = value.to_bits();
        f64::from_bits(if value.is_sign_positive() {
            bits - 1
        } else {
            bits + 1
        })
    }

    /// Error-free TwoSum residual for finite, non-overflowing additions.
    fn two_sum_error(a: f64, b: f64, sum: f64) -> f64 {
        let b_virtual = sum - a;
        let a_virtual = sum - b_virtual;
        let b_roundoff = b - b_virtual;
        let a_roundoff = a - a_virtual;
        a_roundoff + b_roundoff
    }

    /// Applies FPSCR-directed binary64 rounding and reports whether the
    /// operation was inexact and whether the stored fraction rounded away
    /// from zero. The residual is exact for add/sub/mul/div/sqrt in the
    /// ordinary finite range; fused operations use a compensated residual.
    fn round_binary64_result(
        &self,
        operation: u32,
        a: f64,
        b: f64,
        c: f64,
        result: f64,
    ) -> (f64, bool, bool, bool) {
        if result.is_nan() {
            return (result, false, false, false);
        }
        if result.is_infinite() {
            let operands_finite = match operation {
                21 | 20 | 18 => a.is_finite() && b.is_finite(),
                25 => a.is_finite() && c.is_finite(),
                22 | 24 | 26 => b.is_finite(),
                28..=31 => a.is_finite() && b.is_finite() && c.is_finite(),
                _ => false,
            };
            let divide_by_zero =
                matches!(operation, 18 | 24 | 26) && b == 0.0 && a != 0.0 && a.is_finite();
            if !operands_finite || divide_by_zero {
                return (result, false, false, false);
            }
            let negative = result.is_sign_negative();
            let adjusted = match self.fpscr_rounding_mode() {
                0 => result,
                1 => {
                    if negative {
                        -f64::MAX
                    } else {
                        f64::MAX
                    }
                }
                2 if negative => -f64::MAX,
                3 if !negative => f64::MAX,
                _ => result,
            };
            return (adjusted, true, adjusted.is_infinite(), true);
        }

        let underflowed_to_zero = result == 0.0
            && match operation {
                18 => a != 0.0 && b != 0.0 && a.is_finite() && b.is_finite(),
                25 => a != 0.0 && c != 0.0 && a.is_finite() && c.is_finite(),
                _ => false,
            };
        if underflowed_to_zero {
            let negative = match operation {
                18 => a.is_sign_negative() ^ b.is_sign_negative(),
                25 => a.is_sign_negative() ^ c.is_sign_negative(),
                _ => false,
            };
            let min_subnormal = f64::from_bits(1);
            let adjusted = match self.fpscr_rounding_mode() {
                2 if !negative => min_subnormal,
                3 if negative => -min_subnormal,
                _ => result,
            };
            return (adjusted, true, adjusted != 0.0, false);
        }

        let residual = match operation {
            21 => Self::two_sum_error(a, b, result),
            20 => Self::two_sum_error(a, -b, result),
            18 if b != 0.0 && a.is_finite() && b.is_finite() => (-result).mul_add(b, a) / b,
            25 => a.mul_add(c, -result),
            22 if b >= 0.0 => (-result).mul_add(result, b),
            28..=31 => {
                let subtract_b = matches!(operation, 28 | 30);
                let negate = matches!(operation, 30 | 31);
                let addend = if subtract_b { -b } else { b };
                let product = a * c;
                let product_error = a.mul_add(c, -product);
                let sum = product + addend;
                let sum_error = Self::two_sum_error(product, addend, sum);
                let compensated =
                    (sum - if negate { -result } else { result }) + product_error + sum_error;
                if negate { -compensated } else { compensated }
            }
            _ => 0.0,
        };

        if !residual.is_finite() {
            return (result, false, false, false);
        }
        let inexact = residual != 0.0;
        if !inexact {
            return (result, false, false, false);
        }

        let adjusted = match self.fpscr_rounding_mode() {
            0 => result,
            1 if (result.is_sign_positive() && residual < 0.0)
                || (result.is_sign_negative() && residual > 0.0) =>
            {
                if result.is_sign_positive() {
                    Self::next_down_f64(result)
                } else {
                    Self::next_up_f64(result)
                }
            }
            2 if residual > 0.0 => Self::next_up_f64(result),
            3 if residual < 0.0 => Self::next_down_f64(result),
            _ => result,
        };
        let rounded_minus_exact = (adjusted - result) - residual;
        let fraction_rounded = if adjusted.is_sign_positive() {
            adjusted > 0.0 && rounded_minus_exact > 0.0
        } else {
            adjusted < 0.0 && rounded_minus_exact < 0.0
        };
        (adjusted, true, fraction_rounded, false)
    }

    fn round_double_underflow_enabled(
        &self,
        operation: u32,
        a: f64,
        b: f64,
        c: f64,
        result: f64,
    ) -> (f64, bool, bool) {
        match operation {
            18 => {
                let numerator_exponent = a.abs().log2().floor() as i32;
                let (scaled_a, scaled_b) = if numerator_exponent <= -513 {
                    (Self::scale_by_power_of_two(a, 1536), b)
                } else {
                    (a, Self::scale_by_power_of_two(b, -1536))
                };
                let intermediate = scaled_a / scaled_b;
                let rounded = self.round_binary64_result(18, scaled_a, scaled_b, 0.0, intermediate);
                (rounded.0, rounded.1, rounded.2)
            }
            25 => {
                let (scaled_a, scaled_c) = if a.abs() <= c.abs() {
                    (Self::scale_by_power_of_two(a, 1536), c)
                } else {
                    (a, Self::scale_by_power_of_two(c, 1536))
                };
                let intermediate = scaled_a * scaled_c;
                let rounded = self.round_binary64_result(25, scaled_a, 0.0, scaled_c, intermediate);
                (rounded.0, rounded.1, rounded.2)
            }
            28..=31 if b == 0.0 => {
                let (mut scaled_a, scaled_c) = if a.abs() <= c.abs() {
                    (Self::scale_by_power_of_two(a, 1536), c)
                } else {
                    (a, Self::scale_by_power_of_two(c, 1536))
                };
                if matches!(operation, 30 | 31) {
                    scaled_a = -scaled_a;
                }
                let intermediate = scaled_a * scaled_c;
                let rounded = self.round_binary64_result(25, scaled_a, 0.0, scaled_c, intermediate);
                (rounded.0, rounded.1, rounded.2)
            }
            _ => (Self::scale_by_power_of_two(result, 1536), false, false),
        }
    }

    fn round_double_overflow_enabled(
        &self,
        operation: u32,
        a: f64,
        b: f64,
        c: f64,
    ) -> (f64, bool, bool) {
        let (scaled_a, scaled_b, scaled_c, intermediate) = match operation {
            21 => {
                let sa = Self::scale_by_power_of_two(a, -1536);
                let sb = Self::scale_by_power_of_two(b, -1536);
                (sa, sb, c, sa + sb)
            }
            20 => {
                let sa = Self::scale_by_power_of_two(a, -1536);
                let sb = Self::scale_by_power_of_two(b, -1536);
                (sa, sb, c, sa - sb)
            }
            18 => {
                let exponent = b.abs().log2().floor() as i32;
                if exponent <= -513 {
                    let sb = Self::scale_by_power_of_two(b, 1536);
                    (a, sb, c, a / sb)
                } else {
                    let sa = Self::scale_by_power_of_two(a, -1536);
                    (sa, b, c, sa / b)
                }
            }
            25 => {
                let sa = Self::scale_by_power_of_two(a, -768);
                let sc = Self::scale_by_power_of_two(c, -768);
                (sa, b, sc, sa * sc)
            }
            28..=31 => {
                let sa = Self::scale_by_power_of_two(a, -768);
                let sb = Self::scale_by_power_of_two(b, -1536);
                let sc = Self::scale_by_power_of_two(c, -768);
                let result = match operation {
                    29 => sa.mul_add(sc, sb),
                    28 => sa.mul_add(sc, -sb),
                    31 => -sa.mul_add(sc, sb),
                    30 => -sa.mul_add(sc, -sb),
                    _ => unreachable!(),
                };
                (sa, sb, sc, result)
            }
            _ => return (f64::NAN, false, false),
        };
        let rounded =
            self.round_binary64_result(operation, scaled_a, scaled_b, scaled_c, intermediate);
        (rounded.0, rounded.1, rounded.2)
    }

    fn fpscr_rounding_mode(&self) -> u32 {
        self.state.fpscr & 0b11
    }

    fn round_i64_to_f64(&self, integer: i64) -> (f64, bool, bool) {
        let nearest = integer as f64;
        let represented = nearest as i128;
        let exact = integer as i128;
        if represented == exact {
            return (nearest, false, false);
        }

        let adjusted = match self.fpscr_rounding_mode() {
            0 => nearest,
            1 if integer > 0 && represented > exact => Self::next_down_f64(nearest),
            1 if integer < 0 && represented < exact => Self::next_up_f64(nearest),
            2 if represented < exact => Self::next_up_f64(nearest),
            3 if represented > exact => Self::next_down_f64(nearest),
            _ => nearest,
        };
        let adjusted_integer = adjusted as i128;
        let fraction_rounded = if integer > 0 {
            adjusted_integer > exact
        } else {
            integer < 0 && adjusted_integer < exact
        };
        (adjusted, true, fraction_rounded)
    }

    fn round_fp_to_integer(&self, value: f64) -> f64 {
        match self.fpscr_rounding_mode() {
            0 => value.round_ties_even(),
            1 => value.trunc(),
            2 => value.ceil(),
            _ => value.floor(),
        }
    }

    fn set_fx_for_new_exception_bits(&mut self, previous_fpscr: u32) {
        const EXCEPTION_BITS: u32 = 0x1FF8_0700;
        let newly_set = self.state.fpscr & EXCEPTION_BITS & !previous_fpscr;
        if newly_set != 0 {
            self.state.fpscr |= 1 << 31;
        }
    }

    fn write_fpscr_field(&mut self, field: usize, value: u8) {
        let shift = 28 - (field * 4);
        let mut mask = 0xF_u32 << shift;
        if field == 0 {
            // FEX and VX are computed summaries, not writable field bits.
            mask &= !((1 << 30) | (1 << 29));
        }
        let previous_fpscr = self.state.fpscr;
        self.state.fpscr = (self.state.fpscr & !mask) | (((value as u32) << shift) & mask);
        // mtfsfi writes FX explicitly; unlike arithmetic and mtfsb1, it must
        // not set FX as a side effect of setting a sticky exception cause.
        self.refresh_fpscr_fex();
        self.queue_fpscr_write_exception(self.state.pc, previous_fpscr);
    }

    fn set_cr_bit(&mut self, bit_index: usize, value: bool) {
        let field = bit_index / 4;
        let mask = 1 << (3 - (bit_index % 4));
        if value {
            self.state.cr[field] |= mask;
        } else {
            self.state.cr[field] &= !mask;
        }
    }

    fn is_fpu_instruction(opcode: u32, instruction: u32) -> bool {
        match opcode {
            48..=55 | 59 | 63 => true,
            31 => matches!((instruction >> 1) & 0x3FF, 855 | 887 | 983),
            _ => false,
        }
    }

    fn is_vpu_instruction(opcode: u32, instruction: u32) -> bool {
        match opcode {
            4 => true,
            31 => matches!(
                (instruction >> 1) & 0x3FF,
                6 | 7
                    | 38
                    | 39
                    | 71
                    | 103
                    | 135
                    | 167
                    | 199
                    | 231
                    | 359
                    | 487
                    | 519
                    | 551
                    | 647
                    | 679
                    | 775
                    | 807
                    | 903
                    | 935
            ),
            _ => false,
        }
    }

    /// Executes one instruction, then recognizes pending hardware exceptions
    /// at the appropriate instruction boundary. DEC advances from time-base ticks.
    pub fn step<M>(&mut self, memory: &mut M) -> Result<(), PpcError>
    where
        M: GuestMemoryAccess,
        M::Error: Into<PpcError>,
    {
        if let Some(exception) = self.queue_enabled_interrupt()? {
            return Err(PpcError::PendingException(exception));
        }
        self.last_step_was_branch = false;
        self.last_step_was_rfid = false;
        self.last_step_was_isync = false;
        self.time_base = self.time_base.wrapping_add(1);
        self.step_inner(memory)?;
        if (self.state.msr & PPC_MSR_SE != 0
            && !self.last_step_was_rfid
            && !self.last_step_was_isync)
            || (self.state.msr & PPC_MSR_BE != 0 && self.last_step_was_branch)
        {
            self.trace_pending = true;
        }
        if let Some(exception) = self.queue_enabled_interrupt()? {
            return Err(PpcError::PendingException(exception));
        }
        Ok(())
    }

    fn restore_msr_from_srr1(&self, saved: u64) -> u64 {
        const RESTORE_MASK: u64 = 0xEFFF_FFFF_87C0_6FCF;
        const HYPERVISOR_RESTORE_MASK: u64 = PPC_MSR_HV | PPC_MSR_ME;
        let mut restored = saved & RESTORE_MASK;
        if self.state.msr & PPC_MSR_HV != 0 {
            restored |= saved & HYPERVISOR_RESTORE_MASK;
        }
        if saved & ((1 << 63) | (1 << 62)) != 0 {
            restored |= 1 << 63;
        }
        if saved & ((1 << 15) | (1 << 14)) != 0 {
            restored |= 1 << 15;
        }
        if saved & ((1 << 5) | (1 << 14)) != 0 {
            restored |= 1 << 5;
        }
        if saved & ((1 << 4) | (1 << 14)) != 0 {
            restored |= 1 << 4;
        }
        restored
    }

    fn step_inner<M>(&mut self, memory: &mut M) -> Result<(), PpcError>
    where
        M: GuestMemoryAccess,
        M::Error: Into<PpcError>,
    {
        // A precise exception must be dispatched before another instruction executes.
        // Imprecise-mode events remain pending while the guest advances to a
        // synchronization point; the outer CPU loop owns that scheduling.
        if let Some(
            exception @ PpcException::FloatingPoint {
                mode: PpcFpExceptionMode::Precise,
                ..
            },
        ) = self.pending_exception
        {
            return Err(PpcError::PendingException(exception));
        }
        if let Some(
            exception @ (PpcException::InstructionStorage { .. }
            | PpcException::DataStorage { .. }
            | PpcException::DataSegment { .. }
            | PpcException::InstructionSegment { .. }
            | PpcException::InstructionAddressBreakpoint { .. }
            | PpcException::Alignment { .. }
            | PpcException::Program { .. }
            | PpcException::FloatingPointUnavailable { .. }
            | PpcException::SystemReset { .. }
            | PpcException::MachineCheck { .. }
            | PpcException::ExternalInterrupt { .. }
            | PpcException::DecrementerInterrupt { .. }
            | PpcException::HypervisorDecrementer { .. }
            | PpcException::Trace { .. }
            | PpcException::PerformanceMonitor { .. }
            | PpcException::Maintenance { .. }
            | PpcException::Thermal { .. }
            | PpcException::AltivecUnavailable { .. }
            | PpcException::VectorAssist { .. }
            | PpcException::FloatingPointEnableTransition { .. }),
        ) = self.pending_exception
        {
            return Err(PpcError::PendingException(exception));
        }
        let pc = self.state.pc;
        if self.instruction_address_breakpoint == Some(pc) {
            let exception = PpcException::InstructionAddressBreakpoint { instruction_pc: pc };
            self.pending_exception = Some(exception);
            return Err(PpcError::PendingException(exception));
        }
        let instruction = match memory.fetch_u32_be(GuestAddress(pc)) {
            Ok(instruction) => instruction,
            Err(error) => {
                let error = error.into();
                if matches!(error, PpcError::Memory(_) | PpcError::AddressSpace(_)) {
                    let exception = PpcException::InstructionStorage { instruction_pc: pc };
                    self.pending_exception = Some(exception);
                    return Err(PpcError::PendingException(exception));
                }
                return Err(error);
            }
        };
        let opcode = instruction >> 26;
        if Self::is_vpu_instruction(opcode, instruction) && self.state.msr & PPC_MSR_VP == 0 {
            let exception = self.raise_altivec_unavailable(pc);
            return Err(PpcError::PendingException(exception));
        }
        if Self::is_fpu_instruction(opcode, instruction) && self.state.msr & PPC_MSR_FP == 0 {
            let exception = PpcException::FloatingPointUnavailable { instruction_pc: pc };
            self.pending_exception = Some(exception);
            return Err(PpcError::PendingException(exception));
        }
        let rt_rs = ((instruction >> 21) & 0x1F) as usize;
        let ra = ((instruction >> 16) & 0x1F) as usize;
        let immediate = instruction as u16 as i16 as i64;
        let next_pc = pc.wrapping_add(4);

        match opcode {
            // tdi TO,RA,SI — the doubleword form of twi: the full 64-bit RA against the
            // sign-extended immediate.
            2 => {
                let to = ((instruction >> 21) & 0x1F) as u8;
                if Self::trap_condition(to, self.state.gpr[ra], immediate as u64, false) {
                    let exception =
                        self.raise_program_exception(pc, PpcProgramExceptionCause::Trap);
                    return Err(PpcError::PendingException(exception));
                }
                self.state.pc = next_pc;
            }
            // twi TO,RA,SI — raise a Program exception when any selected
            // signed/unsigned comparison condition is true.
            3 => {
                let to = ((instruction >> 21) & 0x1F) as u8;
                let lhs = self.state.gpr[ra];
                let rhs = immediate as u64;
                if Self::trap_condition(to, lhs, rhs, true) {
                    let exception =
                        self.raise_program_exception(pc, PpcProgramExceptionCause::Trap);
                    return Err(PpcError::PendingException(exception));
                }
                self.state.pc = next_pc;
            }
            // addi RT,RA,SI — RA=0 selects the literal zero, not GPR[0].
            14 => {
                let base = if ra == 0 { 0 } else { self.state.gpr[ra] };
                self.state.gpr[rt_rs] = base.wrapping_add(immediate as u64);
                self.state.pc = next_pc;
            }
            // addis RT,RA,SI — sign-extended immediate shifted left by 16.
            15 => {
                let base = if ra == 0 { 0 } else { self.state.gpr[ra] };
                self.state.gpr[rt_rs] = base.wrapping_add((immediate << 16) as u64);
                self.state.pc = next_pc;
            }
            // mulli RT,RA,SI — multiply by a sign-extended immediate.
            7 => {
                let base = self.state.gpr[ra];
                self.state.gpr[rt_rs] = (base as i64).wrapping_mul(immediate) as u64;
                self.state.pc = next_pc;
            }
            // subfic RT,RA,SI — subtract RA from the sign-extended immediate.
            8 => {
                let base = self.state.gpr[ra];
                let minuend = immediate as u64;
                let value = minuend.wrapping_sub(base);
                self.state.gpr[rt_rs] = value;
                self.set_carry(carry_out_of_low_word(!base, minuend, 1));
                self.state.pc = next_pc;
            }
            // addic/addic. RT,RA,SI — add immediate and set carry.
            12 | 13 => {
                let base = self.state.gpr[ra];
                let value = base.wrapping_add(immediate as u64);
                self.state.gpr[rt_rs] = value;
                self.set_carry(carry_out_of_low_word(base, immediate as u64, 0));
                if opcode == 13 {
                    self.set_cr_field(0, (value as i64).cmp(&0));
                }
                self.state.pc = next_pc;
            }
            // cmpwi BF,RA,SI — compare signed word or doubleword.
            11 => {
                let field = ((instruction >> 23) & 0x7) as usize;
                let is_64_bit = instruction & (1 << 21) != 0;
                let left = if is_64_bit {
                    self.state.gpr[ra] as i64
                } else {
                    self.state.gpr[ra] as u32 as i32 as i64
                };
                let right = if is_64_bit {
                    immediate
                } else {
                    immediate as i32 as i64
                };
                self.set_cr_field(field, left.cmp(&right));
                self.state.pc = next_pc;
            }
            // cmplwi BF,RA,UI — compare unsigned word or doubleword.
            10 => {
                let field = ((instruction >> 23) & 0x7) as usize;
                let is_64_bit = instruction & (1 << 21) != 0;
                let left = if is_64_bit {
                    self.state.gpr[ra]
                } else {
                    self.state.gpr[ra] as u32 as u64
                };
                let right = (instruction & 0xFFFF) as u64;
                self.set_cr_field(field, left.cmp(&right));
                self.state.pc = next_pc;
            }
            // rlwimi/rlwinm/rlwnm — rotate left word, optionally merge, then mask.
            20 | 21 | 23 => {
                let shift = if opcode == 23 {
                    (self.state.gpr[((instruction >> 11) & 0x1F) as usize] as u32) & 0x1F
                } else {
                    (instruction >> 11) & 0x1F
                };
                let mask =
                    Self::rotate_mask32((instruction >> 6) & 0x1F, (instruction >> 1) & 0x1F);
                let rotated = (self.state.gpr[rt_rs] as u32).rotate_left(shift);
                let value = if opcode == 20 {
                    ((self.state.gpr[ra] as u32) & !mask) | (rotated & mask)
                } else {
                    rotated & mask
                };
                self.state.gpr[ra] = value as u64;
                // Rc is the lowest bit; bit 10 belongs to the MB operand.
                if instruction & 1 != 0 {
                    self.set_cr_field(0, (value as i32).cmp(&0));
                }
                self.state.pc = next_pc;
            }
            // Rotate Left Doubleword (MD and MDS forms). RS is the
            // source, RA is the destination, and the high mask/shift
            // bits are encoded non-contiguously at instruction bits 5/1.
            // This includes clrldi (rldicl RA,RS,0,MB), needed by XSDK.
            30 => {
                let secondary = (instruction >> 1) & 0xF;
                let mask_bit = (instruction >> 5) & 1;
                let mb = ((instruction >> 6) & 0x1F) | (mask_bit << 5);
                let source = self.state.gpr[rt_rs];
                let value = match secondary {
                    // rldicl, rldicr, rldic, rldimi: MD-form.
                    0..=7 => {
                        let kind = (instruction >> 2) & 0x7;
                        let shift = ((instruction >> 11) & 0x1F) | (((instruction >> 1) & 1) << 5);
                        let rotated = source.rotate_left(shift);
                        let mask = match kind {
                            0 => Self::rotate_mask64(mb, 63),
                            1 => Self::rotate_mask64(0, mb),
                            2 | 3 => Self::rotate_mask64(mb, 63 - shift),
                            _ => return Err(PpcError::UnsupportedInstruction { pc, opcode }),
                        };
                        if kind == 3 {
                            (self.state.gpr[ra] & !mask) | (rotated & mask)
                        } else {
                            rotated & mask
                        }
                    }
                    // rldcl, rldcr: MDS-form; shift comes from RB.
                    8 | 9 => {
                        let rb = ((instruction >> 11) & 0x1F) as usize;
                        let shift = (self.state.gpr[rb] & 0x3F) as u32;
                        let mask = if secondary == 8 {
                            Self::rotate_mask64(mb, 63)
                        } else {
                            Self::rotate_mask64(0, mb)
                        };
                        source.rotate_left(shift) & mask
                    }
                    _ => return Err(PpcError::UnsupportedInstruction { pc, opcode }),
                };
                self.state.gpr[ra] = value;
                if instruction & 1 != 0 {
                    self.set_cr_field(0, (value as i64).cmp(&0));
                }
                self.state.pc = next_pc;
            }
            // xori/xoris, andi./andis. — immediate logical operations.
            26..=29 => {
                let source = self.state.gpr[rt_rs];
                let immediate = (instruction & 0xFFFF) as u64;
                let (value, record) = match opcode {
                    26 => (source ^ immediate, false),
                    27 => (source ^ (immediate << 16), false),
                    28 => (source & immediate, true),
                    29 => (source & (immediate << 16), true),
                    _ => unreachable!(),
                };
                self.state.gpr[ra] = value;
                if record {
                    self.set_cr_field(0, (value as i64).cmp(&0));
                }
                self.state.pc = next_pc;
            }
            // sc LEV — hand system calls and import thunks to the host kernel bridge.
            17 => {
                let level = ((instruction >> 5) & 0x7F) as u8;
                if level == 0 || level == 2 {
                    return Err(PpcError::SystemCall { pc, level });
                }
                return Err(PpcError::UnsupportedInstruction { pc, opcode });
            }
            // bc BO,BI,BD,AA,LK — CR and CTR condition handling.
            16 => {
                self.last_step_was_branch = true;
                let bo = ((instruction >> 21) & 0x1F) as u8;
                let bi = ((instruction >> 16) & 0x1F) as usize;
                let displacement = ((((instruction >> 2) & 0x3FFF) << 2) as u16 as i16) as i32;
                let absolute = instruction & 0x2 != 0;
                let link = instruction & 1 != 0;
                let taken = self.branch_condition(bo, bi);
                if link {
                    self.state.lr = next_pc as u64;
                }
                self.state.pc = if taken {
                    if absolute {
                        displacement as u32
                    } else {
                        pc.wrapping_add(displacement as u32)
                    }
                } else {
                    next_pc
                };
            }
            // bclr/bcctr — branch to the link or count register.
            19 => {
                let bo = ((instruction >> 21) & 0x1F) as u8;
                let bi = ((instruction >> 16) & 0x1F) as usize;
                let extended_opcode = (instruction >> 1) & 0x3FF;
                if extended_opcode == 274 {
                    self.last_step_was_rfid = true;
                    if self.state.msr & PPC_MSR_HV == 0 {
                        let exception = self.raise_program_exception(
                            pc,
                            PpcProgramExceptionCause::PrivilegedInstruction,
                        );
                        return Err(PpcError::PendingException(exception));
                    }
                    self.state.msr = self.restore_msr_from_srr1(self.state.hsrr1);
                    self.state.pc = (self.state.hsrr0 as u32) & !3;
                    return Ok(());
                }
                if extended_opcode == 18 {
                    self.last_step_was_rfid = true;
                    if self.state.msr & PPC_MSR_PR != 0 {
                        let exception = self.raise_program_exception(
                            pc,
                            PpcProgramExceptionCause::PrivilegedInstruction,
                        );
                        return Err(PpcError::PendingException(exception));
                    }
                    self.state.msr = self.restore_msr_from_srr1(self.state.srr1);
                    self.state.pc = (self.state.srr0 as u32) & !3;
                    return Ok(());
                }
                if extended_opcode == 150 {
                    self.last_step_was_isync = true;
                    // isync is context-synchronizing. All prior guest
                    // instructions have completed before an imprecise FP
                    // event is made visible to the outer CPU loop.
                    self.state.pc = next_pc;
                    if let Some(
                        exception @ PpcException::FloatingPoint {
                            mode:
                                PpcFpExceptionMode::ImpreciseNonRecoverable
                                | PpcFpExceptionMode::ImpreciseRecoverable,
                            ..
                        },
                    ) = self.pending_exception
                    {
                        return Err(PpcError::PendingException(exception));
                    }
                    return Ok(());
                }
                if matches!(
                    extended_opcode,
                    257 | 129 | 289 | 225 | 33 | 449 | 417 | 193
                ) {
                    let bt = bo as usize;
                    let ba = bi;
                    let bb = ((instruction >> 11) & 0x1F) as usize;
                    let a = self.state.cr[ba / 4] & (1 << (3 - (ba % 4))) != 0;
                    let b = self.state.cr[bb / 4] & (1 << (3 - (bb % 4))) != 0;
                    match extended_opcode {
                        257 => self.set_cr_bit(bt, a & b),
                        129 => self.set_cr_bit(bt, a & !b),
                        289 => self.set_cr_bit(bt, a == b),
                        225 => self.set_cr_bit(bt, !(a & b)),
                        33 => self.set_cr_bit(bt, !(a | b)),
                        449 => self.set_cr_bit(bt, a | b),
                        417 => self.set_cr_bit(bt, a | !b),
                        193 => self.set_cr_bit(bt, a ^ b),
                        _ => unreachable!(),
                    }
                    self.state.pc = next_pc;
                    return Ok(());
                }
                self.last_step_was_branch = true;
                let target = match extended_opcode {
                    16 => self.state.lr as u32 & !3,
                    528 => {
                        if bo & 0x04 == 0 {
                            let exception = self.raise_program_exception(
                                pc,
                                PpcProgramExceptionCause::IllegalInstruction,
                            );
                            return Err(PpcError::PendingException(exception));
                        }
                        self.state.ctr as u32 & !3
                    }
                    _ => return Err(PpcError::UnsupportedInstruction { pc, opcode }),
                };
                let taken = self.branch_condition(bo, bi);
                let link = instruction & 1 != 0;
                if link {
                    self.state.lr = next_pc as u64;
                }
                self.state.pc = if taken { target } else { next_pc };
            }
            // cmpw/cmplw, add, subf, and, or, xor — common X-form integer operations.
            31 => {
                let rb = ((instruction >> 11) & 0x1F) as usize;
                let extended_opcode = (instruction >> 1) & 0x3FF;
                let xo = extended_opcode & 0x1FF;
                let record = instruction & 1 != 0;
                let oe = instruction & (1 << 10) != 0;
                let left = self.state.gpr[ra];
                let right = self.state.gpr[rb];
                match extended_opcode {
                    20 | 84 | 150 | 214 => {
                        // lwarx/ldarx and stwcx./stdcx. - the reservation is
                        // associated with the effective address and width.
                        let is_load = matches!(extended_opcode, 20 | 84);
                        if record == is_load {
                            let exception = self.raise_program_exception(
                                pc,
                                PpcProgramExceptionCause::IllegalInstruction,
                            );
                            return Err(PpcError::PendingException(exception));
                        }
                        let effective_address =
                            (if ra == 0 { 0 } else { left as u32 }).wrapping_add(right as u32);
                        let width = if matches!(extended_opcode, 20 | 150) {
                            4
                        } else {
                            8
                        };
                        let access = if is_load {
                            PpcMemoryAccess::Read
                        } else {
                            PpcMemoryAccess::Write
                        };
                        self.check_data_alignment(pc, effective_address, width, access)?;
                        let address = GuestAddress(effective_address);
                        if is_load {
                            let observed = if width == 4 {
                                memory.read_u32_be(address).map_err(Into::into)? as u64
                            } else {
                                memory.read_u64_be(address).map_err(Into::into)?
                            };
                            self.state.gpr[rt_rs] = observed;
                            self.load_reservation = Some(LoadReservation {
                                address: effective_address,
                                width: width as u8,
                                observed,
                            });
                        } else {
                            let reservation = self.load_reservation.take();
                            let matches_reservation = reservation.is_some_and(|saved| {
                                saved.address == effective_address && saved.width == width as u8
                            });
                            let success = if matches_reservation {
                                let current = if width == 4 {
                                    memory.read_u32_be(address).map_err(Into::into)? as u64
                                } else {
                                    memory.read_u64_be(address).map_err(Into::into)?
                                };
                                current == reservation.expect("checked reservation").observed
                            } else {
                                false
                            };
                            if success {
                                if width == 4 {
                                    memory
                                        .write_u32_be(address, self.state.gpr[rt_rs] as u32)
                                        .map_err(Into::into)?;
                                } else {
                                    memory
                                        .write_u64_be(address, self.state.gpr[rt_rs])
                                        .map_err(Into::into)?;
                                }
                            }
                            // CR0: EQ means store succeeded; copy XER[SO].
                            self.state.cr[0] = (if success { 0b0010 } else { 0 })
                                | ((self.state.xer >> 31) as u8 & 1);
                        }
                    }
                    // tw compares the low 32 bits, td the full 64.
                    4 | 68 => {
                        let to = ((instruction >> 21) & 0x1F) as u8;
                        if Self::trap_condition(to, left, right, extended_opcode == 4) {
                            let exception =
                                self.raise_program_exception(pc, PpcProgramExceptionCause::Trap);
                            return Err(PpcError::PendingException(exception));
                        }
                    }
                    19 => {
                        // mfcr/mfocrf RT,FXM: register-form moves use the
                        // original CR field bit positions. In the XSDK
                        // bootstrap, 0x7D180026 reads CR0 (FXM=0x80).
                        if record {
                            let exception = self.raise_program_exception(
                                pc,
                                PpcProgramExceptionCause::IllegalInstruction,
                            );
                            return Err(PpcError::PendingException(exception));
                        }
                        let one_field = instruction & (1 << 20) != 0;
                        let fxm = ((instruction >> 12) & 0xFF) as u8;
                        let value = if one_field {
                            if fxm.count_ones() != 1 {
                                let exception = self.raise_program_exception(
                                    pc,
                                    PpcProgramExceptionCause::IllegalInstruction,
                                );
                                return Err(PpcError::PendingException(exception));
                            }
                            // Preserve only the selected field in the
                            // architectural CR bit position.
                            self.packed_cr() & (0xF000_0000 >> (fxm.leading_zeros() * 4))
                        } else {
                            self.packed_cr()
                        };
                        self.state.gpr[rt_rs] = value as u64;
                    }
                    144 => {
                        // mtcrf/mtocrf FXM,RS. Each selected field is written
                        // from the corresponding nibble in the low 32 bits.
                        if record {
                            let exception = self.raise_program_exception(
                                pc,
                                PpcProgramExceptionCause::IllegalInstruction,
                            );
                            return Err(PpcError::PendingException(exception));
                        }
                        let fxm = ((instruction >> 12) & 0xFF) as u8;
                        let one_field = instruction & (1 << 20) != 0;
                        if one_field && fxm.count_ones() != 1 {
                            let exception = self.raise_program_exception(
                                pc,
                                PpcProgramExceptionCause::IllegalInstruction,
                            );
                            return Err(PpcError::PendingException(exception));
                        }
                        self.store_cr_fields(self.state.gpr[rt_rs] as u32, fxm);
                    }
                    83 => {
                        // mfmsr is privileged on Xenon.
                        if record || instruction & 0x001F_0000 != 0 {
                            let exception = self.raise_program_exception(
                                pc,
                                PpcProgramExceptionCause::IllegalInstruction,
                            );
                            return Err(PpcError::PendingException(exception));
                        }
                        if self.state.msr & PPC_MSR_PR != 0 {
                            let exception = self.raise_program_exception(
                                pc,
                                PpcProgramExceptionCause::PrivilegedInstruction,
                            );
                            return Err(PpcError::PendingException(exception));
                        }
                        self.state.gpr[rt_rs] = self.state.msr;
                    }
                    339 | 371 | 467 => {
                        // mfspr / mftb / mtspr. The SPR field is split across the
                        // instruction and its two five-bit halves are swapped.
                        if record {
                            let exception = self.raise_program_exception(
                                pc,
                                PpcProgramExceptionCause::IllegalInstruction,
                            );
                            return Err(PpcError::PendingException(exception));
                        }
                        let spr =
                            (((instruction >> 11) & 0x1F) << 5) | ((instruction >> 16) & 0x1F);
                        if self.state.msr & PPC_MSR_PR != 0
                            && matches!(spr, 18 | 19 | 22 | 26 | 27 | 310 | 314 | 315)
                        {
                            let exception = self.raise_program_exception(
                                pc,
                                PpcProgramExceptionCause::PrivilegedInstruction,
                            );
                            return Err(PpcError::PendingException(exception));
                        }
                        if matches!(spr, 310 | 314 | 315) && self.state.msr & PPC_MSR_HV == 0 {
                            let exception = self.raise_program_exception(
                                pc,
                                PpcProgramExceptionCause::PrivilegedInstruction,
                            );
                            return Err(PpcError::PendingException(exception));
                        }
                        match (extended_opcode, spr) {
                            // TB is a 64-bit clock; TBU reads bits 63..32.
                            // mftb (XO=371) and mfspr TB/TBU (XO=339)
                            // access the same architectural time base.
                            (339 | 371, 268) => self.state.gpr[rt_rs] = self.read_time_base(),
                            (339 | 371, 269) => self.state.gpr[rt_rs] = self.read_time_base() >> 32,
                            (339, 1) => self.state.gpr[rt_rs] = self.state.xer as u32 as u64,
                            (339, 22) => self.state.gpr[rt_rs] = self.decrementer as u64,
                            (339, 310) => {
                                self.state.gpr[rt_rs] = self.hypervisor_decrementer as u64
                            }
                            (339, 314) => self.state.gpr[rt_rs] = self.state.hsrr0,
                            (339, 315) => self.state.gpr[rt_rs] = self.state.hsrr1,
                            (339, 1010) => {
                                self.state.gpr[rt_rs] =
                                    self.instruction_address_breakpoint.unwrap_or(0) as u64
                            }
                            (339, 8) => self.state.gpr[rt_rs] = self.state.lr,
                            (339, 9) => self.state.gpr[rt_rs] = self.state.ctr,
                            (339, 18) => self.state.gpr[rt_rs] = self.state.dsisr as u64,
                            (339, 19) => self.state.gpr[rt_rs] = self.state.dar as u64,
                            (339, 26) => self.state.gpr[rt_rs] = self.state.srr0,
                            (339, 27) => self.state.gpr[rt_rs] = self.state.srr1,
                            (467, 1) => self.state.xer = self.state.gpr[rt_rs] as u32 as u64,
                            (467, 22) => {
                                self.set_decrementer(self.state.gpr[rt_rs] as u32);
                            }
                            (467, 310) => {
                                self.set_hypervisor_decrementer(self.state.gpr[rt_rs] as u32);
                            }
                            (467, 314) => self.state.hsrr0 = self.state.gpr[rt_rs],
                            (467, 315) => self.state.hsrr1 = self.state.gpr[rt_rs],
                            (467, 8) => self.state.lr = self.state.gpr[rt_rs],
                            (467, 9) => self.state.ctr = self.state.gpr[rt_rs],
                            (467, 18) => self.state.dsisr = self.state.gpr[rt_rs] as u32,
                            (467, 19) => self.state.dar = self.state.gpr[rt_rs] as u32,
                            (467, 26) => self.state.srr0 = self.state.gpr[rt_rs],
                            (467, 27) => self.state.srr1 = self.state.gpr[rt_rs],
                            _ => return Err(PpcError::UnsupportedInstruction { pc, opcode }),
                        }
                        self.state.pc = next_pc;
                    }
                    146 | 178 => {
                        if self.state.msr & PPC_MSR_PR != 0 {
                            let exception = self.raise_program_exception(
                                pc,
                                PpcProgramExceptionCause::PrivilegedInstruction,
                            );
                            return Err(PpcError::PendingException(exception));
                        }
                        // mtmsr and mtmsrd are context-synchronizing: delayed
                        // imprecise FP events must be surfaced before the MSR
                        // can be changed.
                        if let Some(
                            exception @ PpcException::FloatingPoint {
                                mode:
                                    PpcFpExceptionMode::ImpreciseNonRecoverable
                                    | PpcFpExceptionMode::ImpreciseRecoverable,
                                ..
                            },
                        ) = self.pending_exception
                        {
                            return Err(PpcError::PendingException(exception));
                        }

                        let source = self.state.gpr[rt_rs];
                        let value = if extended_opcode == 146 {
                            // mtmsr's L=1 form is reserved in this encoding.
                            if instruction & 0x001F_0000 != 0 {
                                let exception = self.raise_program_exception(
                                    pc,
                                    PpcProgramExceptionCause::IllegalInstruction,
                                );
                                return Err(PpcError::PendingException(exception));
                            }
                            source
                        } else {
                            // mtmsrd permits L=0 (full write with architectural
                            // aliases) and L=1 (update only EE and RI).
                            if instruction & 0x001E_0000 != 0 {
                                let exception = self.raise_program_exception(
                                    pc,
                                    PpcProgramExceptionCause::IllegalInstruction,
                                );
                                return Err(PpcError::PendingException(exception));
                            }
                            if instruction & (1 << 16) != 0 {
                                let mut value = self.state.msr;
                                const EE: u64 = 1 << 15; // MSR[48]
                                const RI: u64 = 1 << 1; // MSR[62]
                                value = (value & !EE) | (source & EE);
                                value = (value & !RI) | (source & RI);
                                value
                            } else {
                                let mut value = source;
                                if source & ((1 << 63) | (1 << 62)) != 0 {
                                    value |= 1 << 63; // MSR[0] <- RS[0] | RS[1].
                                }
                                if source & ((1 << 15) | (1 << 14)) != 0 {
                                    value |= 1 << 15; // MSR[48] <- RS[48] | RS[49].
                                }
                                if source & ((1 << 5) | (1 << 14)) != 0 {
                                    value |= 1 << 5; // MSR[58] <- RS[58] | RS[49].
                                }
                                if source & ((1 << 4) | (1 << 14)) != 0 {
                                    value |= 1 << 4; // MSR[59] <- RS[59] | RS[49].
                                }
                                value
                            }
                        };
                        self.apply_msr_write(value, next_pc);
                        return Ok(());
                    }
                    598 => {
                        // sync is execution-synchronizing. Surface delayed
                        // imprecise FP exceptions only after advancing past it.
                        self.state.pc = next_pc;
                        if let Some(
                            exception @ PpcException::FloatingPoint {
                                mode:
                                    PpcFpExceptionMode::ImpreciseNonRecoverable
                                    | PpcFpExceptionMode::ImpreciseRecoverable,
                                ..
                            },
                        ) = self.pending_exception
                        {
                            return Err(PpcError::PendingException(exception));
                        }
                        return Ok(());
                    }
                    // dcbz / dcbz128: zero one aligned cache block. RT = 1 is the Xenon's 128-byte
                    // form, RT = 0 the standard 32-byte one (that pairing is NOT verified against
                    // hardware here).
                    1014 => {
                        let base = if ra == 0 {
                            0
                        } else {
                            self.state.gpr[ra] as u32
                        };
                        let address = base.wrapping_add(self.state.gpr[rb] as u32);
                        let size: u32 = if rt_rs == 1 { 128 } else { 32 };
                        let start = address & !(size - 1);
                        memory
                            .write_bytes(GuestAddress(start), &vec![0_u8; size as usize])
                            .map_err(Into::into)?;
                        self.state.pc = next_pc;
                        return Ok(());
                    }
                    // dcbst, dcbf, dcbtst, dcbt, icbi, eieio: cache-management hints and a
                    // memory-ordering barrier. Guest memory is coherent and instructions are
                    // fetched straight from it, so there is nothing to flush or order; none of
                    // them can fault.
                    54 | 86 | 246 | 278 | 982 | 854 => {
                        self.state.pc = next_pc;
                        return Ok(());
                    }
                    855 | 887 | 983 => {
                        // Integer-word transfers use the low-order 32 bits of
                        // the FPR. lfiwax sign-fills the upper word; lfiwzx
                        // zero-fills it; stfiwx stores without conversion.
                        let address = (if ra == 0 { 0 } else { left }).wrapping_add(right);
                        match extended_opcode {
                            855 => {
                                let word = memory
                                    .read_u32_be(GuestAddress(address as u32))
                                    .map_err(Into::into)?;
                                let upper = if word & 0x8000_0000 != 0 {
                                    0xFFFF_FFFF_0000_0000
                                } else {
                                    0
                                };
                                self.state.fpr[rt_rs] = f64::from_bits(upper | word as u64);
                            }
                            887 => {
                                let word = memory
                                    .read_u32_be(GuestAddress(address as u32))
                                    .map_err(Into::into)?;
                                self.state.fpr[rt_rs] = f64::from_bits(word as u64);
                            }
                            983 => {
                                memory
                                    .write_u32_be(
                                        GuestAddress(address as u32),
                                        self.state.fpr[rt_rs].to_bits() as u32,
                                    )
                                    .map_err(Into::into)?;
                            }
                            _ => unreachable!(),
                        }
                    }
                    0 | 32 => {
                        let field = ((instruction >> 23) & 0x7) as usize;
                        let is_64_bit = instruction & (1 << 21) != 0;
                        let ordering = if extended_opcode == 0 {
                            if is_64_bit {
                                (left as i64).cmp(&(right as i64))
                            } else {
                                (left as u32 as i32).cmp(&(right as u32 as i32))
                            }
                        } else if is_64_bit {
                            left.cmp(&right)
                        } else {
                            (left as u32).cmp(&(right as u32))
                        };
                        self.set_cr_field(field, ordering);
                    }
                    266 | 778 | 40 | 552 | 10 | 522 | 138 | 650 | 8 | 520 | 136 | 648 => {
                        let (value, carry, overflow) = match xo {
                            266 | 10 | 138 => {
                                let carry_in = if xo == 138 && self.state.xer & (1 << 29) != 0 {
                                    1_u64
                                } else {
                                    0
                                };
                                let value = left.wrapping_add(right).wrapping_add(carry_in);
                                let overflow = ((!(left ^ right) & (left ^ value)) >> 63) != 0;
                                (
                                    value,
                                    carry_out_of_low_word(left, right, carry_in),
                                    overflow,
                                )
                            }
                            40 | 8 | 136 => {
                                let borrow_in = if xo == 136 && self.state.xer & (1 << 29) == 0 {
                                    1_u64
                                } else {
                                    0_u64
                                };
                                let value = right.wrapping_sub(left).wrapping_sub(borrow_in);
                                let overflow = (((right ^ left) & (right ^ value)) >> 63) != 0;
                                (
                                    value,
                                    carry_out_of_low_word(!left, right, 1 - borrow_in),
                                    overflow,
                                )
                            }
                            _ => unreachable!(),
                        };
                        self.state.gpr[rt_rs] = value;
                        if oe {
                            self.update_overflow(overflow);
                        }
                        if xo == 10 || xo == 8 || xo == 138 || xo == 136 {
                            self.set_carry(carry);
                        }
                        if record {
                            self.set_cr_field(0, (value as i64).cmp(&0));
                        }
                    }
                    200 | 202 | 232 | 234 | 712 | 714 | 744 | 746 => {
                        // subfze/subfme/addze/addme and their OE variants.
                        let carry_in = (self.state.xer >> 29) & 1;
                        let addend = match xo {
                            200 | 232 => !left,
                            202 | 234 => left,
                            _ => unreachable!(),
                        };
                        let minus_one = matches!(xo, 232 | 234);
                        let second = if minus_one { u64::MAX } else { 0 };
                        let value = addend.wrapping_add(second).wrapping_add(carry_in);
                        let carry_32 = carry_out_of_low_word(addend, second, carry_in);
                        let signed_base = addend as i64 as i128;
                        let signed_second = if minus_one { -1_i128 } else { 0_i128 };
                        let signed_result = signed_base + signed_second + carry_in as i128;
                        self.state.gpr[rt_rs] = value;
                        self.set_carry(carry_32);
                        if oe {
                            self.update_overflow(
                                signed_result < i64::MIN as i128
                                    || signed_result > i64::MAX as i128,
                            );
                        }
                        if record {
                            self.set_cr_field(0, (value as i64).cmp(&0));
                        }
                    }
                    104 | 616 => {
                        let value = self.state.gpr[ra].wrapping_neg();
                        let overflow = self.state.gpr[ra] == (1_u64 << 63);
                        self.state.gpr[rt_rs] = value;
                        if oe {
                            self.update_overflow(overflow);
                        }
                        if record {
                            self.set_cr_field(0, (value as i64).cmp(&0));
                        }
                    }
                    233 | 745 => {
                        // mulld/mulldo use the low 64 bits of the signed
                        // 128-bit product; OE updates XER[OV/SO].
                        let a = self.state.gpr[ra] as i64;
                        let b = self.state.gpr[rb] as i64;
                        let product = (a as i128) * (b as i128);
                        let value = product as u64;
                        self.state.gpr[rt_rs] = value;
                        if oe {
                            self.update_overflow(product != (product as i64 as i128));
                        }
                        if record {
                            self.set_cr_field(0, (value as i64).cmp(&0));
                        }
                    }
                    235 | 747 => {
                        let a = self.state.gpr[ra] as u32 as i32 as i64;
                        let b = self.state.gpr[rb] as u32 as i32 as i64;
                        let product = a.wrapping_mul(b);
                        let value = product as u32 as i32 as i64 as u64;
                        let overflow = product != (product as i32 as i64);
                        self.state.gpr[rt_rs] = value;
                        if oe {
                            self.update_overflow(overflow);
                        }
                        if record {
                            self.set_cr_field(0, (value as i64).cmp(&0));
                        }
                    }
                    9 | 11 | 73 | 75 => {
                        // Multiply-high operations must use a product wide enough
                        // for the full architectural operand width. In particular,
                        // mulhwu's u32*u32 product does not fit in i64 for all inputs.
                        let value = match xo {
                            9 => {
                                let product = (left as u128) * (right as u128);
                                (product >> 64) as u64
                            }
                            11 => {
                                let product = (left as u32 as u128) * (right as u32 as u128);
                                (product >> 32) as u64
                            }
                            73 => {
                                let product = (left as i64 as i128) * (right as i64 as i128);
                                (product >> 64) as u64
                            }
                            75 => {
                                let a = left as u32 as i32 as i64;
                                let b = right as u32 as i32 as i64;
                                ((a * b) >> 32) as u64
                            }
                            _ => unreachable!(),
                        };
                        self.state.gpr[rt_rs] = value;
                        if record {
                            self.set_cr_field(0, (value as i64).cmp(&0));
                        }
                    }
                    457 | 459 | 489 | 491 | 969 | 971 | 1001 | 1003 => {
                        // divdu/divwu/divd/divw. OE is decoded independently from
                        // the XO field; it must not be mistaken for a 64-bit opcode.
                        let is_64_bit = matches!(xo, 457 | 489);
                        let signed = matches!(xo, 489 | 491);
                        let (value, overflow) = if is_64_bit {
                            if signed {
                                match (left as i64).checked_div(right as i64) {
                                    Some(result) => (result as u64, false),
                                    None => (0, true),
                                }
                            } else {
                                match left.checked_div(right) {
                                    Some(result) => (result, false),
                                    None => (0, true),
                                }
                            }
                        } else {
                            let dividend = left as u32;
                            let divisor = right as u32;
                            if signed {
                                match (dividend as i32).checked_div(divisor as i32) {
                                    Some(result) => (result as u32 as u64, false),
                                    None => (0, true),
                                }
                            } else {
                                match dividend.checked_div(divisor) {
                                    Some(result) => (result as u64, false),
                                    None => (0, true),
                                }
                            }
                        };
                        self.state.gpr[rt_rs] = value;
                        if oe {
                            self.update_overflow(overflow);
                        }
                        if record {
                            self.set_cr_field(0, (value as i64).cmp(&0));
                        }
                    }
                    535 | 567 | 599 | 631 => {
                        let update = matches!(extended_opcode, 567 | 631);
                        if update && (ra == 0 || ra == rt_rs) {
                            let exception = self.raise_program_exception(
                                pc,
                                PpcProgramExceptionCause::IllegalInstruction,
                            );
                            return Err(PpcError::PendingException(exception));
                        }
                        let base = if ra == 0 {
                            0
                        } else {
                            self.state.gpr[ra] as u32
                        };
                        let address = base.wrapping_add(self.state.gpr[rb] as u32);
                        if matches!(extended_opcode, 535 | 567) {
                            self.check_fp_single_load_alignment(pc, address)?;
                        }
                        let value = if extended_opcode == 535 || extended_opcode == 567 {
                            Self::extend_single_preserving_nan(f32::from_bits(
                                memory
                                    .read_u32_be(GuestAddress(address))
                                    .map_err(Into::into)?,
                            ))
                        } else {
                            f64::from_bits(
                                memory
                                    .read_u64_be(GuestAddress(address))
                                    .map_err(Into::into)?,
                            )
                        };
                        self.state.fpr[rt_rs] = value;
                        if update {
                            self.state.gpr[ra] = address as u64;
                        }
                    }
                    663 | 695 | 727 | 759 => {
                        let update = matches!(extended_opcode, 695 | 759);
                        if update && ra == 0 {
                            let exception = self.raise_program_exception(
                                pc,
                                PpcProgramExceptionCause::IllegalInstruction,
                            );
                            return Err(PpcError::PendingException(exception));
                        }
                        let base = if ra == 0 {
                            0
                        } else {
                            self.state.gpr[ra] as u32
                        };
                        let address = base.wrapping_add(self.state.gpr[rb] as u32);
                        self.check_fp_store_alignment(
                            pc,
                            address,
                            if matches!(extended_opcode, 663 | 695) {
                                4
                            } else {
                                8
                            },
                        )?;
                        if extended_opcode == 663 || extended_opcode == 695 {
                            memory
                                .write_u32_be(
                                    GuestAddress(address),
                                    self.narrow_single_for_store(self.state.fpr[rt_rs])
                                        .to_bits(),
                                )
                                .map_err(Into::into)?;
                        } else {
                            memory
                                .write_u64_be(
                                    GuestAddress(address),
                                    self.state.fpr[rt_rs].to_bits(),
                                )
                                .map_err(Into::into)?;
                        }
                        if update {
                            self.state.gpr[ra] = address as u64;
                        }
                    }
                    6 | 38 => {
                        let base = if ra == 0 {
                            0
                        } else {
                            self.state.gpr[ra] as u32
                        };
                        let address = base.wrapping_add(self.state.gpr[rb] as u32);
                        let offset = (address & 0xF) as u8;
                        let start = if xo == 6 {
                            offset
                        } else {
                            16_u8.wrapping_sub(offset)
                        };
                        let mut vector = [0_u8; 16];
                        for (lane, byte) in vector.iter_mut().enumerate() {
                            *byte = start.wrapping_add(lane as u8);
                        }
                        self.state.vr[rt_rs] = vector;
                    }
                    7 | 39 | 71 => {
                        let base = if ra == 0 {
                            0
                        } else {
                            self.state.gpr[ra] as u32
                        };
                        let address = base.wrapping_add(self.state.gpr[rb] as u32);
                        let mut vector = self.state.vr[rt_rs];
                        match xo {
                            7 => {
                                let lane = (address & 0xF) as usize;
                                vector[lane] =
                                    memory.read_u8(GuestAddress(address)).map_err(Into::into)?;
                            }
                            39 => {
                                let lane = ((address & 0xE) >> 1) as usize;
                                let value = memory
                                    .read_u16_be(GuestAddress(address))
                                    .map_err(Into::into)?;
                                vector[lane * 2..lane * 2 + 2]
                                    .copy_from_slice(&value.to_be_bytes());
                            }
                            71 => {
                                let lane = ((address & 0xC) >> 2) as usize;
                                let value = memory
                                    .read_u32_be(GuestAddress(address))
                                    .map_err(Into::into)?;
                                vector[lane * 4..lane * 4 + 4]
                                    .copy_from_slice(&value.to_be_bytes());
                            }
                            _ => unreachable!(),
                        }
                        self.state.vr[rt_rs] = vector;
                    }
                    135 | 167 | 199 => {
                        let base = if ra == 0 {
                            0
                        } else {
                            self.state.gpr[ra] as u32
                        };
                        let address = base.wrapping_add(self.state.gpr[rb] as u32);
                        let vector = self.state.vr[rt_rs];
                        match xo {
                            135 => {
                                let lane = (address & 0xF) as usize;
                                memory
                                    .write_u8(GuestAddress(address), vector[lane])
                                    .map_err(Into::into)?;
                            }
                            167 => {
                                let lane = ((address & 0xE) >> 1) as usize;
                                let value =
                                    u16::from_be_bytes([vector[lane * 2], vector[lane * 2 + 1]]);
                                memory
                                    .write_u16_be(GuestAddress(address), value)
                                    .map_err(Into::into)?;
                            }
                            199 => {
                                let lane = ((address & 0xC) >> 2) as usize;
                                let value = u32::from_be_bytes(
                                    vector[lane * 4..lane * 4 + 4].try_into().unwrap(),
                                );
                                memory
                                    .write_u32_be(GuestAddress(address), value)
                                    .map_err(Into::into)?;
                            }
                            _ => unreachable!(),
                        }
                    }
                    359 => {
                        let base = if ra == 0 {
                            0
                        } else {
                            self.state.gpr[ra] as u32
                        };
                        let address = base.wrapping_add(self.state.gpr[rb] as u32) & !0xF;
                        let mut vector = [0_u8; 16];
                        memory
                            .read_bytes(GuestAddress(address), &mut vector)
                            .map_err(Into::into)?;
                        self.state.vr[rt_rs] = vector;
                    }
                    487 => {
                        let base = if ra == 0 {
                            0
                        } else {
                            self.state.gpr[ra] as u32
                        };
                        let address = base.wrapping_add(self.state.gpr[rb] as u32) & !0xF;
                        memory
                            .write_bytes(GuestAddress(address), &self.state.vr[rt_rs])
                            .map_err(Into::into)?;
                    }
                    519 | 775 => {
                        let base = if ra == 0 {
                            0
                        } else {
                            self.state.gpr[ra] as u32
                        };
                        let address = base.wrapping_add(self.state.gpr[rb] as u32);
                        let aligned = address & !0xF;
                        let offset = (address & 0xF) as usize;
                        let mut loaded = [0; 16];
                        memory
                            .read_bytes(GuestAddress(aligned), &mut loaded)
                            .map_err(Into::into)?;
                        let mut vector = [0; 16];
                        for lane in 0..16 {
                            if lane + offset < 16 {
                                vector[lane] = loaded[lane + offset];
                            }
                        }
                        self.state.vr[rt_rs] = vector;
                    }
                    551 | 807 => {
                        let base = if ra == 0 {
                            0
                        } else {
                            self.state.gpr[ra] as u32
                        };
                        let address = base.wrapping_add(self.state.gpr[rb] as u32);
                        let aligned = address & !0xF;
                        let offset = (address & 0xF) as usize;
                        let mut vector = [0; 16];
                        if offset != 0 {
                            let mut loaded = [0; 16];
                            memory
                                .read_bytes(GuestAddress(aligned), &mut loaded)
                                .map_err(Into::into)?;
                            vector[16 - offset..].copy_from_slice(&loaded[..offset]);
                        }
                        self.state.vr[rt_rs] = vector;
                    }
                    647 | 903 => {
                        let base = if ra == 0 {
                            0
                        } else {
                            self.state.gpr[ra] as u32
                        };
                        let address = base.wrapping_add(self.state.gpr[rb] as u32);
                        let aligned = address & !0xF;
                        let offset = (address & 0xF) as usize;
                        let mut merged = [0; 16];
                        memory
                            .read_bytes(GuestAddress(aligned), &mut merged)
                            .map_err(Into::into)?;
                        merged[offset..].copy_from_slice(&self.state.vr[rt_rs][..16 - offset]);
                        memory
                            .write_bytes(GuestAddress(aligned), &merged)
                            .map_err(Into::into)?;
                    }
                    679 | 935 => {
                        let base = if ra == 0 {
                            0
                        } else {
                            self.state.gpr[ra] as u32
                        };
                        let address = base.wrapping_add(self.state.gpr[rb] as u32);
                        let aligned = address & !0xF;
                        let offset = (address & 0xF) as usize;
                        if offset != 0 {
                            let mut merged = [0; 16];
                            memory
                                .read_bytes(GuestAddress(aligned), &mut merged)
                                .map_err(Into::into)?;
                            merged[..offset].copy_from_slice(&self.state.vr[rt_rs][16 - offset..]);
                            memory
                                .write_bytes(GuestAddress(aligned), &merged)
                                .map_err(Into::into)?;
                        }
                    }
                    103 => {
                        let base = if ra == 0 {
                            0
                        } else {
                            self.state.gpr[ra] as u32
                        };
                        let address = base.wrapping_add(self.state.gpr[rb] as u32) & !0xF;
                        let mut vector = [0_u8; 16];
                        for (index, byte) in vector.iter_mut().enumerate() {
                            *byte = memory
                                .read_u8(GuestAddress(address.wrapping_add(index as u32)))
                                .map_err(Into::into)?;
                        }
                        self.state.vr[rt_rs] = vector;
                    }
                    231 => {
                        let base = if ra == 0 {
                            0
                        } else {
                            self.state.gpr[ra] as u32
                        };
                        let address = base.wrapping_add(self.state.gpr[rb] as u32) & !0xF;
                        memory
                            .write_bytes(GuestAddress(address), &self.state.vr[rt_rs])
                            .map_err(Into::into)?;
                    }
                    // Byte-reversed indexed memory accesses. XSDK uses
                    // lwbrx in big-endian guest code for little-endian
                    // protocol and asset-format words.
                    534 | 790 | 662 | 918 => {
                        let base = if ra == 0 {
                            0
                        } else {
                            self.state.gpr[ra] as u32
                        };
                        let address = GuestAddress(base.wrapping_add(self.state.gpr[rb] as u32));
                        match extended_opcode {
                            534 => {
                                self.state.gpr[rt_rs] = memory
                                    .read_u32_be(address)
                                    .map_err(Into::into)?
                                    .swap_bytes()
                                    as u64;
                            }
                            790 => {
                                self.state.gpr[rt_rs] = memory
                                    .read_u16_be(address)
                                    .map_err(Into::into)?
                                    .swap_bytes()
                                    as u64;
                            }
                            662 => memory
                                .write_u32_be(address, (self.state.gpr[rt_rs] as u32).swap_bytes())
                                .map_err(Into::into)?,
                            918 => memory
                                .write_u16_be(address, (self.state.gpr[rt_rs] as u16).swap_bytes())
                                .map_err(Into::into)?,
                            _ => unreachable!(),
                        }
                    }
                    87 | 119 | 279 | 311 | 343 | 375 | 23 | 55 => {
                        let update = matches!(xo, 119 | 311 | 375 | 55);
                        if update && (ra == 0 || ra == rt_rs) {
                            let exception = self.raise_program_exception(
                                pc,
                                PpcProgramExceptionCause::IllegalInstruction,
                            );
                            return Err(PpcError::PendingException(exception));
                        }
                        let base = if ra == 0 {
                            0
                        } else {
                            self.state.gpr[ra] as u32
                        };
                        let address = base.wrapping_add(self.state.gpr[rb] as u32);
                        let value = match xo {
                            87 | 119 => {
                                memory.read_u8(GuestAddress(address)).map_err(Into::into)? as u64
                            }
                            279 | 311 => memory
                                .read_u16_be(GuestAddress(address))
                                .map_err(Into::into)?
                                as u64,
                            343 | 375 => {
                                (memory
                                    .read_u16_be(GuestAddress(address))
                                    .map_err(Into::into)? as i16
                                    as i64) as u64
                            }
                            23 | 55 => memory
                                .read_u32_be(GuestAddress(address))
                                .map_err(Into::into)? as u64,
                            _ => unreachable!(),
                        };
                        self.state.gpr[rt_rs] = value;
                        if update {
                            self.state.gpr[ra] = address as u64;
                        }
                    }
                    // ldx, ldux, lwax, lwaux, stdx, stdux: the indexed doubleword forms and the
                    // sign-extending word load. The update forms need RA != 0 (and RA != RT
                    // for loads).
                    21 | 53 | 341 | 373 | 149 | 181 => {
                        let update = matches!(xo, 53 | 373 | 181);
                        let is_load = matches!(xo, 21 | 53 | 341 | 373);
                        if update && (ra == 0 || (is_load && ra == rt_rs)) {
                            let exception = self.raise_program_exception(
                                pc,
                                PpcProgramExceptionCause::IllegalInstruction,
                            );
                            return Err(PpcError::PendingException(exception));
                        }
                        let base = if ra == 0 {
                            0
                        } else {
                            self.state.gpr[ra] as u32
                        };
                        let address = base.wrapping_add(self.state.gpr[rb] as u32);
                        match xo {
                            21 | 53 => {
                                self.state.gpr[rt_rs] = memory
                                    .read_u64_be(GuestAddress(address))
                                    .map_err(Into::into)?;
                            }
                            341 | 373 => {
                                self.state.gpr[rt_rs] =
                                    (memory
                                        .read_u32_be(GuestAddress(address))
                                        .map_err(Into::into)?
                                        as i32 as i64) as u64;
                            }
                            _ => memory
                                .write_u64_be(GuestAddress(address), self.state.gpr[rt_rs])
                                .map_err(Into::into)?,
                        }
                        if update {
                            self.state.gpr[ra] = address as u64;
                        }
                    }
                    215 | 247 | 407 | 439 | 151 | 183 => {
                        let update = matches!(xo, 247 | 439 | 183);
                        if update && ra == 0 {
                            let exception = self.raise_program_exception(
                                pc,
                                PpcProgramExceptionCause::IllegalInstruction,
                            );
                            return Err(PpcError::PendingException(exception));
                        }
                        let base = if ra == 0 {
                            0
                        } else {
                            self.state.gpr[ra] as u32
                        };
                        let address = base.wrapping_add(self.state.gpr[rb] as u32);
                        match xo {
                            215 | 247 => memory
                                .write_u8(GuestAddress(address), self.state.gpr[rt_rs] as u8)
                                .map_err(Into::into)?,
                            407 | 439 => memory
                                .write_u16_be(GuestAddress(address), self.state.gpr[rt_rs] as u16)
                                .map_err(Into::into)?,
                            151 | 183 => memory
                                .write_u32_be(GuestAddress(address), self.state.gpr[rt_rs] as u32)
                                .map_err(Into::into)?,
                            _ => unreachable!(),
                        }
                        if update {
                            self.state.gpr[ra] = address as u64;
                        }
                    }
                    // Doubleword shifts use RS as source and RA as
                    // destination. The shift selector is low seven bits of
                    // RB, with bit 6 forcing zero for logical shifts.
                    27 | 539 | 794 => {
                        let source = self.state.gpr[rt_rs];
                        let shift = (right & 0x7F) as u32;
                        let value = match extended_opcode {
                            27 => {
                                if shift >= 64 {
                                    0
                                } else {
                                    source << shift
                                }
                            }
                            539 => {
                                if shift >= 64 {
                                    0
                                } else {
                                    source >> shift
                                }
                            }
                            794 => {
                                let value = if shift >= 64 {
                                    if (source as i64) < 0 { u64::MAX } else { 0 }
                                } else {
                                    ((source as i64) >> shift) as u64
                                };
                                let discarded = if shift >= 64 {
                                    source != 0
                                } else if shift == 0 {
                                    false
                                } else {
                                    source & (u64::MAX >> (64 - shift)) != 0
                                };
                                self.set_carry((source as i64) < 0 && discarded);
                                value
                            }
                            _ => unreachable!(),
                        };
                        self.state.gpr[ra] = value;
                        if record {
                            self.set_cr_field(0, (value as i64).cmp(&0));
                        }
                    }
                    // PowerPC X-form shift/word-sign/leading-zero operations
                    // use RS (bits 21..25) as the source and RA (bits 16..20)
                    // as the destination. Reading the old RA and writing
                    // back RS corrupts guest arithmetic and computed pointers.
                    24 | 536 | 792 | 824 => {
                        let source_word = self.state.gpr[rt_rs] as u32;
                        let source = source_word as i32;
                        let shift = if extended_opcode == 824 {
                            rb as u32
                        } else {
                            (right as u32) & 0x3F
                        };
                        let value = match extended_opcode {
                            24 => {
                                if shift > 31 {
                                    0
                                } else {
                                    source_word.wrapping_shl(shift)
                                }
                            }
                            536 => {
                                if shift > 31 {
                                    0
                                } else {
                                    source_word >> shift
                                }
                            }
                            792 => {
                                if shift > 31 {
                                    if source < 0 { u32::MAX } else { 0 }
                                } else {
                                    (source >> shift) as u32
                                }
                            }
                            824 => {
                                if shift == 0 {
                                    source_word
                                } else {
                                    (source >> shift) as u32
                                }
                            }
                            _ => unreachable!(),
                        };
                        if extended_opcode == 792 || extended_opcode == 824 {
                            let shifted_out = match shift {
                                0 => false,
                                1..=31 => (source_word & ((1_u32 << shift) - 1)) != 0,
                                _ => source_word != 0,
                            };
                            self.set_carry(source < 0 && shifted_out);
                        }
                        self.state.gpr[ra] = if extended_opcode == 792 || extended_opcode == 824 {
                            (value as i32 as i64) as u64
                        } else {
                            value as u64
                        };
                        if record {
                            self.set_cr_field(0, (value as i32).cmp(&0));
                        }
                    }
                    // sradi (XS-form, XO 413): the shift amount is RB's field with the
                    // sixth bit in instruction bit 1.
                    826 | 827 => {
                        let source = self.state.gpr[rt_rs] as i64;
                        let shift = (rb as u32) | (((instruction >> 1) & 1) << 5);
                        let value = (source >> shift) as u64;
                        let discarded =
                            shift != 0 && (source as u64) & (u64::MAX >> (64 - shift)) != 0;
                        self.set_carry(source < 0 && discarded);
                        self.state.gpr[ra] = value;
                        if record {
                            self.set_cr_field(0, (value as i64).cmp(&0));
                        }
                    }
                    26 | 58 | 954 | 922 | 986 => {
                        let source = self.state.gpr[rt_rs];
                        let value = match extended_opcode {
                            26 => (source as u32).leading_zeros() as u64,
                            58 => source.leading_zeros() as u64,
                            954 => (source as u8 as i8 as i64) as u64,
                            922 => (source as u16 as i16 as i64) as u64,
                            986 => (source as u32 as i32 as i64) as u64,
                            _ => unreachable!(),
                        };
                        self.state.gpr[ra] = value;
                        if record {
                            self.set_cr_field(0, (value as i64).cmp(&0));
                        }
                    }
                    // Logical X-form: RA is the *destination*; RS and RB
                    // are both sources. Using the previous RA value here
                    // corrupts 'mr RA,RS' (encoded as 'or RA,RS,RS') and
                    // poisoned XSDK's pthread TLS slot with stale address bits.
                    28 | 60 | 124 | 284 | 316 | 412 | 444 | 476 => {
                        let source = self.state.gpr[rt_rs];
                        let value = match extended_opcode {
                            28 => source & right,
                            60 => source & !right,
                            124 => !(source | right),
                            284 => !(source ^ right),
                            316 => source ^ right,
                            412 => source | !right,
                            444 => source | right,
                            476 => !(source & right),
                            _ => unreachable!(),
                        };
                        self.state.gpr[ra] = value;
                        if record {
                            self.set_cr_field(0, (value as i64).cmp(&0));
                        }
                    }
                    _ => return Err(PpcError::UnsupportedInstruction { pc, opcode }),
                }
                self.state.pc = next_pc;
            }
            // Initial VMX integer/logic subset (standard 5-bit register forms).
            4 => {
                // Xenon VMX128 indexed memory forms use a dedicated VX128_1
                // register layout and a selector formed from instruction bits 21..27
                // followed by bits 30..31, matching Xenia's VX128_1 decoder.
                let memory_selector = (((instruction >> 4) & 0x7F) << 4) | (instruction & 0x3);
                if matches!(
                    memory_selector,
                    3 | 67
                        | 131
                        | 195
                        | 387
                        | 451
                        | 707
                        | 963
                        | 1027
                        | 1091
                        | 1283
                        | 1347
                        | 1539
                        | 1603
                        | 1795
                        | 1859
                ) {
                    let vd =
                        (((instruction >> 21) & 0x1F) | (((instruction >> 2) & 0x3) << 5)) as usize;
                    let ra = ((instruction >> 16) & 0x1F) as usize;
                    let rb = ((instruction >> 11) & 0x1F) as usize;
                    let base = if ra == 0 {
                        0
                    } else {
                        self.state.gpr[ra] as u32
                    };
                    let address = base.wrapping_add(self.state.gpr[rb] as u32);
                    let aligned = address & !0xF;
                    let offset = (address & 0xF) as usize;
                    let mut vector = self.state.vr[vd];

                    match memory_selector {
                        3 => {
                            for (lane, byte) in vector.iter_mut().enumerate() {
                                *byte = offset.wrapping_add(lane) as u8;
                            }
                            self.state.vr[vd] = vector;
                        }
                        67 => {
                            for (lane, byte) in vector.iter_mut().enumerate() {
                                *byte = (16usize - offset + lane) as u8;
                            }
                            self.state.vr[vd] = vector;
                        }
                        131 | 195 | 707 => {
                            memory
                                .read_bytes(GuestAddress(aligned), &mut vector)
                                .map_err(Into::into)?;
                            self.state.vr[vd] = vector;
                        }
                        387 => {
                            let word_address = address & !3;
                            let lane = ((address & 0xC) >> 2) as usize;
                            let start = lane * 4;
                            memory
                                .write_bytes(GuestAddress(word_address), &vector[start..start + 4])
                                .map_err(Into::into)?;
                        }
                        1027 | 1539 => {
                            let mut loaded = [0; 16];
                            memory
                                .read_bytes(GuestAddress(aligned), &mut loaded)
                                .map_err(Into::into)?;
                            vector = [0; 16];
                            for lane in 0..16 {
                                if lane + offset < 16 {
                                    vector[lane] = loaded[lane + offset];
                                }
                            }
                            self.state.vr[vd] = vector;
                        }
                        1091 | 1603 => {
                            vector = [0; 16];
                            if offset != 0 {
                                let mut loaded = [0; 16];
                                memory
                                    .read_bytes(GuestAddress(aligned), &mut loaded)
                                    .map_err(Into::into)?;
                                vector[16 - offset..].copy_from_slice(&loaded[..offset]);
                            }
                            self.state.vr[vd] = vector;
                        }
                        451 | 963 => {
                            memory
                                .write_bytes(GuestAddress(aligned), &vector)
                                .map_err(Into::into)?;
                        }
                        1283 | 1795 => {
                            let mut merged = [0; 16];
                            memory
                                .read_bytes(GuestAddress(aligned), &mut merged)
                                .map_err(Into::into)?;
                            merged[offset..].copy_from_slice(&vector[..16 - offset]);
                            memory
                                .write_bytes(GuestAddress(aligned), &merged)
                                .map_err(Into::into)?;
                        }
                        1347 | 1859 => {
                            if offset != 0 {
                                let mut merged = [0; 16];
                                memory
                                    .read_bytes(GuestAddress(aligned), &mut merged)
                                    .map_err(Into::into)?;
                                merged[..offset].copy_from_slice(&vector[16 - offset..]);
                                memory
                                    .write_bytes(GuestAddress(aligned), &merged)
                                    .map_err(Into::into)?;
                            }
                        }
                        _ => unreachable!(),
                    }
                    self.state.pc = next_pc;
                    return Ok(());
                }

                let vd = ((instruction >> 21) & 0x1F) as usize;
                let va = ((instruction >> 16) & 0x1F) as usize;
                let vb = ((instruction >> 11) & 0x1F) as usize;
                let compare_xo = instruction & 0x3FF;
                let xo = if matches!(
                    compare_xo,
                    6 | 70 | 134 | 198 | 454 | 518 | 582 | 646 | 710 | 774 | 838 | 902 | 966
                ) {
                    compare_xo
                } else {
                    instruction & 0x7FE
                };
                let a = self.state.vr[va];
                let b = self.state.vr[vb];
                let mut result = [0_u8; 16];

                // VA-format AltiVec operations carry a fourth vector operand
                // or an immediate in bits 6..10.
                let va_operation = instruction & 0x3F;
                if matches!(va_operation, 32..=34 | 36..=47) {
                    let vc = ((instruction >> 6) & 0x1F) as usize;
                    let control = self.state.vr[vc];
                    match va_operation {
                        32 | 33 => {
                            let round = va_operation == 33;
                            let mut saturated = false;
                            for lane in 0..8 {
                                let offset = lane * 2;
                                let av = i16::from_be_bytes([a[offset], a[offset + 1]]) as i32;
                                let bv = i16::from_be_bytes([b[offset], b[offset + 1]]) as i32;
                                let cv = i16::from_be_bytes([control[offset], control[offset + 1]])
                                    as i32;
                                let bias = if round { 0x4000 } else { 0 };
                                let value = ((av * bv + bias) >> 15) + cv;
                                let clamped = value.clamp(i16::MIN as i32, i16::MAX as i32);
                                saturated |= value != clamped;
                                result[offset..offset + 2]
                                    .copy_from_slice(&(clamped as i16).to_be_bytes());
                            }
                            if saturated {
                                self.state.vscr |= 1 << 31;
                            }
                        }
                        34 => {
                            for lane in 0..8 {
                                let offset = lane * 2;
                                let av = u16::from_be_bytes([a[offset], a[offset + 1]]) as u32;
                                let bv = u16::from_be_bytes([b[offset], b[offset + 1]]) as u32;
                                let cv = u16::from_be_bytes([control[offset], control[offset + 1]])
                                    as u32;
                                result[offset..offset + 2].copy_from_slice(
                                    &(av.wrapping_mul(bv).wrapping_add(cv) as u16).to_be_bytes(),
                                );
                            }
                        }
                        36..=41 => {
                            let byte_products = matches!(va_operation, 36 | 37);
                            let signed_a = va_operation == 37 || matches!(va_operation, 40 | 41);
                            let signed_b = matches!(va_operation, 40 | 41);
                            let saturating = matches!(va_operation, 39 | 41);
                            for lane in 0..4 {
                                let offset = lane * 4;
                                let mut sum = 0_i64;
                                if byte_products {
                                    for item in 0..4 {
                                        let av = if signed_a {
                                            a[offset + item] as i8 as i64
                                        } else {
                                            a[offset + item] as i64
                                        };
                                        let bv = if signed_b {
                                            b[offset + item] as i8 as i64
                                        } else {
                                            b[offset + item] as i64
                                        };
                                        sum += av * bv;
                                    }
                                } else {
                                    for item in 0..2 {
                                        let item_offset = offset + item * 2;
                                        let av_raw = u16::from_be_bytes([
                                            a[item_offset],
                                            a[item_offset + 1],
                                        ]);
                                        let bv_raw = u16::from_be_bytes([
                                            b[item_offset],
                                            b[item_offset + 1],
                                        ]);
                                        let av = if signed_a {
                                            av_raw as i16 as i64
                                        } else {
                                            av_raw as i64
                                        };
                                        let bv = if signed_b {
                                            bv_raw as i16 as i64
                                        } else {
                                            bv_raw as i64
                                        };
                                        sum += av * bv;
                                    }
                                }
                                let accumulator_raw = u32::from_be_bytes(
                                    control[offset..offset + 4].try_into().unwrap(),
                                );
                                let accumulator = if signed_a || signed_b {
                                    accumulator_raw as i32 as i64
                                } else {
                                    accumulator_raw as i64
                                };
                                let exact = sum + accumulator;
                                let value = if saturating {
                                    let min = if signed_a || signed_b {
                                        i32::MIN as i64
                                    } else {
                                        0
                                    };
                                    let max = if signed_a || signed_b {
                                        i32::MAX as i64
                                    } else {
                                        u32::MAX as i64
                                    };
                                    exact.clamp(min, max) as u32
                                } else {
                                    exact as u32
                                };
                                if saturating
                                    && ((signed_a || signed_b) && exact != value as i32 as i64
                                        || !(signed_a || signed_b) && exact > u32::MAX as i64)
                                {
                                    self.state.vscr |= 1 << 31;
                                }
                                result[offset..offset + 4].copy_from_slice(&value.to_be_bytes());
                            }
                        }
                        42 => {
                            for lane in 0..16 {
                                result[lane] =
                                    (a[lane] & !control[lane]) | (b[lane] & control[lane]);
                            }
                        }
                        43 => {
                            for lane in 0..16 {
                                // AltiVec vperm uses control bit 7 to zero the
                                // output byte; bits 0..4 select the 32-byte input.
                                if control[lane] & 0x80 != 0 {
                                    result[lane] = 0;
                                } else {
                                    let selector = (control[lane] & 0x1F) as usize;
                                    result[lane] = if selector < 16 {
                                        a[selector]
                                    } else {
                                        b[selector - 16]
                                    };
                                }
                            }
                        }
                        44 => {
                            let shift = vc & 0xF;
                            let mut joined = [0_u8; 32];
                            joined[..16].copy_from_slice(&a);
                            joined[16..].copy_from_slice(&b);
                            result.copy_from_slice(&joined[shift..shift + 16]);
                        }
                        46 | 47 => {
                            for lane in 0..4 {
                                let offset = lane * 4;
                                let av = flush_vscr_nj_denormal(
                                    f32::from_bits(u32::from_be_bytes(
                                        a[offset..offset + 4].try_into().unwrap(),
                                    )),
                                    self.state.vscr,
                                );
                                let bv = flush_vscr_nj_denormal(
                                    f32::from_bits(u32::from_be_bytes(
                                        b[offset..offset + 4].try_into().unwrap(),
                                    )),
                                    self.state.vscr,
                                );
                                let cv = flush_vscr_nj_denormal(
                                    f32::from_bits(u32::from_be_bytes(
                                        control[offset..offset + 4].try_into().unwrap(),
                                    )),
                                    self.state.vscr,
                                );
                                let value = if va_operation == 46 {
                                    av.mul_add(cv, bv)
                                } else {
                                    bv - av * cv
                                };
                                let value = flush_vscr_nj_denormal(value, self.state.vscr);
                                result[offset..offset + 4]
                                    .copy_from_slice(&value.to_bits().to_be_bytes());
                            }
                        }
                        _ => unreachable!(),
                    }
                    self.state.vr[vd] = result;
                    self.state.pc = next_pc;
                    return Ok(());
                }

                // VX128_5 vsldoi128 is selected by instruction bit 27
                // (PPC numbering), while SH occupies bits 6..9. It must be
                // decoded separately from the classic VX/VA XO selectors.
                if instruction & (1 << 4) != 0 {
                    let registers = decode_vmx128_register_fields(instruction);
                    let shift = ((instruction >> 6) & 0xF) as usize;
                    let mut joined = [0_u8; 32];
                    joined[..16].copy_from_slice(&self.state.vr[registers.va]);
                    joined[16..].copy_from_slice(&self.state.vr[registers.vb]);
                    let mut result = [0_u8; 16];
                    result.copy_from_slice(&joined[shift..shift + 16]);
                    self.state.vr[registers.vd] = result;
                    self.state.pc = next_pc;
                    return Ok(());
                }

                match xo {
                    0x000 => {
                        for lane in 0..16 {
                            result[lane] = a[lane].wrapping_add(b[lane]);
                        }
                    }
                    0x040 => {
                        for lane in 0..8 {
                            let offset = lane * 2;
                            let av = u16::from_be_bytes([a[offset], a[offset + 1]]);
                            let bv = u16::from_be_bytes([b[offset], b[offset + 1]]);
                            result[offset..offset + 2]
                                .copy_from_slice(&av.wrapping_add(bv).to_be_bytes());
                        }
                    }
                    0x080 => {
                        for lane in 0..4 {
                            let offset = lane * 4;
                            let av = u32::from_be_bytes(a[offset..offset + 4].try_into().unwrap());
                            let bv = u32::from_be_bytes(b[offset..offset + 4].try_into().unwrap());
                            result[offset..offset + 4]
                                .copy_from_slice(&av.wrapping_add(bv).to_be_bytes());
                        }
                    }
                    0x400 => {
                        for lane in 0..16 {
                            result[lane] = a[lane].wrapping_sub(b[lane]);
                        }
                    }
                    0x440 => {
                        for lane in 0..8 {
                            let offset = lane * 2;
                            let av = u16::from_be_bytes([a[offset], a[offset + 1]]);
                            let bv = u16::from_be_bytes([b[offset], b[offset + 1]]);
                            result[offset..offset + 2]
                                .copy_from_slice(&av.wrapping_sub(bv).to_be_bytes());
                        }
                    }
                    0x480 => {
                        for lane in 0..4 {
                            let offset = lane * 4;
                            let av = u32::from_be_bytes(a[offset..offset + 4].try_into().unwrap());
                            let bv = u32::from_be_bytes(b[offset..offset + 4].try_into().unwrap());
                            result[offset..offset + 4]
                                .copy_from_slice(&av.wrapping_sub(bv).to_be_bytes());
                        }
                    }
                    0x404 => {
                        for lane in 0..16 {
                            result[lane] = a[lane] & b[lane];
                        }
                    }
                    0x444 => {
                        for lane in 0..16 {
                            result[lane] = a[lane] & !b[lane];
                        }
                    }
                    0x484 => {
                        for lane in 0..16 {
                            result[lane] = a[lane] | b[lane];
                        }
                    }
                    0x4C4 => {
                        for lane in 0..16 {
                            result[lane] = a[lane] ^ b[lane];
                        }
                    }
                    0x504 => {
                        for lane in 0..16 {
                            result[lane] = !(a[lane] | b[lane]);
                        }
                    }
                    12 | 76 | 140 | 268 | 332 | 396 => {
                        let width = if matches!(xo, 12 | 268) {
                            1
                        } else if matches!(xo, 76 | 332) {
                            2
                        } else {
                            4
                        };
                        let high = matches!(xo, 12 | 76 | 140);
                        let half = 8 / width;
                        let first = if high { 0 } else { half };
                        for lane in 0..half {
                            let src = (first + lane) * width;
                            let out_a = lane * 2 * width;
                            let out_b = out_a + width;
                            result[out_a..out_a + width].copy_from_slice(&a[src..src + width]);
                            result[out_b..out_b + width].copy_from_slice(&b[src..src + width]);
                        }
                    }
                    1036 | 1100 => {
                        let shift = ((b[15] & 0x78) >> 3) as usize;
                        if xo == 1036 {
                            result[..16 - shift].copy_from_slice(&a[shift..]);
                        } else {
                            result[shift..].copy_from_slice(&a[..16 - shift]);
                        }
                    }
                    452 | 708 => {
                        let shift = (b[15] & 7) as u32;
                        let value = u128::from_be_bytes(a);
                        let shifted = if xo == 452 {
                            value.wrapping_shl(shift)
                        } else {
                            value.wrapping_shr(shift)
                        };
                        result.copy_from_slice(&shifted.to_be_bytes());
                    }
                    1540 => {
                        result[12..16].copy_from_slice(&self.state.vscr.to_be_bytes());
                    }
                    1604 => {
                        self.state.vscr = u32::from_be_bytes(b[12..16].try_into().unwrap());
                    }
                    // AltiVec lane-wise min/max operations.
                    2 | 66 | 130 | 258 | 322 | 386 | 514 | 578 | 642 | 770 | 834 | 898 => {
                        let width = if matches!(xo, 2 | 258 | 514 | 770) {
                            1
                        } else if matches!(xo, 66 | 322 | 578 | 834) {
                            2
                        } else {
                            4
                        };
                        let signed = matches!(xo, 258 | 322 | 386 | 770 | 834 | 898);
                        let maximum = matches!(xo, 2 | 66 | 130 | 258 | 322 | 386);
                        for offset in (0..16).step_by(width) {
                            match width {
                                1 => {
                                    let (av, bv) = if signed {
                                        (a[offset] as i8 as i16, b[offset] as i8 as i16)
                                    } else {
                                        (a[offset] as i16, b[offset] as i16)
                                    };
                                    result[offset] =
                                        (if maximum { av.max(bv) } else { av.min(bv) }) as u8;
                                }
                                2 => {
                                    let av = u16::from_be_bytes([a[offset], a[offset + 1]]);
                                    let bv = u16::from_be_bytes([b[offset], b[offset + 1]]);
                                    let (av, bv) = if signed {
                                        (av as i16 as i32, bv as i16 as i32)
                                    } else {
                                        (av as i32, bv as i32)
                                    };
                                    result[offset..offset + 2].copy_from_slice(
                                        &(if maximum { av.max(bv) } else { av.min(bv) } as u16)
                                            .to_be_bytes(),
                                    );
                                }
                                _ => {
                                    let av = u32::from_be_bytes(
                                        a[offset..offset + 4].try_into().unwrap(),
                                    );
                                    let bv = u32::from_be_bytes(
                                        b[offset..offset + 4].try_into().unwrap(),
                                    );
                                    let value = if signed {
                                        let (av, bv) = (av as i32, bv as i32);
                                        (if maximum { av.max(bv) } else { av.min(bv) }) as u32
                                    } else if maximum {
                                        av.max(bv)
                                    } else {
                                        av.min(bv)
                                    };
                                    result[offset..offset + 4]
                                        .copy_from_slice(&value.to_be_bytes());
                                }
                            }
                        }
                    }
                    // Vector rotate and logical/arithmetic shifts by lane.
                    4 | 68 | 132 | 260 | 324 | 388 | 516 | 580 | 644 | 772 | 836 | 900 => {
                        let width = if matches!(xo, 4 | 260 | 516 | 772) {
                            1
                        } else if matches!(xo, 68 | 324 | 580 | 836) {
                            2
                        } else {
                            4
                        };
                        let arithmetic = matches!(xo, 772 | 836 | 900);
                        let left_shift = matches!(xo, 260 | 324 | 388);
                        for offset in (0..16).step_by(width) {
                            let bits = (width * 8) as u32;
                            let (value, amount) = match width {
                                1 => (a[offset] as u32, (b[offset] & (bits as u8 - 1)) as u32),
                                2 => (
                                    u16::from_be_bytes([a[offset], a[offset + 1]]) as u32,
                                    (u16::from_be_bytes([b[offset], b[offset + 1]])
                                        & (bits as u16 - 1))
                                        as u32,
                                ),
                                _ => (
                                    u32::from_be_bytes(a[offset..offset + 4].try_into().unwrap()),
                                    u32::from_be_bytes(b[offset..offset + 4].try_into().unwrap())
                                        & (bits - 1),
                                ),
                            };
                            let mask = if bits == 32 {
                                u32::MAX
                            } else {
                                (1_u32 << bits) - 1
                            };
                            let shifted = if left_shift {
                                (value << amount) & mask
                            } else if arithmetic {
                                (((value << (32 - bits)) as i32) >> amount) as u32 & mask
                            } else if matches!(xo, 4 | 68 | 132) {
                                if amount == 0 {
                                    value
                                } else {
                                    ((value << amount) | (value >> (bits - amount))) & mask
                                }
                            } else {
                                value >> amount
                            };
                            match width {
                                1 => result[offset] = shifted as u8,
                                2 => result[offset..offset + 2]
                                    .copy_from_slice(&(shifted as u16).to_be_bytes()),
                                _ => result[offset..offset + 4]
                                    .copy_from_slice(&shifted.to_be_bytes()),
                            }
                        }
                    }
                    // Integer/floating-point vector conversions with the VA scaling immediate.
                    778 | 842 | 906 | 970 => {
                        let scale = (instruction >> 16) & 0x1F;
                        let signed = matches!(xo, 842 | 970);
                        let to_integer = matches!(xo, 906 | 970);
                        let mut saturated = false;
                        for lane in 0..4 {
                            let offset = lane * 4;
                            let raw = u32::from_be_bytes(b[offset..offset + 4].try_into().unwrap());
                            let value = if to_integer {
                                let float =
                                    flush_vscr_nj_denormal(f32::from_bits(raw), self.state.vscr)
                                        * 2.0_f32.powi(scale as i32);
                                if signed {
                                    if float.is_nan() {
                                        0
                                    } else {
                                        saturated |= !float.is_finite()
                                            || float < i32::MIN as f32
                                            || float >= 2_147_483_648.0;
                                        float.clamp(i32::MIN as f32, i32::MAX as f32) as i32 as u32
                                    }
                                } else {
                                    if float.is_nan() || float < 0.0 {
                                        saturated = true;
                                        0
                                    } else {
                                        saturated |= !float.is_finite() || float >= 4_294_967_296.0;
                                        float.min(u32::MAX as f32) as u32
                                    }
                                }
                            } else {
                                let number = if signed {
                                    raw as i32 as f32
                                } else {
                                    raw as f32
                                };
                                (number / 2.0_f32.powi(scale as i32)).to_bits()
                            };
                            result[offset..offset + 4].copy_from_slice(&value.to_be_bytes());
                        }
                        if saturated {
                            self.state.vscr |= 1 << 31;
                        }
                    }
                    // Vector floating-point arithmetic, estimates and rounding.
                    10 | 74 | 266 | 330 | 394 | 458 | 522 | 586 | 650 | 714 | 1034 | 1098 => {
                        for lane in 0..4 {
                            let offset = lane * 4;
                            let av = flush_vscr_nj_denormal(
                                f32::from_bits(u32::from_be_bytes(
                                    a[offset..offset + 4].try_into().unwrap(),
                                )),
                                self.state.vscr,
                            );
                            let bv = flush_vscr_nj_denormal(
                                f32::from_bits(u32::from_be_bytes(
                                    b[offset..offset + 4].try_into().unwrap(),
                                )),
                                self.state.vscr,
                            );
                            let value = match xo {
                                10 => av + bv,
                                74 => av - bv,
                                266 => 1.0 / bv,
                                330 => 1.0 / bv.sqrt(),
                                394 => 2.0_f32.powf(bv),
                                458 => bv.log2(),
                                522 => bv.round_ties_even(),
                                586 => bv.trunc(),
                                650 => bv.ceil(),
                                714 => bv.floor(),
                                1034 => altivec_fp_minmax(av, bv, true),
                                1098 => altivec_fp_minmax(av, bv, false),
                                _ => unreachable!(),
                            };
                            let value = flush_vscr_nj_denormal(value, self.state.vscr);
                            result[offset..offset + 4]
                                .copy_from_slice(&value.to_bits().to_be_bytes());
                        }
                    }
                    // Immediate and indexed splats.
                    524 | 588 | 652 | 780 | 844 | 908 => {
                        let selector = (instruction >> 16) & 0x1F;
                        if matches!(xo, 780 | 844 | 908) {
                            let signed = if selector & 0x10 != 0 {
                                (selector | 0xFFFF_FFE0) as i32
                            } else {
                                selector as i32
                            };
                            let width = if xo == 780 {
                                1
                            } else if xo == 844 {
                                2
                            } else {
                                4
                            };
                            for offset in (0..16).step_by(width) {
                                match width {
                                    1 => result[offset] = signed as i8 as u8,
                                    2 => result[offset..offset + 2]
                                        .copy_from_slice(&(signed as i16).to_be_bytes()),
                                    _ => result[offset..offset + 4]
                                        .copy_from_slice(&signed.to_be_bytes()),
                                }
                            }
                        } else {
                            let width = if xo == 524 {
                                1
                            } else if xo == 588 {
                                2
                            } else {
                                4
                            };
                            let index = (selector as usize) % (16 / width);
                            let start = index * width;
                            for offset in (0..16).step_by(width) {
                                result[offset..offset + width]
                                    .copy_from_slice(&b[start..start + width]);
                            }
                        }
                    }
                    // Saturating integer arithmetic and carry-out operations.
                    384 | 1408 | 512 | 576 | 640 | 768 | 832 | 896 | 1536 | 1600 | 1664 | 1792
                    | 1856 | 1920 => {
                        if xo == 384 || xo == 1408 {
                            for lane in 0..4 {
                                let offset = lane * 4;
                                let av =
                                    u32::from_be_bytes(a[offset..offset + 4].try_into().unwrap());
                                let bv =
                                    u32::from_be_bytes(b[offset..offset + 4].try_into().unwrap());
                                let carry = if xo == 384 {
                                    (av as u64 + bv as u64) >> 32
                                } else {
                                    (av >= bv) as u64
                                };
                                result[offset..offset + 4]
                                    .copy_from_slice(&(carry as u32).to_be_bytes());
                            }
                        } else {
                            let width = if matches!(xo, 512 | 768 | 1536 | 1792) {
                                1
                            } else if matches!(xo, 576 | 832 | 1600 | 1856) {
                                2
                            } else {
                                4
                            };
                            let signed = matches!(xo, 768 | 832 | 896 | 1792 | 1856 | 1920);
                            let subtract = xo >= 1536;
                            let mut saturated = false;
                            for offset in (0..16).step_by(width) {
                                let (av, bv) = match width {
                                    1 => (a[offset] as u64, b[offset] as u64),
                                    2 => (
                                        u16::from_be_bytes([a[offset], a[offset + 1]]) as u64,
                                        u16::from_be_bytes([b[offset], b[offset + 1]]) as u64,
                                    ),
                                    _ => (
                                        u32::from_be_bytes(
                                            a[offset..offset + 4].try_into().unwrap(),
                                        ) as u64,
                                        u32::from_be_bytes(
                                            b[offset..offset + 4].try_into().unwrap(),
                                        ) as u64,
                                    ),
                                };
                                let bits = (width * 8) as u32;
                                let raw = if signed {
                                    let (left, right) = if bits == 8 {
                                        (av as u8 as i8 as i64, bv as u8 as i8 as i64)
                                    } else if bits == 16 {
                                        (av as u16 as i16 as i64, bv as u16 as i16 as i64)
                                    } else {
                                        (av as u32 as i32 as i64, bv as u32 as i32 as i64)
                                    };
                                    let exact = if subtract { left - right } else { left + right };
                                    let min = -(1_i64 << (bits - 1));
                                    let max = (1_i64 << (bits - 1)) - 1;
                                    saturated |= exact < min || exact > max;
                                    exact.clamp(min, max) as u64
                                } else {
                                    let max = (1_u64 << bits) - 1;
                                    if subtract {
                                        if av < bv {
                                            saturated = true;
                                            0
                                        } else {
                                            av - bv
                                        }
                                    } else {
                                        let sum = av + bv;
                                        saturated |= sum > max;
                                        sum.min(max)
                                    }
                                };
                                match width {
                                    1 => result[offset] = raw as u8,
                                    2 => result[offset..offset + 2]
                                        .copy_from_slice(&(raw as u16).to_be_bytes()),
                                    _ => result[offset..offset + 4]
                                        .copy_from_slice(&(raw as u32).to_be_bytes()),
                                }
                            }
                            if saturated {
                                self.state.vscr |= 1 << 31;
                            }
                        }
                    }
                    // Rounded averages across byte, halfword and word lanes.
                    1026 | 1090 | 1154 | 1282 | 1346 | 1410 => {
                        let width = if matches!(xo, 1026 | 1282) {
                            1
                        } else if matches!(xo, 1090 | 1346) {
                            2
                        } else {
                            4
                        };
                        let signed = matches!(xo, 1282 | 1346 | 1410);
                        for offset in (0..16).step_by(width) {
                            let bits = (width * 8) as u32;
                            let (av, bv) = match width {
                                1 => (a[offset] as u64, b[offset] as u64),
                                2 => (
                                    u16::from_be_bytes([a[offset], a[offset + 1]]) as u64,
                                    u16::from_be_bytes([b[offset], b[offset + 1]]) as u64,
                                ),
                                _ => (
                                    u32::from_be_bytes(a[offset..offset + 4].try_into().unwrap())
                                        as u64,
                                    u32::from_be_bytes(b[offset..offset + 4].try_into().unwrap())
                                        as u64,
                                ),
                            };
                            let value = if signed {
                                let (av, bv) = if bits == 8 {
                                    (av as u8 as i8 as i64, bv as u8 as i8 as i64)
                                } else if bits == 16 {
                                    (av as u16 as i16 as i64, bv as u16 as i16 as i64)
                                } else {
                                    (av as u32 as i32 as i64, bv as u32 as i32 as i64)
                                };
                                ((av + bv + 1) >> 1) as u64
                            } else {
                                (av + bv + 1) >> 1
                            };
                            match width {
                                1 => result[offset] = value as u8,
                                2 => result[offset..offset + 2]
                                    .copy_from_slice(&(value as u16).to_be_bytes()),
                                _ => result[offset..offset + 4]
                                    .copy_from_slice(&(value as u32).to_be_bytes()),
                            }
                        }
                    }
                    // Even/odd widening vector multiplies.
                    8 | 72 | 264 | 328 | 520 | 584 | 776 | 840 => {
                        let width = if matches!(xo, 8 | 264 | 520 | 776) {
                            1
                        } else {
                            2
                        };
                        let signed = matches!(xo, 264 | 328 | 776 | 840);
                        let odd = matches!(xo, 8 | 72 | 264 | 328);
                        let output_width = width * 2;
                        for lane in 0..(16 / output_width) {
                            let input_lane = lane * 2 + usize::from(odd);
                            let input_offset = input_lane * width;
                            let product = if width == 1 {
                                let av = if signed {
                                    a[input_offset] as i8 as i32
                                } else {
                                    a[input_offset] as i32
                                };
                                let bv = if signed {
                                    b[input_offset] as i8 as i32
                                } else {
                                    b[input_offset] as i32
                                };
                                av * bv
                            } else {
                                let av = u16::from_be_bytes([a[input_offset], a[input_offset + 1]]);
                                let bv = u16::from_be_bytes([b[input_offset], b[input_offset + 1]]);
                                let (av, bv) = if signed {
                                    (av as i16 as i32, bv as i16 as i32)
                                } else {
                                    (av as i32, bv as i32)
                                };
                                av * bv
                            };
                            let output_offset = lane * output_width;
                            if output_width == 2 {
                                result[output_offset..output_offset + 2]
                                    .copy_from_slice(&(product as i16 as u16).to_be_bytes());
                            } else {
                                result[output_offset..output_offset + 4]
                                    .copy_from_slice(&(product as u32).to_be_bytes());
                            }
                        }
                    }
                    // Classic AltiVec pack operations, preserving source order A then B.
                    14 | 78 | 142 | 206 | 270 | 334 | 398 | 462 => {
                        let word_input = matches!(xo, 78 | 206 | 334 | 462);
                        let signed_input = matches!(xo, 270 | 334 | 398 | 462);
                        let saturating = !matches!(xo, 14 | 78);
                        let signed_output = matches!(xo, 398 | 462);
                        let input_width = if word_input { 4 } else { 2 };
                        let output_width = input_width / 2;
                        let mut saturated = false;
                        let mut output = 0;
                        for source in [a, b] {
                            for lane in 0..(16 / input_width) {
                                let offset = lane * input_width;
                                let raw = if word_input {
                                    u32::from_be_bytes(
                                        source[offset..offset + 4].try_into().unwrap(),
                                    ) as u64
                                } else {
                                    u16::from_be_bytes([source[offset], source[offset + 1]]) as u64
                                };
                                let value = if signed_input {
                                    if word_input {
                                        raw as u32 as i32 as i64
                                    } else {
                                        raw as u16 as i16 as i64
                                    }
                                } else {
                                    raw as i64
                                };
                                let (packed, did_saturate) = if saturating && signed_output {
                                    let min = -(1_i64 << (output_width * 8 - 1));
                                    let max = (1_i64 << (output_width * 8 - 1)) - 1;
                                    (value.clamp(min, max) as u64, value < min || value > max)
                                } else if saturating {
                                    let max = (1_i64 << (output_width * 8)) - 1;
                                    (value.clamp(0, max) as u64, value < 0 || value > max)
                                } else {
                                    (raw & ((1_u64 << (output_width * 8)) - 1), false)
                                };
                                saturated |= did_saturate;
                                if output_width == 1 {
                                    result[output] = packed as u8;
                                } else {
                                    result[output..output + 2]
                                        .copy_from_slice(&(packed as u16).to_be_bytes());
                                }
                                output += output_width;
                            }
                        }
                        if saturated {
                            self.state.vscr |= 1 << 31;
                        }
                    }
                    // 1:5:5:5 packed pixel conversion.
                    782 => {
                        let mut output = 0;
                        for source in [a, b] {
                            for lane in 0..4 {
                                let offset = lane * 4;
                                let pixel = u32::from_be_bytes(
                                    source[offset..offset + 4].try_into().unwrap(),
                                );
                                let alpha = u32::from(pixel >> 24 != 0);
                                let red = (pixel >> 19) & 0x1F;
                                let green = (pixel >> 11) & 0x1F;
                                let blue = (pixel >> 3) & 0x1F;
                                let packed =
                                    ((alpha << 15) | (red << 10) | (green << 5) | blue) as u16;
                                result[output..output + 2].copy_from_slice(&packed.to_be_bytes());
                                output += 2;
                            }
                        }
                    }
                    846 | 974 => {
                        let high = xo == 846;
                        for lane in 0..4 {
                            let source_lane = if high { lane } else { lane + 4 };
                            let offset = source_lane * 2;
                            let pixel = u16::from_be_bytes([b[offset], b[offset + 1]]);
                            let expand5 = |value: u16| ((value << 3) | (value >> 2)) as u8;
                            let alpha = if pixel & 0x8000 != 0 { 0xFF } else { 0 };
                            let red = expand5((pixel >> 10) & 0x1F);
                            let green = expand5((pixel >> 5) & 0x1F);
                            let blue = expand5(pixel & 0x1F);
                            let expanded = u32::from_be_bytes([alpha, red, green, blue]);
                            result[lane * 4..lane * 4 + 4].copy_from_slice(&expanded.to_be_bytes());
                        }
                    }
                    // Signed byte/halfword unpack operations.
                    526 | 590 | 654 | 718 => {
                        let high = matches!(xo, 526 | 590);
                        let halfword = matches!(xo, 590 | 718);
                        if halfword {
                            for lane in 0..4 {
                                let source_lane = if high { lane } else { lane + 4 };
                                let offset = source_lane * 2;
                                let value = i16::from_be_bytes([b[offset], b[offset + 1]]) as i32;
                                result[lane * 4..lane * 4 + 4]
                                    .copy_from_slice(&value.to_be_bytes());
                            }
                        } else {
                            for lane in 0..8 {
                                let source_lane = if high { lane } else { lane + 8 };
                                let value = (b[source_lane] as i8 as i16).to_be_bytes();
                                result[lane * 2..lane * 2 + 2].copy_from_slice(&value);
                            }
                        }
                    }
                    // AltiVec compares: the record form summarizes all lanes in CR6.
                    6 | 70 | 134 | 198 | 454 | 518 | 582 | 646 | 710 | 774 | 838 | 902 | 966 => {
                        let width = if matches!(xo, 6 | 518 | 774) {
                            1
                        } else if matches!(xo, 70 | 582 | 838) {
                            2
                        } else {
                            4
                        };
                        let signed = matches!(xo, 774 | 838 | 902);
                        let equal = matches!(xo, 6 | 70 | 134 | 198);
                        let fp = matches!(xo, 198 | 454 | 710 | 966);
                        let greater_equal = xo == 454;
                        let mut all_true = true;
                        let mut all_false = true;
                        if xo == 966 {
                            for lane in 0..4 {
                                let offset = lane * 4;
                                let av = flush_vscr_nj_denormal(
                                    f32::from_bits(u32::from_be_bytes(
                                        a[offset..offset + 4].try_into().unwrap(),
                                    )),
                                    self.state.vscr,
                                );
                                let bv = flush_vscr_nj_denormal(
                                    f32::from_bits(u32::from_be_bytes(
                                        b[offset..offset + 4].try_into().unwrap(),
                                    )),
                                    self.state.vscr,
                                );
                                let unordered = av.is_nan() || bv.is_nan();
                                let above = av > bv || unordered;
                                let below = av < -bv || unordered;
                                let mask: u32 = (if above { 0x8000_0000 } else { 0 })
                                    | (if below { 0x4000_0000 } else { 0 });
                                result[offset..offset + 4].copy_from_slice(&mask.to_be_bytes());
                                let out_of_bounds = mask != 0;
                                all_true &= out_of_bounds;
                                all_false &= !out_of_bounds;
                            }
                        } else {
                            for offset in (0..16).step_by(width) {
                                let (is_true, mask) = match width {
                                    1 => {
                                        let av = if signed {
                                            a[offset] as i8 as i16
                                        } else {
                                            a[offset] as i16
                                        };
                                        let bv = if signed {
                                            b[offset] as i8 as i16
                                        } else {
                                            b[offset] as i16
                                        };
                                        let yes = if equal {
                                            av == bv
                                        } else if greater_equal {
                                            av >= bv
                                        } else {
                                            av > bv
                                        };
                                        (yes, if yes { u32::MAX } else { 0 })
                                    }
                                    2 => {
                                        let av = u16::from_be_bytes([a[offset], a[offset + 1]]);
                                        let bv = u16::from_be_bytes([b[offset], b[offset + 1]]);
                                        let (av, bv) = if signed {
                                            (av as i16 as i32, bv as i16 as i32)
                                        } else {
                                            (av as i32, bv as i32)
                                        };
                                        let yes = if equal {
                                            av == bv
                                        } else if greater_equal {
                                            av >= bv
                                        } else {
                                            av > bv
                                        };
                                        (yes, if yes { u32::MAX } else { 0 })
                                    }
                                    _ => {
                                        if fp {
                                            let av = flush_vscr_nj_denormal(
                                                f32::from_bits(u32::from_be_bytes(
                                                    a[offset..offset + 4].try_into().unwrap(),
                                                )),
                                                self.state.vscr,
                                            );
                                            let bv = flush_vscr_nj_denormal(
                                                f32::from_bits(u32::from_be_bytes(
                                                    b[offset..offset + 4].try_into().unwrap(),
                                                )),
                                                self.state.vscr,
                                            );
                                            let yes = if equal {
                                                av == bv
                                            } else if greater_equal {
                                                av >= bv
                                            } else {
                                                av > bv
                                            };
                                            (yes, if yes { u32::MAX } else { 0 })
                                        } else {
                                            let av = u32::from_be_bytes(
                                                a[offset..offset + 4].try_into().unwrap(),
                                            );
                                            let bv = u32::from_be_bytes(
                                                b[offset..offset + 4].try_into().unwrap(),
                                            );
                                            let (av, bv) = if signed {
                                                (av as i32 as i64, bv as i32 as i64)
                                            } else {
                                                (av as i64, bv as i64)
                                            };
                                            let yes = if equal {
                                                av == bv
                                            } else if greater_equal {
                                                av >= bv
                                            } else {
                                                av > bv
                                            };
                                            (yes, if yes { u32::MAX } else { 0 })
                                        }
                                    }
                                };
                                match width {
                                    1 => result[offset] = mask as u8,
                                    2 => result[offset..offset + 2]
                                        .copy_from_slice(&(mask as u16).to_be_bytes()),
                                    _ => result[offset..offset + 4]
                                        .copy_from_slice(&mask.to_be_bytes()),
                                }
                                all_true &= is_true;
                                all_false &= !is_true;
                            }
                        }
                        if instruction & (1 << 10) != 0 {
                            self.state.cr[6] = if all_true {
                                0b1000
                            } else if all_false {
                                0b0010
                            } else {
                                0b0100
                            };
                        }
                    }
                    _ if instruction & 0x10 != 0 => {
                        let registers = decode_vmx128_register_fields(instruction);
                        let shift = ((instruction >> 6) & 0xF) as usize;
                        let source_a = self.state.vr[registers.va];
                        let source_b = self.state.vr[registers.vb];
                        let mut joined = [0_u8; 32];
                        joined[..16].copy_from_slice(&source_a);
                        joined[16..].copy_from_slice(&source_b);
                        let mut shifted = [0_u8; 16];
                        shifted.copy_from_slice(&joined[shift..shift + 16]);
                        self.state.vr[registers.vd] = shifted;
                        self.state.pc = next_pc;
                        return Ok(());
                    }
                    // Saturating partial sums across byte, halfword and word lanes.
                    1544 | 1608 | 1672 | 1800 | 1928 => {
                        let mut saturated = false;
                        let mut words = [0_u32; 4];
                        match xo {
                            1544 | 1800 => {
                                for (lane, word) in words.iter_mut().enumerate() {
                                    let offset = lane * 4;
                                    let mut sum = 0_i64;
                                    for item in 0..4 {
                                        let value = a[offset + item];
                                        sum += if xo == 1544 {
                                            value as i64
                                        } else {
                                            value as i8 as i64
                                        };
                                    }
                                    let accumulator = u32::from_be_bytes(
                                        b[offset..offset + 4].try_into().unwrap(),
                                    );
                                    let exact = if xo == 1544 {
                                        sum + accumulator as i64
                                    } else {
                                        sum + accumulator as i32 as i64
                                    };
                                    let (min, max) = if xo == 1544 {
                                        (0_i64, u32::MAX as i64)
                                    } else {
                                        (i32::MIN as i64, i32::MAX as i64)
                                    };
                                    saturated |= exact < min || exact > max;
                                    *word = exact.clamp(min, max) as u32;
                                }
                            }
                            1608 => {
                                for (lane, word) in words.iter_mut().enumerate() {
                                    let offset = lane * 4;
                                    let first =
                                        i16::from_be_bytes([a[offset], a[offset + 1]]) as i64;
                                    let second =
                                        i16::from_be_bytes([a[offset + 2], a[offset + 3]]) as i64;
                                    let accumulator = u32::from_be_bytes(
                                        b[offset..offset + 4].try_into().unwrap(),
                                    ) as i32
                                        as i64;
                                    let exact = first + second + accumulator;
                                    saturated |= exact < i32::MIN as i64 || exact > i32::MAX as i64;
                                    *word = exact.clamp(i32::MIN as i64, i32::MAX as i64) as u32;
                                }
                            }
                            1672 => {
                                for (lane, pair) in [(1usize, 0usize), (3, 2)] {
                                    let first = u32::from_be_bytes(
                                        a[pair * 4..pair * 4 + 4].try_into().unwrap(),
                                    ) as i32 as i64;
                                    let second = u32::from_be_bytes(
                                        a[(pair + 1) * 4..(pair + 1) * 4 + 4].try_into().unwrap(),
                                    ) as i32
                                        as i64;
                                    let accumulator = u32::from_be_bytes(
                                        b[lane * 4..lane * 4 + 4].try_into().unwrap(),
                                    ) as i32
                                        as i64;
                                    let exact = first + second + accumulator;
                                    saturated |= exact < i32::MIN as i64 || exact > i32::MAX as i64;
                                    words[lane] =
                                        exact.clamp(i32::MIN as i64, i32::MAX as i64) as u32;
                                }
                            }
                            1928 => {
                                let mut sum = 0_i64;
                                for lane in 0..4 {
                                    sum += u32::from_be_bytes(
                                        a[lane * 4..lane * 4 + 4].try_into().unwrap(),
                                    ) as i32 as i64;
                                }
                                let accumulator =
                                    u32::from_be_bytes(b[12..16].try_into().unwrap()) as i32 as i64;
                                let exact = sum + accumulator;
                                saturated |= exact < i32::MIN as i64 || exact > i32::MAX as i64;
                                words[3] = exact.clamp(i32::MIN as i64, i32::MAX as i64) as u32;
                            }
                            _ => unreachable!(),
                        }
                        for lane in 0..4 {
                            result[lane * 4..lane * 4 + 4]
                                .copy_from_slice(&words[lane].to_be_bytes());
                        }
                        if saturated {
                            self.state.vscr |= 1 << 31;
                        }
                    }
                    _ => return Err(PpcError::UnsupportedInstruction { pc, opcode }),
                }
                self.state.vr[vd] = result;
                self.state.pc = next_pc;
            }
            // Xenon VMX128 operations using the architectural VX128/VX128_2 layouts.
            5 => {
                let registers = decode_vmx128_register_fields(instruction);
                let operation = (((instruction >> 6) & 0xF) << 2) | ((instruction >> 4) & 1);
                let a = self.state.vr[registers.va];
                let b = self.state.vr[registers.vb];
                let mut result = [0_u8; 16];

                // VX128_2: byte permute has an independent 3-bit control operand.
                if instruction & ((1 << 9) | (1 << 4)) == 0 {
                    let vd = registers.vd;
                    let va = registers.va;
                    let vb = registers.vb;
                    let vc = ((instruction >> 6) & 0x7) as usize;
                    let control = self.state.vr[vc];
                    let left = self.state.vr[va];
                    let right = self.state.vr[vb];
                    for lane in 0..16 {
                        // Match the architectural AltiVec byte-permute rule:
                        // a set high bit produces zero, otherwise low 5 bits index
                        // the concatenated VA||VB byte stream.
                        if control[lane] & 0x80 != 0 {
                            result[lane] = 0;
                        } else {
                            let selector = (control[lane] & 0x1F) as usize;
                            result[lane] = if selector < 16 {
                                left[selector]
                            } else {
                                right[selector - 16]
                            };
                        }
                    }
                    self.state.vr[vd] = result;
                    self.state.pc = next_pc;
                    return Ok(());
                }

                match operation {
                    0b000001 | 0b000101 | 0b001001 | 0b001101 | 0b010001 | 0b010101 => {
                        // Four IEEE-754 binary32 lanes. Fused multiply-add variants
                        // use the destination as the third source, as specified by VX128.
                        let destination = self.state.vr[registers.vd];
                        for lane in 0..4 {
                            let offset = lane * 4;
                            let av = flush_vscr_nj_denormal(
                                f32::from_bits(u32::from_be_bytes(
                                    a[offset..offset + 4].try_into().unwrap(),
                                )),
                                self.state.vscr,
                            );
                            let bv = flush_vscr_nj_denormal(
                                f32::from_bits(u32::from_be_bytes(
                                    b[offset..offset + 4].try_into().unwrap(),
                                )),
                                self.state.vscr,
                            );
                            let dv = flush_vscr_nj_denormal(
                                f32::from_bits(u32::from_be_bytes(
                                    destination[offset..offset + 4].try_into().unwrap(),
                                )),
                                self.state.vscr,
                            );
                            let value = match operation {
                                0b000001 => av + bv,
                                0b000101 => av - bv,
                                0b001001 => av * bv,
                                0b001101 | 0b010001 => av.mul_add(dv, bv),
                                0b010101 => (-av).mul_add(dv, bv),
                                _ => unreachable!(),
                            };
                            let value = flush_vscr_nj_denormal(value, self.state.vscr);
                            result[offset..offset + 4]
                                .copy_from_slice(&value.to_bits().to_be_bytes());
                        }
                    }
                    0b011001 | 0b011101 => {
                        let lane_count = if operation == 0b011001 { 3 } else { 4 };
                        let mut sum = 0.0_f32;
                        for lane in 0..lane_count {
                            let offset = lane * 4;
                            let av = flush_vscr_nj_denormal(
                                f32::from_bits(u32::from_be_bytes(
                                    a[offset..offset + 4].try_into().unwrap(),
                                )),
                                self.state.vscr,
                            );
                            let bv = flush_vscr_nj_denormal(
                                f32::from_bits(u32::from_be_bytes(
                                    b[offset..offset + 4].try_into().unwrap(),
                                )),
                                self.state.vscr,
                            );
                            sum = av.mul_add(bv, sum);
                        }
                        let sum = flush_vscr_nj_denormal(sum, self.state.vscr);
                        for lane in 0..4 {
                            let offset = lane * 4;
                            result[offset..offset + 4]
                                .copy_from_slice(&sum.to_bits().to_be_bytes());
                        }
                    }
                    0b100001 | 0b100101 | 0b101001 | 0b101101 | 0b110001 => {
                        for lane in 0..16 {
                            result[lane] = match operation {
                                0b100001 => a[lane] & b[lane],
                                0b100101 => a[lane] & !b[lane],
                                0b101001 => !(a[lane] | b[lane]),
                                0b101101 => a[lane] | b[lane],
                                0b110001 => a[lane] ^ b[lane],
                                _ => unreachable!(),
                            };
                        }
                    }
                    0b110101 => {
                        // vsel128 uses the old destination as the per-bit selector.
                        let mask = self.state.vr[registers.vd];
                        for (lane, output) in result.iter_mut().enumerate() {
                            *output = (a[lane] & !mask[lane]) | (b[lane] & mask[lane]);
                        }
                    }
                    0b111001 | 0b111101 => {
                        let shift = (b[15] & 0x78) >> 3;
                        for (lane, output) in result.iter_mut().enumerate() {
                            let source_lane = if operation == 0b111001 {
                                lane + shift as usize
                            } else {
                                lane.checked_sub(shift as usize).unwrap_or(usize::MAX)
                            };
                            *output = if source_lane < 16 { a[source_lane] } else { 0 };
                        }
                    }
                    // Saturating and modulo pack operations.
                    0b100000 | 0b100100 | 0b101000 | 0b101100 | 0b110000 | 0b110100 | 0b111000
                    | 0b111100 => {
                        let mut saturated = false;
                        let mut out = 0;
                        let signed_input =
                            matches!(operation, 0b100000 | 0b100100 | 0b101000 | 0b101100);
                        let word_input =
                            matches!(operation, 0b101000 | 0b101100 | 0b111000 | 0b111100);
                        for source in [a, b] {
                            if word_input {
                                for lane in 0..4 {
                                    let offset = lane * 4;
                                    let raw = u32::from_be_bytes(
                                        source[offset..offset + 4].try_into().unwrap(),
                                    );
                                    let value = if signed_input {
                                        raw as i32 as i64
                                    } else {
                                        raw as i64
                                    };
                                    let (packed, did_saturate) = match operation {
                                        0b101000 => (
                                            value.clamp(i16::MIN as i64, i16::MAX as i64) as i16
                                                as u16,
                                            value < i16::MIN as i64 || value > i16::MAX as i64,
                                        ),
                                        0b101100 => (
                                            value.clamp(0, u16::MAX as i64) as u16,
                                            value < 0 || value > u16::MAX as i64,
                                        ),
                                        0b111000 => (raw as u16, false),
                                        0b111100 => {
                                            (raw.min(u16::MAX as u32) as u16, raw > u16::MAX as u32)
                                        }
                                        _ => unreachable!(),
                                    };
                                    result[out..out + 2].copy_from_slice(&packed.to_be_bytes());
                                    out += 2;
                                    saturated |= did_saturate;
                                }
                            } else {
                                for lane in 0..8 {
                                    let offset = lane * 2;
                                    let raw = u16::from_be_bytes(
                                        source[offset..offset + 2].try_into().unwrap(),
                                    );
                                    let value = if signed_input {
                                        raw as i16 as i64
                                    } else {
                                        raw as i64
                                    };
                                    let (packed, did_saturate) = match operation {
                                        0b100000 => (
                                            value.clamp(i8::MIN as i64, i8::MAX as i64) as i8 as u8,
                                            value < i8::MIN as i64 || value > i8::MAX as i64,
                                        ),
                                        0b100100 => (
                                            value.clamp(0, u8::MAX as i64) as u8,
                                            value < 0 || value > u8::MAX as i64,
                                        ),
                                        0b110000 => (raw as u8, false),
                                        0b110100 => {
                                            (raw.min(u8::MAX as u16) as u8, raw > u8::MAX as u16)
                                        }
                                        _ => unreachable!(),
                                    };
                                    result[out] = packed;
                                    out += 1;
                                    saturated |= did_saturate;
                                }
                            }
                        }
                        if saturated {
                            // VSCR.SAT is architecturally sticky (bit 0 in PPC numbering).
                            self.state.vscr |= 1 << 31;
                        }
                    }
                    _ => return Err(PpcError::UnsupportedInstruction { pc, opcode }),
                }
                self.state.vr[registers.vd] = result;
                self.state.pc = next_pc;
            }
            // VMX128 extended shifts, comparisons, floating min/max, and permute-immediate.
            6 => {
                let selector_p = (((instruction >> 9) & 0x3) << 5) | ((instruction >> 4) & 0x3);
                if selector_p == 0b0100001 {
                    let vd =
                        (((instruction >> 21) & 0x1F) | (((instruction >> 2) & 0x3) << 5)) as usize;
                    let vb = (((instruction >> 11) & 0x1F) | ((instruction & 0x3) << 5)) as usize;
                    let permutation =
                        ((instruction >> 16) & 0x1F) | (((instruction >> 6) & 0x7) << 5);
                    let source = self.state.vr[vb];
                    let mut result = [0_u8; 16];
                    for output_word in 0..4 {
                        let selector_shift = 6 - (output_word * 2);
                        let source_word = ((permutation >> selector_shift) & 0x3) as usize;
                        let source_start = source_word * 4;
                        let output_start = output_word * 4;
                        result[output_start..output_start + 4]
                            .copy_from_slice(&source[source_start..source_start + 4]);
                    }
                    self.state.vr[vd] = result;
                    self.state.pc = next_pc;
                    return Ok(());
                }

                let registers = decode_vmx128_register_fields(instruction);
                let a = self.state.vr[registers.va];
                let b = self.state.vr[registers.vb];
                let shift_operation = (((instruction >> 6) & 0xF) << 2) | ((instruction >> 4) & 1);
                let compare_operation =
                    (((instruction >> 7) & 0x7) << 3) | ((instruction >> 4) & 1);
                let mut result = [0_u8; 16];

                // VX128_3 unary and conversion instructions. These encodings
                // use VD/VB plus a five-bit immediate in the VA field.
                let unary_operation = (instruction >> 4) & 0x7F;
                let immediate = (instruction >> 16) & 0x1F;

                // VX128_3 vupkd3d128 expands packed D3D formats into float lanes.
                if unary_operation == 0b1111111 {
                    let pack_type = immediate >> 2;
                    let unpacked = match pack_type {
                        0 => {
                            let channels = [b[13], b[14], b[15], b[12]];
                            channels.map(|channel| f32::from_bits(0x3F80_0000 | channel as u32))
                        }
                        1 => {
                            let x = i16::from_be_bytes([b[12], b[13]]) as i32;
                            let y = i16::from_be_bytes([b[14], b[15]]) as i32;
                            [
                                f32::from_bits(0x4040_0000_u32.wrapping_add(x as u32)),
                                f32::from_bits(0x4040_0000_u32.wrapping_add(y as u32)),
                                0.0,
                                1.0,
                            ]
                        }
                        2 => {
                            let packed = u32::from_be_bytes(b[12..16].try_into().unwrap());
                            let sign_extend = |value: u32| ((value << 22) as i32 >> 22) as u32;
                            [
                                f32::from_bits(
                                    0x4040_0000_u32.wrapping_add(sign_extend(packed & 0x3FF)),
                                ),
                                f32::from_bits(
                                    0x4040_0000_u32
                                        .wrapping_add(sign_extend((packed >> 10) & 0x3FF)),
                                ),
                                f32::from_bits(
                                    0x4040_0000_u32
                                        .wrapping_add(sign_extend((packed >> 20) & 0x3FF)),
                                ),
                                f32::from_bits(0x3F80_0000_u32.wrapping_add((packed >> 30) & 0x3)),
                            ]
                        }
                        3 => {
                            let x = u16::from_be_bytes([b[12], b[13]]);
                            let y = u16::from_be_bytes([b[14], b[15]]);
                            [f16_bits_to_f32(x), f16_bits_to_f32(y), 0.0, 1.0]
                        }
                        4 => {
                            let mut lanes = [0.0; 4];
                            for (lane, value) in lanes.iter_mut().enumerate() {
                                let offset = 8 + lane * 2;
                                let raw = i16::from_be_bytes([b[offset], b[offset + 1]]) as i32;
                                *value = f32::from_bits(0x4040_0000_u32.wrapping_add(raw as u32));
                            }
                            lanes
                        }
                        5 => {
                            let mut lanes = [0.0; 4];
                            for (lane, value) in lanes.iter_mut().enumerate() {
                                let offset = 8 + lane * 2;
                                let half = u16::from_be_bytes([b[offset], b[offset + 1]]);
                                *value = f16_bits_to_f32(half);
                            }
                            lanes
                        }
                        6 => {
                            let packed = u64::from_be_bytes(b[8..16].try_into().unwrap());
                            let sign_extend = |value: u32| ((value << 12) as i32 >> 12) as u32;
                            [
                                f32::from_bits(
                                    0x4040_0000_u32
                                        .wrapping_add(sign_extend((packed & 0xF_FFFF) as u32)),
                                ),
                                f32::from_bits(
                                    0x4040_0000_u32.wrapping_add(sign_extend(
                                        ((packed >> 20) & 0xF_FFFF) as u32,
                                    )),
                                ),
                                f32::from_bits(
                                    0x4040_0000_u32.wrapping_add(sign_extend(
                                        ((packed >> 40) & 0xF_FFFF) as u32,
                                    )),
                                ),
                                f32::from_bits(
                                    0x3F80_0000_u32.wrapping_add((packed >> 60) as u32 & 0xF),
                                ),
                            ]
                        }
                        _ => return Err(PpcError::UnsupportedInstruction { pc, opcode }),
                    };
                    for (lane, value) in unpacked.into_iter().enumerate() {
                        result[lane * 4..lane * 4 + 4]
                            .copy_from_slice(&value.to_bits().to_be_bytes());
                    }
                    self.state.vr[registers.vd] = result;
                    self.state.pc = next_pc;
                    return Ok(());
                }

                let unary_handled = match unary_operation {
                    0b0100011 | 0b0100111 | 0b0101011 | 0b0101111 | 0b0110011 | 0b0110111
                    | 0b0111011 | 0b0111111 | 0b1100011 | 0b1100111 | 0b1101011 | 0b1101111
                    | 0b1110011 | 0b1110111 => {
                        for lane in 0..4 {
                            let offset = lane * 4;
                            let raw = u32::from_be_bytes(b[offset..offset + 4].try_into().unwrap());
                            let float =
                                flush_vscr_nj_denormal(f32::from_bits(raw), self.state.vscr);
                            let value = match unary_operation {
                                0b0100011 => {
                                    let scaled = float * 2.0_f32.powi(immediate as i32);
                                    let clamped = scaled.clamp(i32::MIN as f32, i32::MAX as f32);
                                    let integer = if scaled.is_nan() { 0 } else { clamped as i32 };
                                    let saturated = !scaled.is_finite()
                                        || scaled < i32::MIN as f32
                                        || scaled >= 2_147_483_648.0;
                                    if saturated {
                                        self.state.vscr |= 1 << 31;
                                    }
                                    integer as u32
                                }
                                0b0100111 => {
                                    let scaled = float * 2.0_f32.powi(immediate as i32);
                                    let clamped = scaled.clamp(0.0, u32::MAX as f32);
                                    let integer = if scaled.is_nan() || scaled < 0.0 {
                                        0
                                    } else {
                                        clamped as u32
                                    };
                                    if !scaled.is_finite()
                                        || scaled < 0.0
                                        || scaled >= 4_294_967_296.0
                                    {
                                        self.state.vscr |= 1 << 31;
                                    }
                                    integer
                                }
                                0b0101011 => (((raw as i32) as f32)
                                    / 2.0_f32.powi(immediate as i32))
                                .to_bits(),
                                0b0101111 => {
                                    ((raw as f32) / 2.0_f32.powi(immediate as i32)).to_bits()
                                }
                                0b0110011 => float.floor().to_bits(),
                                0b0110111 => float.round_ties_even().to_bits(),
                                0b0111011 => float.ceil().to_bits(),
                                0b0111111 => float.trunc().to_bits(),
                                0b1100011 => (1.0_f32 / float).to_bits(),
                                0b1100111 => (1.0_f32 / float.sqrt()).to_bits(),
                                0b1101011 => 2.0_f32.powf(float).to_bits(),
                                0b1101111 => float.log2().to_bits(),
                                0b1110011 => {
                                    let selected = ((immediate & 3) as usize) * 4;
                                    u32::from_be_bytes(
                                        b[selected..selected + 4].try_into().unwrap(),
                                    )
                                }
                                0b1110111 => {
                                    let signed = if immediate & 0x10 != 0 {
                                        (immediate | 0xFFFF_FFE0) as i32
                                    } else {
                                        immediate as i32
                                    };
                                    signed as u32
                                }
                                _ => unreachable!(),
                            };
                            result[offset..offset + 4].copy_from_slice(&value.to_be_bytes());
                        }
                        true
                    }
                    _ => false,
                };
                if unary_handled {
                    self.state.vr[registers.vd] = result;
                    self.state.pc = next_pc;
                    return Ok(());
                }

                // VX128_4 immediate word rotate/insert.
                let special_selector =
                    (((instruction >> 8) & 0x7) << 4) | ((instruction >> 4) & 0x3);
                // VX128_4 vpkd3d128 packs the D3D vertex formats.
                if special_selector == 0b1100001 {
                    let immediate = (instruction >> 16) & 0x1F;
                    let pack_type = immediate >> 2;
                    let pack_mode = immediate & 3;
                    let source = self.state.vr[registers.vb];
                    let old = self.state.vr[registers.vd];
                    let floats = std::array::from_fn::<_, 4, _>(|lane| {
                        let offset = lane * 4;
                        f32::from_bits(u32::from_be_bytes(
                            source[offset..offset + 4].try_into().unwrap(),
                        ))
                    });
                    let clamp_bits = |value: f32, min: u32, max: u32| {
                        value
                            .max(f32::from_bits(min))
                            .min(f32::from_bits(max))
                            .to_bits()
                    };
                    let mut packed = [0_u8; 16];
                    let packed_len = match pack_type {
                        0 => {
                            let channels = [floats[3], floats[0], floats[1], floats[2]];
                            for (index, value) in channels.into_iter().enumerate() {
                                packed[index] =
                                    (clamp_bits(value, 0x4040_0000, 0x4040_00FF) & 0xFF) as u8;
                            }
                            4
                        }
                        1 => {
                            for lane in 0..2 {
                                let raw = clamp_bits(floats[lane], 0x403F_8001, 0x4040_7FFF) as u16;
                                packed[lane * 2..lane * 2 + 2].copy_from_slice(&raw.to_be_bytes());
                            }
                            4
                        }
                        2 => {
                            let x = clamp_bits(floats[0], 0x403F_FE01, 0x4040_01FF) & 0x3FF;
                            let y = clamp_bits(floats[1], 0x403F_FE01, 0x4040_01FF) & 0x3FF;
                            let z = clamp_bits(floats[2], 0x403F_FE01, 0x4040_01FF) & 0x3FF;
                            let w = clamp_bits(floats[3], 0x4040_0000, 0x4040_0003) & 0x3;
                            let value = x | (y << 10) | (z << 20) | (w << 30);
                            packed[..4].copy_from_slice(&value.to_be_bytes());
                            4
                        }
                        3 => {
                            for lane in 0..2 {
                                packed[lane * 2..lane * 2 + 2].copy_from_slice(
                                    &f32_to_f16_bits_toward_zero(floats[lane]).to_be_bytes(),
                                );
                            }
                            4
                        }
                        4 => {
                            for lane in 0..4 {
                                let raw = clamp_bits(floats[lane], 0x403F_8001, 0x4040_7FFF) as u16;
                                packed[lane * 2..lane * 2 + 2].copy_from_slice(&raw.to_be_bytes());
                            }
                            8
                        }
                        5 => {
                            for lane in 0..4 {
                                packed[lane * 2..lane * 2 + 2].copy_from_slice(
                                    &f32_to_f16_bits_toward_zero(floats[lane]).to_be_bytes(),
                                );
                            }
                            8
                        }
                        6 => {
                            let x =
                                (clamp_bits(floats[0], 0x4038_0001, 0x4047_FFFF) & 0xF_FFFF) as u64;
                            let y =
                                (clamp_bits(floats[1], 0x4038_0001, 0x4047_FFFF) & 0xF_FFFF) as u64;
                            let z =
                                (clamp_bits(floats[2], 0x4038_0001, 0x4047_FFFF) & 0xF_FFFF) as u64;
                            let w = (clamp_bits(floats[3], 0x4040_0000, 0x4040_000F) & 0xF) as u64;
                            let value = x | (y << 20) | (z << 40) | (w << 60);
                            packed[..8].copy_from_slice(&value.to_be_bytes());
                            8
                        }
                        _ => return Err(PpcError::UnsupportedInstruction { pc, opcode }),
                    };
                    // HIR Pack places its low 32/64-bit result in the
                    // rightmost vector word(s), matching Xenia's word permute.
                    let packed_low = packed[..packed_len].to_vec();
                    packed = [0; 16];
                    packed[16 - packed_len..].copy_from_slice(&packed_low);
                    let mut output = old;
                    let shift = ((instruction >> 6) & 3) as usize;
                    let lanes: [(bool, usize); 4] = match pack_mode {
                        0 => [(false, 0), (false, 1), (false, 2), (false, 3)],
                        1 => match shift {
                            0 => [(false, 0), (false, 1), (false, 2), (true, 3)],
                            1 => [(false, 0), (false, 1), (true, 3), (false, 3)],
                            2 => [(false, 0), (true, 3), (false, 2), (false, 3)],
                            3 => [(true, 3), (false, 1), (false, 2), (false, 3)],
                            _ => unreachable!(),
                        },
                        2 => match shift {
                            0 => [(false, 0), (false, 1), (true, 2), (true, 3)],
                            1 => [(false, 0), (true, 2), (true, 3), (false, 3)],
                            2 => [(true, 2), (true, 3), (false, 2), (false, 3)],
                            3 => [(true, 3), (false, 1), (false, 2), (false, 3)],
                            _ => unreachable!(),
                        },
                        3 => match shift {
                            0 => [(false, 0), (false, 1), (true, 2), (true, 3)],
                            1 => [(false, 0), (true, 2), (true, 3), (false, 3)],
                            2 => [(true, 2), (true, 3), (false, 2), (false, 3)],
                            3 => [(false, 0), (false, 1), (false, 2), (true, 2)],
                            _ => unreachable!(),
                        },
                        _ => unreachable!(),
                    };
                    for (destination_lane, (from_packed, source_lane)) in
                        lanes.into_iter().enumerate()
                    {
                        if from_packed {
                            let source_offset = source_lane * 4;
                            let destination_offset = destination_lane * 4;
                            output[destination_offset..destination_offset + 4]
                                .copy_from_slice(&packed[source_offset..source_offset + 4]);
                        }
                    }
                    self.state.vr[registers.vd] = output;
                    self.state.pc = next_pc;
                    return Ok(());
                }

                if special_selector == 0b1110001 {
                    let rotate = ((instruction >> 6) & 0x3) as usize;
                    let mask = (instruction >> 16) & 0x1F;
                    let source = self.state.vr[registers.vb];
                    let old = self.state.vr[registers.vd];
                    for lane in 0..4 {
                        let use_source = mask & (1 << (3 - lane)) != 0;
                        let start = lane * 4;
                        if use_source {
                            let source_start = ((lane + rotate) & 3) * 4;
                            result[start..start + 4]
                                .copy_from_slice(&source[source_start..source_start + 4]);
                        } else {
                            result[start..start + 4].copy_from_slice(&old[start..start + 4]);
                        }
                    }
                    self.state.vr[registers.vd] = result;
                    self.state.pc = next_pc;
                    return Ok(());
                }

                match shift_operation {
                    0b000101 | 0b001101 | 0b010101 | 0b011101 => {
                        for lane in 0..4 {
                            let offset = lane * 4;
                            let value =
                                u32::from_be_bytes(a[offset..offset + 4].try_into().unwrap());
                            let amount =
                                u32::from_be_bytes(b[offset..offset + 4].try_into().unwrap())
                                    & 0x1F;
                            let shifted = match shift_operation {
                                0b000101 => value.rotate_left(amount),
                                0b001101 => value.wrapping_shl(amount),
                                0b010101 => ((value as i32) >> amount) as u32,
                                0b011101 => value.wrapping_shr(amount),
                                _ => unreachable!(),
                            };
                            result[offset..offset + 4].copy_from_slice(&shifted.to_be_bytes());
                        }
                    }
                    0b101000 | 0b101100 => {
                        for lane in 0..4 {
                            let offset = lane * 4;
                            let av = flush_vscr_nj_denormal(
                                f32::from_bits(u32::from_be_bytes(
                                    a[offset..offset + 4].try_into().unwrap(),
                                )),
                                self.state.vscr,
                            );
                            let bv = flush_vscr_nj_denormal(
                                f32::from_bits(u32::from_be_bytes(
                                    b[offset..offset + 4].try_into().unwrap(),
                                )),
                                self.state.vscr,
                            );
                            // Use the same Xenon AltiVec min/max semantics as
                            // the classic VMX instructions: NaNs are quieted
                            // with operand precedence and signed zero is
                            // selected by the architectural bitwise rule.
                            let value = altivec_fp_minmax(av, bv, shift_operation == 0b101000);
                            let value = flush_vscr_nj_denormal(value, self.state.vscr);
                            result[offset..offset + 4]
                                .copy_from_slice(&value.to_bits().to_be_bytes());
                        }
                    }
                    0b110000 | 0b110100 => {
                        for lane in 0..2 {
                            let source_lane = if shift_operation == 0b110000 {
                                lane
                            } else {
                                lane + 2
                            };
                            let output_a = lane * 2;
                            let output_b = output_a + 1;
                            result[output_a * 4..output_a * 4 + 4]
                                .copy_from_slice(&a[source_lane * 4..source_lane * 4 + 4]);
                            result[output_b * 4..output_b * 4 + 4]
                                .copy_from_slice(&b[source_lane * 4..source_lane * 4 + 4]);
                        }
                    }
                    0b111000 | 0b111100 => {
                        if registers.va == 0x60 {
                            for lane in 0..4 {
                                let source_lane = if shift_operation == 0b111000 {
                                    lane
                                } else {
                                    lane + 4
                                };
                                let offset = source_lane * 2;
                                let half = i16::from_be_bytes([b[offset], b[offset + 1]]);
                                result[lane * 4..lane * 4 + 4]
                                    .copy_from_slice(&(half as i32).to_be_bytes());
                            }
                        } else {
                            for lane in 0..8 {
                                let source_lane = if shift_operation == 0b111000 {
                                    lane
                                } else {
                                    lane + 8
                                };
                                let byte = b[source_lane];
                                let value = (byte as i8 as i16).to_be_bytes();
                                result[lane * 2..lane * 2 + 2].copy_from_slice(&value);
                            }
                        }
                    }
                    _ => match compare_operation {
                        0b000000 | 0b001000 | 0b010000 | 0b011000 | 0b100000 => {
                            let mut all_true = true;
                            let mut all_false = true;
                            for lane in 0..4 {
                                let offset = lane * 4;
                                let av =
                                    u32::from_be_bytes(a[offset..offset + 4].try_into().unwrap());
                                let bv =
                                    u32::from_be_bytes(b[offset..offset + 4].try_into().unwrap());
                                let af =
                                    flush_vscr_nj_denormal(f32::from_bits(av), self.state.vscr);
                                let bf =
                                    flush_vscr_nj_denormal(f32::from_bits(bv), self.state.vscr);
                                let (mask, condition) = if compare_operation == 0b011000 {
                                    let unordered = af.is_nan() || bf.is_nan();
                                    let above_upper = af > bf || unordered;
                                    let below_lower = af < -bf || unordered;
                                    let mask = (if above_upper { 0x8000_0000 } else { 0 })
                                        | (if below_lower { 0x4000_0000 } else { 0 });
                                    (mask, mask != 0)
                                } else {
                                    let condition = match compare_operation {
                                        0b000000 => af == bf,
                                        0b001000 => af >= bf,
                                        0b010000 => af > bf,
                                        0b100000 => av == bv,
                                        _ => unreachable!(),
                                    };
                                    (if condition { u32::MAX } else { 0 }, condition)
                                };
                                result[offset..offset + 4].copy_from_slice(&mask.to_be_bytes());
                                all_true &= condition;
                                all_false &= !condition;
                            }
                            if instruction & (1 << 6) != 0 {
                                self.state.cr[6] = if all_true {
                                    0b1000
                                } else if all_false {
                                    0b0010
                                } else {
                                    0b0100
                                };
                            }
                        }
                        _ => return Err(PpcError::UnsupportedInstruction { pc, opcode }),
                    },
                }
                self.state.vr[registers.vd] = result;
                self.state.pc = next_pc;
            }
            // Floating-point displacement loads/stores.
            48..=51 => {
                let update = matches!(opcode, 49 | 51);
                if update && (ra == 0 || ra == rt_rs) {
                    let exception = self
                        .raise_program_exception(pc, PpcProgramExceptionCause::IllegalInstruction);
                    return Err(PpcError::PendingException(exception));
                }
                let address = (if ra == 0 {
                    0
                } else {
                    self.state.gpr[ra] as u32
                })
                .wrapping_add(immediate as u32);
                if matches!(opcode, 48 | 49) {
                    self.check_fp_single_load_alignment(pc, address)?;
                }
                let value = match opcode {
                    48 | 49 => Self::extend_single_preserving_nan(f32::from_bits(
                        memory
                            .read_u32_be(GuestAddress(address))
                            .map_err(Into::into)?,
                    )),
                    50 | 51 => f64::from_bits(
                        memory
                            .read_u64_be(GuestAddress(address))
                            .map_err(Into::into)?,
                    ),
                    _ => unreachable!(),
                };
                self.state.fpr[rt_rs] = value;
                if update {
                    self.state.gpr[ra] = address as u64;
                }
                self.state.pc = next_pc;
            }
            52..=55 => {
                let update = matches!(opcode, 53 | 55);
                if update && ra == 0 {
                    let exception = self
                        .raise_program_exception(pc, PpcProgramExceptionCause::IllegalInstruction);
                    return Err(PpcError::PendingException(exception));
                }
                let address = (if ra == 0 {
                    0
                } else {
                    self.state.gpr[ra] as u32
                })
                .wrapping_add(immediate as u32);
                let bits = self.state.fpr[rt_rs].to_bits();
                self.check_fp_store_alignment(
                    pc,
                    address,
                    if matches!(opcode, 52 | 53) { 4 } else { 8 },
                )?;
                if matches!(opcode, 52 | 53) {
                    memory
                        .write_u32_be(
                            GuestAddress(address),
                            self.narrow_single_for_store(self.state.fpr[rt_rs])
                                .to_bits(),
                        )
                        .map_err(Into::into)?;
                } else {
                    memory
                        .write_u64_be(GuestAddress(address), bits)
                        .map_err(Into::into)?;
                }
                if update {
                    self.state.gpr[ra] = address as u64;
                }
                self.state.pc = next_pc;
            }
            // lmw/stmw transfer the selected GPR range in ascending register order.
            // Stage lmw values before committing them so a failed memory read cannot
            // leave only part of the architectural register range modified.
            46 => {
                let base = if ra == 0 {
                    0
                } else {
                    self.state.gpr[ra] as u32
                };
                let address = base.wrapping_add(immediate as u32);
                self.check_data_alignment(pc, address, 4, PpcMemoryAccess::Read)?;
                let mut loaded = [0_u64; 32];
                for (register, value) in loaded.iter_mut().enumerate().skip(rt_rs) {
                    let offset = ((register - rt_rs) as u32).wrapping_mul(4);
                    *value = memory
                        .read_u32_be(GuestAddress(address.wrapping_add(offset)))
                        .map_err(Into::into)? as u64;
                }
                self.state.gpr[rt_rs..32].copy_from_slice(&loaded[rt_rs..32]);
                self.state.pc = next_pc;
            }
            47 => {
                let base = if ra == 0 {
                    0
                } else {
                    self.state.gpr[ra] as u32
                };
                let address = base.wrapping_add(immediate as u32);
                self.check_data_alignment(pc, address, 4, PpcMemoryAccess::Write)?;
                for (register, value) in self.state.gpr.iter().enumerate().skip(rt_rs) {
                    let offset = ((register - rt_rs) as u32).wrapping_mul(4);
                    memory
                        .write_u32_be(GuestAddress(address.wrapping_add(offset)), *value as u32)
                        .map_err(Into::into)?;
                }
                self.state.pc = next_pc;
            }
            // Scalar PowerPC floating-point arithmetic and FPSCR control.
            59 | 63 => {
                let frt = rt_rs;
                let fra = ra;
                let frb = ((instruction >> 11) & 0x1F) as usize;
                let frc = ((instruction >> 6) & 0x1F) as usize;
                let xo10 = (instruction >> 1) & 0x3FF;
                let xo5 = xo10 & 0x1F;
                let single = opcode == 59;

                // All FPSCR access instructions serialize prior floating-point
                // operations. Deliver a delayed exception before the current
                // instruction can read, clear, or replace the FPSCR state.
                if opcode == 63 && matches!(xo10, 64 | 38 | 70 | 134 | 711 | 583) {
                    if let Some(exception) = self.pending_imprecise_fp_exception() {
                        return Err(PpcError::PendingException(exception));
                    }
                }
                if (single && !matches!(xo5, 18 | 20 | 21 | 22 | 24 | 25 | 28..=31))
                    || (!single && xo10 == 24)
                {
                    return Err(PpcError::UnsupportedInstruction { pc, opcode });
                }
                let record = instruction & 1 != 0;
                let source_a = self.state.fpr[fra];
                let source_b = self.state.fpr[frb];
                let source_c = self.state.fpr[frc];
                let mut a = source_a;
                let mut b = source_b;
                let mut c = source_c;
                if single && xo10 != 24 {
                    // Single-precision arithmetic consumes binary32 source
                    // operands. FRES is the exception: its source is binary64.
                    a = (a as f32) as f64;
                    b = (b as f32) as f64;
                    c = (c as f32) as f64;
                }

                // FPSCR field moves and bit operations use PowerPC's MSB-first
                // bit numbering. They do not execute an arithmetic operation.
                match xo10 {
                    64 => {
                        // mcrfs CRFD,CRFS
                        let crfd = ((instruction >> 23) & 0x7) as usize;
                        let crfs = ((instruction >> 18) & 0x7) as usize;
                        let shift = 28 - crfs * 4;
                        let field = ((self.state.fpscr >> shift) & 0xF) as u8;
                        self.state.cr[crfd] = field;
                        let clear_mask = match crfs {
                            0 => (1 << 31) | (1 << 28), // FX and OX; FEX/VX are summaries.
                            1 => 0x0F00_0000,           // UX, ZX, XX, VXSNAN.
                            2 => 0x00F0_0000,           // VXISI, VXIDI, VXZDZ, VXIMZ.
                            3 => (1 << 19) | (1 << 18) | (1 << 17), // VXVC, FR, FI.
                            5 => 0x0000_0700,           // VXSOFT, VXSQRT, VXCVI.
                            _ => 0,                     // Non-exception status/control fields.
                        };
                        self.state.fpscr &= !clear_mask;
                        self.refresh_fpscr_fex();
                        self.state.pc = next_pc;
                        return Ok(());
                    }
                    38 | 70 => {
                        // mtfsb1 / mtfsb0
                        let previous_fpscr = self.state.fpscr;
                        let bit = (instruction >> 21) & 0x1F;
                        // FEX and VX are derived summaries and cannot be
                        // explicitly changed by mtfsb0/mtfsb1.
                        if bit != 1 && bit != 2 {
                            let mask = 1_u32 << (31 - bit);
                            if xo10 == 38 {
                                self.state.fpscr |= mask;
                                self.set_fx_for_new_exception_bits(previous_fpscr);
                            } else {
                                self.state.fpscr &= !mask;
                            }
                        }
                        self.refresh_fpscr_fex();
                        self.queue_fpscr_write_exception(pc, previous_fpscr);
                        if record {
                            self.copy_fpscr_to_cr1();
                        }
                        self.state.pc = next_pc;
                        return Ok(());
                    }
                    134 => {
                        // mtfsfi BF,IMM
                        let field = ((instruction >> 23) & 0x7) as usize;
                        let immediate = ((instruction >> 12) & 0xF) as u8;
                        self.write_fpscr_field(field, immediate);
                        if record {
                            self.copy_fpscr_to_cr1();
                        }
                        self.state.pc = next_pc;
                        return Ok(());
                    }
                    711 => {
                        // mtfsf FM,FRB (and the Xenia-supported L form)
                        let previous_fpscr = self.state.fpscr;
                        let field_mask = ((instruction >> 17) & 0xFF) as u8;
                        let value = self.state.fpr[frb].to_bits() as u32;
                        if instruction & (1 << 16) != 0 {
                            let summary_mask = (1 << 30) | (1 << 29);
                            self.state.fpscr =
                                (value & !summary_mask) | (self.state.fpscr & summary_mask);
                        } else {
                            let mut mask = 0_u32;
                            for field in 0..8 {
                                if field_mask & (1 << (7 - field)) != 0 {
                                    mask |= 0xF << (28 - field * 4);
                                }
                            }
                            mask &= !((1 << 30) | (1 << 29));
                            self.state.fpscr = (self.state.fpscr & !mask) | (value & mask);
                        }
                        // mtfsf can explicitly write FX, so setting a sticky
                        // cause in the same transfer must not implicitly set it.
                        self.refresh_fpscr_fex();
                        self.queue_fpscr_write_exception(pc, previous_fpscr);
                        if record {
                            self.copy_fpscr_to_cr1();
                        }
                        self.state.pc = next_pc;
                        return Ok(());
                    }
                    _ => {}
                }

                if xo10 == 583 {
                    // mffs
                    // Xenia's Xenon execution model zero-extends the
                    // 32-bit FPSCR payload into the 64-bit FPR container.
                    self.state.fpr[frt] = f64::from_bits(self.state.fpscr as u64);
                    if record {
                        self.copy_fpscr_to_cr1();
                    }
                    self.state.pc = next_pc;
                    return Ok(());
                }

                if xo10 == 0 || xo10 == 32 {
                    // fcmpu / fcmpo
                    let field = ((instruction >> 23) & 0x7) as usize;
                    let unordered = a.is_nan() || b.is_nan();
                    let (cr_condition, fprf_condition) = if unordered {
                        (0b0001, 0b1_0001)
                    } else if a < b {
                        (0b1000, 0b0_1000)
                    } else if a > b {
                        (0b0100, 0b0_0100)
                    } else {
                        (0b0010, 0b0_0010)
                    };
                    self.state.cr[field] = cr_condition;
                    let signaling_nan = [a, b].iter().any(|value| {
                        let bits = value.to_bits();
                        (bits & 0x7FF0_0000_0000_0000) == 0x7FF0_0000_0000_0000
                            && (bits & 0x000F_FFFF_FFFF_FFFF) != 0
                            && (bits & 0x0008_0000_0000_0000) == 0
                    });
                    let invalid = unordered && (xo10 == 32 || signaling_nan);
                    // Compare instructions update FPCC only; the FPRF
                    // class bit C is preserved for all comparison results.
                    self.set_fprf_condition(fprf_condition);
                    let mut invalid_cause = 0;
                    if signaling_nan {
                        invalid_cause |= 1 << 24; // VXSNAN
                    }
                    if unordered
                        && xo10 == 32
                        && (!signaling_nan || self.state.fpscr & (1 << 7) == 0)
                    {
                        invalid_cause |= 1 << 19; // VXVC
                    }
                    self.update_fpscr_exceptions(
                        FpExceptionFlags {
                            invalid,
                            invalid_cause,
                            ..FpExceptionFlags::default()
                        },
                        false,
                    );
                    self.state.pc = next_pc;
                    return Ok(());
                }

                let source_signaling_nan = match xo10 {
                    846 => false, // fcfid interprets the source register as an integer bit pattern.
                    12 | 14 | 15 | 814 | 815 => Self::is_signaling_nan(source_b),
                    _ => match xo5 {
                        18 => Self::is_signaling_nan(source_a) || Self::is_signaling_nan(source_b),
                        22 | 26 | 24 => Self::is_signaling_nan(source_b),
                        25 => Self::is_signaling_nan(source_a) || Self::is_signaling_nan(source_c),
                        29..=31 => {
                            Self::is_signaling_nan(source_a)
                                || Self::is_signaling_nan(source_b)
                                || Self::is_signaling_nan(source_c)
                        }
                        _ => Self::is_signaling_nan(source_a) || Self::is_signaling_nan(source_b),
                    },
                };

                let mut arithmetic = false;
                let mut update_status = false;
                let mut conversion_invalid = false;
                let mut conversion_inexact = false;
                let mut conversion_fraction_rounded = false;
                let mut frsp_overflow = false;
                let mut frsp_underflow = false;
                let mut frsp_inexact = false;
                let mut frsp_fraction_rounded = false;
                let mut value = match xo10 {
                    264 => b.abs(),  // fabs
                    72 => b,         // fmr
                    136 => -b.abs(), // fnabs
                    40 => -b,        // fneg
                    12 => {
                        update_status = true;
                        frsp_overflow = b.is_finite() && b.abs() > f32::MAX as f64;
                        let tiny = b != 0.0 && b.abs() < f32::MIN_POSITIVE as f64;
                        let overflow_enabled = frsp_overflow && self.state.fpscr & (1 << 6) != 0;
                        let underflow_enabled = tiny && self.state.fpscr & (1 << 5) != 0;
                        let adjusted_value = if overflow_enabled {
                            Self::scale_by_power_of_two(b, -192)
                        } else if underflow_enabled {
                            Self::scale_by_power_of_two(b, 192)
                        } else {
                            b
                        };
                        let adjusted = overflow_enabled || underflow_enabled;
                        let mut rounded = if adjusted {
                            self.round_to_single_significand(adjusted_value)
                        } else {
                            self.round_to_single(b)
                        };
                        let ni_flush = !underflow_enabled
                            && self.state.fpscr & (1 << 2) != 0
                            && rounded != 0.0
                            && rounded.abs() < f32::MIN_POSITIVE as f64;
                        if ni_flush {
                            rounded = if rounded.is_sign_negative() {
                                -0.0
                            } else {
                                0.0
                            };
                        }
                        frsp_inexact = ni_flush
                            || if adjusted {
                                rounded != adjusted_value
                            } else {
                                (b.is_finite() && rounded.is_finite() && rounded != b)
                                    || (frsp_overflow && !overflow_enabled)
                            };
                        frsp_underflow = tiny && (underflow_enabled || frsp_inexact);
                        frsp_fraction_rounded = !frsp_overflow
                            && if adjusted {
                                rounded.abs() > adjusted_value.abs()
                            } else {
                                frsp_inexact && b.is_finite() && rounded.abs() > b.abs()
                            };
                        rounded
                    } // frsp
                    14 | 15 | 814 | 815 => {
                        // fctiw/z and fctid/z
                        let rounded = if xo10 == 15 || xo10 == 815 {
                            b.trunc()
                        } else {
                            self.round_fp_to_integer(b)
                        };
                        let (min, max_exclusive) = if xo10 == 14 || xo10 == 15 {
                            (i32::MIN as f64, (i32::MAX as f64) + 1.0)
                        } else {
                            (i64::MIN as f64, 9_223_372_036_854_775_808.0)
                        };
                        update_status = true;
                        if !rounded.is_finite() || rounded < min || rounded >= max_exclusive {
                            conversion_invalid = true;
                            self.state.fpscr |= 1 << 8; // VXCVI
                            let negative_or_nan = rounded.is_nan() || rounded < min;
                            if xo10 == 14 || xo10 == 15 {
                                let integer = if negative_or_nan { i32::MIN } else { i32::MAX };
                                f64::from_bits(
                                    (self.state.fpr[frt].to_bits() & 0xFFFF_FFFF_0000_0000)
                                        | (integer as u32 as u64),
                                )
                            } else {
                                let integer = if negative_or_nan { i64::MIN } else { i64::MAX };
                                f64::from_bits(integer as u64)
                            }
                        } else {
                            conversion_inexact = rounded != b;
                            conversion_fraction_rounded =
                                conversion_inexact && rounded.abs() > b.abs();
                            if xo10 == 14 || xo10 == 15 {
                                f64::from_bits(
                                    (self.state.fpr[frt].to_bits() & 0xFFFF_FFFF_0000_0000)
                                        | (rounded as i32 as u32 as u64),
                                )
                            } else {
                                f64::from_bits((rounded as i64) as u64)
                            }
                        }
                    }
                    846 => {
                        update_status = true;
                        let converted = self.round_i64_to_f64(b.to_bits() as i64);
                        conversion_inexact = converted.1;
                        conversion_fraction_rounded = converted.2;
                        converted.0
                    } // fcfid
                    _ => {
                        arithmetic = true;
                        update_status = xo5 != 23;
                        match xo5 {
                            21 => a + b, // fadd
                            20 => a - b, // fsub
                            18 => a / b, // fdiv
                            25 => a * c, // fmul
                            23 => {
                                if a >= 0.0 {
                                    c
                                } else {
                                    b
                                }
                            } // fsel
                            22 => b.sqrt(), // fsqrt
                            24 => 1.0 / b, // fres: binary64 source, binary32 estimate result
                            26 => 1.0 / b.sqrt(), // frsqrte
                            29 => a.mul_add(c, b), // fmadd
                            28 => a.mul_add(c, -b), // fmsub
                            31 => -a.mul_add(c, b), // fnmadd
                            30 => -a.mul_add(c, -b), // fnmsub
                            _ => return Err(PpcError::UnsupportedInstruction { pc, opcode }),
                        }
                    }
                };

                let mut double_inexact = false;
                let mut double_fraction_rounded = false;
                let mut double_overflow = false;
                let mut double_underflow = false;
                if arithmetic && !single && update_status && !matches!(xo5, 23 | 24 | 26) {
                    let rounded = self.round_binary64_result(xo5, a, b, c, value);
                    value = rounded.0;
                    double_inexact = rounded.1;
                    double_fraction_rounded = rounded.2;
                    double_overflow = rounded.3;
                    if double_overflow && self.state.fpscr & (1 << 6) != 0 {
                        let adjusted = self.round_double_overflow_enabled(xo5, a, b, c);
                        value = adjusted.0;
                        double_inexact = adjusted.1;
                        double_fraction_rounded = adjusted.2;
                    }
                    let double_tiny = value.is_subnormal()
                        || (value == 0.0 && double_inexact)
                        || (value.abs() == f64::MIN_POSITIVE && double_fraction_rounded);
                    let underflow_enabled = self.state.fpscr & (1 << 5) != 0;
                    if !underflow_enabled
                        && self.state.fpscr & (1 << 2) != 0
                        && value.is_subnormal()
                    {
                        value = if value.is_sign_negative() { -0.0 } else { 0.0 };
                        double_inexact = true;
                        double_fraction_rounded = false;
                    }
                    double_underflow = double_tiny && (underflow_enabled || double_inexact);
                    if double_underflow && underflow_enabled {
                        let adjusted = self.round_double_underflow_enabled(xo5, a, b, c, value);
                        value = adjusted.0;
                        if matches!(xo5, 18 | 25) || (matches!(xo5, 28..=31) && b == 0.0) {
                            double_inexact = adjusted.1;
                            double_fraction_rounded = adjusted.2;
                        }
                    }
                }

                if xo5 == 23 && !update_status {
                    // fsel updates FPRF regardless of the record bit.
                    self.set_fprf_for_value(value);
                } else if !arithmetic && !update_status && record {
                    // Unary move/sign instructions update FPRF only in their
                    // record form; they never raise arithmetic exceptions.
                    self.set_fprf_for_value(value);
                }

                let operand_storage = match xo5 {
                    18 | 20 | 21 => [a, b, 0.0],
                    25 => [a, c, 0.0],
                    22 | 24 | 26 => [b, 0.0, 0.0],
                    28..=31 => [a, b, c],
                    _ => [a, b, c],
                };
                let operand_count = match xo5 {
                    22 | 24 | 26 => 1,
                    28..=31 => 3,
                    _ => 2,
                };
                let operands = &operand_storage[..operand_count];

                if arithmetic && single {
                    // Single-precision arithmetic rounds the stored result,
                    // not the source operands, to IEEE-754 binary32.
                    let divide_by_zero = match xo5 {
                        18 => {
                            operands.len() >= 2
                                && operands[1] == 0.0
                                && operands[0] != 0.0
                                && operands[0].is_finite()
                        }
                        24 | 26 => operands.first().is_some_and(|operand| *operand == 0.0),
                        _ => false,
                    };
                    let overflow = !divide_by_zero
                        && operands.iter().all(|operand| operand.is_finite())
                        && (value.is_infinite()
                            || (value.is_finite() && value.abs() > f32::MAX as f64));
                    let tiny = value != 0.0 && value.abs() < f32::MIN_POSITIVE as f64;
                    let overflow_enabled = overflow && self.state.fpscr & (1 << 6) != 0;
                    let underflow_enabled = tiny && self.state.fpscr & (1 << 5) != 0;
                    let adjusted_value = if overflow_enabled {
                        if xo5 == 24 && value.is_infinite() && b.is_finite() && b != 0.0 {
                            1.0 / Self::scale_by_power_of_two(b, 192)
                        } else {
                            Self::scale_by_power_of_two(value, -192)
                        }
                    } else if underflow_enabled {
                        Self::scale_by_power_of_two(value, 192)
                    } else {
                        value
                    };
                    let adjusted_exponent = overflow_enabled || underflow_enabled;
                    let mut rounded = if adjusted_exponent {
                        self.round_to_single_significand(adjusted_value)
                    } else {
                        self.round_to_single(value)
                    };
                    let ni_flush = !underflow_enabled
                        && self.state.fpscr & (1 << 2) != 0
                        && rounded != 0.0
                        && rounded.abs() < f32::MIN_POSITIVE as f64;
                    if ni_flush {
                        rounded = if rounded.is_sign_negative() {
                            -0.0
                        } else {
                            0.0
                        };
                    }
                    let previous_fpr = self.state.fpr[frt];
                    self.state.fpr[frt] = rounded;
                    if update_status {
                        let inexact = ni_flush
                            || if adjusted_exponent {
                                rounded != adjusted_value
                            } else {
                                (value.is_finite() && rounded.is_finite() && rounded != value)
                                    || (overflow && !overflow_enabled)
                            };
                        let fraction_rounded = if overflow {
                            false
                        } else if adjusted_exponent {
                            rounded.abs() > adjusted_value.abs()
                        } else {
                            (value.is_finite() && rounded.abs() > value.abs())
                                || (value.is_infinite()
                                    && rounded.is_infinite()
                                    && !divide_by_zero
                                    && operands.iter().all(|operand| operand.is_finite()))
                        };
                        let underflow = tiny && (underflow_enabled || inexact);
                        let invalid_enabled = self.update_fpscr_for_result(
                            rounded,
                            operands,
                            source_signaling_nan,
                            xo5,
                            inexact,
                            fraction_rounded,
                            overflow,
                            underflow,
                            true,
                            record,
                        );
                        if invalid_enabled {
                            self.state.fpr[frt] = previous_fpr;
                        }
                    } else if record {
                        self.copy_fpscr_to_cr1();
                    }
                } else {
                    let previous_fpr = self.state.fpr[frt];
                    self.state.fpr[frt] = value;
                    if update_status {
                        let operands: &[f64] = match xo10 {
                            12 | 14 | 15 | 814 | 815 | 846 => &[b],
                            _ => match xo5 {
                                18 => &[a, b],
                                22 => &[b],
                                24 | 26 => &[1.0, b],
                                25 => &[a, c],
                                29..=31 => &[a, b, c],
                                _ => &[a, b],
                            },
                        };
                        let inexact = if arithmetic {
                            double_inexact
                        } else if matches!(xo10, 14 | 15 | 814 | 815 | 846) {
                            conversion_inexact
                        } else {
                            frsp_inexact
                        };
                        if matches!(xo10, 14 | 15 | 814 | 815) {
                            self.update_fpscr_exceptions(
                                FpExceptionFlags {
                                    invalid: conversion_invalid,
                                    inexact,
                                    raise_inexact: inexact,
                                    fraction_rounded: conversion_fraction_rounded,
                                    update_rounding: true,
                                    invalid_cause: (if conversion_invalid { 1 << 8 } else { 0 })
                                        | (if source_signaling_nan { 1 << 24 } else { 0 }),
                                    ..FpExceptionFlags::default()
                                },
                                record,
                            );
                            if conversion_invalid && self.state.fpscr & (1 << 7) != 0 {
                                self.state.fpr[frt] = previous_fpr;
                            }
                        } else {
                            let invalid_enabled = self.update_fpscr_for_result(
                                value,
                                operands,
                                source_signaling_nan,
                                xo5,
                                inexact,
                                if arithmetic {
                                    double_fraction_rounded
                                } else if xo10 == 846 {
                                    conversion_fraction_rounded
                                } else {
                                    frsp_fraction_rounded
                                },
                                double_overflow || frsp_overflow,
                                double_underflow || frsp_underflow,
                                xo10 == 12,
                                record,
                            );
                            let reciprocal_zero_divide_enabled = matches!(xo5, 24 | 26)
                                && b == 0.0
                                && self.state.fpscr & (1 << 4) != 0;
                            if invalid_enabled || reciprocal_zero_divide_enabled {
                                self.state.fpr[frt] = previous_fpr;
                            }
                        }
                    } else if record {
                        self.copy_fpscr_to_cr1();
                    }
                }
                self.state.pc = next_pc;
            }
            // lbz RT,D(RA) — load a zero-extended byte.
            34 => {
                let base = if ra == 0 {
                    0
                } else {
                    self.state.gpr[ra] as u32
                };
                let address = base.wrapping_add(immediate as u32);
                self.state.gpr[rt_rs] =
                    memory.read_u8(GuestAddress(address)).map_err(Into::into)? as u64;
                self.state.pc = next_pc;
            }
            // lhz/lha RT,D(RA) — load an unsigned/signed big-endian halfword.
            40 | 42 => {
                let base = if ra == 0 {
                    0
                } else {
                    self.state.gpr[ra] as u32
                };
                let address = base.wrapping_add(immediate as u32);
                let value = memory
                    .read_u16_be(GuestAddress(address))
                    .map_err(Into::into)?;
                self.state.gpr[rt_rs] = if opcode == 42 {
                    (value as i16 as i64) as u64
                } else {
                    value as u64
                };
                self.state.pc = next_pc;
            }
            // stb/sth RS,D(RA) — store the low byte/halfword in guest big-endian order.
            38 | 44 => {
                let base = if ra == 0 {
                    0
                } else {
                    self.state.gpr[ra] as u32
                };
                let address = base.wrapping_add(immediate as u32);
                if opcode == 38 {
                    memory
                        .write_u8(GuestAddress(address), self.state.gpr[rt_rs] as u8)
                        .map_err(Into::into)?;
                } else {
                    memory
                        .write_u16_be(GuestAddress(address), self.state.gpr[rt_rs] as u16)
                        .map_err(Into::into)?;
                }
                self.state.pc = next_pc;
            }
            // Update-form D loads: effective address is written back to RA.
            33 | 35 | 41 | 43 => {
                if ra == 0 || ra == rt_rs {
                    let exception = self
                        .raise_program_exception(pc, PpcProgramExceptionCause::IllegalInstruction);
                    return Err(PpcError::PendingException(exception));
                }
                let address = (self.state.gpr[ra] as u32).wrapping_add(immediate as u32);
                let value = match opcode {
                    33 => memory
                        .read_u32_be(GuestAddress(address))
                        .map_err(Into::into)? as u64,
                    35 => memory.read_u8(GuestAddress(address)).map_err(Into::into)? as u64,
                    41 => memory
                        .read_u16_be(GuestAddress(address))
                        .map_err(Into::into)? as u64,
                    43 => {
                        (memory
                            .read_u16_be(GuestAddress(address))
                            .map_err(Into::into)? as i16 as i64) as u64
                    }
                    _ => unreachable!(),
                };
                self.state.gpr[rt_rs] = value;
                self.state.gpr[ra] = address as u64;
                self.state.pc = next_pc;
            }
            // lwz RT,D(RA) — load a zero-extended 32-bit word.
            32 => {
                let base = if ra == 0 {
                    0
                } else {
                    self.state.gpr[ra] as u32
                };
                let address = base.wrapping_add(immediate as u32);
                self.state.gpr[rt_rs] = memory
                    .read_u32_be(GuestAddress(address))
                    .map_err(Into::into)? as u64;
                self.state.pc = next_pc;
            }
            // Update-form D stores.
            37 | 39 | 45 => {
                if ra == 0 {
                    let exception = self
                        .raise_program_exception(pc, PpcProgramExceptionCause::IllegalInstruction);
                    return Err(PpcError::PendingException(exception));
                }
                let address = (self.state.gpr[ra] as u32).wrapping_add(immediate as u32);
                match opcode {
                    37 => memory
                        .write_u32_be(GuestAddress(address), self.state.gpr[rt_rs] as u32)
                        .map_err(Into::into)?,
                    39 => memory
                        .write_u8(GuestAddress(address), self.state.gpr[rt_rs] as u8)
                        .map_err(Into::into)?,
                    45 => memory
                        .write_u16_be(GuestAddress(address), self.state.gpr[rt_rs] as u16)
                        .map_err(Into::into)?,
                    _ => unreachable!(),
                }
                self.state.gpr[ra] = address as u64;
                self.state.pc = next_pc;
            }
            // DS-form 64-bit loads: ld / ldu, and sign-extending lwa.
            // The low two instruction bits select the DS variant; the
            // signed displacement itself is always a multiple of four.
            58 => {
                let variant = instruction & 0x3;
                if variant == 3 || (variant == 1 && (ra == 0 || ra == rt_rs)) {
                    let exception = self
                        .raise_program_exception(pc, PpcProgramExceptionCause::IllegalInstruction);
                    return Err(PpcError::PendingException(exception));
                }
                let displacement = ((instruction & 0xFFFC) as i16 as i64) as u32;
                let base = if ra == 0 {
                    0
                } else {
                    self.state.gpr[ra] as u32
                };
                let address = base.wrapping_add(displacement);
                // Ordinary LD/LWA may read unaligned guest addresses on
                // Xenon's title-memory path. The Canary translator uses a
                // normal big-endian memory read here, unlike ldarx.
                let value = if variant == 2 {
                    (memory
                        .read_u32_be(GuestAddress(address))
                        .map_err(Into::into)? as i32 as i64) as u64
                } else {
                    memory
                        .read_u64_be(GuestAddress(address))
                        .map_err(Into::into)?
                };
                self.state.gpr[rt_rs] = value;
                if variant == 1 {
                    self.state.gpr[ra] = address as u64;
                }
                self.state.pc = next_pc;
            }
            // DS-form 64-bit stores: std / stdu. The updated RA becomes
            // visible only after the memory write succeeds.
            62 => {
                let variant = instruction & 0x3;
                if variant > 1 || (variant == 1 && ra == 0) {
                    let exception = self
                        .raise_program_exception(pc, PpcProgramExceptionCause::IllegalInstruction);
                    return Err(PpcError::PendingException(exception));
                }
                let displacement = ((instruction & 0xFFFC) as i16 as i64) as u32;
                let base = if ra == 0 {
                    0
                } else {
                    self.state.gpr[ra] as u32
                };
                let address = base.wrapping_add(displacement);
                // The reference interpreter permits ordinary 'std' on an
                // unaligned address. In the released XSDK executable this is
                // an intentional store at 0x8239A01C; only reservation forms
                // require strict doubleword alignment here.
                memory
                    .write_u64_be(GuestAddress(address), self.state.gpr[rt_rs])
                    .map_err(Into::into)?;
                if variant == 1 {
                    self.state.gpr[ra] = address as u64;
                }
                self.state.pc = next_pc;
            }
            // stw RS,D(RA) — store the low 32 bits of RS.
            36 => {
                let base = if ra == 0 {
                    0
                } else {
                    self.state.gpr[ra] as u32
                };
                let address = base.wrapping_add(immediate as u32);
                memory
                    .write_u32_be(GuestAddress(address), self.state.gpr[rt_rs] as u32)
                    .map_err(Into::into)?;
                self.state.pc = next_pc;
            }
            // ori RA,RS,UIMM — destination is RA, source is RS.
            24 => {
                let destination = ra;
                let source = rt_rs;
                let uimm = (instruction & 0xFFFF) as u64;
                self.state.gpr[destination] = self.state.gpr[source] | uimm;
                self.state.pc = next_pc;
            }
            // oris RA,RS,UIMM
            25 => {
                let destination = ra;
                let source = rt_rs;
                let uimm = ((instruction & 0xFFFF) as u64) << 16;
                self.state.gpr[destination] = self.state.gpr[source] | uimm;
                self.state.pc = next_pc;
            }
            // b LI,AA,LK
            18 => {
                self.last_step_was_branch = true;
                let displacement = (((instruction >> 2) & 0x00FF_FFFF) << 2) as i32;
                let displacement = (displacement << 6 >> 6) as i64;
                let absolute = instruction & 0x2 != 0;
                let link = instruction & 1 != 0;
                if link {
                    self.state.lr = next_pc as u64;
                }
                self.state.pc = if absolute {
                    displacement as u32
                } else {
                    pc.wrapping_add(displacement as u32)
                };
            }
            _ => {
                return Err(PpcError::UnsupportedInstruction { pc, opcode });
            }
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{
        PPC_ALIGNMENT_VECTOR, PPC_ALTIVEC_UNAVAILABLE_VECTOR, PPC_DATA_SEGMENT_VECTOR,
        PPC_DATA_STORAGE_VECTOR, PPC_DECREMENTER_VECTOR, PPC_DSISR_STORE,
        PPC_EXTERNAL_INTERRUPT_VECTOR, PPC_FP_UNAVAILABLE_VECTOR,
        PPC_HYPERVISOR_DECREMENTER_VECTOR, PPC_INSTRUCTION_ADDRESS_BREAKPOINT_VECTOR,
        PPC_INSTRUCTION_SEGMENT_VECTOR, PPC_INSTRUCTION_STORAGE_VECTOR, PPC_MACHINE_CHECK_VECTOR,
        PPC_MAINTENANCE_VECTOR, PPC_MSR_BE, PPC_MSR_EE, PPC_MSR_FE0, PPC_MSR_FE1, PPC_MSR_FP,
        PPC_MSR_HV, PPC_MSR_ME, PPC_MSR_PR, PPC_MSR_SE, PPC_MSR_SF, PPC_MSR_VP,
        PPC_PERFORMANCE_MONITOR_VECTOR, PPC_PROGRAM_EXCEPTION_VECTOR,
        PPC_SPR_HYPERVISOR_DECREMENTER, PPC_SPR_HYPERVISOR_SRR0, PPC_SPR_HYPERVISOR_SRR1,
        PPC_SRR1_FP_ENABLED_EXCEPTION, PPC_SRR1_IMPRECISE, PPC_SYSTEM_RESET_VECTOR,
        PPC_THERMAL_VECTOR, PPC_TRACE_VECTOR, PPC_VECTOR_ASSIST_VECTOR, PpcError, PpcException,
        PpcFpExceptionMode, PpcInterpreter, PpcMemoryAccess, PpcProgramExceptionCause,
        decode_vmx128_register_fields, f16_bits_to_f32, f32_to_f16_bits,
        f32_to_f16_bits_toward_zero,
    };

    fn fp_enabled_cpu() -> PpcInterpreter {
        let mut cpu = PpcInterpreter::default();
        cpu.state.msr |= PPC_MSR_FP | PPC_MSR_VP;
        cpu
    }

    fn vmx_enabled_cpu() -> PpcInterpreter {
        let mut cpu = PpcInterpreter::default();
        cpu.state.msr |= PPC_MSR_VP;
        cpu
    }

    use crate::address_space::{GuestAddressSpace, MemoryPermissions};
    use crate::memory::{GuestAddress, GuestMemory, MemoryError};

    fn put_instruction(memory: &mut GuestMemory, pc: u32, instruction: u32) {
        memory.write_u32_be(GuestAddress(pc), instruction).unwrap();
    }

    #[test]
    fn instruction_fetch_fault_enters_instruction_storage_vector() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        memory
            .write_u32_be(GuestAddress(0x1000), 0x6000_0000)
            .unwrap();
        let mut interpreter = vmx_enabled_cpu();
        interpreter.state.pc = 0x2000;

        assert!(matches!(
            interpreter.step(&mut memory),
            Err(PpcError::PendingException(
                PpcException::InstructionStorage {
                    instruction_pc: 0x2000
                }
            ))
        ));
        assert!(matches!(
            interpreter.enter_pending_exception(),
            Some(PpcException::InstructionStorage {
                instruction_pc: 0x2000
            })
        ));
        assert_eq!(interpreter.state.srr0, 0x2000);
        assert_eq!(interpreter.state.pc, PPC_INSTRUCTION_STORAGE_VECTOR);
    }

    #[test]
    fn misaligned_lmw_enters_alignment_vector_with_dar_and_dsisr() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 0x1000);
        // lmw r3,1(r4)
        put_instruction(&mut memory, 0x1000, (46 << 26) | (3 << 21) | (4 << 16) | 1);
        let mut cpu = vmx_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.gpr[4] = 0x2000;
        cpu.state.dsisr = 0xDEAD_BEEF;

        assert!(matches!(
            cpu.step(&mut memory),
            Err(PpcError::PendingException(PpcException::Alignment {
                instruction_pc: 0x1000,
                effective_address: 0x2001,
                access: PpcMemoryAccess::Read,
                ..
            }))
        ));
        cpu.enter_pending_exception().unwrap();
        assert_eq!(cpu.state.srr0, 0x1000);
        assert_eq!(cpu.state.dar, 0x2001);
        assert_eq!(cpu.state.dsisr, 0xDEAD_BEEF);
        assert_eq!(cpu.state.pc, PPC_ALIGNMENT_VECTOR);
    }

    #[test]
    fn misaligned_stmw_enters_alignment_vector_with_dsisr() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 0x1000);
        // stmw r3,2(r4)
        put_instruction(&mut memory, 0x1000, (47 << 26) | (3 << 21) | (4 << 16) | 2);
        let mut cpu = vmx_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.gpr[4] = 0x2000;
        cpu.state.dsisr = 0xDEAD_BEEF;

        assert!(matches!(
            cpu.step(&mut memory),
            Err(PpcError::PendingException(PpcException::Alignment {
                effective_address: 0x2002,
                access: PpcMemoryAccess::Write,
                ..
            }))
        ));
        cpu.enter_pending_exception().unwrap();
        assert_eq!(cpu.state.dar, 0x2002);
        assert_eq!(cpu.state.dsisr, 0xDEAD_BEEF);
        assert_eq!(cpu.state.pc, PPC_ALIGNMENT_VECTOR);
    }

    #[test]
    fn misaligned_lwarx_enters_alignment_vector_with_indexed_dsisr() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        // lwarx r3,r4,r5
        let instruction = (31 << 26) | (3 << 21) | (4 << 16) | (5 << 11) | (20 << 1);
        put_instruction(&mut memory, 0x1000, instruction);
        let mut cpu = vmx_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.gpr[4] = 0x2000;
        cpu.state.gpr[5] = 1;
        cpu.state.dsisr = 0xDEAD_BEEF;

        assert!(matches!(
            cpu.step(&mut memory),
            Err(PpcError::PendingException(PpcException::Alignment {
                effective_address: 0x2001,
                access: PpcMemoryAccess::Read,
                ..
            }))
        ));
        cpu.enter_pending_exception().unwrap();
        assert_eq!(cpu.state.dar, 0x2001);
        assert_eq!(cpu.state.dsisr, 0xDEAD_BEEF);
        assert_eq!(cpu.state.pc, PPC_ALIGNMENT_VECTOR);
    }

    #[test]
    fn misaligned_stwcx_enters_alignment_vector() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        // stwcx. r3,r4,r5
        let instruction = (31 << 26) | (3 << 21) | (4 << 16) | (5 << 11) | (150 << 1) | 1;
        put_instruction(&mut memory, 0x1000, instruction);
        let mut cpu = vmx_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.gpr[4] = 0x2000;
        cpu.state.gpr[5] = 1;
        cpu.state.dsisr = 0xDEAD_BEEF;

        assert!(matches!(
            cpu.step(&mut memory),
            Err(PpcError::PendingException(PpcException::Alignment {
                effective_address: 0x2001,
                access: PpcMemoryAccess::Write,
                ..
            }))
        ));
        cpu.enter_pending_exception().unwrap();
        assert_eq!(cpu.state.dsisr, 0xDEAD_BEEF);
        assert_eq!(cpu.state.pc, PPC_ALIGNMENT_VECTOR);
    }

    #[test]
    fn ordinary_unaligned_doubleword_store_and_load_match_canary() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 0x2000);
        // XSDK uses std r9,0(r8) on an address with low bits 0x1C.
        put_instruction(&mut memory, 0x1000, 0xF928_0000);
        put_instruction(&mut memory, 0x1004, (58 << 26) | (10 << 21) | (8 << 16));
        let mut cpu = PpcInterpreter::default();
        cpu.state.pc = 0x1000;
        cpu.state.gpr[8] = 0x201C;
        cpu.state.gpr[9] = 0x0123_4567_89AB_CDEF;
        cpu.step(&mut memory).unwrap();
        assert_eq!(
            memory.read_u64_be(GuestAddress(0x201C)),
            Ok(0x0123_4567_89AB_CDEF)
        );
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.gpr[10], 0x0123_4567_89AB_CDEF);
    }

    #[test]
    fn ds_form_doubleword_load_store_and_update_preserve_guest_endianness() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 0x2000);
        // std r3,-8(r4); ld r5,-8(r4); stdu r3,-16(r4);
        // ldu r6,0(r4); lwa r7,4(r4).
        let instructions = [
            (62 << 26) | (3 << 21) | (4 << 16) | 0xFFF8,
            (58 << 26) | (5 << 21) | (4 << 16) | 0xFFF8,
            (62 << 26) | (3 << 21) | (4 << 16) | 0xFFF1,
            (58 << 26) | (6 << 21) | (4 << 16) | 1,
            (58 << 26) | (7 << 21) | (4 << 16) | 6,
        ];
        for (index, instruction) in instructions.iter().enumerate() {
            put_instruction(&mut memory, 0x1000 + 4 * index as u32, *instruction);
        }
        let mut cpu = PpcInterpreter::default();
        cpu.state.pc = 0x1000;
        cpu.state.gpr[3] = 0xDEAD_BEEF_1234_5678;
        cpu.state.gpr[4] = 0x2100;
        cpu.step(&mut memory).unwrap();
        assert_eq!(
            memory.read_u64_be(GuestAddress(0x20F8)).unwrap(),
            0xDEAD_BEEF_1234_5678
        );
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.gpr[5], 0xDEAD_BEEF_1234_5678);
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.gpr[4], 0x20F0);
        assert_eq!(
            memory.read_u64_be(GuestAddress(0x20F0)).unwrap(),
            0xDEAD_BEEF_1234_5678
        );
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.gpr[6], 0xDEAD_BEEF_1234_5678);
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.gpr[7], 0x1234_5678);
        assert_eq!(cpu.state.pc, 0x1014);
    }

    #[test]
    fn ds_form_update_fails_without_modifying_base_on_invalid_store() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 0x1000);
        // stdu r3,-8(r4), target is unmapped.
        put_instruction(
            &mut memory,
            0x1000,
            (62 << 26) | (3 << 21) | (4 << 16) | 0xFFF9,
        );
        let mut cpu = PpcInterpreter::default();
        cpu.state.pc = 0x1000;
        cpu.state.gpr[3] = 0xDEAD_BEEF_1234_5678;
        cpu.state.gpr[4] = 0x2100;
        assert!(cpu.step(&mut memory).is_err());
        assert_eq!(cpu.state.gpr[4], 0x2100);
        assert_eq!(cpu.state.pc, 0x1000);
    }

    #[test]
    fn ds_form_illegal_variants_raise_program_exception() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 0x1000);
        // stdu with RA=0 is reserved, as is std with variant 2.
        for insn in [
            (62 << 26) | (3 << 21) | 1,
            (62 << 26) | (3 << 21) | (4 << 16) | 2,
            (58 << 26) | (3 << 21) | (3 << 16) | 1,
        ] {
            put_instruction(&mut memory, 0x1000, insn);
            let mut cpu = PpcInterpreter::default();
            cpu.state.pc = 0x1000;
            assert!(matches!(
                cpu.step(&mut memory),
                Err(PpcError::PendingException(PpcException::Program {
                    cause: PpcProgramExceptionCause::IllegalInstruction,
                    ..
                }))
            ));
        }
    }

    #[test]
    fn misaligned_ldarx_enters_doubleword_alignment_exception() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        // ldarx r3,r4,r5
        let instruction = (31 << 26) | (3 << 21) | (4 << 16) | (5 << 11) | (84 << 1);
        put_instruction(&mut memory, 0x1000, instruction);
        let mut cpu = PpcInterpreter::default();
        cpu.state.pc = 0x1000;
        cpu.state.gpr[4] = 0x2000;
        cpu.state.gpr[5] = 4;
        cpu.state.dsisr = 0xDEAD_BEEF;

        assert!(matches!(
            cpu.step(&mut memory),
            Err(PpcError::PendingException(PpcException::Alignment {
                effective_address: 0x2004,
                access: PpcMemoryAccess::Read,
                ..
            }))
        ));
        cpu.enter_pending_exception().unwrap();
        assert_eq!(cpu.state.dsisr, 0xDEAD_BEEF);
        assert_eq!(cpu.state.pc, PPC_ALIGNMENT_VECTOR);
    }

    #[test]
    fn unaligned_scalar_word_load_and_store_do_not_raise_alignment_exception() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 0x2000);
        put_instruction(&mut memory, 0x1000, (32 << 26) | (3 << 21) | (4 << 16) | 1);
        put_instruction(&mut memory, 0x1004, (36 << 26) | (3 << 21) | (4 << 16) | 1);
        memory
            .write_u32_be(GuestAddress(0x2001), 0x1234_5678)
            .unwrap();
        let mut cpu = PpcInterpreter::default();
        cpu.state.pc = 0x1000;
        cpu.state.gpr[4] = 0x2000;

        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.gpr[3], 0x1234_5678);
        cpu.state.gpr[3] = 0xCAFE_BABE;
        cpu.step(&mut memory).unwrap();
        assert_eq!(
            memory.read_u32_be(GuestAddress(0x2001)).unwrap(),
            0xCAFE_BABE
        );
        assert_eq!(cpu.state.pc, 0x1008);
    }

    #[test]
    fn unaligned_lfs_only_faults_when_crossing_32_byte_boundary() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 0x2000);
        put_instruction(&mut memory, 0x1000, (48 << 26) | (1 << 21) | (4 << 16));
        memory
            .write_u32_be(GuestAddress(0x2001), 0x3F80_0000)
            .unwrap();
        let mut cpu = PpcInterpreter::default();
        cpu.state.pc = 0x1000;
        cpu.state.msr |= PPC_MSR_FP;
        cpu.state.gpr[4] = 0x2001;

        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.fpr[1], 1.0);

        let mut crossing_memory = GuestMemory::new(GuestAddress(0x1000), 0x2000);
        put_instruction(
            &mut crossing_memory,
            0x1000,
            (48 << 26) | (1 << 21) | (4 << 16),
        );
        let mut crossing_cpu = PpcInterpreter::default();
        crossing_cpu.state.pc = 0x1000;
        crossing_cpu.state.msr |= PPC_MSR_FP;
        crossing_cpu.state.gpr[4] = 0x201F;
        assert!(matches!(
            crossing_cpu.step(&mut crossing_memory),
            Err(PpcError::PendingException(PpcException::Alignment {
                effective_address: 0x201F,
                access: PpcMemoryAccess::Read,
                ..
            }))
        ));
    }

    #[test]
    fn unaligned_fp_store_crossing_page_boundary_enters_alignment_vector() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 0x2000);
        put_instruction(&mut memory, 0x1000, (52 << 26) | (1 << 21) | (4 << 16));
        let mut cpu = vmx_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.msr |= PPC_MSR_FP;
        cpu.state.gpr[4] = 0x1FFF;
        cpu.state.fpr[1] = 1.0;

        assert!(matches!(
            cpu.step(&mut memory),
            Err(PpcError::PendingException(PpcException::Alignment {
                effective_address: 0x1FFF,
                access: PpcMemoryAccess::Write,
                ..
            }))
        ));
        cpu.enter_pending_exception().unwrap();
        assert_eq!(cpu.state.pc, PPC_ALIGNMENT_VECTOR);
    }

    #[test]
    fn twi_trap_enters_program_vector_with_trap_syndrome() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        // twi TO=unsigned-greater, r3, 4: 5 >u 4 traps.
        let instruction = (3 << 26) | (0x01 << 21) | (3 << 16) | 4;
        put_instruction(&mut memory, 0x1000, instruction);
        let mut cpu = vmx_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.gpr[3] = 5;

        assert!(matches!(
            cpu.step(&mut memory),
            Err(PpcError::PendingException(PpcException::Program {
                instruction_pc: 0x1000,
                cause: PpcProgramExceptionCause::Trap,
            }))
        ));
        cpu.enter_pending_exception().unwrap();
        assert_eq!(cpu.state.srr0, 0x1000);
        assert_eq!(cpu.state.srr1 & (1 << 17), 1 << 17);
        assert_eq!(cpu.state.pc, PPC_PROGRAM_EXCEPTION_VECTOR);
    }

    #[test]
    fn invalid_update_form_enters_program_vector_as_illegal_instruction() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        // lwzu r3,0(r0) is an invalid update-form load (RA must not be zero).
        put_instruction(&mut memory, 0x1000, (33 << 26) | (3 << 21));
        let mut cpu = vmx_enabled_cpu();
        cpu.state.pc = 0x1000;

        assert!(matches!(
            cpu.step(&mut memory),
            Err(PpcError::PendingException(PpcException::Program {
                instruction_pc: 0x1000,
                cause: PpcProgramExceptionCause::IllegalInstruction,
            }))
        ));
        cpu.enter_pending_exception().unwrap();
        assert_eq!(cpu.state.srr1 & (1 << 19), 1 << 19);
        assert_eq!(cpu.state.pc, PPC_PROGRAM_EXCEPTION_VECTOR);
    }

    #[test]
    fn trap_to_bits_follow_the_isa_order() {
        // twi 6,r3,0 is the compiler's divide-by-zero check: TO = equal | unsigned-less.
        let run = |to: u32, r3: u64, immediate: u32| {
            let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
            put_instruction(
                &mut memory,
                0x1000,
                (3 << 26) | (to << 21) | (3 << 16) | immediate,
            );
            let mut cpu = vmx_enabled_cpu();
            cpu.state.pc = 0x1000;
            cpu.state.gpr[3] = r3;
            matches!(cpu.step(&mut memory), Err(PpcError::PendingException(_)))
        };
        assert!(!run(6, 1, 0), "a nonzero divisor must not trap");
        assert!(run(6, 0, 0), "a zero divisor traps");
        // Signed less-than (0x10) versus unsigned less-than (0x02) on -1 against 0.
        assert!(run(0x10, u64::MAX, 0));
        assert!(!run(0x02, u64::MAX, 0));
        // Signed greater-than (0x08) versus unsigned greater-than (0x01) on -1 against 0.
        assert!(!run(0x08, u64::MAX, 0));
        assert!(run(0x01, u64::MAX, 0));
        // 31 traps unconditionally.
        assert!(run(31, 7, 7));
    }

    #[test]
    fn dcbz_zeroes_an_aligned_block_of_32_or_128_bytes() {
        let run = |rt: u32| {
            let mut memory = GuestMemory::new(GuestAddress(0x1000), 0x400);
            for offset in 0..0x400_u32 {
                memory
                    .write_u8(GuestAddress(0x1000 + offset), 0xFF)
                    .unwrap();
            }
            // dcbz RT,r5,r6 at an unaligned address.
            put_instruction(
                &mut memory,
                0x1000,
                (31 << 26) | (rt << 21) | (5 << 16) | (6 << 11) | (1014 << 1),
            );
            let mut cpu = PpcInterpreter::default();
            cpu.state.pc = 0x1000;
            cpu.state.gpr[5] = 0x1100;
            cpu.state.gpr[6] = 0x47;
            cpu.step(&mut memory).unwrap();
            (0x1100_u32..0x1200)
                .filter(|address| memory.read_u8(GuestAddress(*address)) == Ok(0))
                .collect::<Vec<_>>()
        };
        // 0x1147 rounds down to 0x1140 (32) or 0x1100 (128).
        assert_eq!(run(0), (0x1140..0x1160).collect::<Vec<_>>());
        assert_eq!(run(1), (0x1100..0x1180).collect::<Vec<_>>());
    }

    #[test]
    fn tdi_compares_all_64_bits() {
        let run = |r3: u64| {
            let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
            // tdi 6,r3,0 is the 64-bit divide-by-zero check.
            put_instruction(&mut memory, 0x1000, (2 << 26) | (6 << 21) | (3 << 16));
            let mut cpu = vmx_enabled_cpu();
            cpu.state.pc = 0x1000;
            cpu.state.gpr[3] = r3;
            matches!(cpu.step(&mut memory), Err(PpcError::PendingException(_)))
        };
        assert!(!run(1));
        assert!(run(0));
        // The high word counts: 0x1_0000_0000 is not zero (twi would see a zero low word).
        assert!(!run(0x1_0000_0000));
    }

    #[test]
    fn tw_compares_32_bits_and_td_compares_64() {
        let run = |xo: u32| {
            let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
            // TO = equal.
            put_instruction(
                &mut memory,
                0x1000,
                (31 << 26) | (4 << 21) | (3 << 16) | (4 << 11) | (xo << 1),
            );
            let mut cpu = PpcInterpreter::default();
            cpu.state.pc = 0x1000;
            cpu.state.gpr[3] = 0x1_0000_0005;
            cpu.state.gpr[4] = 0x5;
            matches!(cpu.step(&mut memory), Err(PpcError::PendingException(_)))
        };
        assert!(run(4), "tw: the low words are equal");
        assert!(!run(68), "td: the 64-bit values differ");
    }

    #[test]
    fn tw_register_trap_uses_signed_comparison() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        // tw TO=signed-less-than, r3, r4: -1 < 1
        let instruction = (31 << 26) | (0x10 << 21) | (3 << 16) | (4 << 11) | (4 << 1);
        put_instruction(&mut memory, 0x1000, instruction);
        let mut cpu = PpcInterpreter::default();
        cpu.state.pc = 0x1000;
        cpu.state.gpr[3] = u64::MAX;
        cpu.state.gpr[4] = 1;

        assert!(matches!(
            cpu.step(&mut memory),
            Err(PpcError::PendingException(PpcException::Program {
                cause: PpcProgramExceptionCause::Trap,
                ..
            }))
        ));
    }

    #[test]
    fn privileged_rfid_enters_program_vector() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        put_instruction(&mut memory, 0x1000, (19 << 26) | (18 << 1));
        let mut cpu = vmx_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.msr = PPC_MSR_PR;

        assert!(matches!(
            cpu.step(&mut memory),
            Err(PpcError::PendingException(PpcException::Program {
                instruction_pc: 0x1000,
                cause: PpcProgramExceptionCause::PrivilegedInstruction,
            }))
        ));
        cpu.enter_pending_exception().unwrap();
        assert_eq!(cpu.state.pc, PPC_PROGRAM_EXCEPTION_VECTOR);
    }

    #[test]
    fn privileged_mfspr_decrementer_enters_program_vector() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        // mfspr r3,DEC (SPR 22).
        let instruction = (31 << 26) | (3 << 21) | (22 << 16) | (339 << 1);
        put_instruction(&mut memory, 0x1000, instruction);
        let mut cpu = vmx_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.msr = PPC_MSR_PR;

        assert!(matches!(
            cpu.step(&mut memory),
            Err(PpcError::PendingException(PpcException::Program {
                cause: PpcProgramExceptionCause::PrivilegedInstruction,
                ..
            }))
        ));
        cpu.enter_pending_exception().unwrap();
        assert_eq!(cpu.state.pc, PPC_PROGRAM_EXCEPTION_VECTOR);
    }

    #[test]
    fn privileged_mfmsr_enters_program_vector() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        put_instruction(&mut memory, 0x1000, (31 << 26) | (3 << 21) | (83 << 1));
        let mut cpu = vmx_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.msr = PPC_MSR_PR;

        assert!(matches!(
            cpu.step(&mut memory),
            Err(PpcError::PendingException(PpcException::Program {
                cause: PpcProgramExceptionCause::PrivilegedInstruction,
                ..
            }))
        ));
        cpu.enter_pending_exception().unwrap();
        assert_eq!(cpu.state.srr1 & (1 << 18), 1 << 18);
        assert_eq!(cpu.state.pc, PPC_PROGRAM_EXCEPTION_VECTOR);
    }

    #[test]
    fn external_interrupt_waits_for_ee_and_saves_next_instruction() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 8);
        put_instruction(&mut memory, 0x1000, 0x6000_0000);
        put_instruction(&mut memory, 0x1004, 0x6000_0000);
        let mut cpu = PpcInterpreter::default();
        cpu.state.pc = 0x1000;
        cpu.state.msr |= PPC_MSR_ME;
        cpu.request_external_interrupt();

        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.pc, 0x1004);
        cpu.state.msr |= PPC_MSR_EE;
        assert!(matches!(
            cpu.step(&mut memory),
            Err(PpcError::PendingException(
                PpcException::ExternalInterrupt { next_pc: 0x1004 }
            ))
        ));
        cpu.enter_pending_exception().unwrap();
        assert_eq!(cpu.state.srr0, 0x1004);
        assert_eq!(cpu.state.pc, PPC_EXTERNAL_INTERRUPT_VECTOR);
        assert_eq!(cpu.state.msr, PPC_MSR_SF | PPC_MSR_ME);
    }

    #[test]
    fn system_reset_is_delivered_without_external_interrupt_enable() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        put_instruction(&mut memory, 0x1000, 0x6000_0000);
        let mut cpu = PpcInterpreter::default();
        cpu.state.pc = 0x1000;
        cpu.request_system_reset();

        assert!(matches!(
            cpu.step(&mut memory),
            Err(PpcError::PendingException(PpcException::SystemReset {
                next_pc: 0x1000,
            }))
        ));
        cpu.enter_pending_exception().unwrap();
        assert_eq!(cpu.state.srr0, 0x1000);
        assert_eq!(cpu.state.msr, PPC_MSR_SF);
        assert_eq!(cpu.state.pc, PPC_SYSTEM_RESET_VECTOR);
    }

    #[test]
    fn machine_check_requires_me_and_enters_machine_check_vector() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        put_instruction(&mut memory, 0x1000, 0x6000_0000);
        let mut cpu = vmx_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.request_machine_check();

        assert_eq!(cpu.step(&mut memory), Err(PpcError::MachineCheckCheckstop));
        assert_eq!(cpu.state.pc, 0x1000);
        cpu.state.msr |= PPC_MSR_ME;
        assert!(matches!(
            cpu.step(&mut memory),
            Err(PpcError::PendingException(PpcException::MachineCheck {
                next_pc: 0x1000,
            }))
        ));
        cpu.enter_pending_exception().unwrap();
        assert_eq!(cpu.state.srr0, 0x1000);
        assert_eq!(cpu.state.msr, PPC_MSR_SF);
        assert_eq!(cpu.state.pc, PPC_MACHINE_CHECK_VECTOR);
    }

    #[test]
    fn msr_single_step_generates_trace_after_instruction_completion() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        put_instruction(&mut memory, 0x1000, 0x6000_0000);
        let mut cpu = PpcInterpreter::default();
        cpu.state.pc = 0x1000;
        cpu.state.msr |= PPC_MSR_SE;

        assert!(matches!(
            cpu.step(&mut memory),
            Err(PpcError::PendingException(PpcException::Trace {
                next_pc: 0x1004,
            }))
        ));
        cpu.enter_pending_exception().unwrap();
        assert_eq!(cpu.state.srr0, 0x1004);
        assert_eq!(cpu.state.pc, PPC_TRACE_VECTOR);
    }

    #[test]
    fn branch_trace_only_triggers_for_branch_instruction() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 8);
        put_instruction(&mut memory, 0x1000, (18 << 26) | (1 << 2));
        put_instruction(&mut memory, 0x1004, 0x6000_0000);
        let mut cpu = PpcInterpreter::default();
        cpu.state.pc = 0x1000;
        cpu.state.msr |= PPC_MSR_BE;

        assert!(matches!(
            cpu.step(&mut memory),
            Err(PpcError::PendingException(PpcException::Trace {
                next_pc: 0x1004,
            }))
        ));
        cpu.enter_pending_exception().unwrap();
        assert_eq!(cpu.state.srr0, 0x1004);
        assert_eq!(cpu.state.pc, PPC_TRACE_VECTOR);
    }

    #[test]
    fn hypervisor_srr_sprs_are_hypervisor_only_and_round_trip() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 8);
        let srr0 = PPC_SPR_HYPERVISOR_SRR0 as u32;
        let srr1 = PPC_SPR_HYPERVISOR_SRR1 as u32;
        let srr0_fields = ((srr0 >> 5) << 11) | ((srr0 & 0x1F) << 16);
        let srr1_fields = ((srr1 >> 5) << 11) | ((srr1 & 0x1F) << 16);
        put_instruction(
            &mut memory,
            0x1000,
            (31 << 26) | (3 << 21) | srr0_fields | (339 << 1),
        );
        put_instruction(
            &mut memory,
            0x1004,
            (31 << 26) | (4 << 21) | srr1_fields | (467 << 1),
        );
        let mut cpu = PpcInterpreter::default();
        cpu.state.pc = 0x1000;
        cpu.state.msr = PPC_MSR_HV;
        cpu.state.hsrr0 = 0x1234_5678;
        cpu.state.gpr[4] = 0x8765_4321;

        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.gpr[3], 0x1234_5678);
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.hsrr1, 0x8765_4321);

        let mut denied_cpu = PpcInterpreter::default();
        denied_cpu.state.pc = 0x1000;
        assert!(matches!(
            denied_cpu.step(&mut memory),
            Err(PpcError::PendingException(PpcException::Program {
                instruction_pc: 0x1000,
                cause: PpcProgramExceptionCause::PrivilegedInstruction
            }))
        ));
    }

    #[test]
    fn instruction_address_breakpoint_routes_to_architectural_vector() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        put_instruction(&mut memory, 0x1000, 0x6000_0000);
        let mut cpu = PpcInterpreter::default();
        cpu.state.pc = 0x1000;
        cpu.set_instruction_address_breakpoint(Some(0x1000));

        assert!(matches!(
            cpu.step(&mut memory),
            Err(PpcError::PendingException(
                PpcException::InstructionAddressBreakpoint {
                    instruction_pc: 0x1000
                }
            ))
        ));
        cpu.enter_pending_exception().unwrap();
        assert_eq!(cpu.state.srr0, 0x1000);
        assert_eq!(cpu.state.pc, PPC_INSTRUCTION_ADDRESS_BREAKPOINT_VECTOR);
    }

    #[test]
    fn segment_exceptions_route_to_their_architectural_vectors() {
        let mut cpu = PpcInterpreter::default();
        cpu.raise_data_segment_exception(0x1000, 0xDEAD_BEEF);
        cpu.enter_pending_exception().unwrap();
        assert_eq!(cpu.state.srr0, 0x1000);
        assert_eq!(cpu.state.dar, 0xDEAD_BEEF);
        assert_eq!(cpu.state.pc, PPC_DATA_SEGMENT_VECTOR);

        cpu.raise_instruction_segment_exception(0x2000);
        cpu.enter_pending_exception().unwrap();
        assert_eq!(cpu.state.srr0, 0x2000);
        assert_eq!(cpu.state.pc, PPC_INSTRUCTION_SEGMENT_VECTOR);
    }

    #[test]
    fn pending_data_storage_must_dispatch_before_next_instruction() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        put_instruction(&mut memory, 0x1000, 0x6000_0000);
        let mut cpu = PpcInterpreter::default();
        cpu.state.pc = 0x1000;
        let exception = cpu.raise_data_storage_exception(0x1000, 0x2000, PpcMemoryAccess::Write);

        assert_eq!(
            cpu.step(&mut memory),
            Err(PpcError::PendingException(exception))
        );
        assert_eq!(cpu.state.pc, 0x1000);
        assert_eq!(cpu.pending_exception(), Some(exception));
        assert_eq!(cpu.enter_pending_exception(), Some(exception));
        assert_eq!(cpu.state.pc, PPC_DATA_STORAGE_VECTOR);
        assert_eq!(cpu.state.srr0, 0x1000);
        assert_eq!(cpu.state.dar, 0x2000);
        assert_eq!(cpu.state.dsisr, PPC_DSISR_STORE);
    }

    #[test]
    fn hypervisor_decrementer_uses_hsrr_and_hrfid_return_path() {
        let mut memory = GuestMemory::new(GuestAddress(0), 0x2000);
        put_instruction(&mut memory, 0x1000, 0x6000_0000);
        put_instruction(&mut memory, 0x1004, 0x6000_0000);
        let mut cpu = PpcInterpreter::default();
        cpu.state.pc = 0x1000;
        cpu.state.msr = PPC_MSR_HV;
        cpu.advance_hypervisor_decrementer(1);

        // HDEC is masked while executing in hypervisor mode with EE clear.
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.pc, 0x1004);
        cpu.state.msr |= PPC_MSR_EE;
        assert!(matches!(
            cpu.step(&mut memory),
            Err(PpcError::PendingException(
                PpcException::HypervisorDecrementer { next_pc: 0x1004 }
            ))
        ));
        cpu.enter_pending_exception().unwrap();
        assert_eq!(cpu.state.hsrr0, 0x1004);
        assert_eq!(cpu.state.hsrr1, PPC_MSR_HV | PPC_MSR_EE);
        assert_eq!(cpu.state.srr0, 0);
        assert_eq!(cpu.state.srr1, 0);
        assert_eq!(cpu.state.msr, PPC_MSR_SF | PPC_MSR_HV);
        assert_eq!(cpu.state.pc, PPC_HYPERVISOR_DECREMENTER_VECTOR);

        // The hypervisor acknowledges HDEC, then returns with HRFID.
        cpu.set_hypervisor_decrementer(0x1000);
        put_instruction(
            &mut memory,
            PPC_HYPERVISOR_DECREMENTER_VECTOR,
            (19 << 26) | (274 << 1),
        );
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.pc, 0x1004);
        assert_eq!(cpu.state.msr, PPC_MSR_HV | PPC_MSR_EE);
    }

    #[test]
    fn hypervisor_decrementer_interrupt_enters_hypervisor_when_hv_is_clear() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        put_instruction(&mut memory, 0x1000, 0x6000_0000);
        let mut cpu = PpcInterpreter::default();
        cpu.state.pc = 0x1000;
        cpu.advance_hypervisor_decrementer(1);

        assert!(matches!(
            cpu.step(&mut memory),
            Err(PpcError::PendingException(
                PpcException::HypervisorDecrementer { next_pc: 0x1000 }
            ))
        ));
        cpu.enter_pending_exception().unwrap();
        assert_eq!(cpu.state.hsrr0, 0x1000);
        assert_eq!(cpu.state.msr, PPC_MSR_SF | PPC_MSR_HV);
    }

    #[test]
    fn hypervisor_decrementer_spr_is_privileged_and_round_trips() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 8);
        let spr = PPC_SPR_HYPERVISOR_DECREMENTER as u32;
        let spr_fields = ((spr >> 5) << 11) | ((spr & 0x1F) << 16);
        put_instruction(
            &mut memory,
            0x1000,
            (31 << 26) | (3 << 21) | spr_fields | (339 << 1),
        );
        put_instruction(
            &mut memory,
            0x1004,
            (31 << 26) | (4 << 21) | spr_fields | (467 << 1),
        );
        let mut cpu = PpcInterpreter::default();
        cpu.state.pc = 0x1000;
        cpu.state.msr = PPC_MSR_HV;
        cpu.set_hypervisor_decrementer(0x1234_5678);
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.gpr[3], 0x1234_5678);
        cpu.state.gpr[4] = 0x7654_3210;
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.hypervisor_decrementer, 0x7654_3210);
    }

    #[test]
    fn maintenance_and_thermal_interrupts_use_xenon_vectors() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        put_instruction(&mut memory, 0x1000, 0x6000_0000);
        let mut maintenance_cpu = PpcInterpreter::default();
        maintenance_cpu.state.pc = 0x1000;
        maintenance_cpu.state.msr |= PPC_MSR_EE;
        maintenance_cpu.request_maintenance_interrupt();
        assert!(matches!(
            maintenance_cpu.step(&mut memory),
            Err(PpcError::PendingException(PpcException::Maintenance {
                next_pc: 0x1000,
            }))
        ));
        maintenance_cpu.enter_pending_exception().unwrap();
        assert_eq!(maintenance_cpu.state.pc, PPC_MAINTENANCE_VECTOR);

        let mut thermal_cpu = PpcInterpreter::default();
        thermal_cpu.state.pc = 0x1000;
        thermal_cpu.state.msr |= PPC_MSR_EE;
        thermal_cpu.request_thermal_interrupt();
        assert!(matches!(
            thermal_cpu.step(&mut memory),
            Err(PpcError::PendingException(PpcException::Thermal {
                next_pc: 0x1000,
            }))
        ));
        thermal_cpu.enter_pending_exception().unwrap();
        assert_eq!(thermal_cpu.state.pc, PPC_THERMAL_VECTOR);
    }

    #[test]
    fn performance_monitor_interrupt_uses_ee_and_its_vector() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        put_instruction(&mut memory, 0x1000, 0x6000_0000);
        let mut cpu = vmx_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.msr |= PPC_MSR_EE;
        cpu.request_performance_monitor_interrupt();

        assert!(matches!(
            cpu.step(&mut memory),
            Err(PpcError::PendingException(
                PpcException::PerformanceMonitor { next_pc: 0x1000 }
            ))
        ));
        cpu.enter_pending_exception().unwrap();
        assert_eq!(cpu.state.pc, PPC_PERFORMANCE_MONITOR_VECTOR);
    }

    #[test]
    fn vpu_unavailable_and_assist_use_xenon_vectors() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        // VMX128 opcode group: MSR[VP] clear must raise VPU unavailable.
        put_instruction(&mut memory, 0x1000, 0x1000_0000);
        let mut cpu = PpcInterpreter::default();
        cpu.state.pc = 0x1000;
        assert!(matches!(
            cpu.step(&mut memory),
            Err(PpcError::PendingException(
                PpcException::AltivecUnavailable {
                    instruction_pc: 0x1000
                }
            ))
        ));
        cpu.enter_pending_exception().unwrap();
        assert_eq!(cpu.state.pc, PPC_ALTIVEC_UNAVAILABLE_VECTOR);

        assert_eq!(
            cpu.raise_vector_assist(0x1008),
            PpcException::VectorAssist {
                instruction_pc: 0x1008
            }
        );
        cpu.enter_pending_exception().unwrap();
        assert_eq!(cpu.state.pc, PPC_VECTOR_ASSIST_VECTOR);
    }

    #[test]
    fn external_interrupt_remains_asserted_until_controller_clears_line() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 8);
        put_instruction(&mut memory, 0x1000, 0x6000_0000);
        put_instruction(&mut memory, 0x1004, 0x6000_0000);
        let mut cpu = PpcInterpreter::default();
        cpu.state.pc = 0x1000;
        cpu.state.msr |= PPC_MSR_EE | PPC_MSR_ME;
        cpu.request_external_interrupt();

        assert!(matches!(
            cpu.step(&mut memory),
            Err(PpcError::PendingException(
                PpcException::ExternalInterrupt { .. }
            ))
        ));
        cpu.enter_pending_exception().unwrap();
        cpu.state.msr |= PPC_MSR_EE;
        cpu.state.pc = 0x1004;
        assert!(matches!(
            cpu.step(&mut memory),
            Err(PpcError::PendingException(
                PpcException::ExternalInterrupt { next_pc: 0x1004 }
            ))
        ));
        cpu.enter_pending_exception().unwrap();
        cpu.clear_external_interrupt();
        cpu.state.msr |= PPC_MSR_EE;
        cpu.state.pc = 0x1004;
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.pc, 0x1008);
    }

    #[test]
    fn decrementer_wrap_requests_interrupt_only_when_ee_is_enabled() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        put_instruction(&mut memory, 0x1000, 0x6000_0000);
        let mut cpu = PpcInterpreter::default();
        cpu.state.pc = 0x1000;
        cpu.decrementer = 1;
        cpu.advance_decrementer(2);
        assert_eq!(cpu.decrementer, u32::MAX);

        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.pc, 0x1004);
        cpu.state.msr |= PPC_MSR_EE;
        assert!(matches!(
            cpu.step(&mut memory),
            Err(PpcError::PendingException(
                PpcException::DecrementerInterrupt { next_pc: 0x1004 }
            ))
        ));
        cpu.enter_pending_exception().unwrap();
        assert_eq!(cpu.state.srr0, 0x1004);
        assert_eq!(cpu.state.pc, PPC_DECREMENTER_VECTOR);
        assert!(cpu.decrementer_interrupt_pending);
        cpu.set_decrementer(1);
        assert_eq!(cpu.decrementer, 1);
        assert!(!cpu.decrementer_interrupt_pending);
    }

    #[test]
    fn sc_level_zero_surfaces_a_guest_system_call_without_advancing_pc() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        put_instruction(&mut memory, 0x1000, 0x4400_0002);
        let mut cpu = PpcInterpreter::default();
        cpu.state.pc = 0x1000;

        assert_eq!(
            cpu.step(&mut memory),
            Err(PpcError::SystemCall {
                pc: 0x1000,
                level: 0,
            })
        );
        assert_eq!(cpu.state.pc, 0x1000);
    }

    #[test]
    fn sc_level_two_surfaces_an_import_thunk_without_advancing_pc() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        put_instruction(&mut memory, 0x1000, 0x4400_0042);
        let mut cpu = PpcInterpreter::default();
        cpu.state.pc = 0x1000;

        assert_eq!(
            cpu.step(&mut memory),
            Err(PpcError::SystemCall {
                pc: 0x1000,
                level: 2,
            })
        );
        assert_eq!(cpu.state.pc, 0x1000);
    }

    #[test]
    fn vmx128_register_decode_reconstructs_split_extension_bits() {
        // Encode VD=0x7D, VA=0x72, VB=0x43 using the upstream VX128 layout.
        let instruction = (0x1D_u32 << 21)
            | (0x12_u32 << 16)
            | (0x03_u32 << 11)
            | (0x3_u32 << 2)
            | (0x1_u32 << 5)
            | (0x1_u32 << 10)
            | 0x2_u32;
        let decoded = super::decode_vmx128_register_fields(instruction);

        assert_eq!(decoded.vd, 0x7D);
        assert_eq!(decoded.va, 0x72);
        assert_eq!(decoded.vb, 0x43);
    }

    #[test]
    fn vmx128_register_decode_reaches_all_128_register_indices() {
        let instruction = (0x1F_u32 << 21)
            | (0x1F_u32 << 16)
            | (0x1F_u32 << 11)
            | (0x3_u32 << 2)
            | (0x1_u32 << 5)
            | (0x1_u32 << 10)
            | 0x3_u32;
        let decoded = super::decode_vmx128_register_fields(instruction);

        assert_eq!(decoded.vd, 0x7F);
        assert_eq!(decoded.va, 0x7F);
        assert_eq!(decoded.vb, 0x7F);
    }

    #[test]
    fn vmx_wrapping_add_and_subtract_cover_byte_halfword_and_word_lanes() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 24);
        let encode_vmx = |vd: u32, va: u32, vb: u32, xo: u32| {
            (4 << 26) | (vd << 21) | (va << 16) | (vb << 11) | xo
        };
        // vaddubm v3,v1,v2; vadduhm v4,v1,v2; vadduwm v5,v1,v2
        // vsububm v6,v1,v2; vsubuhm v7,v1,v2; vsubuwm v8,v1,v2
        for (index, (vd, xo)) in [
            (3, 0x000),
            (4, 0x040),
            (5, 0x080),
            (6, 0x400),
            (7, 0x440),
            (8, 0x480),
        ]
        .into_iter()
        .enumerate()
        {
            put_instruction(
                &mut memory,
                0x1000 + (index as u32 * 4),
                encode_vmx(vd, 1, 2, xo),
            );
        }

        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.vr[1] = [
            0xFF, 0x00, 0x7F, 0x80, 0x01, 0x02, 0xFE, 0xFF, 0x10, 0x20, 0x30, 0x40, 0x50, 0x60,
            0x70, 0x80,
        ];
        cpu.state.vr[2] = [
            0x01, 0xFF, 0x01, 0x80, 0xFF, 0xFE, 0x02, 0x01, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06,
            0x07, 0x08,
        ];

        for _ in 0..6 {
            cpu.step(&mut memory).unwrap();
        }

        assert_eq!(
            cpu.state.vr[3],
            [
                0x00, 0xFF, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66,
                0x77, 0x88,
            ]
        );
        assert_eq!(
            cpu.state.vr[4],
            [
                0x00, 0xFF, 0x81, 0x00, 0x01, 0x00, 0x01, 0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66,
                0x77, 0x88,
            ]
        );
        assert_eq!(
            cpu.state.vr[5],
            [
                0x00, 0xFF, 0x81, 0x00, 0x01, 0x01, 0x01, 0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66,
                0x77, 0x88,
            ]
        );
        assert_eq!(
            cpu.state.vr[6],
            [
                0xFE, 0x01, 0x7E, 0x00, 0x02, 0x04, 0xFC, 0xFE, 0x0F, 0x1E, 0x2D, 0x3C, 0x4B, 0x5A,
                0x69, 0x78,
            ]
        );
        assert_eq!(
            cpu.state.vr[7],
            [
                0xFD, 0x01, 0x7E, 0x00, 0x01, 0x04, 0xFC, 0xFE, 0x0F, 0x1E, 0x2D, 0x3C, 0x4B, 0x5A,
                0x69, 0x78,
            ]
        );
        assert_eq!(
            cpu.state.vr[8],
            [
                0xFD, 0x01, 0x7E, 0x00, 0x01, 0x04, 0xFC, 0xFE, 0x0F, 0x1E, 0x2D, 0x3C, 0x4B, 0x5A,
                0x69, 0x78,
            ]
        );
        assert_eq!(cpu.state.pc, 0x1018);
    }

    #[test]
    fn vmx_logical_operations_preserve_guest_byte_order() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 20);
        let encode_vmx = |vd: u32, va: u32, vb: u32, xo: u32| {
            (4 << 26) | (vd << 21) | (va << 16) | (vb << 11) | xo
        };
        // vand, vandc, vor, vxor and vnor
        for (index, (vd, xo)) in [(3, 0x404), (4, 0x444), (5, 0x484), (6, 0x4C4), (7, 0x504)]
            .into_iter()
            .enumerate()
        {
            put_instruction(
                &mut memory,
                0x1000 + (index as u32 * 4),
                encode_vmx(vd, 1, 2, xo),
            );
        }

        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.vr[1] = [
            0xF0, 0xCC, 0xAA, 0x55, 0x0F, 0x33, 0xFF, 0x00, 0x12, 0x34, 0x56, 0x78, 0x9A, 0xBC,
            0xDE, 0xF0,
        ];
        cpu.state.vr[2] = [
            0x0F, 0x0F, 0x55, 0xAA, 0xF0, 0x33, 0x0F, 0xFF, 0x21, 0x43, 0x65, 0x87, 0xA9, 0xCB,
            0xED, 0x0F,
        ];

        for _ in 0..5 {
            cpu.step(&mut memory).unwrap();
        }

        assert_eq!(
            cpu.state.vr[3],
            [
                0x00, 0x0C, 0x00, 0x00, 0x00, 0x33, 0x0F, 0x00, 0x00, 0x00, 0x44, 0x00, 0x88, 0x88,
                0xCC, 0x00
            ]
        );
        assert_eq!(
            cpu.state.vr[4],
            [
                0xF0, 0xC0, 0xAA, 0x55, 0x0F, 0x00, 0xF0, 0x00, 0x12, 0x34, 0x12, 0x78, 0x12, 0x34,
                0x12, 0xF0
            ]
        );
        assert_eq!(
            cpu.state.vr[5],
            [
                0xFF, 0xCF, 0xFF, 0xFF, 0xFF, 0x33, 0xFF, 0xFF, 0x33, 0x77, 0x77, 0xFF, 0xBB, 0xFF,
                0xFF, 0xFF
            ]
        );
        assert_eq!(
            cpu.state.vr[6],
            [
                0xFF, 0xC3, 0xFF, 0xFF, 0xFF, 0x00, 0xF0, 0xFF, 0x33, 0x77, 0x33, 0xFF, 0x33, 0x77,
                0x33, 0xFF
            ]
        );
        assert_eq!(
            cpu.state.vr[7],
            [
                0x00, 0x30, 0x00, 0x00, 0x00, 0xCC, 0x00, 0x00, 0xCC, 0x88, 0x88, 0x00, 0x44, 0x00,
                0x00, 0x00
            ]
        );
        assert_eq!(cpu.state.pc, 0x1014);
    }

    #[test]
    fn addi_uses_zero_when_ra_is_zero_and_sign_extends_immediate() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 16);
        // addi r3, r0, -1
        put_instruction(&mut memory, 0x1000, (14 << 26) | (3 << 21) | 0xFFFF);
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;

        cpu.step(&mut memory).unwrap();

        assert_eq!(cpu.state.gpr[3], u64::MAX);
        assert_eq!(cpu.state.pc, 0x1004);
    }

    #[test]
    fn ori_uses_rs_as_source_and_ra_as_destination() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 16);
        put_instruction(
            &mut memory,
            0x1000,
            (24 << 26) | (4 << 21) | (5 << 16) | 0x00FF,
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.gpr[4] = 0x1200;

        cpu.step(&mut memory).unwrap();

        assert_eq!(cpu.state.gpr[5], 0x12FF);
        assert_eq!(cpu.state.pc, 0x1004);
    }

    #[test]
    fn cache_hints_and_eieio_advance_without_touching_state_or_memory() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 64);
        // dcbst, dcbf, dcbtst, dcbt, icbi (all "ra=0, rb=4") and eieio.
        for (slot, xo) in [54_u32, 86, 246, 278, 982, 854].into_iter().enumerate() {
            put_instruction(
                &mut memory,
                0x1000 + slot as u32 * 4,
                (31 << 26) | (4 << 11) | (xo << 1),
            );
        }
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        // The hint's address is not even mapped: hints never fault.
        cpu.state.gpr[4] = 0xFFFF_0000;
        let before = cpu.state.gpr;
        for _ in 0..6 {
            cpu.step(&mut memory).unwrap();
        }
        assert_eq!(cpu.state.pc, 0x1018);
        assert_eq!(cpu.state.gpr, before);
    }

    #[test]
    fn indexed_doubleword_and_sign_extending_word_forms_work() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 0x100);
        let xform = |rt: u32, ra: u32, rb: u32, xo: u32| {
            (31 << 26) | (rt << 21) | (ra << 16) | (rb << 11) | (xo << 1)
        };
        memory
            .write_u64_be(GuestAddress(0x1080), 0x0102_0304_0506_0708)
            .unwrap();
        memory
            .write_u32_be(GuestAddress(0x1090), 0xFFFF_FFFE)
            .unwrap();
        // ldx r3,r4,r5; lwax r7,r4,r8; stdx r3,r4,r9;
        // ldux r6,r11,r5; lwaux r10,r12,r8; stdux r3,r13,r9.
        let program = [
            xform(3, 4, 5, 21),
            xform(7, 4, 8, 341),
            xform(3, 4, 9, 149),
            xform(6, 11, 5, 53),
            xform(10, 12, 8, 373),
            xform(3, 13, 9, 181),
        ];
        for (slot, word) in program.into_iter().enumerate() {
            put_instruction(&mut memory, 0x1000 + slot as u32 * 4, word);
        }
        let mut cpu = PpcInterpreter::default();
        cpu.state.pc = 0x1000;
        for register in [4, 11, 12, 13] {
            cpu.state.gpr[register] = 0x1000;
        }
        cpu.state.gpr[5] = 0x80;
        cpu.state.gpr[8] = 0x90;
        cpu.state.gpr[9] = 0xA0;
        for _ in 0..program.len() {
            cpu.step(&mut memory).unwrap();
        }
        assert_eq!(cpu.state.gpr[3], 0x0102_0304_0506_0708);
        assert_eq!(cpu.state.gpr[6], 0x0102_0304_0506_0708);
        // lwax / lwaux sign-extend the word 0xFFFFFFFE to -2.
        assert_eq!(cpu.state.gpr[7], (-2_i64) as u64);
        assert_eq!(cpu.state.gpr[10], (-2_i64) as u64);
        assert_eq!(
            memory.read_u64_be(GuestAddress(0x10A0)),
            Ok(0x0102_0304_0506_0708)
        );
        // The update forms wrote the effective address back into RA.
        assert_eq!(cpu.state.gpr[11], 0x1080);
        assert_eq!(cpu.state.gpr[12], 0x1090);
        assert_eq!(cpu.state.gpr[13], 0x10A0);
        // An update load whose RA is also RT is an illegal form.
        put_instruction(&mut memory, 0x1018, xform(4, 4, 5, 53));
        assert!(matches!(
            cpu.step(&mut memory),
            Err(PpcError::PendingException(_))
        ));
    }

    #[test]
    fn byte_and_halfword_load_store_preserve_big_endian_semantics() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 32);
        // lbz r3,0(r4); lhz r5,2(r4); lha r6,4(r4); stb r3,6(r4); sth r5,8(r4)
        put_instruction(&mut memory, 0x1000, (34 << 26) | (3 << 21) | (4 << 16));
        put_instruction(&mut memory, 0x1004, (40 << 26) | (5 << 21) | (4 << 16) | 2);
        put_instruction(&mut memory, 0x1008, (42 << 26) | (6 << 21) | (4 << 16) | 2);
        put_instruction(&mut memory, 0x100C, (38 << 26) | (3 << 21) | (4 << 16) | 6);
        put_instruction(&mut memory, 0x1010, (44 << 26) | (5 << 21) | (4 << 16) | 8);
        memory.write_u8(GuestAddress(0x1014), 0xAB).unwrap();
        memory.write_u8(GuestAddress(0x1016), 0xFF).unwrap();
        memory.write_u8(GuestAddress(0x1017), 0x80).unwrap();

        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.gpr[4] = 0x1014;

        for _ in 0..5 {
            cpu.step(&mut memory).unwrap();
        }

        assert_eq!(cpu.state.gpr[3], 0xAB);
        assert_eq!(cpu.state.gpr[5], 0xFF80);
        assert_eq!(cpu.state.gpr[6], (-128_i64) as u64);
        assert_eq!(memory.read_u8(GuestAddress(0x101A)), Ok(0xAB));
        assert_eq!(memory.read_u8(GuestAddress(0x101C)), Ok(0xFF));
        assert_eq!(memory.read_u8(GuestAddress(0x101D)), Ok(0x80));
        assert_eq!(cpu.state.pc, 0x1014);
    }

    #[test]
    fn relative_branch_updates_pc_and_link_register() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 16);
        // b +8, LK=1
        put_instruction(&mut memory, 0x1000, (18 << 26) | (2 << 2) | 1);
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;

        cpu.step(&mut memory).unwrap();

        assert_eq!(cpu.state.pc, 0x1008);
        assert_eq!(cpu.state.lr, 0x1004);
    }

    #[test]
    fn bdnz_tests_only_the_low_32_bits_of_ctr() {
        let mut memory = GuestMemory::new(GuestAddress(0), 0x2000);
        // 0x1000: bdnz 0x1000 (branches to itself while CTR's low word is non-zero).
        put_instruction(&mut memory, 0x1000, 0x4200_0000);
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.ctr = 0x1_0000_0001; // decrements to 0x1_0000_0000: low word zero.
        cpu.step(&mut memory).unwrap();
        assert_eq!(
            cpu.state.pc, 0x1004,
            "the loop ends: the low 32 bits are zero"
        );
        cpu.state.pc = 0x1000;
        cpu.state.ctr = 0x1_0000_0002;
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.pc, 0x1000);
    }

    #[test]
    fn cmpwi_sets_equal_condition_and_beq_branches() {
        let mut memory = GuestMemory::new(GuestAddress(0), 0x2000);
        // cmpwi cr0,r3,7
        put_instruction(&mut memory, 0x1000, (11 << 26) | (3 << 16) | 7);
        // beq cr0,+8: BO=12, BI=2
        put_instruction(
            &mut memory,
            0x1004,
            (16 << 26) | (12 << 21) | (2 << 16) | (2 << 2),
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.gpr[3] = 7;

        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.cr[0] & 0x0E, 0b0010);
        cpu.step(&mut memory).unwrap();

        assert_eq!(cpu.state.pc, 0x100C);
    }

    #[test]
    fn bdnz_decrements_ctr_and_branches_until_zero() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 16);
        // bdnz +8 (BO=16, BI ignored)
        put_instruction(&mut memory, 0x1000, (16 << 26) | (16 << 21) | (2 << 2));
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.ctr = 2;

        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.pc, 0x1008);
        assert_eq!(cpu.state.ctr, 1);

        cpu.state.pc = 0x1000;
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.pc, 0x1004);
        assert_eq!(cpu.state.ctr, 0);
    }

    #[test]
    fn bclr_branches_to_aligned_lr_and_sets_link_after_target_capture() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 16);
        // bclrl with BO=20 (ignore CR and CTR), XO=16.
        put_instruction(&mut memory, 0x1000, (19 << 26) | (20 << 21) | (16 << 1) | 1);
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.lr = 0x1237;

        cpu.step(&mut memory).unwrap();

        assert_eq!(cpu.state.pc, 0x1234);
        assert_eq!(cpu.state.lr, 0x1004);
    }

    #[test]
    fn add_and_subf_execute_x_form_arithmetic() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 16);
        // add r5,r3,r4
        put_instruction(
            &mut memory,
            0x1000,
            (31 << 26) | (5 << 21) | (3 << 16) | (4 << 11) | (266 << 1),
        );
        // subf r6,r3,r4 => r4-r3
        put_instruction(
            &mut memory,
            0x1004,
            (31 << 26) | (6 << 21) | (3 << 16) | (4 << 11) | (40 << 1),
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.gpr[3] = 7;
        cpu.state.gpr[4] = 12;

        cpu.step(&mut memory).unwrap();
        cpu.step(&mut memory).unwrap();

        assert_eq!(cpu.state.gpr[5], 19);
        assert_eq!(cpu.state.gpr[6], 5);
    }

    #[test]
    fn addc_and_subfc_update_carry_and_record_result() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 8);
        // addc r5,r3,r4
        put_instruction(
            &mut memory,
            0x1000,
            (31 << 26) | (5 << 21) | (3 << 16) | (4 << 11) | (10 << 1),
        );
        // subfc r6,r3,r4 => r4-r3
        put_instruction(
            &mut memory,
            0x1004,
            (31 << 26) | (6 << 21) | (3 << 16) | (4 << 11) | (8 << 1),
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.gpr[3] = u64::MAX;
        cpu.state.gpr[4] = 1;
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.gpr[5], 0);
        assert_ne!(cpu.state.xer & (1 << 29), 0);
        cpu.state.gpr[3] = 1;
        cpu.state.gpr[4] = 5;
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.gpr[6], 4);
        assert_ne!(cpu.state.xer & (1 << 29), 0);
    }

    #[test]
    fn multiply_high_operations_use_full_width_intermediate_products() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 16);
        let encode = |rt: u32, ra: u32, rb: u32, xo: u32| {
            (31 << 26) | (rt << 21) | (ra << 16) | (rb << 11) | (xo << 1)
        };
        put_instruction(&mut memory, 0x1000, encode(5, 3, 4, 11)); // mulhwu
        put_instruction(&mut memory, 0x1004, encode(6, 3, 4, 75)); // mulhw
        put_instruction(&mut memory, 0x1008, encode(7, 3, 4, 9)); // mulhdu
        put_instruction(&mut memory, 0x100C, encode(8, 3, 4, 73)); // mulhd

        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.gpr[3] = u32::MAX as u64;
        cpu.state.gpr[4] = u32::MAX as u64;
        for _ in 0..2 {
            cpu.step(&mut memory).unwrap();
        }
        assert_eq!(cpu.state.gpr[5], 0xFFFF_FFFE);
        assert_eq!(cpu.state.gpr[6], 0);

        // mulhw writes the signed high-word result sign-extended to 64 bits.
        cpu.state.pc = 0x1004;
        cpu.state.gpr[3] = (-2_i64) as u64;
        cpu.state.gpr[4] = 1;
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.gpr[6], u64::MAX);

        cpu.state.pc = 0x1008;
        cpu.state.gpr[3] = u64::MAX;
        cpu.state.gpr[4] = u64::MAX;
        for _ in 0..2 {
            cpu.step(&mut memory).unwrap();
        }
        assert_eq!(cpu.state.gpr[7], u64::MAX - 1);
        assert_eq!(cpu.state.gpr[8], 0);
    }

    #[test]
    fn divide_instructions_distinguish_word_doubleword_and_overflow_forms() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 28);
        // divdu r5,r3,r4; divd r6,r3,r4; divwu r7,r3,r4; divw r8,r3,r4
        let encode = |rt: u32, xo: u32| (31 << 26) | (rt << 21) | (3 << 16) | (4 << 11) | (xo << 1);
        put_instruction(&mut memory, 0x1000, encode(5, 457));
        put_instruction(&mut memory, 0x1004, encode(6, 489));
        put_instruction(&mut memory, 0x1008, encode(7, 459));
        put_instruction(&mut memory, 0x100C, encode(8, 491));

        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.gpr[3] = 0x1_0000_0000;
        cpu.state.gpr[4] = 2;
        for _ in 0..4 {
            cpu.step(&mut memory).unwrap();
        }
        assert_eq!(cpu.state.gpr[5], 0x8000_0000);
        assert_eq!(cpu.state.gpr[6], 0x8000_0000);
        assert_eq!(cpu.state.gpr[7], 0);
        assert_eq!(cpu.state.gpr[8], 0);

        // divd overflow: signed minimum divided by -1 with OE set.
        put_instruction(&mut memory, 0x1010, encode(9, 489) | (1 << 10));
        put_instruction(&mut memory, 0x1014, encode(10, 459) | (1 << 10));
        put_instruction(&mut memory, 0x1018, encode(11, 491) | (1 << 10));
        cpu.state.pc = 0x1010;
        cpu.state.gpr[3] = i64::MIN as u64;
        cpu.state.gpr[4] = u64::MAX;
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.gpr[9], 0);
        assert_ne!(cpu.state.xer & (1 << 30), 0);
        assert_ne!(cpu.state.xer & (1 << 31), 0);

        // OE variants must decode separately; division by zero sets OV/SO.
        cpu.state.pc = 0x1014;
        cpu.state.gpr[3] = 123;
        cpu.state.gpr[4] = 0;
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.gpr[10], 0);
        assert_ne!(cpu.state.xer & (1 << 30), 0);

        // Signed 32-bit minimum divided by -1 is also an overflow case.
        cpu.state.pc = 0x1018;
        cpu.state.gpr[3] = i32::MIN as i64 as u64;
        cpu.state.gpr[4] = u64::MAX;
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.gpr[11], 0);
        assert_ne!(cpu.state.xer & (1 << 30), 0);
    }

    #[test]
    fn addme_addze_subfme_and_subfze_use_xer_carry() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 16);
        let encode = |rt: u32, ra: u32, xo: u32| (31 << 26) | (rt << 21) | (ra << 16) | (xo << 1);
        put_instruction(&mut memory, 0x1000, encode(5, 3, 234)); // addme r5,r3
        put_instruction(&mut memory, 0x1004, encode(6, 3, 202)); // addze r6,r3
        put_instruction(&mut memory, 0x1008, encode(7, 3, 232)); // subfme r7,r3
        put_instruction(&mut memory, 0x100C, encode(8, 3, 200)); // subfze r8,r3

        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.gpr[3] = 5;
        cpu.state.xer = 1 << 29; // CA=1

        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.gpr[5], 5); // 5 + 1 - 1

        cpu.state.xer |= 1 << 29;
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.gpr[6], 6); // 5 + 1

        cpu.state.xer |= 1 << 29;
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.gpr[7], !5_u64); // ~5 + 1 - 1

        cpu.state.xer |= 1 << 29;
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.gpr[8], !5_u64 + 1); // ~5 + 1
    }

    #[test]
    fn move_to_and_from_supported_special_purpose_registers() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 12);
        // mfspr r5,LR; mtspr LR,r6; mfspr r7,XER
        let encode_spr = |rt_rs: u32, spr: u32, xo: u32| {
            let low = spr & 0x1F;
            let high = (spr >> 5) & 0x1F;
            (31 << 26) | (rt_rs << 21) | (low << 16) | (high << 11) | (xo << 1)
        };
        put_instruction(&mut memory, 0x1000, encode_spr(5, 8, 339));
        put_instruction(&mut memory, 0x1004, encode_spr(6, 8, 467));
        put_instruction(&mut memory, 0x1008, encode_spr(7, 1, 339));

        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.lr = 0x1234_5678_9ABC_DEF0;
        cpu.state.gpr[6] = 0xFEDC_BA98_7654_3210;
        cpu.state.xer = 0xE000_0000;

        for _ in 0..3 {
            cpu.step(&mut memory).unwrap();
        }

        assert_eq!(cpu.state.gpr[5], 0x1234_5678_9ABC_DEF0);
        assert_eq!(cpu.state.lr, 0xFEDC_BA98_7654_3210);
        assert_eq!(cpu.state.gpr[7], 0xE000_0000);
    }

    #[test]
    fn condition_register_logic_updates_individual_bits() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        // crand bt=0, ba=0, bb=0
        put_instruction(&mut memory, 0x1000, (19 << 26) | (257 << 1));
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.cr[0] = 0b1000;
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.cr[0] & 0b1000, 0b1000);
    }

    #[test]
    fn indexed_loads_and_stores_support_update_forms() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 64);
        let encode_x = |rt: u32, ra: u32, rb: u32, xo: u32| {
            (31 << 26) | (rt << 21) | (ra << 16) | (rb << 11) | (xo << 1)
        };
        put_instruction(&mut memory, 0x1000, encode_x(5, 3, 4, 87)); // lbzx
        put_instruction(&mut memory, 0x1004, encode_x(6, 3, 7, 311)); // lhzux
        put_instruction(&mut memory, 0x1008, encode_x(8, 3, 4, 151)); // stwx
        put_instruction(&mut memory, 0x100C, encode_x(9, 3, 7, 183)); // stwux
        memory.write_u8(GuestAddress(0x1014), 0xAB).unwrap();
        memory.write_u16_be(GuestAddress(0x1018), 0x1234).unwrap();

        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.gpr[3] = 0x1010;
        cpu.state.gpr[4] = 4;
        cpu.state.gpr[7] = 8;
        cpu.state.gpr[8] = 0xCAFE_BABE;
        cpu.state.gpr[9] = 0xDEAD_BEEF;

        for _ in 0..4 {
            cpu.step(&mut memory).unwrap();
        }

        assert_eq!(cpu.state.gpr[5], 0xAB);
        assert_eq!(cpu.state.gpr[6], 0x1234);
        assert_eq!(memory.read_u32_be(GuestAddress(0x101C)), Ok(0xCAFE_BABE));
        assert_eq!(memory.read_u32_be(GuestAddress(0x1020)), Ok(0xDEAD_BEEF));
        assert_eq!(cpu.state.gpr[3], 0x1020);
    }

    #[test]
    fn indexed_update_load_rejects_invalid_base_destination_alias() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        // lhzux r3,r3,r4 (RA=RT is invalid for update loads).
        put_instruction(
            &mut memory,
            0x1000,
            (31 << 26) | (3 << 21) | (3 << 16) | (4 << 11) | (311 << 1),
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        assert_eq!(
            cpu.step(&mut memory),
            Err(PpcError::PendingException(PpcException::Program {
                instruction_pc: 0x1000,
                cause: PpcProgramExceptionCause::IllegalInstruction
            }))
        );
    }

    #[test]
    fn displacement_update_load_and_store_write_back_effective_address() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 64);
        // lwzu r5,4(r3); stwu r6,8(r3)
        put_instruction(&mut memory, 0x1000, (33 << 26) | (5 << 21) | (3 << 16) | 4);
        put_instruction(&mut memory, 0x1004, (37 << 26) | (6 << 21) | (3 << 16) | 8);
        memory
            .write_u32_be(GuestAddress(0x1014), 0x1234_5678)
            .unwrap();
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.gpr[3] = 0x1010;
        cpu.state.gpr[6] = 0xCAFE_BABE;

        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.gpr[5], 0x1234_5678);
        assert_eq!(cpu.state.gpr[3], 0x1014);
        cpu.step(&mut memory).unwrap();

        assert_eq!(memory.read_u32_be(GuestAddress(0x101C)), Ok(0xCAFE_BABE));
        assert_eq!(cpu.state.gpr[3], 0x101C);
    }

    #[test]
    fn rotate_shift_and_sign_extension_instructions_execute() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 32);
        // rlwimi r4,r3,8,8,15
        put_instruction(
            &mut memory,
            0x1000,
            (20 << 26) | (3 << 21) | (4 << 16) | (8 << 11) | (8 << 6) | (15 << 1),
        );
        // slw r5,r3,r6
        put_instruction(
            &mut memory,
            0x1004,
            (31 << 26) | (3 << 21) | (5 << 16) | (6 << 11) | (24 << 1),
        );
        // srawi r7,r8,4
        put_instruction(
            &mut memory,
            0x1008,
            (31 << 26) | (8 << 21) | (7 << 16) | (4 << 11) | (824 << 1),
        );
        // extsh r9,r10; cntlzw r11,r12
        put_instruction(
            &mut memory,
            0x100C,
            (31 << 26) | (10 << 21) | (9 << 16) | (922 << 1),
        );
        put_instruction(
            &mut memory,
            0x1010,
            (31 << 26) | (12 << 21) | (11 << 16) | (26 << 1),
        );

        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.gpr[3] = 0x1234_5678;
        cpu.state.gpr[4] = 0xA5A5_A5A5;
        cpu.state.gpr[6] = 4;
        cpu.state.gpr[8] = (-17_i64) as u64;
        cpu.state.gpr[10] = 0x8001;
        cpu.state.gpr[12] = 1;

        for _ in 0..5 {
            cpu.step(&mut memory).unwrap();
        }

        assert_eq!(cpu.state.gpr[4], 0xA556_A5A5);
        assert_eq!(cpu.state.gpr[5], 0x2345_6780);
        assert_eq!(cpu.state.gpr[7], (-2_i64) as u64);
        assert_ne!(cpu.state.xer & (1 << 29), 0);
        assert_eq!(cpu.state.gpr[9], 0xFFFF_FFFF_FFFF_8001);
        assert_eq!(cpu.state.gpr[11], 31);
    }

    #[test]
    fn lmw_and_stmw_transfer_register_ranges_in_big_endian_order() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 0x100);
        // lmw r28,0(r3); stmw r30,16(r3)
        put_instruction(&mut memory, 0x1000, (46 << 26) | (28 << 21) | (3 << 16));
        put_instruction(
            &mut memory,
            0x1004,
            (47 << 26) | (30 << 21) | (3 << 16) | 16,
        );
        for register in 28..32 {
            memory
                .write_u32_be(
                    GuestAddress(0x1020 + ((register - 28) * 4)),
                    0xA000_0000 | register,
                )
                .unwrap();
        }
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.gpr[3] = 0x1020;

        cpu.step(&mut memory).unwrap();
        for (register, value) in cpu.state.gpr.iter().enumerate().skip(28) {
            assert_eq!(*value, 0xA000_0000 | register as u64);
        }
        cpu.state.gpr[30] = 0x1122_3344;
        cpu.state.gpr[31] = 0x5566_7788;
        cpu.step(&mut memory).unwrap();

        assert_eq!(memory.read_u32_be(GuestAddress(0x1030)), Ok(0x1122_3344));
        assert_eq!(memory.read_u32_be(GuestAddress(0x1034)), Ok(0x5566_7788));
    }

    #[test]
    fn lmw_does_not_partially_update_registers_when_a_later_read_faults() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 8);
        put_instruction(&mut memory, 0x1000, (46 << 26) | (30 << 21) | (3 << 16));
        memory
            .write_u32_be(GuestAddress(0x1004), 0x1111_1111)
            .unwrap();
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.gpr[3] = 0x1004;
        cpu.state.gpr[30] = 0xAAAA_AAAA;
        cpu.state.gpr[31] = 0xBBBB_BBBB;

        assert_eq!(
            cpu.step(&mut memory),
            Err(PpcError::Memory(MemoryError::OutOfBounds))
        );
        assert_eq!(cpu.state.gpr[30], 0xAAAA_AAAA);
        assert_eq!(cpu.state.gpr[31], 0xBBBB_BBBB);
        assert_eq!(cpu.state.pc, 0x1000);
    }

    #[test]
    fn scalar_floating_point_arithmetic_and_compare_execute() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 16);
        // fadd f1,f2,f3; fadds f4,f2,f3
        put_instruction(
            &mut memory,
            0x1000,
            (63 << 26) | (1 << 21) | (2 << 16) | (3 << 11) | (21 << 1),
        );
        put_instruction(
            &mut memory,
            0x1004,
            (59 << 26) | (4 << 21) | (2 << 16) | (3 << 11) | (21 << 1),
        );
        // fmul f5,f2,f4; fcmpo cr2,f1,f3
        put_instruction(
            &mut memory,
            0x1008,
            (63 << 26) | (5 << 21) | (2 << 16) | (4 << 6) | (25 << 1),
        );
        put_instruction(
            &mut memory,
            0x100C,
            (63 << 26) | (2 << 23) | (1 << 16) | (3 << 11) | (32 << 1),
        );

        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.fpr[2] = 1.5;
        cpu.state.fpr[3] = 2.25;

        for _ in 0..4 {
            cpu.step(&mut memory).unwrap();
        }

        assert_eq!(cpu.state.fpr[1], 3.75);
        assert_eq!(cpu.state.fpr[4], (3.75_f32) as f64);
        assert_eq!(cpu.state.fpr[5], 5.625);
        assert_eq!(cpu.state.cr[2], 0b0100);
        assert_eq!(cpu.state.fpscr & 0x0001_F000, 0x0000_4000); // FPRF: greater
    }

    #[test]
    fn frsp_classifies_single_precision_denormals_in_fprf() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        // frsp f1,f2
        put_instruction(
            &mut memory,
            0x1000,
            (63 << 26) | (1 << 21) | (2 << 11) | (12 << 1),
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.fpr[2] = f32::from_bits(1) as f64;

        cpu.step(&mut memory).unwrap();

        assert_eq!(cpu.state.fpr[1], f32::from_bits(1) as f64);
        assert_eq!(cpu.state.fpscr & 0x0001_F000, 0x0001_4000); // positive single denormal
    }

    #[test]
    fn stfs_uses_fpscr_rounding_without_changing_fpscr() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 8);
        // stfs f1,4(r3)
        put_instruction(&mut memory, 0x1000, (52 << 26) | (1 << 21) | (3 << 16) | 4);
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.gpr[3] = 0x1000;
        cpu.state.fpr[1] = 1.0 + 2.0_f64.powi(-24);
        cpu.state.fpscr = 0b10; // toward +infinity

        cpu.step(&mut memory).unwrap();

        assert_eq!(
            memory.read_u32_be(GuestAddress(0x1004)).unwrap(),
            f32::from_bits(0x3F80_0001).to_bits()
        );
        assert_eq!(cpu.state.fpscr, 0b10); // stores do not update FPSCR
    }

    #[test]
    fn stfsx_uses_fpscr_rounding_for_indexed_stores() {
        let mut memory = GuestMemory::new(GuestAddress(0), 0x2000);
        // stfsx f1,r0,r2
        put_instruction(
            &mut memory,
            0x1000,
            (31 << 26) | (1 << 21) | (2 << 11) | (663 << 1),
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.gpr[2] = 0x1004;
        cpu.state.fpr[1] = 1.0 + 2.0_f64.powi(-24);
        cpu.state.fpscr = 0b10;

        cpu.step(&mut memory).unwrap();

        assert_eq!(
            memory.read_u32_be(GuestAddress(0x1004)).unwrap(),
            f32::from_bits(0x3F80_0001).to_bits()
        );
        assert_eq!(cpu.state.fpscr, 0b10);
    }

    #[test]
    fn single_precision_load_and_store_preserve_signaling_nan_payloads() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 16);
        // lfs f1,4(r3); stfs f1,12(r3)
        put_instruction(&mut memory, 0x1000, (48 << 26) | (1 << 21) | (3 << 16) | 4);
        put_instruction(&mut memory, 0x1008, (52 << 26) | (1 << 21) | (3 << 16) | 12);
        memory
            .write_u32_be(GuestAddress(0x1004), 0x7F80_0001)
            .unwrap();
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.gpr[3] = 0x1000;

        cpu.step(&mut memory).unwrap();
        assert!(PpcInterpreter::is_signaling_nan(cpu.state.fpr[1]));
        cpu.state.pc = 0x1008;
        cpu.step(&mut memory).unwrap();
        assert_eq!(
            memory.read_u32_be(GuestAddress(0x100C)).unwrap(),
            0x7F80_0001
        );
    }

    #[test]
    fn single_precision_arithmetic_rounds_operands_before_execution() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        // fadds f1,f2,f3
        put_instruction(
            &mut memory,
            0x1000,
            (59 << 26) | (1 << 21) | (2 << 16) | (3 << 11) | (21 << 1),
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.fpr[2] = 1.0 + 2.0_f64.powi(-24);
        cpu.state.fpr[3] = 2.0_f64.powi(-24);

        cpu.step(&mut memory).unwrap();

        // FRA rounds to 1.0f before adding FRB; the exact single-precision
        // result is therefore the halfway value, which rounds to 1.0f.
        assert_eq!(cpu.state.fpr[1].to_bits(), 1.0_f64.to_bits());
    }

    #[test]
    fn single_precision_nan_result_does_not_raise_inexact() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        // fadds f1,f2,f3
        put_instruction(
            &mut memory,
            0x1000,
            (59 << 26) | (1 << 21) | (2 << 16) | (3 << 11) | (21 << 1),
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.fpr[2] = f64::NAN;
        cpu.state.fpr[3] = 1.0;

        cpu.step(&mut memory).unwrap();

        assert!(cpu.state.fpr[1].is_nan());
        assert_eq!(cpu.state.fpscr & ((1 << 17) | (1 << 25)), 0);

        // A signaling NaN can be quieted by the binary32 operand conversion,
        // but VXSNAN must still be raised from the original FPR bit pattern.
        cpu.state.pc = 0x1000;
        cpu.state.fpscr = 0;
        cpu.state.fpr[2] = f64::from_bits(0x7FF0_0000_0000_0001);
        cpu.step(&mut memory).unwrap();
        assert_ne!(cpu.state.fpscr & (1 << 24), 0); // VXSNAN
        assert_ne!(cpu.state.fpscr & (1 << 29), 0); // VX summary
        assert_eq!(cpu.state.fpscr & ((1 << 17) | (1 << 25)), 0);
    }

    #[test]
    fn double_precision_arithmetic_updates_inexact_and_obeys_rounding_mode() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        // fadd f1,f2,f3
        put_instruction(
            &mut memory,
            0x1000,
            (63 << 26) | (1 << 21) | (2 << 16) | (3 << 11) | (21 << 1),
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.fpr[2] = 1.0;
        cpu.state.fpr[3] = 2.0_f64.powi(-53);

        // Nearest-even retains 1.0, but the discarded addend is inexact.
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.fpr[1], 1.0);
        assert_ne!(cpu.state.fpscr & (1 << 17), 0); // FI
        assert_ne!(cpu.state.fpscr & (1 << 25), 0); // XX
        assert_eq!(cpu.state.fpscr & (1 << 18), 0); // FR: rounded down

        // Toward +infinity must advance to the next representable binary64.
        cpu.state.pc = 0x1000;
        cpu.state.fpscr = 0b10;
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.fpr[1].to_bits(), 1.0_f64.to_bits() + 1);
        assert_ne!(cpu.state.fpscr & (1 << 18), 0); // FR: rounded up
        assert_ne!(cpu.state.fpscr & (1 << 17), 0); // FI
    }

    #[test]
    fn floating_point_move_record_form_updates_fprf_without_exceptions() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        // fabs. f1,f2
        put_instruction(
            &mut memory,
            0x1000,
            (63 << 26) | (1 << 21) | (2 << 11) | (264 << 1) | 1,
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.fpr[2] = -2.5;
        cpu.state.fpscr = 0xA000_0000;

        cpu.step(&mut memory).unwrap();

        assert_eq!(cpu.state.fpr[1], 2.5);
        assert_eq!(cpu.state.fpscr & 0x0001_F000, 0x0000_4000); // positive normal
        assert_eq!(cpu.state.fpscr & 0xE600_0000, 0xA000_0000); // exception state unchanged
        assert_eq!(cpu.state.cr[1], 0x0A); // CR1 summary copied from FPSCR

        // Signaling NaNs remain signaling through a sign-only move, so their
        // FPRF class is the architectural signaling-NaN class (0x00).
        cpu.state.pc = 0x1000;
        cpu.state.fpr[2] = f64::from_bits(0x7FF0_0000_0000_0001);
        cpu.state.fpscr = 0x0000_4000;
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.fpscr & 0x0001_F000, 0);
        assert_eq!(cpu.state.fpscr & 0xE600_0000, 0);
    }

    #[test]
    fn floating_point_select_updates_fprf_without_raising_exceptions() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        // fsel. f1,f2,f3,f4
        put_instruction(
            &mut memory,
            0x1000,
            (63 << 26) | (1 << 21) | (2 << 16) | (3 << 11) | (4 << 6) | (23 << 1) | 1,
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.fpr[2] = f64::NAN;
        cpu.state.fpr[3] = -0.0;
        cpu.state.fpr[4] = 3.0;

        cpu.step(&mut memory).unwrap();

        assert_eq!(cpu.state.fpr[1].to_bits(), (-0.0_f64).to_bits());
        assert_eq!(cpu.state.fpscr & 0x0001_F000, 0x0001_2000); // negative zero
        assert_eq!(cpu.state.fpscr & 0xE000_0000, 0); // no FX/FEX/VX

        // The single-precision fsel. form also copies FPSCR[0:3] to CR1.
        put_instruction(
            &mut memory,
            0x1000,
            (63 << 26) | (1 << 21) | (2 << 16) | (3 << 11) | (4 << 6) | (23 << 1) | 1,
        );
        cpu.state.pc = 0x1000;
        cpu.state.fpscr = 0xF000_0280; // Seed FX/FEX/VX/OX for the CR1 copy check
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.cr[1], 0x0F); // FX, FEX, VX and OX
        assert_eq!(cpu.state.fpr[1].to_bits(), (-0.0_f64).to_bits());
    }

    #[test]
    fn floating_point_record_form_copies_fpscr_summary_to_cr1() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        // fadd. f1,f2,f3
        put_instruction(
            &mut memory,
            0x1000,
            (63 << 26) | (1 << 21) | (2 << 16) | (3 << 11) | (21 << 1) | 1,
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.fpr[2] = 1.0;
        cpu.state.fpr[3] = 2.0;
        cpu.state.fpscr = 0xB000_0040; // OX + OE keep FEX asserted without VX

        cpu.step(&mut memory).unwrap();

        assert_eq!(cpu.state.fpr[1], 3.0);
        assert_eq!(cpu.state.cr[1], 0x0D);
    }

    #[test]
    fn mffs_and_mtfsf_transfer_the_raw_fpscr_word() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 8);
        // mffs f1; mtfsf 0xFF,f1
        put_instruction(&mut memory, 0x1000, (63 << 26) | (1 << 21) | (583 << 1));
        put_instruction(
            &mut memory,
            0x1004,
            (63 << 26) | (0xFF << 17) | (1 << 11) | (711 << 1),
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.fpscr = 0xA123_4567;

        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.fpr[1].to_bits(), 0x0000_0000_A123_4567);
        cpu.state.fpscr = 0;

        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.fpscr, 0xA123_4567);
    }

    #[test]
    fn fcfid_converts_raw_signed_integer_with_fpscr_rounding() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        // fcfid f1,f2
        put_instruction(
            &mut memory,
            0x1000,
            (63 << 26) | (1 << 21) | (2 << 11) | (846 << 1),
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.fpr[2] = f64::from_bits(9_007_199_254_740_993);

        cpu.state.fpscr = 0;
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.fpr[1], 9_007_199_254_740_992.0);
        assert_ne!(cpu.state.fpscr & (1 << 17), 0); // FI
        assert_eq!(cpu.state.fpscr & (1 << 18), 0); // rounded toward zero

        cpu.state.pc = 0x1000;
        cpu.state.fpscr = 0b10; // toward +infinity
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.fpr[1], 9_007_199_254_740_994.0);
        assert_ne!(cpu.state.fpscr & (1 << 18), 0); // FR
        assert_ne!(cpu.state.fpscr & (1 << 17), 0); // FI
    }

    #[test]
    fn fpscr_field_instructions_read_write_and_clear_fields() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 16);
        let encode_mtfsfi = |bf: u32, imm: u32| (63 << 26) | (bf << 23) | (imm << 12) | (134 << 1);
        let encode_mcrfs =
            |crfd: u32, crfs: u32| (63 << 26) | (crfd << 23) | (crfs << 18) | (64 << 1);
        put_instruction(&mut memory, 0x1000, encode_mtfsfi(0, 0xA));
        put_instruction(&mut memory, 0x1004, encode_mtfsfi(7, 0x5));
        put_instruction(&mut memory, 0x1008, encode_mcrfs(3, 0));
        put_instruction(&mut memory, 0x100C, encode_mcrfs(4, 7));

        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        for _ in 0..4 {
            cpu.step(&mut memory).unwrap();
        }

        assert_eq!(cpu.state.cr[3], 0x8); // FX and OX; VX summary is derived, not writable
        assert_eq!(cpu.state.cr[4], 0x5);
        assert_eq!(cpu.state.fpscr & 0xF000_0000, 0);
        assert_eq!(cpu.state.fpscr & 0xF, 0x5);
    }

    #[test]
    fn mcrfs_clears_only_exception_bits_and_recomputes_summaries() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 28);
        let encode_mcrfs =
            |crfd: u32, crfs: u32| (63 << 26) | (crfd << 23) | (crfs << 18) | (64 << 1);
        let encode_mtfsb = |bit: u32, xo: u32| (63 << 26) | (bit << 21) | (xo << 1);
        put_instruction(&mut memory, 0x1000, encode_mcrfs(0, 0));
        put_instruction(&mut memory, 0x1004, encode_mtfsb(1, 70)); // cannot clear FEX
        put_instruction(&mut memory, 0x1008, encode_mtfsb(2, 70)); // cannot clear VX
        put_instruction(&mut memory, 0x100C, encode_mcrfs(1, 1));
        put_instruction(&mut memory, 0x1010, encode_mtfsb(1, 38)); // cannot set FEX
        put_instruction(&mut memory, 0x1014, encode_mtfsb(2, 38)); // cannot set VX
        put_instruction(&mut memory, 0x1018, encode_mcrfs(2, 3));

        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.fpscr = (1 << 31)
            | (1 << 30)
            | (1 << 29)
            | (1 << 28)
            | (1 << 27)
            | (1 << 26)
            | (1 << 25)
            | (1 << 24)
            | (1 << 19)
            | (1 << 18)
            | (1 << 17)
            | 0x0001_4000
            | (1 << 7); // VE enables FEX while VXSNAN and VXVC are pending.

        for _ in 0..7 {
            cpu.step(&mut memory).unwrap();
        }

        assert_eq!(cpu.state.cr[0], 0x0F); // original FX/FEX/VX/OX
        assert_eq!(cpu.state.cr[1], 0x0F); // original UX/ZX/XX/VXSNAN
        assert_eq!(cpu.state.cr[2], 0x0F); // VXVC, FR, FI and C copied
        assert_eq!(cpu.state.fpscr & ((1 << 30) | (1 << 29)), 0); // summaries recomputed
        assert_eq!(cpu.state.fpscr & ((1 << 18) | (1 << 17)), 0); // FR/FI cleared
        assert_eq!(cpu.state.fpscr & 0x0001_F000, 0x0001_4000); // C and FPCC preserved
    }

    #[test]
    fn mcrfs_field_five_clears_all_low_invalid_causes() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        // mcrfs cr0, FPSCR field 5
        put_instruction(&mut memory, 0x1000, (63 << 26) | (5 << 18) | (64 << 1));
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.fpscr = (1 << 10) | (1 << 9) | (1 << 8); // VXSOFT, VXSQRT, VXCVI

        cpu.step(&mut memory).unwrap();

        assert_eq!(cpu.state.cr[0], 0x7);
        assert_eq!(cpu.state.fpscr & 0x0000_0700, 0);
        assert_eq!(cpu.state.fpscr & (1 << 29), 0); // VX summary
    }

    #[test]
    fn mtfsb1_sets_fx_when_it_raises_an_invalid_cause() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        // mtfsb1 VXSQRT (FPSCR bit 22 in PowerPC numbering)
        put_instruction(&mut memory, 0x1000, (63 << 26) | (22 << 21) | (38 << 1));
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;

        cpu.step(&mut memory).unwrap();

        assert_ne!(cpu.state.fpscr & (1 << 9), 0); // VXSQRT
        assert_ne!(cpu.state.fpscr & (1 << 29), 0); // VX summary
        assert_ne!(cpu.state.fpscr & (1 << 31), 0); // FX
    }

    #[test]
    fn mtfsfi_sets_exception_bits_without_implicitly_setting_fx() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        // mtfsfi field 5, immediate 2 (VXSQRT)
        put_instruction(
            &mut memory,
            0x1000,
            (63 << 26) | (5 << 23) | (2 << 12) | (134 << 1),
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;

        cpu.step(&mut memory).unwrap();

        assert_ne!(cpu.state.fpscr & (1 << 9), 0); // VXSQRT
        assert_ne!(cpu.state.fpscr & (1 << 29), 0); // VX summary
        assert_eq!(cpu.state.fpscr & (1 << 31), 0); // FX is explicitly controlled
    }

    #[test]
    fn fpscr_vx_summary_excludes_fraction_and_result_flags() {
        let mut cpu = fp_enabled_cpu();
        cpu.state.fpscr = (1 << 18) | (1 << 17) | 0x0001_F000;
        cpu.refresh_fpscr_fex();
        assert_eq!(cpu.state.fpscr & (1 << 29), 0);

        cpu.state.fpscr |= 1 << 9; // VXSQRT
        cpu.refresh_fpscr_fex();
        assert_ne!(cpu.state.fpscr & (1 << 29), 0);
    }

    #[test]
    fn fpscr_bit_and_masked_field_moves_preserve_unselected_bits() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 12);
        let encode_mtfsb = |bit: u32, xo: u32| (63 << 26) | (bit << 21) | (xo << 1);
        let encode_mtfsf = |fm: u32, rb: u32| (63 << 26) | (fm << 17) | (rb << 11) | (711 << 1);
        put_instruction(&mut memory, 0x1000, encode_mtfsb(0, 38)); // set FPSCR[0]
        put_instruction(&mut memory, 0x1004, encode_mtfsb(1, 70)); // clear FPSCR[1]
        put_instruction(&mut memory, 0x1008, encode_mtfsf(0x01, 2)); // replace FPSCR field 7
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.fpscr = 0x4000_0000;
        cpu.state.fpr[2] = f64::from_bits(0x5);

        for _ in 0..3 {
            cpu.step(&mut memory).unwrap();
        }

        assert_eq!(cpu.state.fpscr & 0xF000_000F, 0x8000_0005);
    }

    #[test]
    fn floating_point_add_with_zero_does_not_raise_divide_by_zero() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 8);
        // fadd f1,f2,f3; fdiv f4,f2,f3
        put_instruction(
            &mut memory,
            0x1000,
            (63 << 26) | (1 << 21) | (2 << 16) | (3 << 11) | (21 << 1),
        );
        put_instruction(
            &mut memory,
            0x1004,
            (63 << 26) | (4 << 21) | (2 << 16) | (3 << 11) | (18 << 1),
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.fpr[2] = 1.0;
        cpu.state.fpr[3] = 0.0;

        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.fpr[1], 1.0);
        assert_eq!(cpu.state.fpscr & (1 << 26), 0); // no ZX for addition

        cpu.step(&mut memory).unwrap();
        assert!(cpu.state.fpr[4].is_infinite());
        assert_ne!(cpu.state.fpscr & (1 << 26), 0); // ZX for division
    }

    #[test]
    fn floating_point_divide_updates_sticky_and_enabled_fpscr_exceptions() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        // fdiv. f1,f2,f3
        put_instruction(
            &mut memory,
            0x1000,
            (63 << 26) | (1 << 21) | (2 << 16) | (3 << 11) | (18 << 1) | 1,
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.fpr[1] = 10.0;
        cpu.state.fpr[2] = 1.0;
        cpu.state.fpr[3] = 0.0;
        cpu.state.fpscr = 1 << 4; // ZE enable
        cpu.state.msr = PPC_MSR_FE0 | PPC_MSR_FE1 | PPC_MSR_FP; // precise FP exception mode

        cpu.step(&mut memory).unwrap();

        assert_eq!(
            cpu.take_pending_exception(),
            Some(PpcException::FloatingPoint {
                instruction_pc: 0x1000,
                causes: 1 << 26,
                mode: PpcFpExceptionMode::Precise,
            })
        );
        assert_eq!(cpu.state.fpr[1], 10.0); // enabled exception suppresses destination write
        assert_ne!(cpu.state.fpscr & (1 << 31), 0); // FX
        assert_ne!(cpu.state.fpscr & (1 << 30), 0); // FEX
        assert_ne!(cpu.state.fpscr & (1 << 26), 0); // ZX
        assert_eq!(cpu.state.cr[1], 0b1100);
    }

    #[test]
    fn floating_point_compare_distinguishes_ordered_and_unordered_nan() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 8);
        // fcmpu cr2,f1,f2; fcmpo cr3,f1,f2
        put_instruction(
            &mut memory,
            0x1000,
            (63 << 26) | (2 << 23) | (1 << 16) | (2 << 11),
        );
        put_instruction(
            &mut memory,
            0x1004,
            (63 << 26) | (3 << 23) | (1 << 16) | (2 << 11) | (32 << 1),
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.fpr[1] = f64::NAN;
        cpu.state.fpr[2] = 1.0;
        // Comparisons update FPRF and invalid causes, but preserve the
        // rounding status left by the preceding arithmetic instruction.
        cpu.state.fpscr = (1 << 18) | (1 << 17);

        cpu.step(&mut memory).unwrap();
        assert_eq!(
            cpu.state.fpscr & ((1 << 18) | (1 << 17)),
            (1 << 18) | (1 << 17)
        );
        assert_eq!(cpu.state.cr[2], 0b0001);
        assert_eq!(cpu.state.fpscr & (1 << 29), 0);
        assert_eq!(cpu.state.fpscr & 0x0001_F000, 0x0000_1000); // unordered FPCC; C remains clear
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.cr[3], 0b0001);
        assert_ne!(cpu.state.fpscr & (1 << 29), 0);
    }

    #[test]
    fn frsp_obeys_all_fpscr_rounding_directions() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        // frsp f1,f2
        put_instruction(
            &mut memory,
            0x1000,
            (63 << 26) | (1 << 21) | (2 << 11) | (12 << 1),
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.fpr[2] = 1.0 + 2.0_f64.powi(-24);

        // Round to nearest, ties to even.
        cpu.state.fpscr = 0;
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.fpr[1].to_bits(), 1.0_f64.to_bits());

        // Round toward +infinity.
        cpu.state.pc = 0x1000;
        cpu.state.fpscr = 0b10;
        cpu.step(&mut memory).unwrap();
        assert_eq!(
            cpu.state.fpr[1].to_bits(),
            (f32::from_bits(0x3F80_0001) as f64).to_bits()
        );

        // Round a negative halfway value toward -infinity.
        cpu.state.pc = 0x1000;
        cpu.state.fpr[2] = -1.0 - 2.0_f64.powi(-24);
        cpu.state.fpscr = 0b11;
        cpu.step(&mut memory).unwrap();
        assert_eq!(
            cpu.state.fpr[1].to_bits(),
            (f32::from_bits(0xBF80_0001) as f64).to_bits()
        );
        assert_ne!(cpu.state.fpscr & (1 << 18), 0); // FR: rounded away from zero.

        // A finite binary64 value that overflows binary32 must still obey
        // directed rounding instead of unconditionally becoming infinity.
        cpu.state.pc = 0x1000;
        cpu.state.fpr[2] = f64::MAX;
        cpu.state.fpscr = 0b01; // toward zero
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.fpr[1], f32::MAX as f64);
        assert_ne!(cpu.state.fpscr & (1 << 28), 0); // OX despite finite directed result
        assert_ne!(cpu.state.fpscr & (1 << 25), 0); // XX

        cpu.state.pc = 0x1000;
        cpu.state.fpscr = 0b10; // toward +infinity
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.fpr[1], f64::INFINITY);
        assert_eq!(cpu.state.fpscr & (1 << 18), 0); // FR is undefined on disabled overflow; model as zero

        cpu.state.pc = 0x1000;
        cpu.state.fpr[2] = -f64::MAX;
        cpu.state.fpscr = 0b10; // toward +infinity, negative magnitude decreases
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.fpr[1], -(f32::MAX as f64));
    }

    #[test]
    fn enabled_zero_divide_preserves_destination_and_fprf() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        // fdiv. f1,f2,f3
        put_instruction(
            &mut memory,
            0x1000,
            (63 << 26) | (1 << 21) | (2 << 16) | (3 << 11) | (18 << 1) | 1,
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.fpr[1] = 99.0;
        cpu.state.fpr[2] = 1.0;
        cpu.state.fpr[3] = 0.0;
        cpu.state.fpscr = (1 << 4) | (1 << 18) | (1 << 17) | 0x0000_4000; // ZE, FR, FI, FPRF

        cpu.step(&mut memory).unwrap();

        assert_eq!(cpu.state.fpr[1], 99.0);
        assert_eq!(cpu.state.fpscr & 0x0001_F000, 0x0000_4000); // FPRF unchanged
        assert_eq!(cpu.state.fpscr & ((1 << 18) | (1 << 17)), 0); // FR/FI cleared
        assert_ne!(cpu.state.fpscr & (1 << 26), 0); // ZX
        assert_ne!(cpu.state.fpscr & (1 << 30), 0); // FEX
        assert_ne!(cpu.state.cr[1], 0); // CR1 summary
    }

    #[test]
    fn reciprocal_estimates_honor_zero_divide_enable() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 8);
        // fres f1,f2; frsqrte f3,f4
        put_instruction(
            &mut memory,
            0x1000,
            (59 << 26) | (1 << 21) | (2 << 11) | (24 << 1),
        );
        put_instruction(
            &mut memory,
            0x1004,
            (63 << 26) | (3 << 21) | (4 << 11) | (26 << 1),
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.fpr[1] = 10.0;
        cpu.state.fpr[2] = 0.0;
        cpu.state.fpr[3] = 20.0;
        cpu.state.fpr[4] = -0.0;
        cpu.state.fpscr = (1 << 4) | (1 << 18) | (1 << 17) | 0x0000_4000; // ZE + status

        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.fpr[1], 10.0);
        assert_eq!(cpu.state.fpscr & 0x0001_F000, 0x0000_4000);
        assert_eq!(cpu.state.fpscr & ((1 << 18) | (1 << 17)), 0);
        assert_ne!(cpu.state.fpscr & (1 << 26), 0); // ZX

        cpu.state.pc = 0x1004;
        cpu.state.fpscr = (1 << 4) | (1 << 18) | (1 << 17) | 0x0000_4000;
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.fpr[3], 20.0);
        assert_eq!(cpu.state.fpscr & 0x0001_F000, 0x0000_4000);
        assert_eq!(cpu.state.fpscr & ((1 << 18) | (1 << 17)), 0);
        assert_ne!(cpu.state.fpscr & (1 << 26), 0); // ZX
    }

    #[test]
    fn frsqrte_preserves_rounding_flags_for_nonexceptional_results() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        // frsqrte f1,f2
        put_instruction(
            &mut memory,
            0x1000,
            (63 << 26) | (1 << 21) | (2 << 11) | (26 << 1),
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.fpr[2] = 4.0;
        cpu.state.fpscr = (1 << 18) | (1 << 17);

        cpu.step(&mut memory).unwrap();

        assert_eq!(cpu.state.fpr[1], 0.5);
        assert_eq!(
            cpu.state.fpscr & ((1 << 18) | (1 << 17)),
            (1 << 18) | (1 << 17)
        );
        assert_eq!(cpu.state.fpscr & (1 << 26), 0); // no ZX
    }

    #[test]
    fn reciprocal_estimate_instructions_are_restricted_to_architectural_opcodes() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 12);
        // fres is opcode 59; frsqrte is opcode 63; fsel has no single form.
        put_instruction(
            &mut memory,
            0x1000,
            (59 << 26) | (1 << 21) | (2 << 11) | (26 << 1),
        );
        put_instruction(
            &mut memory,
            0x1004,
            (63 << 26) | (1 << 21) | (2 << 11) | (24 << 1),
        );
        put_instruction(
            &mut memory,
            0x1008,
            (59 << 26) | (1 << 21) | (2 << 16) | (3 << 11) | (23 << 1),
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        assert!(matches!(
            cpu.step(&mut memory),
            Err(PpcError::UnsupportedInstruction { .. })
        ));
        cpu.state.pc = 0x1004;
        assert!(matches!(
            cpu.step(&mut memory),
            Err(PpcError::UnsupportedInstruction { .. })
        ));
        cpu.state.pc = 0x1008;
        assert!(matches!(
            cpu.step(&mut memory),
            Err(PpcError::UnsupportedInstruction { .. })
        ));
    }

    #[test]
    fn fres_uses_binary64_source_and_rounds_estimate_to_single() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        // fres f1,f2
        put_instruction(
            &mut memory,
            0x1000,
            (59 << 26) | (1 << 21) | (2 << 11) | (24 << 1),
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.fpr[2] = 1.0 + 2.0_f64.powi(-24);

        cpu.step(&mut memory).unwrap();

        let expected = (1.0 / cpu.state.fpr[2]) as f32 as f64;
        assert_eq!(cpu.state.fpr[1], expected);
        assert_ne!(cpu.state.fpr[1], 1.0);
        assert_ne!(cpu.state.fpscr & (1 << 17), 0); // FI
        assert_ne!(cpu.state.fpscr & (1 << 25), 0); // XX is sticky FI
    }

    #[test]
    fn non_ieee_mode_flushes_single_denormal_results_to_signed_zero() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        // fadds f1,f2,f3
        put_instruction(
            &mut memory,
            0x1000,
            (59 << 26) | (1 << 21) | (2 << 16) | (3 << 11) | (21 << 1),
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.fpr[2] = -(f32::from_bits(1) as f64);
        cpu.state.fpr[3] = -0.0;
        cpu.state.fpscr = 1 << 2; // NI

        cpu.step(&mut memory).unwrap();

        assert_eq!(cpu.state.fpr[1].to_bits(), (-0.0_f64).to_bits());
        assert_ne!(cpu.state.fpscr & (1 << 27), 0); // UX
        assert_ne!(cpu.state.fpscr & (1 << 25), 0); // XX
        assert_eq!(cpu.state.fpscr & 0x0001_F000, 0x0001_2000); // negative zero
    }

    #[test]
    fn non_ieee_mode_flushes_double_denormal_results_to_signed_zero() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        // fmul f1,f2,f3
        put_instruction(
            &mut memory,
            0x1000,
            (63 << 26) | (1 << 21) | (2 << 16) | (3 << 6) | (25 << 1),
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.fpr[2] = f64::from_bits(1);
        cpu.state.fpr[3] = -1.0;
        cpu.state.fpscr = 1 << 2; // NI

        cpu.step(&mut memory).unwrap();

        assert_eq!(cpu.state.fpr[1].to_bits(), (-0.0_f64).to_bits());
        assert_ne!(cpu.state.fpscr & (1 << 27), 0); // UX
        assert_ne!(cpu.state.fpscr & (1 << 25), 0); // XX
        assert_eq!(cpu.state.fpscr & 0x0001_F000, 0x0001_2000); // negative zero
    }

    #[test]
    fn enabled_single_overflow_adjusts_exponent_and_reports_normal_fprf() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        // fadds f1,f2,f3
        put_instruction(
            &mut memory,
            0x1000,
            (59 << 26) | (1 << 21) | (2 << 16) | (3 << 11) | (21 << 1),
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.fpr[2] = f32::MAX as f64;
        cpu.state.fpr[3] = f32::MAX as f64;
        cpu.state.fpscr = 1 << 6; // OE
        cpu.state.msr = PPC_MSR_FE0 | PPC_MSR_FE1 | PPC_MSR_FP; // precise FP exception mode

        cpu.step(&mut memory).unwrap();

        assert_eq!(
            cpu.take_pending_exception(),
            Some(PpcException::FloatingPoint {
                instruction_pc: 0x1000,
                causes: 1 << 28,
                mode: PpcFpExceptionMode::Precise,
            })
        );
        assert!(cpu.state.fpr[1].is_finite());
        assert!(cpu.state.fpr[1] > 0.0);
        assert_ne!(cpu.state.fpscr & (1 << 28), 0); // OX
        assert_ne!(cpu.state.fpscr & (1 << 30), 0); // FEX
        assert_eq!(cpu.state.fpscr & ((1 << 18) | (1 << 17)), 0); // FR/FI cleared
        assert_eq!(cpu.state.fpscr & 0x0001_F000, 0x0000_4000); // positive normal
    }

    #[test]
    fn enabled_single_underflow_adjusts_exponent_and_reports_normal_fprf() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        // fadds f1,f2,f3
        put_instruction(
            &mut memory,
            0x1000,
            (59 << 26) | (1 << 21) | (2 << 16) | (3 << 11) | (21 << 1),
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.fpr[2] = f32::from_bits(1) as f64;
        cpu.state.fpr[3] = 0.0;
        cpu.state.fpscr = (1 << 5) | (1 << 2); // UE + NI: enabled underflow keeps adjusted result

        cpu.step(&mut memory).unwrap();

        assert_eq!(cpu.state.fpr[1], 2.0_f64.powi(43));
        assert_ne!(cpu.state.fpscr & (1 << 27), 0); // UX
        assert_ne!(cpu.state.fpscr & (1 << 30), 0); // FEX
        assert_eq!(cpu.state.fpscr & ((1 << 18) | (1 << 17)), 0);
        assert_eq!(cpu.state.fpscr & 0x0001_F000, 0x0000_4000); // positive normal
    }

    #[test]
    fn enabled_double_overflow_and_underflow_adjust_exponents() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 8);
        // fadd f1,f2,f3; fmul f4,f5,f6
        put_instruction(
            &mut memory,
            0x1000,
            (63 << 26) | (1 << 21) | (2 << 16) | (3 << 11) | (21 << 1),
        );
        put_instruction(
            &mut memory,
            0x1004,
            (63 << 26) | (4 << 21) | (5 << 16) | (6 << 6) | (25 << 1),
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.fpr[2] = f64::MAX;
        cpu.state.fpr[3] = f64::MAX;
        cpu.state.fpr[5] = f64::from_bits(1);
        cpu.state.fpr[6] = 1.0;
        cpu.state.fpscr = 1 << 6; // OE
        cpu.state.msr = PPC_MSR_FE0 | PPC_MSR_FE1 | PPC_MSR_FP; // precise FP exception mode

        cpu.step(&mut memory).unwrap();
        assert_eq!(
            cpu.take_pending_exception(),
            Some(PpcException::FloatingPoint {
                instruction_pc: 0x1000,
                causes: 1 << 28,
                mode: PpcFpExceptionMode::Precise,
            })
        );
        assert!(cpu.state.fpr[1].is_finite());
        assert_ne!(cpu.state.fpscr & (1 << 28), 0); // OX
        assert_eq!(cpu.state.fpscr & 0x0001_F000, 0x0000_4000);

        cpu.state.pc = 0x1004;
        cpu.state.fpscr = 1 << 5; // UE
        cpu.state.msr = PPC_MSR_FE0 | PPC_MSR_FE1 | PPC_MSR_FP; // precise FP exception mode
        cpu.step(&mut memory).unwrap();
        assert_eq!(
            cpu.take_pending_exception(),
            Some(PpcException::FloatingPoint {
                instruction_pc: 0x1004,
                causes: 1 << 27,
                mode: PpcFpExceptionMode::Precise,
            })
        );
        assert_eq!(cpu.state.fpr[4], 2.0_f64.powi(462));
        assert_ne!(cpu.state.fpscr & (1 << 27), 0); // UX
        assert_eq!(cpu.state.fpscr & 0x0001_F000, 0x0000_4000);
    }

    #[test]
    fn double_precision_underflow_updates_fpscr_and_obeys_directed_rounding() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        // fdiv f1,f2,f3
        put_instruction(
            &mut memory,
            0x1000,
            (63 << 26) | (1 << 21) | (2 << 16) | (3 << 11) | (18 << 1),
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.fpr[2] = f64::from_bits(1);
        cpu.state.fpr[3] = 2.0;

        cpu.state.fpscr = 0; // nearest-even: half a minimum subnormal becomes zero
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.fpr[1].to_bits(), 0);
        assert_ne!(cpu.state.fpscr & (1 << 27), 0); // UX
        assert_ne!(cpu.state.fpscr & (1 << 25), 0); // XX
        assert_ne!(cpu.state.fpscr & (1 << 17), 0); // FI

        cpu.state.pc = 0x1000;
        cpu.state.fpscr = 0b10; // toward +infinity
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.fpr[1].to_bits(), 1);
        assert_ne!(cpu.state.fpscr & (1 << 18), 0); // FR
        assert_ne!(cpu.state.fpscr & (1 << 27), 0); // UX
    }

    #[test]
    fn double_precision_overflow_obeys_fpscr_rounding_modes() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        // fmul f1,f2,f3
        put_instruction(
            &mut memory,
            0x1000,
            (63 << 26) | (1 << 21) | (2 << 16) | (3 << 6) | (25 << 1),
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.fpr[2] = f64::MAX;
        cpu.state.fpr[3] = 2.0;

        cpu.state.fpscr = 0b01; // toward zero
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.fpr[1], f64::MAX);
        assert_ne!(cpu.state.fpscr & (1 << 28), 0); // OX
        assert_ne!(cpu.state.fpscr & (1 << 25), 0); // XX
        assert_eq!(cpu.state.fpscr & (1 << 18), 0); // not rounded away from zero

        cpu.state.pc = 0x1000;
        cpu.state.fpscr = 0b10; // toward +infinity
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.fpr[1], f64::INFINITY);
        assert_eq!(cpu.state.fpscr & (1 << 18), 0); // FR is undefined on disabled overflow; model as zero

        cpu.state.pc = 0x1000;
        cpu.state.fpr[2] = -f64::MAX;
        cpu.state.fpscr = 0b10; // toward +infinity: negative magnitude decreases
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.fpr[1], -f64::MAX);
        assert_eq!(cpu.state.fpscr & (1 << 18), 0);

        cpu.state.pc = 0x1000;
        cpu.state.fpscr = 0b11; // toward -infinity
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.fpr[1], f64::NEG_INFINITY);
        assert_eq!(cpu.state.fpscr & (1 << 18), 0); // FR undefined on disabled overflow; modeled as zero
    }

    #[test]
    fn ordered_compare_snan_cause_depends_on_invalid_enable() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        // fcmpo cr2,f1,f2
        put_instruction(
            &mut memory,
            0x1000,
            (63 << 26) | (2 << 23) | (1 << 16) | (2 << 11) | (32 << 1),
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.fpr[1] = f64::from_bits(0x7FF0_0000_0000_0001);
        cpu.state.fpr[2] = 1.0;
        cpu.state.fpscr = 1 << 7; // VE
        cpu.state.msr = PPC_MSR_FE0 | PPC_MSR_FE1 | PPC_MSR_FP; // precise FP exception mode enabled

        cpu.step(&mut memory).unwrap();
        assert_ne!(cpu.state.fpscr & (1 << 24), 0); // VXSNAN
        assert_eq!(cpu.state.fpscr & (1 << 19), 0); // VXVC suppressed for enabled SNaN
        assert!(matches!(
            cpu.take_pending_exception(),
            Some(PpcException::FloatingPoint { .. })
        ));

        cpu.state.pc = 0x1000;
        cpu.state.fpscr = 0; // VE disabled
        cpu.step(&mut memory).unwrap();
        assert_ne!(cpu.state.fpscr & (1 << 24), 0); // VXSNAN
        assert_ne!(cpu.state.fpscr & (1 << 19), 0); // VXVC also raised
    }

    #[test]
    fn enabled_invalid_exception_preserves_previous_fprf() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 8);
        // fdiv f1,f2,f3; fcmpo cr2,f4,f5
        put_instruction(
            &mut memory,
            0x1000,
            (63 << 26) | (1 << 21) | (2 << 16) | (3 << 11) | (18 << 1),
        );
        put_instruction(
            &mut memory,
            0x1004,
            (63 << 26) | (2 << 23) | (4 << 16) | (5 << 11) | (32 << 1),
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.fpr[2] = 0.0;
        cpu.state.fpr[3] = 0.0;
        cpu.state.fpr[4] = f64::NAN;
        cpu.state.fpr[5] = 1.0;
        cpu.state.fpscr = (1 << 7) | 0x0001_4000; // VE enabled; prior positive-denormal FPRF (C=1)
        let prior_fprf = cpu.state.fpscr & 0x0001_F000;

        cpu.step(&mut memory).unwrap();
        assert_ne!(cpu.state.fpscr & (1 << 29), 0); // VX
        assert_eq!(cpu.state.fpscr & 0x0001_F000, prior_fprf);

        cpu.state.pc = 0x1004;
        cpu.state.fpscr = (1 << 7) | prior_fprf;
        cpu.step(&mut memory).unwrap();
        assert_ne!(cpu.state.fpscr & (1 << 29), 0); // VX summary
        assert_ne!(cpu.state.fpscr & (1 << 19), 0); // VXVC
        assert_eq!(cpu.state.fpscr & (1 << 16), prior_fprf & (1 << 16)); // C preserved
        assert_eq!(cpu.state.fpscr & 0x0000_F000, 1 << 12); // FPCC = unordered
    }

    #[test]
    fn enabled_invalid_arithmetic_preserves_destination_and_fprf() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        // fdiv. f1,f2,f3
        put_instruction(
            &mut memory,
            0x1000,
            (63 << 26) | (1 << 21) | (2 << 16) | (3 << 11) | (18 << 1) | 1,
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.fpr[1] = 42.0;
        cpu.state.fpr[2] = 0.0;
        cpu.state.fpr[3] = 0.0;
        cpu.state.fpscr = (1 << 7) | 0x0000_4000; // VE; prior positive-normal FPRF

        cpu.step(&mut memory).unwrap();

        assert_eq!(cpu.state.fpr[1], 42.0); // enabled invalid operation suppresses FPR write
        assert_eq!(cpu.state.fpscr & 0x0001_F000, 0x0000_4000); // FPRF unchanged
        assert_eq!(cpu.state.fpscr & ((1 << 18) | (1 << 17)), 0); // FR/FI cleared
        assert_ne!(cpu.state.fpscr & (1 << 21), 0); // VXZDZ
        assert_ne!(cpu.state.fpscr & (1 << 29), 0); // VX
        assert_ne!(cpu.state.fpscr & (1 << 30), 0); // FEX
        assert_ne!(cpu.state.cr[1] & 0x0F, 0); // CR1 summary
    }

    #[test]
    fn enabled_invalid_integer_conversion_preserves_destination() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        // fctiw f1,f2
        put_instruction(
            &mut memory,
            0x1000,
            (63 << 26) | (1 << 21) | (2 << 11) | (14 << 1),
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.fpr[1] = 99.0;
        cpu.state.fpr[2] = f64::NAN;
        cpu.state.fpscr = 1 << 7; // VE
        cpu.state.msr = PPC_MSR_FE0 | PPC_MSR_FE1 | PPC_MSR_FP; // precise FP exception mode

        cpu.step(&mut memory).unwrap();

        assert_eq!(cpu.state.fpr[1], 99.0);
        assert_ne!(cpu.state.fpscr & (1 << 8), 0); // VXCVI
        assert_ne!(cpu.state.fpscr & (1 << 29), 0); // VX
        assert_ne!(cpu.state.fpscr & (1 << 30), 0); // FEX
    }

    #[test]
    fn fx_is_set_only_when_an_exception_status_bit_transitions() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 12);
        // fdiv f1,f2,f3; mtfsb0 FPSCR[FX]; fdiv f1,f2,f3
        let fdiv = (63 << 26) | (1 << 21) | (2 << 16) | (3 << 11) | (18 << 1);
        let clear_fx = (63 << 26) | (70 << 1);
        put_instruction(&mut memory, 0x1000, fdiv);
        put_instruction(&mut memory, 0x1004, clear_fx);
        put_instruction(&mut memory, 0x1008, fdiv);
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.fpr[2] = 0.0;
        cpu.state.fpr[3] = 0.0;

        cpu.step(&mut memory).unwrap();
        assert_ne!(cpu.state.fpscr & (1 << 31), 0); // first VXZDZ transition sets FX
        assert_ne!(cpu.state.fpscr & (1 << 21), 0); // VXZDZ

        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.fpscr & (1 << 31), 0); // explicitly cleared
        assert_ne!(cpu.state.fpscr & (1 << 21), 0); // cause remains sticky

        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.fpscr & (1 << 31), 0); // no new exception-bit transition
        assert_ne!(cpu.state.fpscr & (1 << 21), 0);
    }

    #[test]
    fn fused_multiply_add_sets_infinity_zero_and_infinity_infinity_causes() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 12);
        // fmadd f1,f2,f3,f4; fmadd f5,f2,f3,f6; fmadd f9,f2,f3,f7
        let fmadd = |frt: u32, fra: u32, frb: u32, frc: u32| {
            (63 << 26) | (frt << 21) | (fra << 16) | (frb << 11) | (frc << 6) | (29 << 1)
        };
        put_instruction(&mut memory, 0x1000, fmadd(1, 2, 4, 3));
        put_instruction(&mut memory, 0x1004, fmadd(5, 2, 6, 3));
        put_instruction(&mut memory, 0x1008, fmadd(9, 2, 7, 3));
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.fpr[2] = f64::INFINITY;
        cpu.state.fpr[3] = 0.0;
        cpu.state.fpr[4] = 1.0;
        cpu.state.fpr[6] = f64::NEG_INFINITY;

        cpu.step(&mut memory).unwrap();
        assert!(cpu.state.fpr[1].is_nan());
        assert_ne!(cpu.state.fpscr & (1 << 20), 0); // VXIMZ

        cpu.state.pc = 0x1004;
        cpu.state.fpr[3] = 1.0;
        cpu.step(&mut memory).unwrap();
        assert!(cpu.state.fpr[5].is_nan());
        assert_ne!(cpu.state.fpscr & (1 << 23), 0); // VXISI
        assert_ne!(cpu.state.fpscr & (1 << 29), 0); // VX summary

        // A QNaN addend must not hide the independent infinity-times-zero
        // invalid product in the fused operation.
        cpu.state.pc = 0x1008;
        cpu.state.fpr[3] = 0.0;
        cpu.state.fpr[7] = f64::NAN;
        cpu.state.fpscr = 0;
        cpu.step(&mut memory).unwrap();
        assert!(cpu.state.fpr[9].is_nan());
        assert_ne!(cpu.state.fpscr & (1 << 20), 0); // VXIMZ
    }

    #[test]
    fn negative_square_root_sets_the_vxsqrt_cause_bit() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        // fsqrt f1,f2
        put_instruction(
            &mut memory,
            0x1000,
            (63 << 26) | (1 << 21) | (2 << 11) | (22 << 1),
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.fpr[2] = -1.0;

        cpu.step(&mut memory).unwrap();

        assert!(cpu.state.fpr[1].is_nan());
        assert_ne!(cpu.state.fpscr & (1 << 9), 0); // VXSQRT
        assert_ne!(cpu.state.fpscr & (1 << 29), 0); // VX summary
        assert_ne!(cpu.state.fpscr & (1 << 31), 0); // FX
    }

    #[test]
    fn floating_point_invalid_arithmetic_sets_specific_fpscr_causes() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 12);
        // fdiv f1,f2,f3 (0/0); fsqrt f4,f5 (-1); fmul f6,f7,f8 (inf*0)
        put_instruction(
            &mut memory,
            0x1000,
            (63 << 26) | (1 << 21) | (2 << 16) | (3 << 11) | (18 << 1),
        );
        put_instruction(
            &mut memory,
            0x1004,
            (63 << 26) | (4 << 21) | (5 << 11) | (22 << 1),
        );
        put_instruction(
            &mut memory,
            0x1008,
            (63 << 26) | (6 << 21) | (7 << 16) | (8 << 6) | (25 << 1),
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.fpr[2] = 0.0;
        cpu.state.fpr[3] = 0.0;
        cpu.state.fpr[5] = -1.0;
        cpu.state.fpr[7] = f64::INFINITY;
        cpu.state.fpr[8] = 0.0;

        for _ in 0..3 {
            cpu.step(&mut memory).unwrap();
        }

        assert_ne!(cpu.state.fpscr & (1 << 21), 0); // VXZDZ
        assert_ne!(cpu.state.fpscr & (1 << 9), 0); // VXSQRT
        assert_ne!(cpu.state.fpscr & (1 << 20), 0); // VXIMZ
        assert_ne!(cpu.state.fpscr & (1 << 29), 0); // VX summary
    }

    #[test]
    fn fctiw_stfiwx_and_integer_word_fpr_loads_preserve_register_bits() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 28);
        // fctiw f1,f2; stfiwx f1,r3,r4; lfiwax f5,r3,r4; lfiwzx f6,r3,r4
        put_instruction(
            &mut memory,
            0x1000,
            (63 << 26) | (1 << 21) | (2 << 11) | (14 << 1),
        );
        let encode_x =
            |frt: u32, xo: u32| (31 << 26) | (frt << 21) | (3 << 16) | (4 << 11) | (xo << 1);
        put_instruction(&mut memory, 0x1004, encode_x(1, 983));
        put_instruction(&mut memory, 0x1008, encode_x(5, 855));
        put_instruction(&mut memory, 0x100C, encode_x(6, 887));

        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.fpr[1] = f64::from_bits(0x1234_5678_9ABC_DEF0);
        cpu.state.fpr[2] = -42.75;
        cpu.state.gpr[3] = 0x1000;
        cpu.state.gpr[4] = 0x18;

        for _ in 0..4 {
            cpu.step(&mut memory).unwrap();
        }

        assert_eq!(cpu.state.fpr[1].to_bits(), 0x1234_5678_FFFF_FFD5);
        assert_eq!(
            memory.read_u32_be(GuestAddress(0x1018)).unwrap(),
            0xFFFF_FFD5
        );
        assert_eq!(cpu.state.fpr[5].to_bits(), 0xFFFF_FFFF_FFFF_FFD5);
        assert_eq!(cpu.state.fpr[6].to_bits(), 0x0000_0000_FFFF_FFD5);
    }

    #[test]
    fn floating_point_integer_conversion_obeys_fpscr_rounding_and_truncation() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 8);
        // fctiw f1,f2; fctiwz f3,f2
        put_instruction(
            &mut memory,
            0x1000,
            (63 << 26) | (1 << 21) | (2 << 11) | (14 << 1),
        );
        put_instruction(
            &mut memory,
            0x1004,
            (63 << 26) | (3 << 21) | (2 << 11) | (15 << 1),
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.fpr[1] = f64::from_bits(0x1234_5678_9ABC_DEF0);
        cpu.state.fpr[3] = f64::from_bits(0x8765_4321_ABCD_EF01);
        cpu.state.fpr[2] = 2.75;
        cpu.state.fpscr = 0; // nearest, ties to even

        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.fpr[1].to_bits(), 0x1234_5678_0000_0003);
        assert_ne!(cpu.state.fpscr & (1 << 17), 0); // FI
        assert_ne!(cpu.state.fpscr & (1 << 18), 0); // FR: 2.75 rounded to 3

        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.fpr[3].to_bits(), 0x8765_4321_0000_0002);
        assert_ne!(cpu.state.fpscr & (1 << 17), 0); // FI: fractional bits were discarded
        assert_eq!(cpu.state.fpscr & (1 << 18), 0); // fctiwz truncates toward zero
        assert_ne!(cpu.state.fpscr & (1 << 25), 0); // XX: conversion was inexact
        assert_ne!(cpu.state.fpscr & (1 << 31), 0); // FX: sticky exception summary
    }

    #[test]
    fn floating_point_64_bit_integer_conversions_round_and_truncate() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 8);
        // fctid f1,f2; fctidz f3,f2
        put_instruction(
            &mut memory,
            0x1000,
            (63 << 26) | (1 << 21) | (2 << 11) | (814 << 1),
        );
        put_instruction(
            &mut memory,
            0x1004,
            (63 << 26) | (3 << 21) | (2 << 11) | (815 << 1),
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.fpr[1] = f64::from_bits(0x1234_5678_9ABC_DEF0);
        cpu.state.fpr[2] = 42.75;
        cpu.state.fpr[3] = f64::from_bits(0x8765_4321_ABCD_EF01);

        cpu.step(&mut memory).unwrap();

        assert_eq!(cpu.state.fpr[1].to_bits(), 43_i64 as u64);
        assert_ne!(cpu.state.fpscr & (1 << 17), 0); // FI
        assert_ne!(cpu.state.fpscr & (1 << 18), 0); // FR

        cpu.state.pc = 0x1004;
        cpu.step(&mut memory).unwrap();

        assert_eq!(cpu.state.fpr[3].to_bits(), 42_i64 as u64);
        assert_ne!(cpu.state.fpscr & (1 << 17), 0); // FI
        assert_eq!(cpu.state.fpscr & (1 << 18), 0); // truncation is not away from zero
    }

    #[test]
    fn integer_conversion_overflow_saturates_by_sign() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 16);
        // fctiw f1,f2; fctiw f3,f4; fctid f5,f6; fctid f7,f8
        put_instruction(
            &mut memory,
            0x1000,
            (63 << 26) | (1 << 21) | (2 << 11) | (14 << 1),
        );
        put_instruction(
            &mut memory,
            0x1004,
            (63 << 26) | (3 << 21) | (4 << 11) | (14 << 1),
        );
        put_instruction(
            &mut memory,
            0x1008,
            (63 << 26) | (5 << 21) | (6 << 11) | (814 << 1),
        );
        put_instruction(
            &mut memory,
            0x100C,
            (63 << 26) | (7 << 21) | (8 << 11) | (814 << 1),
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.fpr[2] = f64::INFINITY;
        cpu.state.fpr[4] = f64::NEG_INFINITY;
        cpu.state.fpr[6] = f64::INFINITY;
        cpu.state.fpr[8] = f64::NEG_INFINITY;

        for _ in 0..4 {
            cpu.step(&mut memory).unwrap();
        }

        assert_eq!(cpu.state.fpr[1].to_bits() as u32, i32::MAX as u32);
        assert_eq!(cpu.state.fpr[3].to_bits() as u32, i32::MIN as u32);
        assert_eq!(cpu.state.fpr[5].to_bits(), i64::MAX as u64);
        assert_eq!(cpu.state.fpr[7].to_bits(), i64::MIN as u64);
        assert_ne!(cpu.state.fpscr & (1 << 8), 0); // VXCVI
        assert_ne!(cpu.state.fpscr & (1 << 29), 0); // VX
    }

    #[test]
    fn vmx_byte_halfword_and_logic_operations_execute() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 12);
        let encode_vx = |vd: u32, va: u32, vb: u32, xo: u32| {
            (4 << 26) | (vd << 21) | (va << 16) | (vb << 11) | xo
        };
        put_instruction(&mut memory, 0x1000, encode_vx(3, 1, 2, 0x000)); // vaddubm
        put_instruction(&mut memory, 0x1004, encode_vx(4, 1, 2, 0x040)); // vadduhm
        put_instruction(&mut memory, 0x1008, encode_vx(5, 1, 2, 0x404)); // vand

        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        for lane in 0..16 {
            cpu.state.vr[1][lane] = lane as u8;
            cpu.state.vr[2][lane] = 1;
        }

        for _ in 0..3 {
            cpu.step(&mut memory).unwrap();
        }

        assert_eq!(cpu.state.vr[3], std::array::from_fn(|i| (i + 1) as u8));
        assert_eq!(
            cpu.state.vr[4],
            [
                0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0A, 0x0B, 0x0C, 0x0D, 0x0E,
                0x0F, 0x10
            ]
        );
        assert_eq!(
            cpu.state.vr[5],
            [0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1]
        );
    }

    #[test]
    fn vmx128_permute_selects_bytes_from_both_extended_sources() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        let encode = |vd: u32, va: u32, vb: u32, vc: u32| {
            (5 << 26)
                | ((vd & 0x1F) << 21)
                | ((va & 0x1F) << 16)
                | ((vb & 0x1F) << 11)
                | (((vd >> 5) & 3) << 2)
                | (((va >> 5) & 1) << 5)
                | (((va >> 6) & 1) << 10)
                | ((vc & 7) << 6)
                | ((vb >> 5) & 3)
        };
        put_instruction(&mut memory, 0x1000, encode(0x7D, 0x72, 0x43, 5));
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.vr[0x72] = std::array::from_fn(|i| i as u8);
        cpu.state.vr[0x43] = std::array::from_fn(|i| (0x80 + i) as u8);
        cpu.state.vr[5] = [
            0x80, 0x8F, 16, 31, 1, 14, 17, 30, 2, 13, 18, 29, 3, 12, 19, 28,
        ];
        cpu.step(&mut memory).unwrap();
        assert_eq!(
            cpu.state.vr[0x7D],
            [
                0, 0, 0x80, 0x8F, 1, 14, 0x81, 0x8E, 2, 13, 0x82, 0x8D, 3, 12, 0x83, 0x8C
            ]
        );
    }

    #[test]
    fn vmx128_vcmpbfp_sets_nan_masks_and_record_summary() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        let vd = 0x41_u32;
        let va = 0x22_u32;
        let vb = 0x35_u32;
        let instruction = (6 << 26)
            | ((vd & 0x1F) << 21)
            | ((va & 0x1F) << 16)
            | ((vb & 0x1F) << 11)
            | (3 << 7)
            | (1 << 6)
            | (((vd >> 5) & 3) << 2)
            | (((va >> 5) & 1) << 5)
            | (((va >> 6) & 1) << 10)
            | ((vb >> 5) & 3);
        put_instruction(&mut memory, 0x1000, instruction);

        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        let a = [0.0_f32, 2.0, -2.0, f32::NAN];
        let b = [1.0_f32; 4];
        for lane in 0..4 {
            cpu.state.vr[va as usize][lane * 4..lane * 4 + 4]
                .copy_from_slice(&a[lane].to_bits().to_be_bytes());
            cpu.state.vr[vb as usize][lane * 4..lane * 4 + 4]
                .copy_from_slice(&b[lane].to_bits().to_be_bytes());
        }

        cpu.step(&mut memory).unwrap();
        assert_eq!(
            cpu.state.vr[vd as usize],
            [0, 0, 0, 0, 0x80, 0, 0, 0, 0x40, 0, 0, 0, 0xC0, 0, 0, 0]
        );
        assert_eq!(cpu.state.cr[6], 0b0100);

        cpu.state.pc = 0x1000;
        for lane in 0..4 {
            cpu.state.vr[va as usize][lane * 4..lane * 4 + 4]
                .copy_from_slice(&0.0_f32.to_bits().to_be_bytes());
        }
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.cr[6], 0b0010);
    }

    #[test]
    fn vmx128_word_shifts_and_comparisons_execute_on_extended_registers() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 16);
        let encode_shift = |vd: u32, va: u32, vb: u32, operation: u32| {
            (6 << 26)
                | ((vd & 0x1F) << 21)
                | ((va & 0x1F) << 16)
                | ((vb & 0x1F) << 11)
                | (((vd >> 5) & 3) << 2)
                | (((va >> 5) & 1) << 5)
                | (((va >> 6) & 1) << 10)
                | ((vb >> 5) & 3)
                | (((operation >> 2) & 0xF) << 6)
                | ((operation & 1) << 4)
        };
        let encode_compare = |vd: u32, va: u32, vb: u32, operation: u32| {
            (6 << 26)
                | ((vd & 0x1F) << 21)
                | ((va & 0x1F) << 16)
                | ((vb & 0x1F) << 11)
                | (((vd >> 5) & 3) << 2)
                | (((va >> 5) & 1) << 5)
                | (((va >> 6) & 1) << 10)
                | ((vb >> 5) & 3)
                | (((operation >> 3) & 7) << 7)
                | ((operation & 1) << 4)
        };
        put_instruction(
            &mut memory,
            0x1000,
            encode_shift(0x7D, 0x72, 0x43, 0b001101),
        );
        put_instruction(
            &mut memory,
            0x1004,
            encode_shift(0x7D, 0x72, 0x43, 0b011101),
        );
        put_instruction(
            &mut memory,
            0x1008,
            encode_compare(0x7D, 0x72, 0x43, 0b100000),
        );
        put_instruction(
            &mut memory,
            0x100C,
            encode_compare(0x7D, 0x72, 0x43, 0b001000) | (1 << 6),
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.vr[0x72] = [
            0x80, 0, 0, 1, 0x80, 0, 0, 2, 0xFF, 0xFF, 0xFF, 0xFF, 0, 0, 0, 1,
        ];
        cpu.state.vr[0x43] = [0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1];
        cpu.step(&mut memory).unwrap();
        assert_eq!(
            cpu.state.vr[0x7D],
            [0, 0, 0, 2, 0, 0, 0, 4, 0xFF, 0xFF, 0xFF, 0xFE, 0, 0, 0, 2]
        );
        cpu.step(&mut memory).unwrap();
        assert_eq!(
            cpu.state.vr[0x7D],
            [
                0x40, 0, 0, 0, 0x40, 0, 0, 1, 0x7F, 0xFF, 0xFF, 0xFF, 0, 0, 0, 0
            ]
        );
        cpu.step(&mut memory).unwrap();
        assert_eq!(
            cpu.state.vr[0x7D],
            [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF]
        );

        cpu.state.vr[0x72] = [
            1.0_f32.to_bits().to_be_bytes(),
            2.0_f32.to_bits().to_be_bytes(),
            3.0_f32.to_bits().to_be_bytes(),
            4.0_f32.to_bits().to_be_bytes(),
        ]
        .concat()
        .try_into()
        .unwrap();
        cpu.state.vr[0x43] = [
            1.0_f32.to_bits().to_be_bytes(),
            3.0_f32.to_bits().to_be_bytes(),
            2.0_f32.to_bits().to_be_bytes(),
            4.0_f32.to_bits().to_be_bytes(),
        ]
        .concat()
        .try_into()
        .unwrap();
        cpu.step(&mut memory).unwrap();
        assert_eq!(
            cpu.state.vr[0x7D],
            [
                0xFF, 0xFF, 0xFF, 0xFF, 0, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF
            ]
        );
        assert_eq!(cpu.state.cr[6], 0b0100);
    }

    #[test]
    fn vmx128_float_arithmetic_and_saturating_pack_update_architectural_state() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 8);
        let encode = |vd: u32, va: u32, vb: u32, operation: u32| {
            (5 << 26)
                | ((vd & 0x1F) << 21)
                | ((va & 0x1F) << 16)
                | ((vb & 0x1F) << 11)
                | (((vd >> 5) & 3) << 2)
                | (((va >> 5) & 1) << 5)
                | (((va >> 6) & 1) << 10)
                | ((vb >> 5) & 3)
                | (((operation >> 2) & 0xF) << 6)
                | ((operation & 1) << 4)
        };
        put_instruction(&mut memory, 0x1000, encode(0x7D, 0x72, 0x43, 0b000001));
        put_instruction(&mut memory, 0x1004, encode(0x7D, 0x72, 0x43, 0b100000));
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        for lane in 0..4 {
            cpu.state.vr[0x72][lane * 4..lane * 4 + 4]
                .copy_from_slice(&(1.5_f32 + lane as f32).to_bits().to_be_bytes());
            cpu.state.vr[0x43][lane * 4..lane * 4 + 4]
                .copy_from_slice(&(2.5_f32 + lane as f32).to_bits().to_be_bytes());
        }
        cpu.step(&mut memory).unwrap();
        for lane in 0..4 {
            let offset = lane * 4;
            let actual = f32::from_bits(u32::from_be_bytes(
                cpu.state.vr[0x7D][offset..offset + 4].try_into().unwrap(),
            ));
            assert_eq!(actual, 4.0 + (lane as f32 * 2.0));
        }

        cpu.state.vr[0x72] = [
            0x00, 0x7F, 0xFF, 0x80, 0x00, 0x01, 0xFF, 0xFF, 0x00, 0x02, 0x00, 0x03, 0x00, 0x04,
            0x00, 0x05,
        ];
        cpu.state.vr[0x43] = [
            0x00, 0x80, 0x00, 0x7F, 0x00, 0x02, 0x00, 0x03, 0x00, 0x04, 0x00, 0x05, 0x00, 0x06,
            0x00, 0x07,
        ];
        cpu.step(&mut memory).unwrap();
        assert_eq!(
            cpu.state.vr[0x7D],
            [
                0x7F, 0x80, 0x01, 0xFF, 0x02, 0x03, 0x04, 0x05, 0x7F, 0x7F, 0x02, 0x03, 0x04, 0x05,
                0x06, 0x07
            ]
        );
        assert_ne!(cpu.state.vscr & (1 << 31), 0);
    }

    #[test]
    fn vmx128_logical_instructions_execute_with_extended_register_indices() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 20);
        let encode_vmx128 = |vd: u32, va: u32, vb: u32, operation: u32| {
            (5 << 26)
                | ((vd & 0x1F) << 21)
                | ((va & 0x1F) << 16)
                | ((vb & 0x1F) << 11)
                | (((vd >> 5) & 0x3) << 2)
                | (((va >> 5) & 0x1) << 5)
                | (((va >> 6) & 0x1) << 10)
                | ((vb >> 5) & 0x3)
                | (((operation >> 2) & 0xF) << 6)
                | ((operation & 0x1) << 4)
        };
        let operations = [0b100001, 0b100101, 0b101001, 0b101101, 0b110001];
        for (index, operation) in operations.into_iter().enumerate() {
            put_instruction(
                &mut memory,
                0x1000 + (index as u32 * 4),
                encode_vmx128(0x7D, 0x72, 0x43, operation),
            );
        }

        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        let a = [
            0xF0, 0x0F, 0xAA, 0x55, 0xFF, 0x00, 0x81, 0x18, 0x12, 0x34, 0x56, 0x78, 0x9A, 0xBC,
            0xDE, 0xF0,
        ];
        let b = [
            0x0F, 0xF0, 0x0F, 0xF0, 0x55, 0xAA, 0x18, 0x81, 0xFF, 0x0F, 0xF0, 0xAA, 0x55, 0x33,
            0xCC, 0x0F,
        ];
        cpu.state.vr[0x72] = a;
        cpu.state.vr[0x43] = b;

        for (index, operation) in operations.into_iter().enumerate() {
            cpu.step(&mut memory).unwrap();
            let expected = std::array::from_fn(|lane| match operation {
                0b100001 => a[lane] & b[lane],
                0b100101 => a[lane] & !b[lane],
                0b101001 => !(a[lane] | b[lane]),
                0b101101 => a[lane] | b[lane],
                0b110001 => a[lane] ^ b[lane],
                _ => unreachable!(),
            });
            assert_eq!(cpu.state.vr[0x7D], expected, "operation {operation:#08b}");
            assert_eq!(cpu.state.pc, 0x1004 + index as u32 * 4);
        }
    }

    #[test]
    fn vmx128_byte_shifts_cover_left_right_zero_and_extended_registers() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 8);
        let encode_vmx128 = |vd: u32, va: u32, vb: u32, operation: u32| {
            (5 << 26)
                | ((vd & 0x1F) << 21)
                | ((va & 0x1F) << 16)
                | ((vb & 0x1F) << 11)
                | (((vd >> 5) & 0x3) << 2)
                | (((va >> 5) & 0x1) << 5)
                | (((va >> 6) & 0x1) << 10)
                | ((vb >> 5) & 0x3)
                | (((operation >> 2) & 0xF) << 6)
                | ((operation & 0x1) << 4)
        };
        put_instruction(
            &mut memory,
            0x1000,
            encode_vmx128(0x7D, 0x72, 0x43, 0b111001),
        );
        put_instruction(
            &mut memory,
            0x1004,
            encode_vmx128(0x7D, 0x72, 0x43, 0b111101),
        );

        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        let source = std::array::from_fn(|index| index as u8);
        cpu.state.vr[0x72] = source;
        cpu.state.vr[0x43] = [0; 16];
        cpu.state.vr[0x43][15] = 0x10;

        cpu.step(&mut memory).unwrap();
        assert_eq!(
            cpu.state.vr[0x7D],
            [2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 0, 0]
        );

        cpu.state.vr[0x43][15] = 0x08;
        cpu.step(&mut memory).unwrap();
        assert_eq!(
            cpu.state.vr[0x7D],
            [0, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14]
        );
        assert_eq!(cpu.state.pc, 0x1008);
    }

    #[test]
    fn vmx128_word_permutation_immediate_uses_extended_registers_and_guest_word_order() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 8);
        let encode_vpermwi128 = |vd: u32, vb: u32, permutation: u32| {
            (6 << 26)
                | (1 << 9)
                | (1 << 4)
                | ((vd & 0x1F) << 21)
                | ((permutation & 0x1F) << 16)
                | ((vb & 0x1F) << 11)
                | (((permutation >> 5) & 0x7) << 6)
                | (((vd >> 5) & 0x3) << 2)
                | ((vb >> 5) & 0x3)
        };
        // Identity permutation, followed by reverse word order.
        put_instruction(&mut memory, 0x1000, encode_vpermwi128(0x7D, 0x43, 0x1B));
        put_instruction(&mut memory, 0x1004, encode_vpermwi128(0x7D, 0x43, 0xE4));

        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.vr[0x43] = [
            0x00, 0x01, 0x02, 0x03, 0x10, 0x11, 0x12, 0x13, 0x20, 0x21, 0x22, 0x23, 0x30, 0x31,
            0x32, 0x33,
        ];

        cpu.step(&mut memory).unwrap();
        assert_eq!(
            cpu.state.vr[0x7D],
            [
                0x00, 0x01, 0x02, 0x03, 0x10, 0x11, 0x12, 0x13, 0x20, 0x21, 0x22, 0x23, 0x30, 0x31,
                0x32, 0x33,
            ]
        );

        cpu.step(&mut memory).unwrap();
        assert_eq!(
            cpu.state.vr[0x7D],
            [
                0x30, 0x31, 0x32, 0x33, 0x20, 0x21, 0x22, 0x23, 0x10, 0x11, 0x12, 0x13, 0x00, 0x01,
                0x02, 0x03,
            ]
        );
        assert_eq!(cpu.state.pc, 0x1008);
    }

    #[test]
    fn vmx_aligned_load_store_round_trip_vector_bytes() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 64);
        // lvx v1,r3,r4; stvx v1,r5,r6
        put_instruction(
            &mut memory,
            0x1000,
            (31 << 26) | (1 << 21) | (3 << 16) | (4 << 11) | (103 << 1),
        );
        put_instruction(
            &mut memory,
            0x1004,
            (31 << 26) | (1 << 21) | (5 << 16) | (6 << 11) | (231 << 1),
        );
        for index in 0..16 {
            memory
                .write_u8(GuestAddress(0x1010 + index), (0xA0 + index) as u8)
                .unwrap();
        }

        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.gpr[3] = 0x1013;
        cpu.state.gpr[4] = 0;
        cpu.state.gpr[5] = 0x1023;
        cpu.state.gpr[6] = 0;

        cpu.step(&mut memory).unwrap();
        cpu.step(&mut memory).unwrap();

        assert_eq!(
            cpu.state.vr[1],
            std::array::from_fn(|index| (0xA0 + index) as u8)
        );
        for index in 0..16 {
            assert_eq!(
                memory.read_u8(GuestAddress(0x1020 + index)),
                Ok((0xA0 + index) as u8)
            );
        }
    }

    #[test]
    fn floating_point_single_and_double_memory_operations_round_trip() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 64);
        // lfs f1,0(r3); stfd f2,8(r3); lfd f3,8(r3); stfs f3,16(r3)
        put_instruction(&mut memory, 0x1000, (48 << 26) | (1 << 21) | (3 << 16));
        put_instruction(&mut memory, 0x1004, (54 << 26) | (2 << 21) | (3 << 16) | 8);
        put_instruction(&mut memory, 0x1008, (50 << 26) | (3 << 21) | (3 << 16) | 8);
        put_instruction(&mut memory, 0x100C, (52 << 26) | (3 << 21) | (3 << 16) | 16);
        memory
            .write_u32_be(GuestAddress(0x1010), 1.5_f32.to_bits())
            .unwrap();

        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.gpr[3] = 0x1010;
        cpu.state.fpr[2] = 2.25;

        for _ in 0..4 {
            cpu.step(&mut memory).unwrap();
        }

        assert_eq!(cpu.state.fpr[1], 1.5);
        assert_eq!(cpu.state.fpr[3], 2.25);
        assert_eq!(
            memory.read_u32_be(GuestAddress(0x1020)),
            Ok(2.25_f32.to_bits())
        );
    }

    #[test]
    fn addic_sets_carry_and_andi_updates_cr0() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 8);
        // addic r4,r3,1
        put_instruction(&mut memory, 0x1000, (12 << 26) | (4 << 21) | (3 << 16) | 1);
        // andi. r5,r4,0xFFFF
        put_instruction(
            &mut memory,
            0x1004,
            (28 << 26) | (5 << 21) | (4 << 16) | 0xFFFF,
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.gpr[3] = u64::MAX;

        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.gpr[4], 0);
        assert_ne!(cpu.state.xer & (1 << 29), 0);
        cpu.step(&mut memory).unwrap();

        assert_eq!(cpu.state.gpr[5], 0);
        assert_eq!(cpu.state.cr[0] & 0x0E, 0b0010);
    }

    #[test]
    fn carry_comes_from_the_low_word_like_canary() {
        // The D3D runtime tests `x == 0xFFFF0000` as sub; subfic r,r,0; subfe r,r,r on a
        // value whose upper word is 1 after the 64-bit sub. Canary derives CA from the low
        // 32 bits, so the test must read "equal" (CA = 1) and yield zero.
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 8);
        // subfic r11,r11,0 ; subfe r11,r11,r11
        put_instruction(&mut memory, 0x1000, (8 << 26) | (11 << 21) | (11 << 16));
        put_instruction(
            &mut memory,
            0x1004,
            (31 << 26) | (11 << 21) | (11 << 16) | (11 << 11) | (136 << 1),
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.gpr[11] = 0x1_0000_0000;
        cpu.step(&mut memory).unwrap();
        assert_ne!(
            cpu.state.xer & (1 << 29),
            0,
            "subfic carry from the low word"
        );
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.gpr[11], 0);

        // addic: carry out of bit 31 only, whatever the upper word holds.
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        put_instruction(&mut memory, 0x1000, (12 << 26) | (4 << 21) | (3 << 16) | 1);
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.gpr[3] = 0x0000_0001_FFFF_FFFF;
        cpu.step(&mut memory).unwrap();
        assert_ne!(cpu.state.xer & (1 << 29), 0);
        assert_eq!(cpu.state.gpr[4], 0x2_0000_0000);
    }

    #[test]
    fn mulli_reads_gpr_zero_as_a_register() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        // mulli r4,r0,2
        put_instruction(&mut memory, 0x1000, (7 << 26) | (4 << 21) | 2);
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.gpr[0] = 3;

        cpu.step(&mut memory).unwrap();

        assert_eq!(cpu.state.gpr[4], 6);
    }

    #[test]
    fn rlwinm_rotates_and_masks_word_results() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 8);
        // rlwinm r4,r3,8,8,23
        put_instruction(
            &mut memory,
            0x1000,
            (21 << 26) | (3 << 21) | (4 << 16) | (8 << 11) | (8 << 6) | (23 << 1),
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.gpr[3] = 0x1234_5678;

        cpu.step(&mut memory).unwrap();

        assert_eq!(cpu.state.gpr[4], 0x0056_7800);
    }

    #[test]
    fn rotate_word_updates_cr0_only_when_rc_is_set() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 8);
        // rlwinm r9,r9,0,30,27 as emitted by XSDK: MB >= 16, Rc = 0.
        put_instruction(&mut memory, 0x1000, 0x5529_07B6);
        // rlwinm. r4,r3,0,0,31: MB < 16, Rc = 1.
        put_instruction(
            &mut memory,
            0x1004,
            (21 << 26) | (3 << 21) | (4 << 16) | (31 << 1) | 1,
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.gpr[9] = 8;
        cpu.set_cr_field(0, std::cmp::Ordering::Greater);
        let before = cpu.state.cr;

        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.gpr[9], 0);
        assert_eq!(cpu.state.cr, before);

        cpu.step(&mut memory).unwrap();
        assert_ne!(cpu.state.cr, before);
    }

    #[test]
    fn stw_and_lwz_round_trip_big_endian_memory() {
        let mut memory = GuestMemory::new(GuestAddress(0), 0x2000);
        // stw r3, 16(r0)
        put_instruction(&mut memory, 0x1000, (36 << 26) | (3 << 21) | 16);
        // lwz r4, 16(r0)
        put_instruction(&mut memory, 0x1004, (32 << 26) | (4 << 21) | 16);
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.gpr[3] = 0x1234_ABCD_FEDC_BA98;

        cpu.step(&mut memory).unwrap();
        assert_eq!(memory.read_u32_be(GuestAddress(0x10)), Ok(0xFEDC_BA98));
        cpu.step(&mut memory).unwrap();

        assert_eq!(cpu.state.gpr[4], 0xFEDC_BA98);
        assert_eq!(cpu.state.pc, 0x1008);
    }

    #[test]
    fn interpreter_uses_permissioned_address_space() {
        let mut memory = GuestAddressSpace::new();
        memory
            .map(
                GuestAddress(0x1000),
                16,
                MemoryPermissions::READ_WRITE_EXECUTE,
            )
            .unwrap();
        memory
            .write_u32_be(GuestAddress(0x1000), (14 << 26) | (3 << 21) | 9)
            .unwrap();
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;

        cpu.step(&mut memory).unwrap();

        assert_eq!(cpu.state.gpr[3], 9);
        assert_eq!(cpu.state.pc, 0x1004);
    }

    #[test]
    fn unsupported_instruction_fails_instead_of_succeeding_silently() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        put_instruction(&mut memory, 0x1000, 0);
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;

        assert_eq!(
            cpu.step(&mut memory),
            Err(PpcError::UnsupportedInstruction {
                pc: 0x1000,
                opcode: 0
            })
        );
    }

    #[test]
    fn instruction_fetch_fault_becomes_pending_instruction_storage_exception() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 0);
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;

        assert_eq!(
            cpu.step(&mut memory),
            Err(PpcError::PendingException(
                PpcException::InstructionStorage {
                    instruction_pc: 0x1000
                }
            ))
        );
    }

    #[test]
    fn exact_single_precision_subnormal_raises_underflow_when_ue_is_enabled() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        // fadds f1,f2,f3
        put_instruction(
            &mut memory,
            0x1000,
            (59 << 26) | (1 << 21) | (2 << 16) | (3 << 11) | (21 << 1),
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.fpr[2] = f32::from_bits(1) as f64;
        cpu.state.fpr[3] = 0.0;
        cpu.state.fpscr = 1 << 5; // UE
        cpu.state.msr = PPC_MSR_FE0 | PPC_MSR_FE1 | PPC_MSR_FP; // precise FP exception mode enabled

        cpu.step(&mut memory).unwrap();

        assert_eq!(
            cpu.take_pending_exception(),
            Some(PpcException::FloatingPoint {
                instruction_pc: 0x1000,
                causes: 1 << 27,
                mode: PpcFpExceptionMode::Precise,
            })
        );
        assert_eq!(cpu.state.fpr[1], 2.0_f64.powi(43)); // enabled underflow adjusts exponent by +192
        assert_ne!(cpu.state.fpscr & (1 << 27), 0); // enabled underflow: UX
        assert_eq!(cpu.state.fpscr & 0x0001_F000, 0x0000_4000); // adjusted positive normal
        assert_ne!(cpu.state.fpscr & (1 << 30), 0); // FEX
    }

    #[test]
    fn exact_single_precision_subnormal_does_not_raise_underflow_when_ue_is_disabled() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        // fadds f1,f2,f3
        put_instruction(
            &mut memory,
            0x1000,
            (59 << 26) | (1 << 21) | (2 << 16) | (3 << 11) | (21 << 1),
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.fpr[2] = f32::from_bits(1) as f64;
        cpu.state.fpr[3] = 0.0;
        cpu.state.fpscr = 0; // UE disabled

        cpu.step(&mut memory).unwrap();

        assert_eq!(cpu.pending_exception(), None);
        assert_eq!(
            cpu.state.fpr[1].to_bits(),
            (f32::from_bits(1) as f64).to_bits()
        );
        assert_eq!(cpu.state.fpscr & (1 << 27), 0); // exact subnormal: no UX
        assert_eq!(cpu.state.fpscr & (1 << 30), 0); // no enabled exception summary
    }
    #[test]
    fn enabled_floating_point_invalid_exception_is_reported_to_cpu_layer() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        // fdiv f1,f2,f3
        put_instruction(
            &mut memory,
            0x1000,
            (63 << 26) | (1 << 21) | (2 << 16) | (3 << 11) | (18 << 1),
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.fpr[1] = 123.0;
        cpu.state.fpr[2] = 0.0;
        cpu.state.fpr[3] = 0.0;
        cpu.state.fpscr = 1 << 7; // VE
        cpu.state.msr = PPC_MSR_FE0 | PPC_MSR_FE1 | PPC_MSR_FP; // precise FP exception mode

        let expected = PpcException::FloatingPoint {
            instruction_pc: 0x1000,
            causes: (1 << 29) | (1 << 21),
            mode: PpcFpExceptionMode::Precise,
        };
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.pending_exception(), Some(expected));
        assert_eq!(cpu.take_pending_exception(), Some(expected));
        assert_eq!(cpu.state.fpr[1], 123.0); // enabled invalid suppresses destination write
    }

    #[test]
    fn mtfsfi_enabling_existing_fpscr_cause_raises_fp_exception() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        // mtfsfi 6,8: set FPSCR[VE] while VXZDZ is already sticky.
        put_instruction(
            &mut memory,
            0x1000,
            (63 << 26) | (6 << 23) | (8 << 12) | (134 << 1),
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.fpscr = 1 << 21; // VXZDZ, VE initially clear
        cpu.state.msr = PPC_MSR_FE0 | PPC_MSR_FE1 | PPC_MSR_FP;

        cpu.step(&mut memory).unwrap();

        assert_eq!(
            cpu.pending_exception(),
            Some(PpcException::FloatingPoint {
                instruction_pc: 0x1000,
                causes: (1 << 29) | (1 << 21),
                mode: PpcFpExceptionMode::Precise,
            })
        );
        assert_eq!(cpu.state.fpscr & (1 << 31), 0); // mtfsfi does not implicitly set FX
        assert_ne!(cpu.state.fpscr & (1 << 30), 0); // FEX derived after VE is enabled
    }

    #[test]
    fn mtfsf_setting_invalid_cause_and_enable_raises_fp_exception() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        // mtfsf 0xFF,f2: write VXZDZ and VE in one FPSCR transfer.
        put_instruction(
            &mut memory,
            0x1000,
            (63 << 26) | (0xFF << 17) | (2 << 11) | (711 << 1),
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.fpr[2] = f64::from_bits((1 << 21) | (1 << 7));
        cpu.state.msr = PPC_MSR_FE0 | PPC_MSR_FE1 | PPC_MSR_FP;

        cpu.step(&mut memory).unwrap();

        assert_eq!(
            cpu.pending_exception(),
            Some(PpcException::FloatingPoint {
                instruction_pc: 0x1000,
                causes: (1 << 29) | (1 << 21),
                mode: PpcFpExceptionMode::Precise,
            })
        );
        assert_eq!(cpu.state.fpscr & (1 << 31), 0); // mtfsf explicitly supplied FX=0
        assert_ne!(cpu.state.fpscr & (1 << 30), 0); // FEX recomputed from VX + VE
    }

    #[test]
    fn mtfsb1_setting_invalid_cause_raises_fp_exception() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        // mtfsb1 10: set FPSCR[VXZDZ].
        put_instruction(&mut memory, 0x1000, (63 << 26) | (10 << 21) | (38 << 1));
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.fpscr = 1 << 7; // VE already enabled
        cpu.state.msr = PPC_MSR_FE0 | PPC_MSR_FE1 | PPC_MSR_FP;

        cpu.step(&mut memory).unwrap();

        assert_eq!(
            cpu.pending_exception(),
            Some(PpcException::FloatingPoint {
                instruction_pc: 0x1000,
                causes: (1 << 29) | (1 << 21),
                mode: PpcFpExceptionMode::Precise,
            })
        );
        assert_ne!(cpu.state.fpscr & (1 << 31), 0); // FX set by mtfsb1
    }

    #[test]
    fn msr_fe_bits_decode_all_four_powerpc_exception_modes() {
        let mut cpu = fp_enabled_cpu();
        assert_eq!(cpu.fp_exception_mode(), PpcFpExceptionMode::Disabled);

        cpu.state.msr = PPC_MSR_FE1 | PPC_MSR_FP;
        assert_eq!(
            cpu.fp_exception_mode(),
            PpcFpExceptionMode::ImpreciseNonRecoverable
        );

        cpu.state.msr = PPC_MSR_FE0 | PPC_MSR_FP;
        assert_eq!(
            cpu.fp_exception_mode(),
            PpcFpExceptionMode::ImpreciseRecoverable
        );

        cpu.state.msr = PPC_MSR_FE0 | PPC_MSR_FE1 | PPC_MSR_FP;
        assert_eq!(cpu.fp_exception_mode(), PpcFpExceptionMode::Precise);
    }

    #[test]
    fn imprecise_recoverable_mode_is_preserved_in_fp_exception_event() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        // fdiv f1,f2,f3
        put_instruction(
            &mut memory,
            0x1000,
            (63 << 26) | (1 << 21) | (2 << 16) | (3 << 11) | (18 << 1),
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.fpr[2] = 0.0;
        cpu.state.fpr[3] = 0.0;
        cpu.state.fpscr = 1 << 7; // VE
        cpu.state.msr = PPC_MSR_FE0 | PPC_MSR_FP; // imprecise recoverable

        cpu.step(&mut memory).unwrap();

        assert_eq!(
            cpu.pending_exception(),
            Some(PpcException::FloatingPoint {
                instruction_pc: 0x1000,
                causes: (1 << 29) | (1 << 21),
                mode: PpcFpExceptionMode::ImpreciseRecoverable,
            })
        );
    }

    #[test]
    fn mtmsr_l_form_is_not_misinterpreted_as_a_full_msr_write() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        // mtmsr r3,1 (L=1)
        put_instruction(
            &mut memory,
            0x1000,
            (31 << 26) | (3 << 21) | (1 << 16) | (146 << 1),
        );
        let mut cpu = PpcInterpreter::default();
        cpu.state.pc = 0x1000;
        cpu.state.gpr[3] = PPC_MSR_FE0 | PPC_MSR_FE1;

        assert_eq!(
            cpu.step(&mut memory),
            Err(PpcError::PendingException(PpcException::Program {
                instruction_pc: 0x1000,
                cause: PpcProgramExceptionCause::IllegalInstruction
            }))
        );
        assert_eq!(cpu.state.msr, 0);
        assert_eq!(cpu.state.pc, 0x1000);
    }

    #[test]
    fn mtmsr_enabling_fp_exceptions_with_sticky_fex_raises_at_next_pc() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 8);
        // mtmsr r3; addi r4,r4,1
        put_instruction(&mut memory, 0x1000, (31 << 26) | (3 << 21) | (146 << 1));
        put_instruction(&mut memory, 0x1004, (14 << 26) | (4 << 21) | (4 << 16) | 1);
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.gpr[3] = PPC_MSR_FE0 | PPC_MSR_FE1;
        cpu.state.fpscr = (1 << 30) | (1 << 29) | (1 << 24) | (1 << 7);

        cpu.step(&mut memory).unwrap();

        let pending = PpcException::FloatingPointEnableTransition {
            next_pc: 0x1004,
            causes: (1 << 29) | (1 << 24),
            mode: PpcFpExceptionMode::Precise,
        };
        assert_eq!(cpu.state.msr, PPC_MSR_FE0 | PPC_MSR_FE1);
        assert_eq!(cpu.state.pc, 0x1004);
        assert_eq!(cpu.pending_exception(), Some(pending));
        assert_eq!(
            cpu.step(&mut memory),
            Err(PpcError::PendingException(pending))
        );
        assert_eq!(cpu.state.pc, 0x1004);
        assert_eq!(cpu.state.gpr[4], 0);
    }

    #[test]
    fn mtmsr_surfaces_prior_imprecise_fp_event_before_changing_msr() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        // mtmsr r3
        put_instruction(&mut memory, 0x1000, (31 << 26) | (3 << 21) | (146 << 1));
        let mut cpu = PpcInterpreter::default();
        cpu.state.pc = 0x1000;
        cpu.state.gpr[3] = PPC_MSR_FE0 | PPC_MSR_FE1;
        cpu.state.msr = PPC_MSR_FE1;
        cpu.pending_exception = Some(PpcException::FloatingPoint {
            instruction_pc: 0x0FFC,
            causes: (1 << 26) | (1 << 25),
            mode: PpcFpExceptionMode::ImpreciseNonRecoverable,
        });
        let pending = cpu.pending_exception();

        assert_eq!(
            cpu.step(&mut memory),
            Err(PpcError::PendingException(pending.unwrap()))
        );
        assert_eq!(cpu.state.pc, 0x1000);
        assert_eq!(cpu.state.msr, PPC_MSR_FE1);
    }

    #[test]
    fn mtmsr_fe_imprecise_transition_is_still_delivered_at_next_boundary() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 8);
        // mtmsr r3; addi r4,r4,1
        put_instruction(&mut memory, 0x1000, (31 << 26) | (3 << 21) | (146 << 1));
        put_instruction(&mut memory, 0x1004, (14 << 26) | (4 << 21) | (4 << 16) | 1);
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.gpr[3] = PPC_MSR_FE1;
        cpu.state.fpscr = (1 << 30) | (1 << 26) | (1 << 4); // ZX + ZE => FEX

        cpu.step(&mut memory).unwrap();

        let pending = PpcException::FloatingPointEnableTransition {
            next_pc: 0x1004,
            causes: 1 << 26,
            mode: PpcFpExceptionMode::ImpreciseNonRecoverable,
        };
        assert_eq!(cpu.pending_exception(), Some(pending));
        assert_eq!(
            cpu.step(&mut memory),
            Err(PpcError::PendingException(pending))
        );
        assert_eq!(cpu.state.pc, 0x1004);
        assert_eq!(cpu.state.gpr[4], 0);
    }

    #[test]
    fn mtmsr_does_not_retrigger_when_fe_was_already_enabled() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        // mtmsr r3
        put_instruction(&mut memory, 0x1000, (31 << 26) | (3 << 21) | (146 << 1));
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.msr = PPC_MSR_FE0 | PPC_MSR_FP;
        cpu.state.gpr[3] = PPC_MSR_FE0;
        cpu.state.fpscr = (1 << 30) | (1 << 29) | (1 << 24) | (1 << 7);

        cpu.step(&mut memory).unwrap();

        assert_eq!(cpu.pending_exception(), None);
        assert_eq!(cpu.state.pc, 0x1004);
    }

    #[test]
    fn imprecise_fp_exception_is_reported_at_sync_after_prior_work_completes() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 12);
        // fdiv f1,f2,f3; addi r4,r4,1; sync
        put_instruction(
            &mut memory,
            0x1000,
            (63 << 26) | (1 << 21) | (2 << 16) | (3 << 11) | (18 << 1),
        );
        put_instruction(&mut memory, 0x1004, (14 << 26) | (4 << 21) | (4 << 16) | 1);
        put_instruction(&mut memory, 0x1008, (31 << 26) | (598 << 1));
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.fpr[2] = 0.0;
        cpu.state.fpr[3] = 0.0;
        cpu.state.fpscr = 1 << 7; // VE
        cpu.state.msr = PPC_MSR_FE1 | PPC_MSR_FP; // imprecise nonrecoverable

        cpu.step(&mut memory).unwrap();
        let pending = cpu.pending_exception().expect("imprecise FP event");
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.gpr[4], 1);
        assert_eq!(cpu.state.pc, 0x1008);

        assert_eq!(
            cpu.step(&mut memory),
            Err(PpcError::PendingException(pending))
        );
        assert_eq!(cpu.state.pc, 0x100C);
        assert_eq!(cpu.pending_exception(), Some(pending));
    }

    #[test]
    fn imprecise_fp_exception_is_reported_at_isync() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 8);
        // fdiv f1,f2,f3; isync
        put_instruction(
            &mut memory,
            0x1000,
            (63 << 26) | (1 << 21) | (2 << 16) | (3 << 11) | (18 << 1),
        );
        put_instruction(&mut memory, 0x1004, (19 << 26) | (150 << 1));
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.fpr[2] = 0.0;
        cpu.state.fpr[3] = 0.0;
        cpu.state.fpscr = 1 << 7; // VE
        cpu.state.msr = PPC_MSR_FE0 | PPC_MSR_FP; // imprecise recoverable

        cpu.step(&mut memory).unwrap();
        let pending = cpu.pending_exception().expect("imprecise FP event");

        assert_eq!(
            cpu.step(&mut memory),
            Err(PpcError::PendingException(pending))
        );
        assert_eq!(cpu.state.pc, 0x1008);
        assert_eq!(cpu.pending_exception(), Some(pending));
    }

    #[test]
    fn imprecise_fp_exception_mode_does_not_block_following_instruction() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 8);
        // fdiv f1,f2,f3; addi r4,r4,1
        put_instruction(
            &mut memory,
            0x1000,
            (63 << 26) | (1 << 21) | (2 << 16) | (3 << 11) | (18 << 1),
        );
        put_instruction(&mut memory, 0x1004, (14 << 26) | (4 << 21) | (4 << 16) | 1);
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.fpr[2] = 0.0;
        cpu.state.fpr[3] = 0.0;
        cpu.state.fpscr = 1 << 7; // VE
        cpu.state.msr = PPC_MSR_FE1 | PPC_MSR_FP; // imprecise nonrecoverable

        cpu.step(&mut memory).unwrap();
        assert_eq!(
            cpu.pending_exception(),
            Some(PpcException::FloatingPoint {
                instruction_pc: 0x1000,
                causes: (1 << 29) | (1 << 21),
                mode: PpcFpExceptionMode::ImpreciseNonRecoverable,
            })
        );

        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.gpr[4], 1);
        assert_eq!(cpu.state.pc, 0x1008);
    }

    #[test]
    fn fpscr_enabled_exception_is_not_dispatched_when_msr_fe_bits_are_clear() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        // fdiv f1,f2,f3
        put_instruction(
            &mut memory,
            0x1000,
            (63 << 26) | (1 << 21) | (2 << 16) | (3 << 11) | (18 << 1),
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.fpr[2] = 0.0;
        cpu.state.fpr[3] = 0.0;
        cpu.state.fpscr = 1 << 7; // VE enabled, but MSR[FE0:FE1] = 00

        cpu.step(&mut memory).unwrap();

        assert_eq!(cpu.pending_exception(), None);
        assert_ne!(cpu.state.fpscr & (1 << 29), 0); // sticky VX is still recorded
        assert_ne!(cpu.state.fpscr & (1 << 30), 0); // FPSCR FEX still reflects VE + VX
    }

    #[test]
    fn interpreter_does_not_drop_an_unconsumed_fp_exception_on_next_step() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 8);
        // fdiv f1,f2,f3; nop-like supported addi r0,r0,0
        put_instruction(
            &mut memory,
            0x1000,
            (63 << 26) | (1 << 21) | (2 << 16) | (3 << 11) | (18 << 1),
        );
        put_instruction(&mut memory, 0x1004, 14 << 26);
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.fpr[2] = 0.0;
        cpu.state.fpr[3] = 0.0;
        cpu.state.fpscr = 1 << 7; // VE
        cpu.state.msr = PPC_MSR_FE0 | PPC_MSR_FE1 | PPC_MSR_FP;

        cpu.step(&mut memory).unwrap();
        let pending = cpu.pending_exception().expect("enabled FP exception");
        assert_eq!(
            cpu.step(&mut memory),
            Err(PpcError::PendingException(pending))
        );
        assert_eq!(cpu.state.pc, 0x1004);
        assert_eq!(cpu.pending_exception(), Some(pending));
    }

    #[test]
    fn disabled_floating_point_invalid_exception_does_not_notify_cpu_layer() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        // fdiv f1,f2,f3
        put_instruction(
            &mut memory,
            0x1000,
            (63 << 26) | (1 << 21) | (2 << 16) | (3 << 11) | (18 << 1),
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.fpr[2] = 0.0;
        cpu.state.fpr[3] = 0.0;

        cpu.step(&mut memory).unwrap();

        assert_ne!(cpu.state.fpscr & (1 << 29), 0); // sticky VX still records
    }

    #[test]
    fn enabled_inexact_single_precision_emits_guest_exception_event() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        // fadds f1,f2,f3
        put_instruction(
            &mut memory,
            0x1000,
            (59 << 26) | (1 << 21) | (2 << 16) | (3 << 11) | (21 << 1),
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.fpr[2] = 1.0;
        cpu.state.fpr[3] = 2.0_f64.powi(-24);
        cpu.state.fpscr = 1 << 3; // XE
        cpu.state.msr = PPC_MSR_FE0 | PPC_MSR_FE1 | PPC_MSR_FP; // precise FP exception mode

        cpu.step(&mut memory).unwrap();

        assert_eq!(cpu.state.fpr[1], 1.0); // tie rounds to even
        assert_eq!(
            cpu.take_pending_exception(),
            Some(PpcException::FloatingPoint {
                instruction_pc: 0x1000,
                causes: 1 << 25,
                mode: PpcFpExceptionMode::Precise,
            })
        );
        assert_ne!(cpu.state.fpscr & (1 << 25), 0); // XX
        assert_ne!(cpu.state.fpscr & (1 << 30), 0); // FEX
    }

    #[test]
    fn enabled_ordered_nan_compare_reports_vxvc_cause_to_cpu_layer() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        // fcmpo cr1,f2,f3
        put_instruction(
            &mut memory,
            0x1000,
            (63 << 26) | (1 << 23) | (2 << 16) | (3 << 11) | (32 << 1),
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.fpr[2] = f64::NAN;
        cpu.state.fpr[3] = 1.0;
        cpu.state.fpscr = 1 << 7; // VE
        cpu.state.msr = PPC_MSR_FE0 | PPC_MSR_FE1 | PPC_MSR_FP; // precise FP exception mode

        cpu.step(&mut memory).unwrap();

        assert_eq!(
            cpu.take_pending_exception(),
            Some(PpcException::FloatingPoint {
                instruction_pc: 0x1000,
                causes: (1 << 29) | (1 << 19),
                mode: PpcFpExceptionMode::Precise,
            })
        );
        assert_ne!(cpu.state.fpscr & (1 << 19), 0); // VXVC
    }

    #[test]
    fn fpscr_instructions_deliver_prior_imprecise_fp_exceptions_before_execution() {
        let fpscr_instructions = [
            (63 << 26) | (1 << 23) | (64 << 1),  // mcrfs cr1, fpscr0
            (63 << 26) | (1 << 21) | (583 << 1), // mffs f1
            (63 << 26) | (7 << 21) | (38 << 1),  // mtfsb1
            (63 << 26) | (7 << 21) | (70 << 1),  // mtfsb0
            (63 << 26) | (7 << 23) | (1 << 12) | (134 << 1), // mtfsfi
            (63 << 26) | (0xFF << 17) | (1 << 11) | (711 << 1), // mtfsf
        ];
        let pending = PpcException::FloatingPoint {
            instruction_pc: 0x0FFC,
            causes: (1 << 29) | (1 << 21),
            mode: PpcFpExceptionMode::ImpreciseRecoverable,
        };

        for instruction in fpscr_instructions {
            let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
            put_instruction(&mut memory, 0x1000, instruction);
            let mut cpu = fp_enabled_cpu();
            cpu.state.pc = 0x1000;
            cpu.state.fpscr = 0xA123_4567;
            cpu.state.fpr[1] = f64::from_bits(0xFFF8_0000_7654_3210);
            cpu.pending_exception = Some(pending);

            let original_fpscr = cpu.state.fpscr;
            let original_fpr_bits = cpu.state.fpr.map(|value| value.to_bits());
            let original_cr = cpu.state.cr;

            assert_eq!(
                cpu.step(&mut memory),
                Err(PpcError::PendingException(pending))
            );
            assert_eq!(cpu.state.pc, 0x1000);
            assert_eq!(cpu.state.fpscr, original_fpscr);
            assert_eq!(
                cpu.state.fpr.map(|value| value.to_bits()),
                original_fpr_bits
            );
            assert_eq!(cpu.state.cr, original_cr);
            assert_eq!(cpu.pending_exception(), Some(pending));
        }
    }

    #[test]
    fn mtfsf_sets_exception_cause_without_implicitly_setting_fx() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        // mtfsf 0xFF,f2: write VXSQRT while explicitly keeping FX clear.
        put_instruction(
            &mut memory,
            0x1000,
            (63 << 26) | (0xFF << 17) | (2 << 11) | (711 << 1),
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.fpr[2] = f64::from_bits(1 << 9);

        cpu.step(&mut memory).unwrap();

        assert_ne!(cpu.state.fpscr & (1 << 9), 0); // VXSQRT
        assert_ne!(cpu.state.fpscr & (1 << 29), 0); // VX summary
        assert_eq!(cpu.state.fpscr & (1 << 31), 0); // FX comes only from source bit 31
    }

    #[test]
    fn precise_fp_exception_enters_program_vector_and_saves_xenon_state() {
        let mut cpu = fp_enabled_cpu();
        let original_msr = 0x0000_1234_0000_0030 | PPC_MSR_FE0 | PPC_MSR_FE1;
        let exception = PpcException::FloatingPoint {
            instruction_pc: 0x1234,
            causes: 1 << 29,
            mode: PpcFpExceptionMode::Precise,
        };
        cpu.state.pc = 0x1238;
        cpu.state.msr = original_msr;
        cpu.pending_exception = Some(exception);

        assert_eq!(cpu.enter_pending_exception(), Some(exception));

        assert_eq!(cpu.state.srr0, 0x1234);
        assert_eq!(
            cpu.state.srr1 & PPC_SRR1_FP_ENABLED_EXCEPTION,
            PPC_SRR1_FP_ENABLED_EXCEPTION
        );
        assert_eq!(cpu.state.srr1 & PPC_SRR1_IMPRECISE, 0);
        assert_eq!(
            cpu.state.srr1 & 0xFFFF_FFFF_87C0_FFFF,
            original_msr & 0xFFFF_FFFF_87C0_FFFF
        );
        assert_eq!(cpu.state.pc, PPC_PROGRAM_EXCEPTION_VECTOR);
        assert_eq!(cpu.state.msr & (PPC_MSR_FE0 | PPC_MSR_FE1), 0);
        assert_eq!(cpu.state.msr & 0x30, 0); // Xenon exception entry clears IR and DR.
        assert_eq!(cpu.state.msr & PPC_MSR_SF, PPC_MSR_SF);
        assert_eq!(cpu.state.msr & PPC_MSR_HV, 0);
        assert_eq!(cpu.pending_exception(), None);
    }

    #[test]
    fn imprecise_fp_exception_saves_first_faulting_instruction_without_subsequent_marker() {
        let mut cpu = fp_enabled_cpu();
        let exception = PpcException::FloatingPoint {
            instruction_pc: 0x1008,
            causes: 1 << 25,
            mode: PpcFpExceptionMode::ImpreciseRecoverable,
        };
        cpu.state.pc = 0x1020; // A later synchronization boundary reported it.
        cpu.state.msr = PPC_MSR_FE0 | PPC_MSR_FP;
        cpu.pending_exception = Some(exception);

        assert_eq!(cpu.enter_pending_exception(), Some(exception));

        assert_eq!(cpu.state.srr0, 0x1008);
        assert_eq!(
            cpu.state.srr1 & PPC_SRR1_FP_ENABLED_EXCEPTION,
            PPC_SRR1_FP_ENABLED_EXCEPTION
        );
        assert_eq!(cpu.state.srr1 & PPC_SRR1_IMPRECISE, 0);
        assert_eq!(cpu.state.pc, PPC_PROGRAM_EXCEPTION_VECTOR);
    }

    #[test]
    fn enabling_fe_with_sticky_fex_saves_next_pc_and_subsequent_marker() {
        let mut cpu = fp_enabled_cpu();
        let exception = PpcException::FloatingPointEnableTransition {
            next_pc: 0x2004,
            causes: 1 << 29,
            mode: PpcFpExceptionMode::ImpreciseNonRecoverable,
        };
        cpu.state.pc = 0x2004;
        cpu.state.msr = PPC_MSR_FE1 | PPC_MSR_FP;
        cpu.pending_exception = Some(exception);

        assert_eq!(cpu.enter_pending_exception(), Some(exception));

        assert_eq!(cpu.state.srr0, 0x2004);
        assert_eq!(
            cpu.state.srr1 & PPC_SRR1_FP_ENABLED_EXCEPTION,
            PPC_SRR1_FP_ENABLED_EXCEPTION
        );
        assert_eq!(cpu.state.srr1 & PPC_SRR1_IMPRECISE, PPC_SRR1_IMPRECISE);
        assert_eq!(cpu.state.pc, PPC_PROGRAM_EXCEPTION_VECTOR);
    }

    #[test]
    fn rfid_restores_fp_exception_context_without_replaying_srr1_syndrome_bits() {
        let mut memory = GuestMemory::new(GuestAddress(0x700), 4);
        // rfid (opcode 19, XO 18).
        put_instruction(&mut memory, 0x700, (19 << 26) | (18 << 1));
        let mut cpu = fp_enabled_cpu();
        let original_msr = 0x0000_1234_0000_0030 | PPC_MSR_FE0 | PPC_MSR_FE1;
        cpu.state.msr = original_msr;
        cpu.state.pc = 0x1234;
        cpu.pending_exception = Some(PpcException::FloatingPoint {
            instruction_pc: 0x1234,
            causes: 1 << 29,
            mode: PpcFpExceptionMode::Precise,
        });

        cpu.enter_pending_exception().unwrap();
        assert_eq!(cpu.state.pc, PPC_PROGRAM_EXCEPTION_VECTOR);
        assert_ne!(cpu.state.srr1 & PPC_SRR1_FP_ENABLED_EXCEPTION, 0);

        cpu.step(&mut memory).unwrap();

        assert_eq!(cpu.state.pc, 0x1234);
        assert_eq!(
            cpu.state.msr & (PPC_MSR_FE0 | PPC_MSR_FE1),
            PPC_MSR_FE0 | PPC_MSR_FE1
        );
        assert_eq!(cpu.state.msr & 0x30, 0x30); // IR/DR restored from SRR1.
        assert_eq!(cpu.state.msr & (1 << 20), 0); // SRR1 bit 43 is exception syndrome.
        assert_eq!(cpu.state.msr & (1 << 16), 0); // SRR1 bit 47 is not copied into the MSR.
    }

    #[test]
    fn data_storage_exception_sets_dar_dsisr_and_enters_vector() {
        let mut cpu = vmx_enabled_cpu();
        cpu.state.pc = 0x1000;
        let exception =
            cpu.raise_data_storage_exception(0x1000, 0xDEAD_BEEF, PpcMemoryAccess::Write);
        assert_eq!(
            exception,
            PpcException::DataStorage {
                instruction_pc: 0x1000,
                effective_address: 0xDEAD_BEEF,
                access: PpcMemoryAccess::Write,
            }
        );
        assert_eq!(cpu.enter_pending_exception(), Some(exception));
        assert_eq!(cpu.state.pc, PPC_DATA_STORAGE_VECTOR);
        assert_eq!(cpu.state.srr0, 0x1000);
        assert_eq!(cpu.state.dar, 0xDEAD_BEEF);
        assert_eq!(cpu.state.dsisr, PPC_DSISR_STORE);

        let mut memory = GuestMemory::new(GuestAddress(PPC_DATA_STORAGE_VECTOR), 8);
        put_instruction(&mut memory, PPC_DATA_STORAGE_VECTOR, encode_spr(3, 19, 339));
        put_instruction(
            &mut memory,
            PPC_DATA_STORAGE_VECTOR + 4,
            encode_spr(4, 18, 339),
        );
        for _ in 0..2 {
            cpu.step(&mut memory).unwrap();
        }
        assert_eq!(cpu.state.gpr[3], 0xDEAD_BEEF);
        assert_eq!(cpu.state.gpr[4], PPC_DSISR_STORE as u64);

        fn encode_spr(rt: u32, spr: u32, xo: u32) -> u32 {
            (31 << 26) | (rt << 21) | ((spr & 0x1F) << 16) | (((spr >> 5) & 0x1F) << 11) | (xo << 1)
        }
    }

    #[test]
    fn mfspr_and_mtspr_access_srr0_and_srr1_for_exception_handlers() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 16);
        let encode_spr = |rt: u32, spr: u32, xo: u32| {
            (31 << 26) | (rt << 21) | ((spr & 0x1F) << 16) | (((spr >> 5) & 0x1F) << 11) | (xo << 1)
        };
        put_instruction(&mut memory, 0x1000, encode_spr(3, 26, 339)); // mfspr r3,SRR0
        put_instruction(&mut memory, 0x1004, encode_spr(4, 27, 339)); // mfspr r4,SRR1
        put_instruction(&mut memory, 0x1008, encode_spr(5, 26, 467)); // mtspr SRR0,r5
        put_instruction(&mut memory, 0x100C, encode_spr(6, 27, 467)); // mtspr SRR1,r6

        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.srr0 = 0x1234_5678;
        cpu.state.srr1 = 0xFEDC_BA98_7654_3210;
        cpu.state.gpr[5] = 0x8765_4321;
        cpu.state.gpr[6] = 0x0123_4567_89AB_CDEF;

        for _ in 0..4 {
            cpu.step(&mut memory).unwrap();
        }

        assert_eq!(cpu.state.gpr[3], 0x1234_5678);
        assert_eq!(cpu.state.gpr[4], 0xFEDC_BA98_7654_3210);
        assert_eq!(cpu.state.srr0, 0x8765_4321);
        assert_eq!(cpu.state.srr1, 0x0123_4567_89AB_CDEF);
        assert_eq!(cpu.state.pc, 0x1010);
    }

    #[test]
    fn mtmsr_preserves_the_full_64_bit_xenon_machine_state_register() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        // mtmsr r3 (opcode 31, XO 146).
        put_instruction(&mut memory, 0x1000, (31 << 26) | (3 << 21) | (146 << 1));
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.gpr[3] = 0xA123_4567_89AB_C1EF;

        cpu.step(&mut memory).unwrap();

        assert_eq!(cpu.state.msr, 0xA123_4567_89AB_C1EF);
        assert_eq!(cpu.state.pc, 0x1004);
    }
    #[test]
    fn step_and_dispatch_enters_program_vector_after_precise_fp_fault() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 8);
        // fdiv f1,f2,f3; addi r4,r4,1 (must not execute before exception entry).
        put_instruction(
            &mut memory,
            0x1000,
            (63 << 26) | (1 << 21) | (2 << 16) | (3 << 11) | (18 << 1),
        );
        put_instruction(&mut memory, 0x1004, (14 << 26) | (4 << 21) | (4 << 16) | 1);
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.msr = PPC_MSR_FE0 | PPC_MSR_FE1 | PPC_MSR_FP;
        cpu.state.fpscr = 1 << 4; // ZE
        cpu.state.fpr[2] = 1.0;
        cpu.state.fpr[3] = 0.0;

        assert_eq!(cpu.step_and_dispatch(&mut memory), Ok(None));
        let delivered = cpu.step_and_dispatch(&mut memory).unwrap();

        assert!(matches!(
            delivered,
            Some(PpcException::FloatingPoint {
                instruction_pc: 0x1000,
                mode: PpcFpExceptionMode::Precise,
                ..
            })
        ));
        assert_eq!(cpu.state.pc, PPC_PROGRAM_EXCEPTION_VECTOR);
        assert_eq!(cpu.state.srr0, 0x1000);
        assert_eq!(cpu.state.gpr[4], 0);
    }
    #[test]
    fn mfmsr_reads_the_full_64_bit_machine_state_register() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        // mfmsr r3 (opcode 31, XO 83).
        put_instruction(&mut memory, 0x1000, (31 << 26) | (3 << 21) | (83 << 1));
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.msr = 0xA121_4567_89AB_81EF;

        cpu.step(&mut memory).unwrap();

        assert_eq!(cpu.state.gpr[3], 0xA121_4567_89AB_81EF);
        assert_eq!(cpu.state.pc, 0x1004);
    }

    #[test]
    fn mtmsrd_l_zero_applies_xenon_alias_bits_and_detects_fp_enable_transition() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        // mtmsrd r3,L=0 (opcode 31, XO 178).
        put_instruction(&mut memory, 0x1000, (31 << 26) | (3 << 21) | (178 << 1));
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.gpr[3] = PPC_MSR_FE0 | PPC_MSR_FE1 | (1 << 62) | (1 << 14);
        cpu.state.fpscr = (1 << 30) | (1 << 26) | (1 << 4); // FEX + ZX + ZE

        cpu.step(&mut memory).unwrap();

        assert_eq!(cpu.state.msr, 0xC000_0000_0000_C930); // Xenon mtmsrd L=0 aliases
        assert_eq!(
            cpu.state.msr & (PPC_MSR_FE0 | PPC_MSR_FE1),
            PPC_MSR_FE0 | PPC_MSR_FE1
        );
        assert!(matches!(
            cpu.pending_exception(),
            Some(PpcException::FloatingPointEnableTransition {
                next_pc: 0x1004,
                mode: PpcFpExceptionMode::Precise,
                ..
            })
        ));
    }

    #[test]
    fn mtmsrd_l_one_updates_only_ee_and_ri() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        // mtmsrd r3,L=1 (opcode 31, XO 178).
        put_instruction(
            &mut memory,
            0x1000,
            (31 << 26) | (3 << 21) | (1 << 16) | (178 << 1),
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.msr = PPC_MSR_FE0 | PPC_MSR_FE1 | 0x1234;
        cpu.state.gpr[3] = (1 << 15) | (1 << 1);

        cpu.step(&mut memory).unwrap();

        assert_eq!(cpu.state.msr, PPC_MSR_FE0 | PPC_MSR_FE1 | 0x9236);
        assert_eq!(cpu.state.pc, 0x1004);
    }
    #[test]
    fn fpu_unavailable_uses_vector_800_and_does_not_set_fp_enabled_syndrome() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        // fadd f1,f2,f3.
        put_instruction(
            &mut memory,
            0x1000,
            (63 << 26) | (1 << 21) | (2 << 16) | (3 << 11) | (21 << 1),
        );
        let mut cpu = vmx_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.fpr[1] = 99.0;
        cpu.state.fpr[2] = 2.0;
        cpu.state.fpr[3] = 3.0;
        let exception = PpcException::FloatingPointUnavailable {
            instruction_pc: 0x1000,
        };

        assert_eq!(
            cpu.step(&mut memory),
            Err(PpcError::PendingException(exception))
        );
        assert_eq!(cpu.state.fpr[1], 99.0);
        assert_eq!(cpu.enter_pending_exception(), Some(exception));
        assert_eq!(cpu.state.srr0, 0x1000);
        assert_eq!(cpu.state.srr1 & PPC_SRR1_FP_ENABLED_EXCEPTION, 0);
        assert_eq!(cpu.state.pc, PPC_FP_UNAVAILABLE_VECTOR);
        assert_eq!(cpu.pending_exception(), None);
    }

    #[test]
    fn fpu_unavailable_gate_covers_arithmetic_loads_and_integer_transfers() {
        let instructions = [
            (63 << 26) | (21 << 1),  // fadd
            48 << 26,                // lfs
            (31 << 26) | (887 << 1), // lfiwzx
        ];
        for instruction in instructions {
            let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
            put_instruction(&mut memory, 0x1000, instruction);
            let mut cpu = PpcInterpreter::default();
            cpu.state.pc = 0x1000;
            assert!(matches!(
                cpu.step(&mut memory),
                Err(PpcError::PendingException(
                    PpcException::FloatingPointUnavailable {
                        instruction_pc: 0x1000
                    }
                ))
            ));
        }
    }

    #[test]
    fn rfid_can_restore_msr_fp_and_resume_the_faulting_fpu_instruction() {
        let mut memory = GuestMemory::new(GuestAddress(0x800), 0x804);
        // rfid at the FPU-unavailable vector, then fadd at the saved PC.
        put_instruction(&mut memory, 0x800, (19 << 26) | (18 << 1));
        put_instruction(
            &mut memory,
            0x1000,
            (63 << 26) | (1 << 21) | (2 << 16) | (3 << 11) | (21 << 1),
        );
        let mut cpu = PpcInterpreter::default();
        cpu.state.pc = 0x1000;
        cpu.state.fpr[2] = 2.0;
        cpu.state.fpr[3] = 3.0;

        let delivered = cpu.step_and_dispatch(&mut memory).unwrap().unwrap();
        assert_eq!(
            delivered,
            PpcException::FloatingPointUnavailable {
                instruction_pc: 0x1000
            }
        );
        assert_eq!(cpu.state.pc, PPC_FP_UNAVAILABLE_VECTOR);

        // The guest handler enables FP in its saved context before rfid.
        cpu.state.srr1 |= PPC_MSR_FP;
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.pc, 0x1000);
        assert_ne!(cpu.state.msr & PPC_MSR_FP, 0);

        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.fpr[1], 5.0);
        assert_eq!(cpu.state.pc, 0x1004);
    }

    #[test]
    fn vmx128_unary_conversions_rounding_and_splats_execute() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 16);
        let encode_unary = |vd: u32, vb: u32, immediate: u32, operation: u32| {
            (6 << 26)
                | ((vd & 0x1F) << 21)
                | ((immediate & 0x1F) << 16)
                | ((vb & 0x1F) << 11)
                | (((vd >> 5) & 3) << 2)
                | ((vb >> 5) & 3)
                | (operation << 4)
        };
        put_instruction(&mut memory, 0x1000, encode_unary(0x7D, 0x43, 1, 0b0101011)); // vcsxwfp128
        put_instruction(&mut memory, 0x1004, encode_unary(0x7D, 0x43, 2, 0b1110011)); // vspltw128
        put_instruction(&mut memory, 0x1008, encode_unary(0x7D, 0x43, 0, 0b0110011)); // vrfim128

        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.vr[0x43] = [
            0x00, 0x00, 0x00, 0x02, 0xFF, 0xFF, 0xFF, 0xFE, 0x00, 0x00, 0x00, 0x03, 0x00, 0x00,
            0x00, 0x04,
        ];
        cpu.step(&mut memory).unwrap();
        assert_eq!(
            cpu.state.vr[0x7D],
            [
                0x3F, 0x80, 0x00, 0x00, 0xBF, 0x80, 0x00, 0x00, 0x3F, 0xC0, 0x00, 0x00, 0x40, 0x00,
                0x00, 0x00,
            ]
        );

        cpu.step(&mut memory).unwrap();
        assert_eq!(
            cpu.state.vr[0x7D],
            [
                0x00, 0x00, 0x00, 0x03, 0x00, 0x00, 0x00, 0x03, 0x00, 0x00, 0x00, 0x03, 0x00, 0x00,
                0x00, 0x03
            ]
        );

        cpu.state.vr[0x43] = [
            0x3F, 0xC0, 0x00, 0x00, // 1.5
            0xBF, 0xC0, 0x00, 0x00, // -1.5
            0x40, 0x60, 0x00, 0x00, // 3.5
            0xC0, 0x60, 0x00, 0x00, // -3.5
        ];
        cpu.step(&mut memory).unwrap();
        assert_eq!(
            cpu.state.vr[0x7D],
            [
                0x3F, 0x80, 0x00, 0x00, // floor(1.5) = 1
                0xC0, 0x00, 0x00, 0x00, // floor(-1.5) = -2
                0x40, 0x40, 0x00, 0x00, // floor(3.5) = 3
                0xC0, 0x80, 0x00, 0x00, // floor(-3.5) = -4
            ]
        );
    }
    #[test]
    fn classic_altivec_arithmetic_compare_splat_and_permute_execute() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 24);
        let encode = |vd: u32, va: u32, vb: u32, xo: u32| {
            (4 << 26) | (vd << 21) | (va << 16) | (vb << 11) | xo
        };
        put_instruction(&mut memory, 0x1000, encode(1, 2, 3, 2)); // vmaxub
        put_instruction(&mut memory, 0x1004, encode(1, 2, 3, 512)); // vaddubs
        put_instruction(&mut memory, 0x1008, encode(1, 2, 3, 6 | (1 << 10))); // vcmpequb Rc
        put_instruction(&mut memory, 0x100C, encode(1, 0x1E, 3, 780)); // vspltisb -2
        put_instruction(&mut memory, 0x1010, encode(1, 2, 3, 43 | (5 << 6))); // vperm
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.vr[2] = [
            0, 255, 1, 254, 2, 253, 3, 252, 4, 251, 5, 250, 6, 249, 7, 248,
        ];
        cpu.state.vr[3] = [
            255, 0, 254, 1, 253, 2, 252, 3, 251, 4, 250, 5, 249, 6, 248, 7,
        ];
        cpu.state.vr[5] = [0x80, 0x90, 1, 17, 2, 18, 3, 19, 4, 20, 5, 21, 6, 22, 7, 23];

        cpu.step(&mut memory).unwrap();
        assert_eq!(
            cpu.state.vr[1],
            [
                255, 255, 254, 254, 253, 253, 252, 252, 251, 251, 250, 250, 249, 249, 248, 248
            ]
        );
        cpu.step(&mut memory).unwrap();
        assert_eq!(
            cpu.state.vr[1],
            [
                255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255
            ]
        );
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.cr[6], 0b0010);
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.vr[1], [0xFE; 16]);
        cpu.step(&mut memory).unwrap();
        assert_eq!(
            cpu.state.vr[1],
            [0, 0, 255, 0, 1, 254, 254, 1, 2, 253, 253, 2, 3, 252, 252, 3]
        );
    }
    #[test]
    fn altivec_vcmpbfp_sets_both_nan_bits_and_summarizes_bounds() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        let instruction = (4 << 26) | (1 << 21) | (2 << 16) | (3 << 11) | 966 | (1 << 10);
        put_instruction(&mut memory, 0x1000, instruction);

        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        let a = [0.0_f32, 2.0, -2.0, f32::NAN];
        let b = [1.0_f32; 4];
        for lane in 0..4 {
            cpu.state.vr[2][lane * 4..lane * 4 + 4]
                .copy_from_slice(&a[lane].to_bits().to_be_bytes());
            cpu.state.vr[3][lane * 4..lane * 4 + 4]
                .copy_from_slice(&b[lane].to_bits().to_be_bytes());
        }

        cpu.step(&mut memory).unwrap();
        assert_eq!(
            cpu.state.vr[1],
            [0, 0, 0, 0, 0x80, 0, 0, 0, 0x40, 0, 0, 0, 0xC0, 0, 0, 0]
        );
        assert_eq!(cpu.state.cr[6], 0b0100);

        cpu.state.pc = 0x1000;
        for lane in 0..4 {
            cpu.state.vr[2][lane * 4..lane * 4 + 4]
                .copy_from_slice(&0.0_f32.to_bits().to_be_bytes());
        }
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.cr[6], 0b0010);

        cpu.state.pc = 0x1000;
        for lane in 0..4 {
            cpu.state.vr[2][lane * 4..lane * 4 + 4]
                .copy_from_slice(&2.0_f32.to_bits().to_be_bytes());
        }
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.cr[6], 0b1000);
    }

    #[test]
    fn classic_altivec_integer_float_conversions_apply_scale_and_saturation() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 12);
        let encode = |vd: u32, scale: u32, vb: u32, xo: u32| {
            (4 << 26) | (vd << 21) | (scale << 16) | (vb << 11) | xo
        };
        put_instruction(&mut memory, 0x1000, encode(1, 1, 2, 778)); // vcfux
        put_instruction(&mut memory, 0x1004, encode(1, 1, 2, 842)); // vcfsx
        put_instruction(&mut memory, 0x1008, encode(1, 1, 2, 970)); // vctsxs

        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.vr[2] = [0, 0, 0, 2, 0, 0, 0, 4, 0, 0, 0, 6, 0, 0, 0, 8];
        cpu.step(&mut memory).unwrap();
        assert_eq!(
            cpu.state.vr[1],
            [
                0x3F, 0x80, 0, 0, 0x40, 0, 0, 0, 0x40, 0x40, 0, 0, 0x40, 0x80, 0, 0
            ]
        );

        cpu.state.vr[2] = [0, 0, 0, 2, 0, 0, 0, 4, 0, 0, 0, 6, 0, 0, 0, 8];
        cpu.step(&mut memory).unwrap();
        assert_eq!(
            cpu.state.vr[1],
            [
                0x3F, 0x80, 0, 0, 0x40, 0, 0, 0, 0x40, 0x40, 0, 0, 0x40, 0x80, 0, 0
            ]
        );

        cpu.state.vr[2] = [
            0x3F, 0xC0, 0, 0, 0x40, 0x20, 0, 0, 0x40, 0x60, 0, 0, 0x40, 0x90, 0, 0,
        ];
        cpu.step(&mut memory).unwrap();
        assert_eq!(
            cpu.state.vr[1],
            [0, 0, 0, 3, 0, 0, 0, 5, 0, 0, 0, 7, 0, 0, 0, 9]
        );
    }
    #[test]
    fn classic_altivec_merge_and_multiply_accumulate_operations_execute() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 12);
        let encode_vx = |vd: u32, va: u32, vb: u32, xo: u32| {
            (4 << 26) | (vd << 21) | (va << 16) | (vb << 11) | xo
        };
        let encode_va = |vd: u32, va: u32, vb: u32, vc: u32, xo: u32| {
            (4 << 26) | (vd << 21) | (va << 16) | (vb << 11) | (vc << 6) | xo
        };
        put_instruction(&mut memory, 0x1000, encode_vx(1, 2, 3, 12)); // vmrghb
        put_instruction(&mut memory, 0x1004, encode_va(1, 2, 3, 4, 32)); // vmhaddshs
        put_instruction(&mut memory, 0x1008, encode_va(1, 2, 3, 4, 36)); // vmsumubm
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.vr[2] = [1; 16];
        cpu.state.vr[3] = [2; 16];
        cpu.state.vr[4] = [0; 16];

        cpu.step(&mut memory).unwrap();
        assert_eq!(
            cpu.state.vr[1],
            [1, 2, 1, 2, 1, 2, 1, 2, 1, 2, 1, 2, 1, 2, 1, 2]
        );

        cpu.state.vr[2] = [
            0x40, 0, 0x40, 0, 0x40, 0, 0x40, 0, 0x40, 0, 0x40, 0, 0x40, 0, 0x40, 0,
        ];
        cpu.state.vr[3] = cpu.state.vr[2];
        cpu.state.vr[4] = [0; 16];
        cpu.step(&mut memory).unwrap();
        assert_eq!(
            cpu.state.vr[1],
            [
                0x20, 0, 0x20, 0, 0x20, 0, 0x20, 0, 0x20, 0, 0x20, 0, 0x20, 0, 0x20, 0
            ]
        );

        cpu.state.vr[2] = [1; 16];
        cpu.state.vr[3] = [2; 16];
        cpu.state.vr[4] = [0, 0, 0, 10, 0, 0, 0, 10, 0, 0, 0, 10, 0, 0, 0, 10];
        cpu.step(&mut memory).unwrap();
        assert_eq!(
            cpu.state.vr[1],
            [0, 0, 0, 18, 0, 0, 0, 18, 0, 0, 0, 18, 0, 0, 0, 18]
        );
    }
    #[test]
    fn classic_and_vmx128_vector_fp_add_sub_match_xenia_golden_vectors() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 16);
        let encode_classic = |vd: u32, va: u32, vb: u32, xo: u32| {
            (4 << 26) | (vd << 21) | (va << 16) | (vb << 11) | xo
        };
        let encode_vmx128 = |vd: u32, va: u32, vb: u32, operation: u32| {
            (5 << 26)
                | ((vd & 0x1F) << 21)
                | ((va & 0x1F) << 16)
                | ((vb & 0x1F) << 11)
                | (((vd >> 5) & 3) << 2)
                | (((va >> 5) & 1) << 5)
                | (((va >> 6) & 1) << 10)
                | ((vb >> 5) & 3)
                | (((operation >> 2) & 0xF) << 6)
                | ((operation & 1) << 4)
        };
        put_instruction(&mut memory, 0x1000, encode_classic(1, 2, 3, 10)); // vaddfp
        put_instruction(&mut memory, 0x1004, encode_classic(4, 2, 3, 74)); // vsubfp
        put_instruction(
            &mut memory,
            0x1008,
            encode_vmx128(0x7D, 0x72, 0x43, 0b000001),
        );
        put_instruction(
            &mut memory,
            0x100C,
            encode_vmx128(0x7C, 0x72, 0x43, 0b000101),
        );

        let a = [
            0x41, 0x20, 0, 0, 0xC1, 0x20, 0, 0, 0x41, 0x70, 0, 0, 0xC1, 0x70, 0, 0,
        ];
        let b = [
            0xC1, 0x20, 0, 0, 0x41, 0xA0, 0, 0, 0xC1, 0xA0, 0, 0, 0x41, 0xF0, 0, 0,
        ];
        let expected_add = [
            0, 0, 0, 0, 0x41, 0x20, 0, 0, 0xC0, 0xA0, 0, 0, 0x41, 0x70, 0, 0,
        ];
        let expected_sub = [
            0x41, 0xA0, 0, 0, 0xC1, 0xF0, 0, 0, 0x42, 0x0C, 0, 0, 0xC2, 0x34, 0, 0,
        ];
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.vr[2] = a;
        cpu.state.vr[3] = b;
        cpu.state.vr[0x72] = a;
        cpu.state.vr[0x43] = b;

        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.vr[1], expected_add);
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.vr[4], expected_sub);
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.vr[0x7D], expected_add);
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.vr[0x7C], expected_sub);
        assert_eq!(cpu.state.vr[2], a);
        assert_eq!(cpu.state.vr[3], b);
        assert_eq!(cpu.state.vr[0x72], a);
        assert_eq!(cpu.state.vr[0x43], b);
    }

    #[test]
    fn vmx128_three_and_four_lane_float_sums_match_xenia_golden_vectors() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 8);
        let encode = |operation: u32| {
            let vd = 0x45_u32;
            let va = 0x72_u32;
            let vb = 0x43_u32;
            (5 << 26)
                | ((vd & 0x1F) << 21)
                | ((va & 0x1F) << 16)
                | ((vb & 0x1F) << 11)
                | (((vd >> 5) & 3) << 2)
                | (((va >> 5) & 1) << 5)
                | (((va >> 6) & 1) << 10)
                | ((vb >> 5) & 3)
                | (((operation >> 2) & 0xF) << 6)
                | ((operation & 1) << 4)
        };
        put_instruction(&mut memory, 0x1000, encode(0b011001)); // vmsum3fp128
        put_instruction(&mut memory, 0x1004, encode(0b011101)); // vmsum4fp128

        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.vr[0x72] = [
            0x3F, 0x80, 0, 0, 0x3F, 0xC0, 0, 0, 0x3F, 0x8C, 0xCC, 0xCD, 0x01, 0x02, 0x03, 0x04,
        ];
        cpu.state.vr[0x43] = [
            0x40, 0, 0, 0, 0x40, 0x70, 0, 0, 0x40, 0x13, 0xD7, 0x0A, 0x01, 0x02, 0x03, 0x04,
        ];

        cpu.step(&mut memory).unwrap();
        assert_eq!(
            cpu.state.vr[0x45],
            [
                0x41, 0x22, 0xA7, 0xF0, 0x41, 0x22, 0xA7, 0xF0, 0x41, 0x22, 0xA7, 0xF0, 0x41, 0x22,
                0xA7, 0xF0
            ]
        );
        cpu.state.vr[0x72][12..16].copy_from_slice(&0x3FF3_3333_u32.to_be_bytes());
        cpu.state.vr[0x43][12..16].copy_from_slice(&0x40B0_51EB_u32.to_be_bytes());
        cpu.step(&mut memory).unwrap();
        assert_eq!(
            cpu.state.vr[0x45],
            [
                0x41, 0xA5, 0x14, 0x7B, 0x41, 0xA5, 0x14, 0x7B, 0x41, 0xA5, 0x14, 0x7B, 0x41, 0xA5,
                0x14, 0x7B
            ]
        );
    }

    #[test]
    fn vscr_non_java_mode_flushes_vmx128_fma_and_float_compare_inputs() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 8);
        let vd = 0x7D_u32;
        let va = 0x72_u32;
        let vb = 0x43_u32;
        let encode = |primary: u32, operation: u32| {
            (primary << 26)
                | ((vd & 0x1F) << 21)
                | ((va & 0x1F) << 16)
                | ((vb & 0x1F) << 11)
                | (((vd >> 5) & 3) << 2)
                | (((va >> 5) & 1) << 5)
                | (((va >> 6) & 1) << 10)
                | ((vb >> 5) & 3)
                | (((operation >> 2) & 0xF) << 6)
                | ((operation & 1) << 4)
        };
        put_instruction(&mut memory, 0x1000, encode(5, 0b001101)); // vmaddfp128
        put_instruction(&mut memory, 0x1004, encode(6, 0b000000)); // vcmpeqfp128

        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.vr[vd as usize] = [0x3F, 0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        cpu.state.vr[va as usize] = [0, 0, 0, 1, 0x80, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 0];
        cpu.state.vr[vb as usize] = [0; 16];

        cpu.step(&mut memory).unwrap();
        assert_eq!(&cpu.state.vr[vd as usize][..4], &[0, 0, 0, 1]);
        cpu.state.vscr = 1 << 15;
        cpu.state.pc = 0x1000;
        cpu.step(&mut memory).unwrap();
        assert_eq!(&cpu.state.vr[vd as usize][..8], &[0; 8]);

        cpu.state.vscr = 0;
        cpu.state.pc = 0x1004;
        cpu.step(&mut memory).unwrap();
        assert_eq!(
            cpu.state.vr[vd as usize],
            [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF]
        );
        cpu.state.vscr = 1 << 15;
        cpu.state.pc = 0x1004;
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.vr[vd as usize], [0xFF; 16]);
    }

    #[test]
    fn altivec_fp_minmax_preserves_nan_precedence_and_signed_zero() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 8);
        let encode_vx = |vd: u32, va: u32, vb: u32, xo: u32| {
            (4 << 26) | (vd << 21) | (va << 16) | (vb << 11) | xo
        };
        put_instruction(&mut memory, 0x1000, encode_vx(1, 2, 3, 1034)); // vmaxfp
        put_instruction(&mut memory, 0x1004, encode_vx(4, 2, 3, 1098)); // vminfp

        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.vr[2] = [
            0x3F, 0x80, 0, 0, 0x7F, 0xA1, 0x23, 0x45, 0, 0, 0, 0, 0xBF, 0x80, 0, 0,
        ];
        cpu.state.vr[3] = [
            0x7F, 0xC1, 0x23, 0x45, 0x40, 0, 0, 0, 0x80, 0, 0, 0, 0x40, 0, 0, 0,
        ];

        cpu.step(&mut memory).unwrap();
        assert_eq!(
            cpu.state.vr[1],
            [
                0x7F, 0xC1, 0x23, 0x45, 0x7F, 0xE1, 0x23, 0x45, 0, 0, 0, 0, 0x40, 0, 0, 0
            ]
        );
        cpu.step(&mut memory).unwrap();
        assert_eq!(
            cpu.state.vr[4],
            [
                0x7F, 0xC1, 0x23, 0x45, 0x7F, 0xE1, 0x23, 0x45, 0x80, 0, 0, 0, 0xBF, 0x80, 0, 0
            ]
        );
    }

    #[test]
    fn vscr_non_java_mode_flushes_denormal_inputs_and_underflow_results() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 8);
        let encode_vx = |vd: u32, va: u32, vb: u32, xo: u32| {
            (4 << 26) | (vd << 21) | (va << 16) | (vb << 11) | xo
        };
        put_instruction(&mut memory, 0x1000, encode_vx(1, 2, 3, 10)); // vaddfp
        put_instruction(&mut memory, 0x1004, encode_vx(4, 0, 5, 266)); // vrefp

        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.vr[2] = [
            0, 0, 0, 1, 0x80, 0, 0, 1, 0x3F, 0x80, 0, 0, 0x3F, 0x80, 0, 0,
        ];
        cpu.state.vr[3] = [0, 0, 0, 0, 0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        cpu.step(&mut memory).unwrap();
        assert_eq!(&cpu.state.vr[1][..4], &[0, 0, 0, 1]);
        assert_eq!(&cpu.state.vr[1][4..8], &[0x80, 0, 0, 1]);

        cpu.state.vscr = 1 << 15;
        cpu.state.pc = 0x1000;
        cpu.step(&mut memory).unwrap();
        assert_eq!(&cpu.state.vr[1][..4], &[0, 0, 0, 0]);
        assert_eq!(&cpu.state.vr[1][4..8], &[0x80, 0, 0, 0]);
        assert_eq!(&cpu.state.vr[1][8..12], &[0x3F, 0x80, 0, 0]);

        cpu.state.vr[5] = [
            0x7F, 0x7F, 0xFF, 0xFF, 0xFF, 0x7F, 0xFF, 0xFF, 0x40, 0, 0, 0, 0x3F, 0, 0, 0,
        ];
        cpu.state.pc = 0x1004;
        cpu.step(&mut memory).unwrap();
        assert_eq!(&cpu.state.vr[4][..4], &[0, 0, 0, 0]);
        assert_eq!(&cpu.state.vr[4][4..8], &[0x80, 0, 0, 0]);
        assert_eq!(&cpu.state.vr[4][8..12], &[0x3F, 0, 0, 0]);
        assert_eq!(&cpu.state.vr[4][12..16], &[0x40, 0, 0, 0]);
    }

    #[test]
    fn altivec_packed_pixel_operations_match_reference_lane_order() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 12);
        let encode = |vd: u32, va: u32, vb: u32, xo: u32| {
            (4 << 26) | (vd << 21) | (va << 16) | (vb << 11) | xo
        };
        put_instruction(&mut memory, 0x1000, encode(5, 3, 4, 782)); // vpkpx
        put_instruction(&mut memory, 0x1004, encode(6, 0, 4, 846)); // vupkhpx
        put_instruction(&mut memory, 0x1008, encode(7, 0, 4, 974)); // vupklpx

        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.vr[3] = [
            0x00, 0x10, 0x18, 0x20, 0x01, 0x28, 0x30, 0x38, 0x00, 0x40, 0x48, 0x50, 0x01, 0x58,
            0x60, 0x68,
        ];
        cpu.state.vr[4] = [
            0x01, 0x70, 0x78, 0x80, 0x00, 0x88, 0x90, 0x98, 0x01, 0xA0, 0xA8, 0xB0, 0x00, 0xB8,
            0xC0, 0xC8,
        ];
        cpu.step(&mut memory).unwrap();
        assert_eq!(
            cpu.state.vr[5],
            [
                0x08, 0x64, 0x94, 0xC7, 0x21, 0x2A, 0xAD, 0x8D, 0xB9, 0xF0, 0x46, 0x53, 0xD2, 0xB6,
                0x5F, 0x19,
            ]
        );

        cpu.state.vr[4] = [
            0xFF, 0xFF, 0x80, 0x00, 0x7C, 0x00, 0x03, 0xE0, 0x00, 0x1F, 0x42, 0x10, 0x21, 0x08,
            0x7F, 0xFF,
        ];
        cpu.step(&mut memory).unwrap();
        assert_eq!(
            cpu.state.vr[6],
            [
                0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0, 0, 0, 0, 0xFF, 0, 0, 0, 0, 0xFF, 0,
            ]
        );
        cpu.step(&mut memory).unwrap();
        assert_eq!(
            cpu.state.vr[7],
            [
                0, 0, 0, 0xFF, 0, 0x84, 0x84, 0x84, 0, 0x42, 0x42, 0x42, 0, 0xFF, 0xFF, 0xFF,
            ]
        );
    }

    #[test]
    fn altivec_vector_alignment_and_element_memory_operations_execute() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 0x2000);
        for offset in 0..0x100 {
            memory
                .write_u8(GuestAddress(0x1000 + offset), offset as u8)
                .unwrap();
        }
        let encode = |vd: u32, ra: u32, rb: u32, xo: u32| {
            (31 << 26) | (vd << 21) | (ra << 16) | (rb << 11) | (xo << 1)
        };
        put_instruction(&mut memory, 0x2000, encode(1, 3, 4, 6)); // lvsl
        put_instruction(&mut memory, 0x2004, encode(2, 3, 4, 38)); // lvsr
        put_instruction(&mut memory, 0x2008, encode(3, 3, 4, 7)); // lvebx
        put_instruction(&mut memory, 0x200C, encode(4, 3, 5, 39)); // lvehx
        put_instruction(&mut memory, 0x2010, encode(5, 3, 6, 71)); // lvewx
        put_instruction(&mut memory, 0x2014, encode(3, 3, 4, 135)); // stvebx
        put_instruction(&mut memory, 0x2018, encode(4, 3, 5, 167)); // stvehx
        put_instruction(&mut memory, 0x201C, encode(5, 3, 6, 199)); // stvewx
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x2000;
        cpu.state.gpr[3] = 0x1000;
        cpu.state.gpr[4] = 5;
        cpu.state.gpr[5] = 6;
        cpu.state.gpr[6] = 8;
        cpu.state.vr[3] = [0xAA; 16];
        cpu.state.vr[4] = [0xBB; 16];
        cpu.state.vr[5] = [0xCC; 16];

        cpu.step(&mut memory).unwrap();
        assert_eq!(
            cpu.state.vr[1],
            [5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20]
        );
        cpu.step(&mut memory).unwrap();
        assert_eq!(
            cpu.state.vr[2],
            [
                11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26
            ]
        );
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.vr[3][5], 5);
        assert_eq!(cpu.state.vr[3][4], 0xAA);
        cpu.step(&mut memory).unwrap();
        assert_eq!(&cpu.state.vr[4][6..8], &[6, 7]);
        assert_eq!(&cpu.state.vr[4][4..6], &[0xBB, 0xBB]);
        cpu.step(&mut memory).unwrap();
        assert_eq!(&cpu.state.vr[5][8..12], &[8, 9, 10, 11]);
        cpu.state.vr[3][5] = 0xE5;
        cpu.step(&mut memory).unwrap();
        assert_eq!(memory.read_u8(GuestAddress(0x1005)).unwrap(), 0xE5);

        cpu.state.vr[4][6..8].copy_from_slice(&[0x12, 0x34]);
        cpu.step(&mut memory).unwrap();
        assert_eq!(
            memory.read_bytes(GuestAddress(0x1006), 2),
            Ok(&[0x12, 0x34][..])
        );

        cpu.state.vr[5][8..12].copy_from_slice(&[0x12, 0x34, 0x56, 0x78]);
        cpu.step(&mut memory).unwrap();
        assert_eq!(
            memory.read_bytes(GuestAddress(0x1008), 4),
            Ok(&[0x12, 0x34, 0x56, 0x78][..])
        );
    }
    #[test]
    fn vmx128_d3d_pack_matches_independent_xenia_reference_vectors() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 8);
        let encode_pack = |immediate: u32, shift: u32| {
            let vd = 0x46_u32;
            let vb = 0x25_u32;
            (6 << 26)
                | ((vd & 0x1F) << 21)
                | ((immediate & 0x1F) << 16)
                | ((vb & 0x1F) << 11)
                | (6 << 8)
                | (shift << 6)
                | (1 << 4)
                | (((vd >> 5) & 3) << 2)
                | ((vb >> 5) & 3)
        };
        put_instruction(&mut memory, 0x1000, encode_pack(1, 0)); // D3DCOLOR, mask 1
        put_instruction(&mut memory, 0x1004, encode_pack(22, 0)); // FLOAT16_4, mask 2

        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.vr[0x25] = [
            0x40, 0x40, 0, 1, 0x40, 0x40, 0, 2, 0x40, 0x40, 0, 3, 0x40, 0x40, 0, 4,
        ];
        cpu.state.vr[0x46] = [0xCD; 16];
        cpu.step(&mut memory).unwrap();
        assert_eq!(&cpu.state.vr[0x46][12..16], &[0x04, 0x01, 0x02, 0x03]);

        cpu.state.vr[0x25] = [
            0x44, 0x9A, 0x40, 0x00, 0x45, 0xB1, 0x70, 0x00, 0x41, 0x10, 0x32, 0x61, 0x40, 0x92,
            0x2B, 0x6B,
        ];
        cpu.state.vr[0x46] = [0xCD; 16];
        cpu.step(&mut memory).unwrap();
        assert_eq!(
            &cpu.state.vr[0x46][8..16],
            &[0x64, 0xD2, 0x6D, 0x8B, 0x48, 0x81, 0x44, 0x91]
        );
    }

    #[test]
    fn vmx128_d3d_unpack_matches_independent_xenia_reference_vectors() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 16);
        let encode_unpack = |immediate: u32| {
            let vd = 0x46_u32;
            let vb = 0x25_u32;
            (6 << 26)
                | ((vd & 0x1F) << 21)
                | ((immediate & 0x1F) << 16)
                | ((vb & 0x1F) << 11)
                | (0b1111111 << 4)
                | (((vd >> 5) & 3) << 2)
                | ((vb >> 5) & 3)
        };
        for (index, immediate) in [0, 4, 12, 20].into_iter().enumerate() {
            put_instruction(
                &mut memory,
                0x1000 + index as u32 * 4,
                encode_unpack(immediate),
            );
        }

        let cases = [
            (
                0,
                [0xCD_u8; 12]
                    .into_iter()
                    .chain([0x04, 0x01, 0x02, 0x03])
                    .collect::<Vec<_>>(),
                [0x3F80_0001, 0x3F80_0002, 0x3F80_0003, 0x3F80_0004],
            ),
            (
                1,
                [0xCD_u8; 12]
                    .into_iter()
                    .chain([0x7F, 0xFF, 0x80, 0x01])
                    .collect::<Vec<_>>(),
                [0x4040_7FFF, 0x403F_8001, 0, 0x3F80_0000],
            ),
            (
                3,
                [0xCD_u8; 12]
                    .into_iter()
                    .chain([0x38, 0x00, 0xB8, 0x00])
                    .collect::<Vec<_>>(),
                [0x3F00_0000, 0xBF00_0000, 0, 0x3F80_0000],
            ),
            (
                5,
                [0xCD_u8; 8]
                    .into_iter()
                    .chain([0x38, 0x00, 0xB8, 0x01, 0x38, 0x02, 0xB8, 0x03])
                    .collect::<Vec<_>>(),
                [0x3F00_0000, 0xBF00_2000, 0x3F00_4000, 0xBF00_6000],
            ),
        ];

        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        for (index, (pack_type, source, expected)) in cases.into_iter().enumerate() {
            cpu.state.vr[0x25].copy_from_slice(&source);
            cpu.step(&mut memory).unwrap();
            let actual: [u32; 4] = core::array::from_fn(|lane| {
                u32::from_be_bytes(
                    cpu.state.vr[0x46][lane * 4..lane * 4 + 4]
                        .try_into()
                        .unwrap(),
                )
            });
            assert_eq!(actual, expected, "D3D unpack type {pack_type}");
            if index + 1 < 4 {
                cpu.state.pc = 0x1000 + (index as u32 + 1) * 4;
            }
        }
    }

    #[test]
    fn vmx128_d3d_pack_matches_upstream_reference_vectors() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 24);
        let encode_pack = |pack_type: u32, pack_mode: u32| {
            let vd = 0x46_u32;
            let vb = 0x25_u32;
            (6 << 26)
                | ((vd & 0x1F) << 21)
                | (((pack_type << 2) | pack_mode) << 16)
                | ((vb & 0x1F) << 11)
                | (6 << 8)
                | (1 << 4)
                | (((vd >> 5) & 3) << 2)
                | ((vb >> 5) & 3)
        };
        let cases: [([u32; 4], u32, u32, [u32; 4]); 6] = [
            (
                [0x4040_0001, 0x4040_0002, 0x4040_0003, 0x4040_0004],
                0,
                1,
                [0xCDCD_CDCD, 0xCDCD_CDCD, 0xCDCD_CDCD, 0x0401_0203],
            ),
            (
                [0x4040_7FFF, 0x403F_8001, 0, 0],
                1,
                1,
                [0xCDCD_CDCD, 0xCDCD_CDCD, 0xCDCD_CDCD, 0x7FFF_8001],
            ),
            (
                [0x3F00_0000, 0xBF00_0000, 0x3F80_0000, 0],
                2,
                1,
                [0xCDCD_CDCD, 0xCDCD_CDCD, 0xCDCD_CDCD, 0x2018_0601],
            ),
            (
                [0x3F00_0000, 0xBF00_0000, 0, 0],
                3,
                1,
                [0xCDCD_CDCD, 0xCDCD_CDCD, 0xCDCD_CDCD, 0x3800_B800],
            ),
            (
                [0x403F_8001, 0x403F_FFF8, 0x4040_007F, 0x4040_0000],
                4,
                2,
                [0xCDCD_CDCD, 0xCDCD_CDCD, 0x8001_FFF8, 0x007F_0000],
            ),
            (
                [0x3F00_0000, 0xBF00_0000, 0x3F80_0000, 0xBF80_0000],
                5,
                2,
                [0xCDCD_CDCD, 0xCDCD_CDCD, 0x3800_B800, 0x3C00_BC00],
            ),
        ];
        for (index, (_, pack_type, pack_mode, _)) in cases.iter().enumerate() {
            put_instruction(
                &mut memory,
                0x1000 + index as u32 * 4,
                encode_pack(*pack_type, *pack_mode),
            );
        }

        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        for (source, pack_type, pack_mode, expected) in cases {
            cpu.state.vr[0x25] = source.map(u32::to_be_bytes).concat().try_into().unwrap();
            cpu.state.vr[0x46] = [0xCD; 16];
            cpu.step(&mut memory).unwrap();
            let actual: [u32; 4] = core::array::from_fn(|lane| {
                let offset = lane * 4;
                u32::from_be_bytes(cpu.state.vr[0x46][offset..offset + 4].try_into().unwrap())
            });
            assert_eq!(
                actual, expected,
                "D3D pack type {pack_type}, mode {pack_mode}"
            );
        }
    }

    #[test]
    fn vmx128_d3d_unpack_matches_upstream_reference_vectors() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 24);
        let encode_unpack = |pack_type: u32| {
            let vd = 0x46_u32;
            let vb = 0x45_u32;
            (6 << 26)
                | ((vd & 0x1F) << 21)
                | ((pack_type << 2) << 16)
                | ((vb & 0x1F) << 11)
                | (0b1111111 << 4)
                | (((vd >> 5) & 3) << 2)
                | ((vb >> 5) & 3)
        };
        let cases: [([u8; 16], [u32; 4]); 6] = [
            (
                [
                    0xCD, 0xCD, 0xCD, 0xCD, 0xCD, 0xCD, 0xCD, 0xCD, 0xCD, 0xCD, 0xCD, 0xCD, 0x04,
                    0x01, 0x02, 0x03,
                ],
                [0x3F80_0001, 0x3F80_0002, 0x3F80_0003, 0x3F80_0004],
            ),
            (
                [
                    0xCD, 0xCD, 0xCD, 0xCD, 0xCD, 0xCD, 0xCD, 0xCD, 0xCD, 0xCD, 0xCD, 0xCD, 0x7F,
                    0xFF, 0x80, 0x01,
                ],
                [0x4040_7FFF, 0x403F_8001, 0, 0x3F80_0000],
            ),
            (
                [
                    0xCD, 0xCD, 0xCD, 0xCD, 0xCD, 0xCD, 0xCD, 0xCD, 0xCD, 0xCD, 0xCD, 0xCD, 0x40,
                    0x00, 0x01, 0xFF,
                ],
                [0x4040_01FF, 0x4040_0000, 0x4040_0000, 0x3F80_0001],
            ),
            (
                [
                    0xCD, 0xCD, 0xCD, 0xCD, 0xCD, 0xCD, 0xCD, 0xCD, 0xCD, 0xCD, 0xCD, 0xCD, 0x38,
                    0x00, 0xB8, 0x00,
                ],
                [0x3F00_0000, 0xBF00_0000, 0, 0x3F80_0000],
            ),
            (
                [
                    0xCD, 0xCD, 0xCD, 0xCD, 0xCD, 0xCD, 0xCD, 0xCD, 0x7F, 0xFF, 0xFF, 0xFF, 0x00,
                    0x7F, 0xFF, 0xF8,
                ],
                [0x4040_7FFF, 0x403F_FFFF, 0x4040_007F, 0x403F_FFF8],
            ),
            (
                [
                    0xCD, 0xCD, 0xCD, 0xCD, 0xCD, 0xCD, 0xCD, 0xCD, 0x64, 0xD2, 0x6D, 0x8B, 0x48,
                    0x81, 0x44, 0x91,
                ],
                [0x449A_4000, 0x45B1_6000, 0x4110_2000, 0x4092_2000],
            ),
        ];
        for pack_type in 0..6 {
            put_instruction(
                &mut memory,
                0x1000 + pack_type * 4,
                encode_unpack(pack_type),
            );
        }

        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        for (pack_type, (source, expected)) in cases.into_iter().enumerate() {
            cpu.state.vr[0x45] = source;
            cpu.step(&mut memory).unwrap();
            let actual: [u32; 4] = core::array::from_fn(|lane| {
                let offset = lane * 4;
                u32::from_be_bytes(cpu.state.vr[0x46][offset..offset + 4].try_into().unwrap())
            });
            assert_eq!(actual, expected, "D3D unpack type {pack_type}");
        }
    }

    #[test]
    fn vmx128_d3d_pack_modes_follow_xenia_word_permute_masks() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 64);
        let encode_pack = |immediate: u32, shift: u32| {
            let vd = 0x46_u32;
            let vb = 0x25_u32;
            (6 << 26)
                | ((vd & 0x1F) << 21)
                | ((immediate & 0x1F) << 16)
                | ((vb & 0x1F) << 11)
                | (6 << 8)
                | (shift << 6)
                | (1 << 4)
                | (((vd >> 5) & 3) << 2)
                | ((vb >> 5) & 3)
        };
        // Each lane source is an old destination word (0..3), packed word 2
        // (4), or packed word 3 (5), matching Xenia's MakePermuteMask tables.
        let cases: [(u32, u32, [usize; 4]); 13] = [
            (20, 0, [0, 1, 2, 3]),
            (21, 0, [0, 1, 2, 5]),
            (21, 1, [0, 1, 5, 3]),
            (21, 2, [0, 5, 2, 3]),
            (21, 3, [5, 1, 2, 3]),
            (22, 0, [0, 1, 4, 5]),
            (22, 1, [0, 4, 5, 3]),
            (22, 2, [4, 5, 2, 3]),
            (22, 3, [5, 1, 2, 3]),
            (23, 0, [0, 1, 4, 5]),
            (23, 1, [0, 4, 5, 3]),
            (23, 2, [4, 5, 2, 3]),
            (23, 3, [0, 1, 2, 4]),
        ];
        for (index, (immediate, shift, _)) in cases.iter().enumerate() {
            put_instruction(
                &mut memory,
                0x1000 + index as u32 * 4,
                encode_pack(*immediate, *shift),
            );
        }

        let old = [
            [0xA0, 0xA1, 0xA2, 0xA3],
            [0xB0, 0xB1, 0xB2, 0xB3],
            [0xC0, 0xC1, 0xC2, 0xC3],
            [0xD0, 0xD1, 0xD2, 0xD3],
        ];
        let packed_words = [[0x3C, 0x00, 0xC0, 0x00], [0x38, 0x00, 0x44, 0x00]];
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.vr[0x25] = [
            0x3F, 0x80, 0, 0, 0xC0, 0, 0, 0, 0x3F, 0, 0, 0, 0x40, 0x80, 0, 0,
        ];

        for (immediate, shift, selectors) in cases {
            cpu.state.vr[0x46] = [
                old[0][0], old[0][1], old[0][2], old[0][3], old[1][0], old[1][1], old[1][2],
                old[1][3], old[2][0], old[2][1], old[2][2], old[2][3], old[3][0], old[3][1],
                old[3][2], old[3][3],
            ];
            cpu.step(&mut memory).unwrap();
            let mut expected = [0; 16];
            for (lane, selector) in selectors.into_iter().enumerate() {
                let word = match selector {
                    0..=3 => old[selector],
                    4..=5 => packed_words[selector - 4],
                    _ => unreachable!(),
                };
                expected[lane * 4..lane * 4 + 4].copy_from_slice(&word);
            }
            assert_eq!(
                cpu.state.vr[0x46], expected,
                "pack immediate {immediate}, shift {shift}"
            );
        }
    }

    #[test]
    fn vmx128_d3d_pack_unpack_formats_follow_encoded_float_contract() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 56);
        let encode_pack = |vd: u32, vb: u32, pack_type: u32| {
            (6 << 26)
                | ((vd & 0x1F) << 21)
                | (((pack_type << 2) | 2) << 16)
                | ((vb & 0x1F) << 11)
                | (6 << 8)
                | (1 << 4)
                | (((vd >> 5) & 3) << 2)
                | ((vb >> 5) & 3)
        };
        let encode_unpack = |vd: u32, vb: u32, pack_type: u32| {
            (6 << 26)
                | ((vd & 0x1F) << 21)
                | ((pack_type << 2) << 16)
                | ((vb & 0x1F) << 11)
                | (0b1111111 << 4)
                | (((vd >> 5) & 3) << 2)
                | ((vb >> 5) & 3)
        };
        let cases: [([u32; 4], [u32; 4]); 7] = [
            (
                [0x4040_0020, 0x4040_0030, 0x4040_0040, 0x4040_0010],
                [0x3F80_0020, 0x3F80_0030, 0x3F80_0040, 0x3F80_0010],
            ),
            (
                [0x4040_0002, 0x403F_FFFE, 0, 0],
                [0x4040_0002, 0x403F_FFFE, 0, 0x3F80_0000],
            ),
            (
                [0x4040_0003, 0x403F_FFFF, 0x4040_0100, 0x4040_0002],
                [0x4040_0003, 0x403F_FFFF, 0x4040_0100, 0x3F80_0002],
            ),
            (
                [
                    1.0007_f32.to_bits(),
                    (-1.0007_f32).to_bits(),
                    0,
                    0x3F80_0000,
                ],
                [0x3F80_0000, 0xBF80_0000, 0, 0x3F80_0000],
            ),
            (
                [0x4040_0002, 0x403F_FFFE, 0x4040_0003, 0x403F_FFFD],
                [0x4040_0002, 0x403F_FFFE, 0x4040_0003, 0x403F_FFFD],
            ),
            (
                [0x3F80_0000, 0xC000_0000, 0x3F00_0000, 0x4080_0000],
                [0x3F80_0000, 0xC000_0000, 0x3F00_0000, 0x4080_0000],
            ),
            (
                [0x4040_0003, 0x403F_FFFF, 0x4040_0100, 0x4040_000A],
                [0x4040_0003, 0x403F_FFFF, 0x4040_0100, 0x3F80_000A],
            ),
        ];
        for (pack_type, _) in cases.iter().enumerate() {
            let address = 0x1000 + pack_type as u32 * 8;
            put_instruction(
                &mut memory,
                address,
                encode_pack(0x46, 0x25, pack_type as u32),
            );
            put_instruction(
                &mut memory,
                address + 4,
                encode_unpack(0x47, 0x46, pack_type as u32),
            );
        }

        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        for (pack_type, (input, expected)) in cases.into_iter().enumerate() {
            for (lane, bits) in input.iter().copied().enumerate() {
                cpu.state.vr[0x25][lane * 4..lane * 4 + 4].copy_from_slice(&bits.to_be_bytes());
            }
            cpu.step(&mut memory).unwrap();
            cpu.step(&mut memory).unwrap();
            let mut expected_bytes = [0; 16];
            for lane in 0..4 {
                expected_bytes[lane * 4..lane * 4 + 4]
                    .copy_from_slice(&expected[lane].to_be_bytes());
            }
            assert_eq!(
                cpu.state.vr[0x47], expected_bytes,
                "D3D pack type {pack_type}"
            );
        }
    }

    #[test]
    fn vmx128_d3d_half_pack_unpack_and_rotate_insert_execute() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 16);
        let encode_pack = |vd: u32, vb: u32, immediate: u32, shift: u32| {
            (6 << 26)
                | ((vd & 0x1F) << 21)
                | ((immediate & 0x1F) << 16)
                | ((vb & 0x1F) << 11)
                | (6 << 8)
                | (shift << 6)
                | (1 << 4)
                | (((vd >> 5) & 3) << 2)
                | ((vb >> 5) & 3)
        };
        let encode_unpack = |vd: u32, vb: u32, immediate: u32| {
            (6 << 26)
                | ((vd & 0x1F) << 21)
                | ((immediate & 0x1F) << 16)
                | ((vb & 0x1F) << 11)
                | (0b1111111 << 4)
                | (((vd >> 5) & 3) << 2)
                | ((vb >> 5) & 3)
        };
        put_instruction(&mut memory, 0x1000, encode_pack(0x46, 0x25, 22, 0)); // vpkd3d128 FLOAT16_4
        put_instruction(&mut memory, 0x1004, encode_unpack(0x47, 0x46, 20)); // vupkd3d128 FLOAT16_4

        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.vr[0x25] = [
            0x3F, 0x80, 0, 0, 0xC0, 0, 0, 0, 0x3F, 0, 0, 0, 0x40, 0x80, 0, 0,
        ];
        cpu.step(&mut memory).unwrap();
        assert_eq!(
            &cpu.state.vr[0x46][8..],
            &[0x3C, 0, 0xC0, 0, 0x38, 0, 0x44, 0]
        );
        cpu.step(&mut memory).unwrap();
        assert_eq!(
            cpu.state.vr[0x47],
            [
                0x3F, 0x80, 0, 0, 0xC0, 0, 0, 0, 0x3F, 0, 0, 0, 0x40, 0x80, 0, 0,
            ]
        );
    }

    #[test]
    fn vmx128_rvlmi_uses_its_distinct_opcode_selector_and_extended_registers() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        let instruction = (6 << 26)
            | (0x41 << 21)
            | (1 << 11)
            | (0x1F << 16)
            | (0b111 << 8)
            | (1 << 6)
            | (1 << 4)
            | (2 << 2);
        put_instruction(&mut memory, 0x1000, instruction);
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.vr[0x41] = [0xAA; 16];
        cpu.state.vr[0x01] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15];

        cpu.step(&mut memory).unwrap();

        assert_eq!(
            cpu.state.vr[0x41],
            [4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 0, 1, 2, 3]
        );
    }
    #[test]
    fn binary16_pack_conversion_rounds_toward_zero() {
        assert_eq!(f32_to_f16_bits_toward_zero(1.0007), 0x3C00);
        assert_eq!(f32_to_f16_bits_toward_zero(-1.0007), 0xBC00);
        assert_eq!(f32_to_f16_bits_toward_zero(65_520.0), 0x7BFF);
        assert_eq!(
            f32_to_f16_bits_toward_zero(f32::from_bits(0x3380_0000)),
            0x0001
        );
        assert_eq!(
            f32_to_f16_bits_toward_zero(f32::from_bits(0x3300_0000)),
            0x0000
        );
    }

    #[test]
    fn binary16_conversion_helpers_cover_normal_subnormal_and_special_values() {
        assert_eq!(f32_to_f16_bits(1.0), 0x3C00);
        assert_eq!(f32_to_f16_bits(-2.0), 0xC000);
        assert_eq!(f32_to_f16_bits(0.5), 0x3800);
        assert_eq!(f32_to_f16_bits(65504.0), 0x7BFF);
        assert_eq!(f32_to_f16_bits(f32::INFINITY), 0x7C00);
        assert_eq!(f16_bits_to_f32(0x3C00), 1.0);
        assert_eq!(f16_bits_to_f32(0xC000), -2.0);
        assert_eq!(f16_bits_to_f32(0x0001), 2.0_f32.powi(-24));
        assert!(f16_bits_to_f32(0x7E00).is_nan());
    }

    #[test]
    fn binary16_conversion_uses_ties_to_even_for_normal_and_subnormal_boundaries() {
        // 1 + 0.5 ULP is exactly halfway and rounds to the even lower value.
        assert_eq!(f32_to_f16_bits(1.0 + 2.0_f32.powi(-11)), 0x3C00);
        // The next midpoint rounds upward because the retained LSB is odd.
        assert_eq!(f32_to_f16_bits(1.0 + 3.0 * 2.0_f32.powi(-11)), 0x3C02);

        // Halfway between zero and the least half subnormal rounds to zero.
        assert_eq!(f32_to_f16_bits(2.0_f32.powi(-25)), 0x0000);
        // Halfway between subnormal 1 and 2 rounds to the even value 2.
        assert_eq!(f32_to_f16_bits(3.0 * 2.0_f32.powi(-25)), 0x0002);
        // Rounding the largest subnormal midpoint reaches the minimum normal.
        assert_eq!(
            f32_to_f16_bits(2.0_f32.powi(-14) - 2.0_f32.powi(-25)),
            0x0400
        );
        assert_eq!(f32_to_f16_bits(-2.0_f32.powi(-25)), 0x8000);
    }

    #[test]
    fn vmx128_register_decoder_covers_all_128_register_indices() {
        for register in 0..128_u32 {
            let vd_instruction = ((register & 0x1F) << 21) | (((register >> 5) & 3) << 2);
            let vd = decode_vmx128_register_fields(vd_instruction);
            assert_eq!(vd.vd, register as usize);

            let va_instruction = ((register & 0x1F) << 16)
                | (((register >> 5) & 1) << 5)
                | (((register >> 6) & 1) << 10);
            let va = decode_vmx128_register_fields(va_instruction);
            assert_eq!(va.va, register as usize);

            let vb_instruction = ((register & 0x1F) << 11) | ((register >> 5) & 3);
            let vb = decode_vmx128_register_fields(vb_instruction);
            assert_eq!(vb.vb, register as usize);
        }
    }

    #[test]
    fn binary16_round_trip_preserves_every_non_nan_encoding_and_quiets_signaling_nans() {
        for bits in 0..=u16::MAX {
            let exponent = bits & 0x7C00;
            let fraction = bits & 0x03FF;
            let expected = if exponent == 0x7C00 && fraction != 0 {
                bits | 0x0200
            } else {
                bits
            };
            assert_eq!(
                f32_to_f16_bits(f16_bits_to_f32(bits)),
                expected,
                "binary16 encoding {bits:#06x}"
            );
        }
    }

    #[test]
    fn vmx128_indexed_memory_load_store_and_alignment_masks_use_extended_registers() {
        let mut memory = GuestMemory::new(GuestAddress(0x2000), 0x100);
        for index in 0..16 {
            memory
                .write_u8(GuestAddress(0x2040 + index), index as u8)
                .unwrap();
        }
        let encode_memory = |selector: u32, vd: u32, ra: u32, rb: u32| {
            (4 << 26)
                | ((vd & 0x1F) << 21)
                | ((ra & 0x1F) << 16)
                | ((rb & 0x1F) << 11)
                | (((selector >> 4) & 0x7F) << 4)
                | (selector & 3)
                | (((vd >> 5) & 3) << 2)
        };
        put_instruction(&mut memory, 0x2000, encode_memory(131, 0x64, 1, 2)); // lvewx128
        put_instruction(&mut memory, 0x2004, encode_memory(195, 0x65, 1, 2)); // lvx128
        put_instruction(&mut memory, 0x2008, encode_memory(67, 0x66, 1, 2)); // lvsr128
        put_instruction(&mut memory, 0x200C, encode_memory(451, 0x65, 1, 3)); // stvx128
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x2000;
        cpu.state.gpr[1] = 0x2040;
        cpu.state.gpr[2] = 3;
        cpu.state.gpr[3] = 0x10;

        for _ in 0..4 {
            cpu.step(&mut memory).unwrap();
        }

        assert_eq!(cpu.state.vr[0x64], core::array::from_fn(|i| i as u8));
        assert_eq!(cpu.state.vr[0x65], core::array::from_fn(|i| i as u8));
        assert_eq!(cpu.state.vr[0x66], core::array::from_fn(|i| (13 + i) as u8));
        for index in 0..16 {
            assert_eq!(
                memory.read_u8(GuestAddress(0x2050 + index)),
                Ok(index as u8)
            );
        }
    }

    #[test]
    fn vmx128_element_word_store_uses_address_selected_lane() {
        let mut memory = GuestMemory::new(GuestAddress(0x2000), 0x100);
        let encode_memory = |selector: u32, vd: u32, ra: u32, rb: u32| {
            (4 << 26)
                | ((vd & 0x1F) << 21)
                | ((ra & 0x1F) << 16)
                | ((rb & 0x1F) << 11)
                | (((selector >> 4) & 0x7F) << 4)
                | (selector & 3)
                | (((vd >> 5) & 3) << 2)
        };
        put_instruction(&mut memory, 0x2000, encode_memory(387, 0x65, 1, 2));
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x2000;
        cpu.state.gpr[1] = 0x2040;
        cpu.state.gpr[2] = 0x0B;
        cpu.state.vr[0x65] = core::array::from_fn(|index| index as u8);

        cpu.step(&mut memory).unwrap();

        assert_eq!(
            memory.read_bytes(GuestAddress(0x2048), 4),
            Ok(&[8, 9, 10, 11][..])
        );
        assert_eq!(
            cpu.state.vr[0x65],
            core::array::from_fn(|index| index as u8)
        );
        assert_eq!(cpu.state.pc, 0x2004);
    }

    #[test]
    fn vmx128_full_and_partial_vector_stores_are_atomic_on_fault() {
        let encode_memory = |selector: u32, vd: u32, ra: u32, rb: u32| {
            (4 << 26)
                | ((vd & 0x1F) << 21)
                | ((ra & 0x1F) << 16)
                | ((rb & 0x1F) << 11)
                | (((selector >> 4) & 0x7F) << 4)
                | (selector & 3)
                | (((vd >> 5) & 3) << 2)
        };

        for (selector, address) in [
            (451, 0x2020),  // stvx128
            (963, 0x2020),  // stvxl128
            (1283, 0x2021), // stvlx128
            (1795, 0x2021), // stvlxl128
            (1347, 0x2023), // stvrx128
            (1859, 0x2023), // stvrxl128
        ] {
            let mut memory = GuestMemory::new(GuestAddress(0x2000), 0x22);
            put_instruction(&mut memory, 0x2000, encode_memory(selector, 0x65, 1, 2));
            let mut cpu = fp_enabled_cpu();
            cpu.state.pc = 0x2000;
            cpu.state.gpr[1] = address;
            cpu.state.gpr[2] = 0;
            cpu.state.vr[0x65] = [0xA5; 16];

            assert!(cpu.step(&mut memory).is_err(), "selector {selector}");
            assert_eq!(
                memory.read_bytes(GuestAddress(0x2020), 2),
                Ok(&[0; 2][..]),
                "selector {selector} partially changed guest RAM"
            );
            assert_eq!(cpu.state.pc, 0x2000);
        }
    }

    #[test]
    fn classic_and_vmx128_partial_right_loads_require_full_aligned_block() {
        let mut classic_memory = GuestMemory::new(GuestAddress(0x2000), 0x22);
        let classic_instruction = (31 << 26) | (1 << 21) | (3 << 16) | (4 << 11) | (551 << 1);
        put_instruction(&mut classic_memory, 0x2000, classic_instruction);
        let mut classic_cpu = fp_enabled_cpu();
        classic_cpu.state.pc = 0x2000;
        classic_cpu.state.gpr[3] = 0x2020;
        classic_cpu.state.gpr[4] = 1;
        classic_cpu.state.vr[1] = [0xAA; 16];

        assert!(classic_cpu.step(&mut classic_memory).is_err());
        assert_eq!(classic_cpu.state.vr[1], [0xAA; 16]);
        assert_eq!(classic_cpu.state.pc, 0x2000);

        let mut vmx128_memory = GuestMemory::new(GuestAddress(0x2000), 0x22);
        let vd = 0x41_u32;
        let selector = 1091_u32;
        let vmx128_instruction = (4 << 26)
            | ((vd & 0x1F) << 21)
            | (1 << 16)
            | (2 << 11)
            | (((selector >> 4) & 0x7F) << 4)
            | (selector & 3)
            | (((vd >> 5) & 3) << 2);
        put_instruction(&mut vmx128_memory, 0x2000, vmx128_instruction);
        let mut vmx128_cpu = fp_enabled_cpu();
        vmx128_cpu.state.pc = 0x2000;
        vmx128_cpu.state.gpr[1] = 0x2020;
        vmx128_cpu.state.gpr[2] = 1;
        vmx128_cpu.state.vr[vd as usize] = [0xBB; 16];

        assert!(vmx128_cpu.step(&mut vmx128_memory).is_err());
        assert_eq!(vmx128_cpu.state.vr[vd as usize], [0xBB; 16]);
        assert_eq!(vmx128_cpu.state.pc, 0x2000);
    }

    #[test]
    fn classic_altivec_partial_vector_loads_and_stores_execute() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 0x2000);
        for offset in 0..16 {
            memory
                .write_u8(GuestAddress(0x1040 + offset), offset as u8)
                .unwrap();
        }
        let encode = |vd: u32, ra: u32, rb: u32, xo: u32| {
            (31 << 26) | (vd << 21) | (ra << 16) | (rb << 11) | (xo << 1)
        };
        for (index, xo) in [519_u32, 775, 551, 807, 647, 903, 679, 935]
            .into_iter()
            .enumerate()
        {
            put_instruction(&mut memory, 0x2000 + index as u32 * 4, encode(1, 3, 4, xo));
        }

        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x2000;
        cpu.state.gpr[3] = 0x1040;
        cpu.state.gpr[4] = 5;
        cpu.state.vr[1] = [0xA5; 16];

        cpu.step(&mut memory).unwrap(); // lvlx
        assert_eq!(
            cpu.state.vr[1],
            [5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 0, 0, 0, 0, 0]
        );
        cpu.step(&mut memory).unwrap(); // lvlxl
        assert_eq!(
            cpu.state.vr[1],
            [5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 0, 0, 0, 0, 0]
        );
        cpu.step(&mut memory).unwrap(); // lvrx
        assert_eq!(
            cpu.state.vr[1],
            [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 2, 3, 4]
        );
        cpu.step(&mut memory).unwrap(); // lvrxl
        assert_eq!(
            cpu.state.vr[1],
            [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 2, 3, 4]
        );

        cpu.state.vr[1] = core::array::from_fn(|index| index as u8);
        cpu.step(&mut memory).unwrap(); // stvlx
        assert_eq!(
            memory.read_bytes(GuestAddress(0x1045), 11),
            Ok(&[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10][..])
        );
        cpu.state.vr[1] = core::array::from_fn(|index| (0xA0 + index) as u8);
        cpu.step(&mut memory).unwrap(); // stvlxl
        assert_eq!(
            memory.read_bytes(GuestAddress(0x1045), 11),
            Ok(&[
                0xA0, 0xA1, 0xA2, 0xA3, 0xA4, 0xA5, 0xA6, 0xA7, 0xA8, 0xA9, 0xAA
            ][..])
        );
        cpu.state.vr[1] = core::array::from_fn(|index| index as u8);
        cpu.step(&mut memory).unwrap(); // stvrx
        assert_eq!(
            memory.read_bytes(GuestAddress(0x1040), 5),
            Ok(&[11, 12, 13, 14, 15][..])
        );
        cpu.state.vr[1] = core::array::from_fn(|index| (0xB0 + index) as u8);
        cpu.step(&mut memory).unwrap(); // stvrxl
        assert_eq!(
            memory.read_bytes(GuestAddress(0x1040), 5),
            Ok(&[0xBB, 0xBC, 0xBD, 0xBE, 0xBF][..])
        );
    }

    #[test]
    fn altivec_partial_sum_instructions_saturate_and_set_vscr_sat() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 12);
        let encode = |vd: u32, va: u32, vb: u32, xo: u32| {
            (4 << 26) | (vd << 21) | (va << 16) | (vb << 11) | xo
        };
        put_instruction(&mut memory, 0x1000, encode(1, 2, 3, 1544)); // vsum4ubs
        put_instruction(&mut memory, 0x1004, encode(1, 2, 3, 1672)); // vsum2sws
        put_instruction(&mut memory, 0x1008, encode(1, 2, 3, 1928)); // vsumsws
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.vr[2] = [255; 16];
        cpu.state.vr[3] = [0xFF; 16];
        cpu.state.vr[3][12..16].copy_from_slice(&1_u32.to_be_bytes());

        cpu.step(&mut memory).unwrap();
        assert_eq!(
            u32::from_be_bytes(cpu.state.vr[1][..4].try_into().unwrap()),
            u32::MAX
        );
        assert_ne!(cpu.state.vscr & (1 << 31), 0);

        cpu.state.vr[2] = [0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0, 3, 0, 0, 0, 4];
        cpu.state.vr[3] = [0; 16];
        cpu.state.pc = 0x1004;
        cpu.step(&mut memory).unwrap();
        assert_eq!(
            u32::from_be_bytes(cpu.state.vr[1][4..8].try_into().unwrap()),
            3
        );
        assert_eq!(
            u32::from_be_bytes(cpu.state.vr[1][12..16].try_into().unwrap()),
            7
        );

        cpu.state.pc = 0x1008;
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.vr[1][..12], [0; 12]);
        assert_eq!(
            u32::from_be_bytes(cpu.state.vr[1][12..16].try_into().unwrap()),
            10
        );
    }
    #[test]
    fn vmx128_rotate_insert_uses_the_four_mask_bits_in_word_order() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        let vd = 0x65_u32;
        let vb = 0x43_u32;
        let instruction = (6 << 26)
            | ((vd & 0x1F) << 21)
            | (0b1010 << 16)
            | ((vb & 0x1F) << 11)
            | (0b111 << 8)
            | (1 << 6)
            | (1 << 4)
            | (((vd >> 5) & 3) << 2)
            | ((vb >> 5) & 3);
        put_instruction(&mut memory, 0x1000, instruction);

        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.vr[vd as usize] = [0xA0, 0, 0, 0, 0xA1, 0, 0, 0, 0xA2, 0, 0, 0, 0xA3, 0, 0, 0];
        cpu.state.vr[vb as usize] = [0xB0, 0, 0, 0, 0xB1, 0, 0, 0, 0xB2, 0, 0, 0, 0xB3, 0, 0, 0];

        cpu.step(&mut memory).unwrap();

        assert_eq!(&cpu.state.vr[vd as usize][..4], &[0xB1, 0, 0, 0]);
        assert_eq!(&cpu.state.vr[vd as usize][4..8], &[0xA1, 0, 0, 0]);
        assert_eq!(&cpu.state.vr[vd as usize][8..12], &[0xB3, 0, 0, 0]);
        assert_eq!(&cpu.state.vr[vd as usize][12..16], &[0xA3, 0, 0, 0]);
    }

    #[test]
    fn altivec_multiply_sum_families_preserve_signedness_and_saturation() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 24);
        let encode = |xo: u32| (4 << 26) | (1 << 21) | (2 << 16) | (3 << 11) | (4 << 6) | xo;
        for (index, xo) in [36_u32, 37, 38, 39, 40, 41].into_iter().enumerate() {
            put_instruction(&mut memory, 0x1000 + index as u32 * 4, encode(xo));
        }

        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;

        // vmsumubm: (1*2 + 2*3 + 3*4 + 4*5) + 10 = 50.
        cpu.state.vr[2] = [1, 2, 3, 4, 1, 2, 3, 4, 1, 2, 3, 4, 1, 2, 3, 4];
        cpu.state.vr[3] = [2, 3, 4, 5, 2, 3, 4, 5, 2, 3, 4, 5, 2, 3, 4, 5];
        cpu.state.vr[4] = [0; 16];
        for lane in 0..4 {
            cpu.state.vr[4][lane * 4..lane * 4 + 4].copy_from_slice(&10_u32.to_be_bytes());
        }
        cpu.step(&mut memory).unwrap();
        assert_eq!(
            u32::from_be_bytes(cpu.state.vr[1][..4].try_into().unwrap()),
            50
        );

        // vmsummbm: signed bytes from VA times unsigned bytes from VB.
        cpu.state.pc = 0x1004;
        cpu.state.vr[2] = [
            0xFF, 2, 0xFD, 4, 0xFF, 2, 0xFD, 4, 0xFF, 2, 0xFD, 4, 0xFF, 2, 0xFD, 4,
        ];
        cpu.step(&mut memory).unwrap();
        assert_eq!(
            u32::from_be_bytes(cpu.state.vr[1][..4].try_into().unwrap()),
            22
        );

        // vmsumuhm: unsigned halfword products, modulo 2^32.
        cpu.state.pc = 0x1008;
        cpu.state.vr[2] = [0, 2, 0, 3, 0, 2, 0, 3, 0, 2, 0, 3, 0, 2, 0, 3];
        cpu.state.vr[3] = [0, 4, 0, 5, 0, 4, 0, 5, 0, 4, 0, 5, 0, 4, 0, 5];
        cpu.step(&mut memory).unwrap();
        assert_eq!(
            u32::from_be_bytes(cpu.state.vr[1][..4].try_into().unwrap()),
            33
        );

        // vmsumuhs saturates an unsigned halfword sum to UINT32_MAX.
        cpu.state.pc = 0x100C;
        cpu.state.vr[2] = [0xFF; 16];
        cpu.state.vr[3] = [0xFF; 16];
        cpu.state.vr[4] = [0xFF; 16];
        cpu.step(&mut memory).unwrap();
        assert_eq!(
            u32::from_be_bytes(cpu.state.vr[1][..4].try_into().unwrap()),
            u32::MAX
        );
        assert_ne!(cpu.state.vscr & (1 << 31), 0);

        // vmsumshm: signed halfword products, modulo 2^32.
        cpu.state.pc = 0x1010;
        cpu.state.vr[2] = [
            0xFF, 0xFE, 0, 3, 0xFF, 0xFE, 0, 3, 0xFF, 0xFE, 0, 3, 0xFF, 0xFE, 0, 3,
        ];
        cpu.state.vr[3] = [
            0, 4, 0xFF, 0xFB, 0, 4, 0xFF, 0xFB, 0, 4, 0xFF, 0xFB, 0, 4, 0xFF, 0xFB,
        ];
        cpu.state.vr[4] = [0; 16];
        for lane in 0..4 {
            cpu.state.vr[4][lane * 4..lane * 4 + 4].copy_from_slice(&10_u32.to_be_bytes());
        }
        cpu.step(&mut memory).unwrap();
        assert_eq!(
            u32::from_be_bytes(cpu.state.vr[1][..4].try_into().unwrap()),
            (-13_i32) as u32
        );

        // vmsumshs saturates a signed halfword sum to INT32_MIN.
        cpu.state.pc = 0x1014;
        cpu.state.vr[2] = [
            0x80, 0, 0x80, 0, 0x80, 0, 0x80, 0, 0x80, 0, 0x80, 0, 0x80, 0, 0x80, 0,
        ];
        cpu.state.vr[3] = [
            0x7F, 0xFF, 0x7F, 0xFF, 0x7F, 0xFF, 0x7F, 0xFF, 0x7F, 0xFF, 0x7F, 0xFF, 0x7F, 0xFF,
            0x7F, 0xFF,
        ];
        cpu.state.vr[4] = [
            0xC4, 0x65, 0x36, 0x00, 0xC4, 0x65, 0x36, 0x00, 0xC4, 0x65, 0x36, 0x00, 0xC4, 0x65,
            0x36, 0x00,
        ]; // -1,000,000,000
        cpu.step(&mut memory).unwrap();
        assert_eq!(
            u32::from_be_bytes(cpu.state.vr[1][..4].try_into().unwrap()),
            i32::MIN as u32
        );
        assert_ne!(cpu.state.vscr & (1 << 31), 0);
    }
    #[test]
    fn vmx128_float_minmax_preserves_nan_precedence_signed_zero_and_vscr_nj() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 8);
        let encode = |vd: u32, operation: u32| {
            (6 << 26) | (vd << 21) | (2 << 16) | (3 << 11) | (operation << 6)
        };
        put_instruction(&mut memory, 0x1000, encode(1, 0b1010)); // vmaxfp128
        put_instruction(&mut memory, 0x1004, encode(4, 0b1011)); // vminfp128

        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.vr[2] = [
            0x3F, 0x80, 0, 0, 0x7F, 0xA1, 0x23, 0x45, 0, 0, 0, 0, 0x80, 0, 0, 0,
        ];
        cpu.state.vr[3] = [
            0x7F, 0xC1, 0x23, 0x45, 0x40, 0, 0, 0, 0x80, 0, 0, 0, 0, 0, 0, 0,
        ];

        cpu.step(&mut memory).unwrap();
        assert_eq!(
            cpu.state.vr[1],
            [
                0x7F, 0xC1, 0x23, 0x45, 0x7F, 0xE1, 0x23, 0x45, 0, 0, 0, 0, 0, 0, 0, 0,
            ]
        );
        cpu.step(&mut memory).unwrap();
        assert_eq!(
            cpu.state.vr[4],
            [
                0x7F, 0xC1, 0x23, 0x45, 0x7F, 0xE1, 0x23, 0x45, 0x80, 0, 0, 0, 0x80, 0, 0, 0,
            ]
        );

        // VSCR.NJ flushes denormal operands before the comparison operation.
        cpu.state.pc = 0x1000;
        cpu.state.vscr = 1 << 15;
        cpu.state.vr[2] = [0; 16];
        cpu.state.vr[3] = [0; 16];
        cpu.state.vr[3][12..16].copy_from_slice(&1_u32.to_be_bytes());
        cpu.step(&mut memory).unwrap();
        assert_eq!(&cpu.state.vr[1][12..16], &[0, 0, 0, 0]);
    }

    #[test]
    fn all_vmx_and_vmx128_opcode_decoders_execute_without_unsupported_fallback() {
        // Exhaustive opcode smoke inventory from the preserved Xenia Canary
        // ppc_opcode_table_gen.cc, including classic VMX and VMX128 forms.
        const VMX_OPCODES: [u32; 205] = [
            0x7c00000c, // lvsl
            0x10000003, // lvsl128
            0x7c00004c, // lvsr
            0x10000043, // lvsr128
            0x10000180, // vaddcuw
            0x1000000a, // vaddfp
            0x14000010, // vaddfp128
            0x10000300, // vaddsbs
            0x10000340, // vaddshs
            0x10000380, // vaddsws
            0x10000000, // vaddubm
            0x10000200, // vaddubs
            0x10000040, // vadduhm
            0x10000240, // vadduhs
            0x10000080, // vadduwm
            0x10000280, // vadduws
            0x10000404, // vand
            0x14000210, // vand128
            0x10000444, // vandc
            0x14000250, // vandc128
            0x10000502, // vavgsb
            0x10000542, // vavgsh
            0x10000582, // vavgsw
            0x10000402, // vavgub
            0x10000442, // vavguh
            0x10000482, // vavguw
            0x18000230, // vcfpsxws128
            0x18000270, // vcfpuxws128
            0x1000034a, // vcfsx
            0x1000030a, // vcfux
            0x100003c6, // vcmpbfp
            0x18000180, // vcmpbfp128
            0x100000c6, // vcmpeqfp
            0x18000000, // vcmpeqfp128
            0x10000006, // vcmpequb
            0x10000046, // vcmpequh
            0x10000086, // vcmpequw
            0x18000200, // vcmpequw128
            0x100001c6, // vcmpgefp
            0x18000080, // vcmpgefp128
            0x100002c6, // vcmpgtfp
            0x18000100, // vcmpgtfp128
            0x10000306, // vcmpgtsb
            0x10000346, // vcmpgtsh
            0x10000386, // vcmpgtsw
            0x10000206, // vcmpgtub
            0x10000246, // vcmpgtuh
            0x10000286, // vcmpgtuw
            0x180002b0, // vcsxwfp128
            0x100003ca, // vctsxs
            0x1000038a, // vctuxs
            0x180002f0, // vcuxwfp128
            0x1000018a, // vexptefp
            0x180006b0, // vexptefp128
            0x100001ca, // vlogefp
            0x180006f0, // vlogefp128
            0x14000110, // vmaddcfp128
            0x1000002e, // vmaddfp
            0x140000d0, // vmaddfp128
            0x1000040a, // vmaxfp
            0x18000280, // vmaxfp128
            0x10000102, // vmaxsb
            0x10000142, // vmaxsh
            0x10000182, // vmaxsw
            0x10000002, // vmaxub
            0x10000042, // vmaxuh
            0x10000082, // vmaxuw
            0x10000020, // vmhaddshs
            0x10000021, // vmhraddshs
            0x1000044a, // vminfp
            0x180002c0, // vminfp128
            0x10000302, // vminsb
            0x10000342, // vminsh
            0x10000382, // vminsw
            0x10000202, // vminub
            0x10000242, // vminuh
            0x10000282, // vminuw
            0x10000022, // vmladduhm
            0x1000000c, // vmrghb
            0x1000004c, // vmrghh
            0x1000008c, // vmrghw
            0x18000300, // vmrghw128
            0x1000010c, // vmrglb
            0x1000014c, // vmrglh
            0x1000018c, // vmrglw
            0x18000340, // vmrglw128
            0x14000190, // vmsum3fp128
            0x140001d0, // vmsum4fp128
            0x10000025, // vmsummbm
            0x10000028, // vmsumshm
            0x10000029, // vmsumshs
            0x10000024, // vmsumubm
            0x10000026, // vmsumuhm
            0x10000027, // vmsumuhs
            0x10000308, // vmulesb
            0x10000348, // vmulesh
            0x10000208, // vmuleub
            0x10000248, // vmuleuh
            0x14000090, // vmulfp128
            0x10000108, // vmulosb
            0x10000148, // vmulosh
            0x10000008, // vmuloub
            0x10000048, // vmulouh
            0x1000002f, // vnmsubfp
            0x14000150, // vnmsubfp128
            0x10000504, // vnor
            0x14000290, // vnor128
            0x10000484, // vor
            0x140002d0, // vor128
            0x1000002b, // vperm
            0x14000000, // vperm128
            0x18000210, // vpermwi128
            0x18000610, // vpkd3d128
            0x1000030e, // vpkpx
            0x1000018e, // vpkshss
            0x14000200, // vpkshss128
            0x1000010e, // vpkshus
            0x14000240, // vpkshus128
            0x100001ce, // vpkswss
            0x14000280, // vpkswss128
            0x1000014e, // vpkswus
            0x140002c0, // vpkswus128
            0x1000000e, // vpkuhum
            0x14000300, // vpkuhum128
            0x1000008e, // vpkuhus
            0x14000340, // vpkuhus128
            0x1000004e, // vpkuwum
            0x14000380, // vpkuwum128
            0x100000ce, // vpkuwus
            0x140003c0, // vpkuwus128
            0x1000010a, // vrefp
            0x18000630, // vrefp128
            0x100002ca, // vrfim
            0x18000330, // vrfim128
            0x1000020a, // vrfin
            0x18000370, // vrfin128
            0x1000028a, // vrfip
            0x180003b0, // vrfip128
            0x1000024a, // vrfiz
            0x180003f0, // vrfiz128
            0x10000004, // vrlb
            0x10000044, // vrlh
            0x18000710, // vrlimi128
            0x10000084, // vrlw
            0x18000050, // vrlw128
            0x1000014a, // vrsqrtefp
            0x18000670, // vrsqrtefp128
            0x1000002a, // vsel
            0x14000350, // vsel128
            0x100001c4, // vsl
            0x10000104, // vslb
            0x1000002c, // vsldoi
            0x10000010, // vsldoi128
            0x10000144, // vslh
            0x1000040c, // vslo
            0x14000390, // vslo128
            0x10000184, // vslw
            0x180000d0, // vslw128
            0x1000020c, // vspltb
            0x1000024c, // vsplth
            0x1000030c, // vspltisb
            0x1000034c, // vspltish
            0x1000038c, // vspltisw
            0x18000770, // vspltisw128
            0x1000028c, // vspltw
            0x18000730, // vspltw128
            0x100002c4, // vsr
            0x10000304, // vsrab
            0x10000344, // vsrah
            0x10000384, // vsraw
            0x18000150, // vsraw128
            0x10000204, // vsrb
            0x10000244, // vsrh
            0x1000044c, // vsro
            0x140003d0, // vsro128
            0x10000284, // vsrw
            0x180001d0, // vsrw128
            0x10000580, // vsubcuw
            0x1000004a, // vsubfp
            0x14000050, // vsubfp128
            0x10000700, // vsubsbs
            0x10000740, // vsubshs
            0x10000780, // vsubsws
            0x10000400, // vsububm
            0x10000600, // vsububs
            0x10000440, // vsubuhm
            0x10000640, // vsubuhs
            0x10000480, // vsubuwm
            0x10000680, // vsubuws
            0x10000688, // vsum2sws
            0x10000708, // vsum4sbs
            0x10000648, // vsum4shs
            0x10000608, // vsum4ubs
            0x10000788, // vsumsws
            0x180007f0, // vupkd3d128
            0x1000034e, // vupkhpx
            0x1000020e, // vupkhsb
            0x18000380, // vupkhsb128
            0x1000024e, // vupkhsh
            0x100003ce, // vupklpx
            0x1000028e, // vupklsb
            0x180003c0, // vupklsb128
            0x100002ce, // vupklsh
            0x100004c4, // vxor
            0x14000310, // vxor128
        ];
        const VECTOR_MEMORY_OPCODES: [u32; 32] = [
            0x7c00000e, // lvebx
            0x7c00004e, // lvehx
            0x7c00008e, // lvewx
            0x10000083, // lvewx128
            0x7c00040e, // lvlx
            0x10000403, // lvlx128
            0x7c00060e, // lvlxl
            0x10000603, // lvlxl128
            0x7c00044e, // lvrx
            0x10000443, // lvrx128
            0x7c00064e, // lvrxl
            0x10000643, // lvrxl128
            0x7c0000ce, // lvx
            0x100000c3, // lvx128
            0x7c0002ce, // lvxl
            0x100002c3, // lvxl128
            0x7c00010e, // stvebx
            0x7c00014e, // stvehx
            0x7c00018e, // stvewx
            0x10000183, // stvewx128
            0x7c00050e, // stvlx
            0x10000503, // stvlx128
            0x7c00070e, // stvlxl
            0x10000703, // stvlxl128
            0x7c00054e, // stvrx
            0x10000543, // stvrx128
            0x7c00074e, // stvrxl
            0x10000743, // stvrxl128
            0x7c0001ce, // stvx
            0x100001c3, // stvx128
            0x7c0003ce, // stvxl
            0x100003c3, // stvxl128
        ];

        let mut memory = GuestMemory::new(GuestAddress(0x1000), 0x4000);
        for (index, opcode) in VMX_OPCODES.iter().enumerate() {
            put_instruction(&mut memory, 0x1000 + (index as u32) * 4, *opcode);
        }
        let memory_code_base = 0x1000 + (VMX_OPCODES.len() as u32) * 4;
        for (index, opcode) in VECTOR_MEMORY_OPCODES.iter().enumerate() {
            // Use a valid aligned guest address through RA+RB for every
            // indexed vector memory form.
            let instruction = *opcode | (1 << 16) | (2 << 11);
            put_instruction(
                &mut memory,
                memory_code_base + (index as u32) * 4,
                instruction,
            );
        }

        let mut cpu = fp_enabled_cpu();
        cpu.state.gpr[1] = 0x3000;
        cpu.state.gpr[2] = 0;
        for (index, opcode) in VMX_OPCODES.iter().enumerate() {
            cpu.state.pc = 0x1000 + (index as u32) * 4;
            cpu.step(&mut memory)
                .unwrap_or_else(|error| panic!("VMX opcode {opcode:#010x} failed: {error:?}"));
        }
        for (index, opcode) in VECTOR_MEMORY_OPCODES.iter().enumerate() {
            let instruction = *opcode | (1 << 16) | (2 << 11);
            cpu.state.pc = memory_code_base + (index as u32) * 4;
            cpu.step(&mut memory).unwrap_or_else(|error| {
                panic!("VMX128 memory opcode {instruction:#010x} failed: {error:?}")
            });
        }
    }

    #[test]
    fn vmx128_vsldoi_covers_all_immediates_and_extended_registers() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 64);
        let encode = |vd: u32, va: u32, vb: u32, shift: u32| {
            (4 << 26)
                | ((vd & 0x1F) << 21)
                | ((va & 0x1F) << 16)
                | ((vb & 0x1F) << 11)
                | ((shift & 0xF) << 6)
                | (((va >> 5) & 1) << 5)
                | (1 << 4)
                | (((vd >> 5) & 0x3) << 2)
                | ((vb >> 5) & 0x3)
                | (((va >> 6) & 1) << 10)
        };
        for shift in 0..16 {
            put_instruction(
                &mut memory,
                0x1000 + shift * 4,
                encode(0x7D, 0x72, 0x43, shift),
            );
        }

        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        let left = std::array::from_fn(|index| index as u8);
        let right = std::array::from_fn(|index| 0x80 + index as u8);
        cpu.state.vr[0x72] = left;
        cpu.state.vr[0x43] = right;

        let mut joined = [0_u8; 32];
        joined[..16].copy_from_slice(&left);
        joined[16..].copy_from_slice(&right);
        for shift in 0..16 {
            cpu.step(&mut memory).unwrap();
            let expected: [u8; 16] = joined[shift as usize..shift as usize + 16]
                .try_into()
                .unwrap();
            assert_eq!(cpu.state.vr[0x7D], expected, "vsldoi128 shift {shift}");
        }
    }
    #[test]
    fn logical_x_form_reads_rs_not_stale_destination() {
        // Xenon X-form logical operations encode RA as the destination,
        // unlike the arithmetic X-form operations which read RA as a source.
        // Using the stale RA bits made mr r9,r3 turn 1 into 0x8239_0001.
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 64);
        let source = 0x0123_4567_89AB_CDEF_u64;
        let right = 0xF0F0_0FF0_3333_5555_u64;
        let cases = [
            (28_u32, source & right),
            (60, source & !right),
            (124, !(source | right)),
            (284, !(source ^ right)),
            (316, source ^ right),
            (412, source | !right),
            (444, source | right),
            (476, !(source & right)),
        ];
        for (index, (xo, expected)) in cases.into_iter().enumerate() {
            let pc = 0x1000 + (index as u32) * 4;
            // Logical X-form: RS=r3, RA=r9, RB=r4.
            let word = (31 << 26) | (3 << 21) | (9 << 16) | (4 << 11) | (xo << 1);
            put_instruction(&mut memory, pc, word);
            let mut cpu = fp_enabled_cpu();
            cpu.state.pc = pc;
            cpu.state.gpr[3] = source;
            cpu.state.gpr[4] = right;
            cpu.state.gpr[9] = 0x8239_0000;
            cpu.step(&mut memory).unwrap();
            assert_eq!(cpu.state.gpr[9], expected, "logical XO={xo}");
            assert_eq!(cpu.state.gpr[3], source, "RS must remain unchanged");
            assert_eq!(cpu.state.gpr[4], right, "RB must remain unchanged");
        }
    }

    #[test]
    fn doubleword_rotate_masks_preserve_powerpc_bit_numbering() {
        assert_eq!(PpcInterpreter::rotate_mask64(0, 63), u64::MAX);
        assert_eq!(PpcInterpreter::rotate_mask64(0, 31), 0xFFFF_FFFF_0000_0000);
        assert_eq!(PpcInterpreter::rotate_mask64(32, 63), 0x0000_0000_FFFF_FFFF);
        assert_eq!(PpcInterpreter::rotate_mask64(63, 0), 0x8000_0000_0000_0001);
    }

    #[test]
    fn mfocrf_reads_selected_cr0_field_for_homebrew_atomic_sequence() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 16);
        // 0x7D180026: mfocrf r8,0x80 (CR0).
        put_instruction(&mut memory, 0x1000, 0x7D18_0026);
        // mfcr r9.
        put_instruction(&mut memory, 0x1004, (31 << 26) | (9 << 21) | (19 << 1));
        // mtcrf 0x80,r10 (CR0 only).
        put_instruction(
            &mut memory,
            0x1008,
            (31 << 26) | (10 << 21) | (0x80 << 12) | (144 << 1),
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.cr[0] = 0xB;
        cpu.state.cr[1] = 0x7;
        cpu.state.gpr[10] = 0x2000_0000;
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.gpr[8], 0xB000_0000);
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.gpr[9], 0xB700_0000);
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.cr[0], 2);
        assert_eq!(cpu.state.cr[1], 7);
    }

    #[test]
    fn xex_lwbrx_and_reversed_indexed_load_store_preserve_byte_order() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 0x100);
        // 0x7CE0242C is lwbrx r7,0,r4 at XSDK PC 0x82310FB0.
        put_instruction(&mut memory, 0x1000, 0x7CE0_242C);
        let encode = |reg: u32, xo: u32| (31 << 26) | (reg << 21) | (4 << 11) | (xo << 1);
        put_instruction(&mut memory, 0x1004, encode(9, 662));
        put_instruction(&mut memory, 0x1008, encode(10, 790));
        put_instruction(&mut memory, 0x100C, encode(11, 918));
        memory
            .write_bytes(GuestAddress(0x1080), &[0x11, 0x22, 0x33, 0x44])
            .unwrap();
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.gpr[4] = 0x1080;
        cpu.state.gpr[9] = 0xA1B2_C3D4;
        cpu.state.gpr[11] = 0x1234;
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.gpr[7], 0x4433_2211);
        cpu.step(&mut memory).unwrap();
        assert_eq!(
            memory.read_bytes(GuestAddress(0x1080), 4),
            Ok(&[0xD4, 0xC3, 0xB2, 0xA1][..])
        );
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.gpr[10], 0xC3D4);
        cpu.step(&mut memory).unwrap();
        assert_eq!(
            memory.read_bytes(GuestAddress(0x1080), 4),
            Ok(&[0x34, 0x12, 0xB2, 0xA1][..])
        );
    }

    #[test]
    fn xex_srawi_uses_rs_not_stale_ra_and_preserves_source() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 12);
        // 0x7CF43E70 is srawi r20,r7,7 at XSDK PC 0x82310D24.
        put_instruction(&mut memory, 0x1000, 0x7CF4_3E70);
        // extsh r9,r10 and cntlzw r11,r12 independently source RS.
        put_instruction(
            &mut memory,
            0x1004,
            (31 << 26) | (10 << 21) | (9 << 16) | (922 << 1),
        );
        put_instruction(
            &mut memory,
            0x1008,
            (31 << 26) | (12 << 21) | (11 << 16) | (26 << 1),
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.gpr[7] = 0x8000_0001;
        cpu.state.gpr[20] = 0x8239_0000;
        cpu.state.gpr[10] = 0x8001;
        cpu.state.gpr[9] = 0xCAFE_0000;
        cpu.state.gpr[12] = 1;
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.gpr[20], 0xFFFF_FFFF_FF00_0000);
        assert_eq!(cpu.state.gpr[7], 0x8000_0001);
        assert_ne!(cpu.state.xer & (1 << 29), 0);
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.gpr[9], 0xFFFF_FFFF_FFFF_8001);
        assert_eq!(cpu.state.gpr[10], 0x8001);
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.gpr[11], 31);
        assert_eq!(cpu.state.gpr[12], 1);
    }

    #[test]
    fn xex_mulld_uses_64bit_operands_and_tracks_signed_overflow() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 16);
        // 0x7D4A31D2: mulld r10,r10,r6, from XSDK startup.
        put_instruction(&mut memory, 0x1000, 0x7D4A_31D2);
        // mulldo. r10,r10,r6
        put_instruction(
            &mut memory,
            0x1004,
            (31 << 26) | (10 << 21) | (10 << 16) | (6 << 11) | (745 << 1) | 1,
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.gpr[10] = 0x1_0000_0000;
        cpu.state.gpr[6] = 3;
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.gpr[10], 0x3_0000_0000);
        cpu.state.gpr[10] = 1 << 63;
        cpu.state.gpr[6] = 2;
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.gpr[10], 0);
        assert_ne!(cpu.state.xer & (1 << 30), 0);
        assert_ne!(cpu.state.xer & (1 << 31), 0);
        assert_eq!(cpu.state.cr[0] & 0b1110, 0b0010);
    }

    #[test]
    fn sleeping_advances_the_time_base_beyond_the_instruction_count() {
        let mut cpu = PpcInterpreter {
            time_base: 0x0000_0001_FFFF_FFF0,
            ..PpcInterpreter::default()
        };
        cpu.advance_time_base(0x20);
        assert_eq!(cpu.time_base, 0x0000_0002_0000_0010);
        cpu.advance_time_base(u64::MAX);
        assert_eq!(cpu.time_base, 0x0000_0002_0000_000F);
    }

    #[test]
    fn xenon_timebase_reads_tb_and_tbu_consistently() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 16);
        let mfspr = |rt: u32, spr: u32, xo: u32| {
            (31 << 26) | (rt << 21) | ((spr & 0x1F) << 16) | (((spr >> 5) & 0x1F) << 11) | (xo << 1)
        };
        // This is the actual XSDK mfspr r9,TBU at 0x823454F8.
        put_instruction(&mut memory, 0x1000, 0x7D2D_42A6);
        put_instruction(&mut memory, 0x1004, mfspr(10, 268, 339));
        put_instruction(&mut memory, 0x1008, mfspr(11, 269, 371));
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.time_base = 0x1234_5678_0000_1000;
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.gpr[9], 0x1234_5678);
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.gpr[10], 0x1234_5678_0000_1002);
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.gpr[11], 0x1234_5678);
    }

    #[test]
    fn xex_srd_instruction_shifts_source_not_old_destination() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 24);
        // 0x7CC84C36: srd r8,r6,r9, from the homebrew XEX.
        put_instruction(&mut memory, 0x1000, 0x7CC8_4C36);
        // sld r8,r6,r9
        put_instruction(
            &mut memory,
            0x1004,
            (31 << 26) | (6 << 21) | (8 << 16) | (9 << 11) | (27 << 1),
        );
        // srad r8,r6,r9
        put_instruction(
            &mut memory,
            0x1008,
            (31 << 26) | (6 << 21) | (8 << 16) | (9 << 11) | (794 << 1),
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.gpr[6] = 0x8000_0000_0000_0007;
        cpu.state.gpr[8] = 0x1111_0000_1111_0000;
        cpu.state.gpr[9] = 2;
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.gpr[8], 0x2000_0000_0000_0001);
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.gpr[8], 0x0000_0000_0000_001C);
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.gpr[8], 0xE000_0000_0000_0001);
        assert_ne!(cpu.state.xer & (1 << 29), 0);
    }

    #[test]
    fn sradi_shifts_arithmetically_with_a_six_bit_amount_and_sets_carry() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 8);
        // sradi r11,r11,10 as the D3D timer code encodes it (0x7D6B5674), then sradi by 40
        // (sh5 set: instruction bit 1).
        put_instruction(&mut memory, 0x1000, 0x7D6B_5674);
        put_instruction(
            &mut memory,
            0x1004,
            (31 << 26) | (11 << 21) | (12 << 16) | (8 << 11) | (413 << 2) | (1 << 1),
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.gpr[11] = 0xFFFF_FFFF_FFFF_FC01;
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.gpr[11], 0xFFFF_FFFF_FFFF_FFFF);
        assert_ne!(cpu.state.xer & (1 << 29), 0);
        cpu.state.gpr[11] = 0x0000_1234_5678_0000;
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.gpr[12], 0x0000_1234_5678_0000_u64 >> 40);
        assert_eq!(cpu.state.xer & (1 << 29), 0);
    }

    #[test]
    fn doubleword_logical_shifts_by_64_or_more_are_zero() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 8);
        put_instruction(
            &mut memory,
            0x1000,
            (31 << 26) | (6 << 21) | (8 << 16) | (9 << 11) | (539 << 1),
        );
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.gpr[6] = u64::MAX;
        cpu.state.gpr[9] = 64;
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.gpr[8], 0);
    }

    #[test]
    fn xex_lwarx_opcode_loads_reserved_word_and_can_store_conditionally() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 0x100);
        // lwarx r10,0,r31 (actual XSDK opcode at 0x82343F48).
        put_instruction(&mut memory, 0x1000, 0x7D40_F828);
        // stwcx. r9,0,r31
        put_instruction(
            &mut memory,
            0x1004,
            (31 << 26) | (9 << 21) | (31 << 11) | (150 << 1) | 1,
        );
        memory
            .write_u32_be(GuestAddress(0x1080), 0x8239_1234)
            .unwrap();
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.gpr[31] = 0x1080;
        cpu.state.gpr[9] = 0xDEAD_BEEF;
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.gpr[10], 0x8239_1234);
        cpu.step(&mut memory).unwrap();
        assert_eq!(memory.read_u32_be(GuestAddress(0x1080)), Ok(0xDEAD_BEEF));
        assert_eq!(cpu.state.cr[0] & 0b1110, 0b0010);
        assert_eq!(cpu.state.pc, 0x1008);
    }

    #[test]
    fn store_conditional_fails_without_reservation_or_after_external_change() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 0x100);
        let store = (31 << 26) | (9 << 21) | (31 << 11) | (150 << 1) | 1;
        put_instruction(&mut memory, 0x1000, 0x7D40_F828);
        put_instruction(&mut memory, 0x1004, store);
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1004;
        cpu.state.gpr[31] = 0x1080;
        cpu.state.gpr[9] = 99;
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.cr[0] & 0b1110, 0);
        cpu.state.pc = 0x1000;
        cpu.step(&mut memory).unwrap();
        memory.write_u32_be(GuestAddress(0x1080), 77).unwrap();
        cpu.step(&mut memory).unwrap();
        assert_eq!(memory.read_u32_be(GuestAddress(0x1080)), Ok(77));
        assert_eq!(cpu.state.cr[0] & 0b1110, 0);
    }

    #[test]
    fn doubleword_reservation_reads_and_conditional_store_updates_memory() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 0x100);
        put_instruction(
            &mut memory,
            0x1000,
            (31 << 26) | (10 << 21) | (31 << 11) | (84 << 1),
        );
        put_instruction(
            &mut memory,
            0x1004,
            (31 << 26) | (9 << 21) | (31 << 11) | (214 << 1) | 1,
        );
        memory
            .write_u64_be(GuestAddress(0x1080), 0x0123_4567_89AB_CDEF)
            .unwrap();
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.gpr[31] = 0x1080;
        cpu.state.gpr[9] = 0xFEDC_BA98_7654_3210;
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.gpr[10], 0x0123_4567_89AB_CDEF);
        cpu.step(&mut memory).unwrap();
        assert_eq!(
            memory.read_u64_be(GuestAddress(0x1080)),
            Ok(0xFEDC_BA98_7654_3210)
        );
        assert_eq!(cpu.state.cr[0] & 0b1110, 0b0010);
    }

    #[test]
    fn xex_clrldi_instruction_zero_extends_register_to_32_bits() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        // Actual homebrew opcode at 0x82375BC8: rldicl r21,r21,0,32.
        put_instruction(&mut memory, 0x1000, 0x7AB5_0020);
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.gpr[21] = 0xFFFF_0000_8239_ABCD;
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.gpr[21], 0x8239_ABCD);
    }

    #[test]
    fn rotate_doubleword_md_and_mds_forms_handle_high_fields_and_merge() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 64);
        let md = |kind: u32, shift: u32, mask: u32, rc: u32| {
            (30 << 26)
                | (3 << 21)
                | (9 << 16)
                | ((shift & 31) << 11)
                | ((mask & 31) << 6)
                | (((mask >> 5) & 1) << 5)
                | (kind << 2)
                | (((shift >> 5) & 1) << 1)
                | rc
        };
        let mds = |kind: u32, rb: u32, mask: u32| {
            (30 << 26)
                | (3 << 21)
                | (9 << 16)
                | (rb << 11)
                | ((mask & 31) << 6)
                | (((mask >> 5) & 1) << 5)
                | (kind << 1)
        };
        let source = 0x0123_4567_89AB_CDEF_u64;
        let stale = 0xFFFF_0000_FFFF_0000_u64;
        let cases = [
            (
                md(0, 36, 40, 0),
                source.rotate_left(36) & 0x0000_0000_00FF_FFFF,
            ),
            (md(1, 0, 31, 0), source & 0xFFFF_FFFF_0000_0000),
            (
                md(2, 8, 48, 0),
                source.rotate_left(8) & PpcInterpreter::rotate_mask64(48, 55),
            ),
            (
                md(3, 4, 32, 1),
                (stale & !PpcInterpreter::rotate_mask64(32, 59))
                    | (source.rotate_left(4) & PpcInterpreter::rotate_mask64(32, 59)),
            ),
            (mds(8, 4, 32), source.rotate_left(6) & 0x0000_0000_FFFF_FFFF),
            (mds(9, 4, 31), source.rotate_left(6) & 0xFFFF_FFFF_0000_0000),
        ];
        for (index, (opcode, expected)) in cases.into_iter().enumerate() {
            let pc = 0x1000 + (index as u32) * 4;
            put_instruction(&mut memory, pc, opcode);
            let mut cpu = fp_enabled_cpu();
            cpu.state.pc = pc;
            cpu.state.gpr[3] = source;
            cpu.state.gpr[4] = 6;
            cpu.state.gpr[9] = stale;
            cpu.step(&mut memory).unwrap();
            assert_eq!(cpu.state.gpr[9], expected, "opcode={opcode:08X}");
            assert_eq!(cpu.state.gpr[3], source, "source RS must be unchanged");
        }
    }

    #[test]
    fn mr_does_not_merge_previous_destination_bits() {
        let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
        // or r9,r3,r3 = mr r9,r3 (opcode observed in homebrew XSDK).
        put_instruction(&mut memory, 0x1000, 0x7C69_1B78);
        let mut cpu = fp_enabled_cpu();
        cpu.state.pc = 0x1000;
        cpu.state.gpr[3] = 1;
        cpu.state.gpr[9] = 0x8239_0000;
        cpu.step(&mut memory).unwrap();
        assert_eq!(cpu.state.gpr[9], 1);
        assert_eq!(cpu.state.gpr[3], 1);
    }
}
