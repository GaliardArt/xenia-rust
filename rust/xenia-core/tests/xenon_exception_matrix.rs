//! Cross-cutting exception integration tests: event delivery, vector selection,
//! saved guest PC, address syndromes, interrupt masks and trap priority.
use xenia_core::{
    GuestAddress, GuestMemory, PPC_ALIGNMENT_VECTOR, PPC_DATA_SEGMENT_VECTOR,
    PPC_DATA_STORAGE_VECTOR, PPC_DECREMENTER_VECTOR, PPC_DSISR_STORE,
    PPC_EXTERNAL_INTERRUPT_VECTOR, PPC_FP_UNAVAILABLE_VECTOR, PPC_HYPERVISOR_DECREMENTER_VECTOR,
    PPC_INSTRUCTION_ADDRESS_BREAKPOINT_VECTOR, PPC_INSTRUCTION_SEGMENT_VECTOR,
    PPC_INSTRUCTION_STORAGE_VECTOR, PPC_MACHINE_CHECK_VECTOR, PPC_MAINTENANCE_VECTOR, PPC_MSR_EE,
    PPC_MSR_HV, PPC_MSR_ME, PPC_MSR_SF, PPC_PERFORMANCE_MONITOR_VECTOR,
    PPC_PROGRAM_EXCEPTION_VECTOR, PPC_SYSTEM_RESET_VECTOR, PPC_THERMAL_VECTOR, PPC_TRACE_VECTOR,
    PPC_VECTOR_ASSIST_VECTOR, PPC_VPU_UNAVAILABLE_VECTOR, PpcError, PpcException, PpcInterpreter,
    PpcMemoryAccess, PpcProgramExceptionCause,
};

fn nop_memory() -> GuestMemory {
    let mut memory = GuestMemory::new(GuestAddress(0x1000), 4);
    memory
        .write_u32_be(GuestAddress(0x1000), 0x6000_0000)
        .unwrap();
    memory
}

#[test]
fn architectural_exception_vector_and_saved_pc_matrix() {
    let cases = [
        (
            PpcException::DataStorage {
                instruction_pc: 0x1000,
                effective_address: 0x2340,
                access: PpcMemoryAccess::Write,
            },
            PPC_DATA_STORAGE_VECTOR,
            0x1000,
        ),
        (
            PpcException::DataSegment {
                instruction_pc: 0x1000,
                effective_address: 0x2340,
            },
            PPC_DATA_SEGMENT_VECTOR,
            0x1000,
        ),
        (
            PpcException::InstructionStorage {
                instruction_pc: 0x1000,
            },
            PPC_INSTRUCTION_STORAGE_VECTOR,
            0x1000,
        ),
        (
            PpcException::InstructionSegment {
                instruction_pc: 0x1000,
            },
            PPC_INSTRUCTION_SEGMENT_VECTOR,
            0x1000,
        ),
        (
            PpcException::InstructionAddressBreakpoint {
                instruction_pc: 0x1000,
            },
            PPC_INSTRUCTION_ADDRESS_BREAKPOINT_VECTOR,
            0x1000,
        ),
        (
            PpcException::Alignment {
                instruction_pc: 0x1000,
                effective_address: 0x2341,
                access: PpcMemoryAccess::Read,
            },
            PPC_ALIGNMENT_VECTOR,
            0x1000,
        ),
        (
            PpcException::Program {
                instruction_pc: 0x1000,
                cause: PpcProgramExceptionCause::IllegalInstruction,
            },
            PPC_PROGRAM_EXCEPTION_VECTOR,
            0x1000,
        ),
        (
            PpcException::FloatingPointUnavailable {
                instruction_pc: 0x1000,
            },
            PPC_FP_UNAVAILABLE_VECTOR,
            0x1000,
        ),
        (
            PpcException::SystemReset { next_pc: 0x1004 },
            PPC_SYSTEM_RESET_VECTOR,
            0x1004,
        ),
        (
            PpcException::MachineCheck { next_pc: 0x1004 },
            PPC_MACHINE_CHECK_VECTOR,
            0x1004,
        ),
        (
            PpcException::ExternalInterrupt { next_pc: 0x1004 },
            PPC_EXTERNAL_INTERRUPT_VECTOR,
            0x1004,
        ),
        (
            PpcException::DecrementerInterrupt { next_pc: 0x1004 },
            PPC_DECREMENTER_VECTOR,
            0x1004,
        ),
        (
            PpcException::Trace { next_pc: 0x1004 },
            PPC_TRACE_VECTOR,
            0x1004,
        ),
        (
            PpcException::PerformanceMonitor { next_pc: 0x1004 },
            PPC_PERFORMANCE_MONITOR_VECTOR,
            0x1004,
        ),
        (
            PpcException::Maintenance { next_pc: 0x1004 },
            PPC_MAINTENANCE_VECTOR,
            0x1004,
        ),
        (
            PpcException::Thermal { next_pc: 0x1004 },
            PPC_THERMAL_VECTOR,
            0x1004,
        ),
        (
            PpcException::AltivecUnavailable {
                instruction_pc: 0x1000,
            },
            PPC_VPU_UNAVAILABLE_VECTOR,
            0x1000,
        ),
        (
            PpcException::VectorAssist {
                instruction_pc: 0x1000,
            },
            PPC_VECTOR_ASSIST_VECTOR,
            0x1000,
        ),
    ];
    for (exception, vector, saved_pc) in cases {
        let mut cpu = PpcInterpreter::default();
        cpu.state.pc = 0x1000;
        cpu.state.msr = PPC_MSR_ME | PPC_MSR_EE;
        cpu.restore_pending_exception(Some(exception));
        let mut memory = nop_memory();
        assert_eq!(
            cpu.step(&mut memory),
            Err(PpcError::PendingException(exception)),
            "{exception:?}"
        );
        assert_eq!(cpu.state.pc, 0x1000, "{exception:?}");
        assert_eq!(cpu.pending_exception(), Some(exception), "{exception:?}");
        assert_eq!(
            cpu.enter_pending_exception(),
            Some(exception),
            "{exception:?}"
        );
        assert_eq!(cpu.state.pc, vector, "{exception:?}");
        assert_eq!(cpu.state.srr0, saved_pc, "{exception:?}");
        assert_eq!(cpu.pending_exception(), None, "{exception:?}");
        assert_eq!(cpu.state.msr & PPC_MSR_EE, 0, "{exception:?}");
    }
}

#[test]
fn fault_address_and_program_syndrome_are_architecturally_visible() {
    let mut cpu = PpcInterpreter::default();
    cpu.restore_pending_exception(Some(PpcException::DataStorage {
        instruction_pc: 0x1000,
        effective_address: 0xA123,
        access: PpcMemoryAccess::Write,
    }));
    cpu.enter_pending_exception();
    assert_eq!(cpu.state.dar, 0xA123);
    assert_eq!(cpu.state.dsisr, PPC_DSISR_STORE);

    cpu.restore_pending_exception(Some(PpcException::DataStorage {
        instruction_pc: 0x1000,
        effective_address: 0xB234,
        access: PpcMemoryAccess::Read,
    }));
    cpu.enter_pending_exception();
    assert_eq!(cpu.state.dar, 0xB234);
    assert_eq!(cpu.state.dsisr & PPC_DSISR_STORE, 0);

    for (cause, syndrome) in [
        (PpcProgramExceptionCause::IllegalInstruction, 1_u64 << 19),
        (PpcProgramExceptionCause::PrivilegedInstruction, 1_u64 << 18),
        (PpcProgramExceptionCause::Trap, 1_u64 << 17),
    ] {
        let mut cpu = PpcInterpreter::default();
        cpu.restore_pending_exception(Some(PpcException::Program {
            instruction_pc: 0x1000,
            cause,
        }));
        cpu.enter_pending_exception();
        assert_ne!(cpu.state.srr1 & syndrome, 0, "{cause:?}");
        assert_eq!(cpu.state.pc, PPC_PROGRAM_EXCEPTION_VECTOR);
    }
}

#[test]
fn interrupt_priority_reset_then_machine_check_then_trace() {
    let mut cpu = PpcInterpreter::default();
    let mut memory = nop_memory();
    cpu.state.pc = 0x1000;
    cpu.state.msr = PPC_MSR_ME | PPC_MSR_EE;
    cpu.request_trace_exception();
    cpu.request_machine_check();
    cpu.request_system_reset();

    assert_eq!(
        cpu.step(&mut memory),
        Err(PpcError::PendingException(PpcException::SystemReset {
            next_pc: 0x1000
        }))
    );
    cpu.enter_pending_exception();
    cpu.state.pc = 0x1000;
    cpu.state.msr = PPC_MSR_ME | PPC_MSR_EE;
    assert_eq!(
        cpu.step(&mut memory),
        Err(PpcError::PendingException(PpcException::MachineCheck {
            next_pc: 0x1000
        }))
    );
    cpu.enter_pending_exception();
    cpu.state.pc = 0x1000;
    cpu.state.msr = PPC_MSR_ME | PPC_MSR_EE;
    assert_eq!(
        cpu.step(&mut memory),
        Err(PpcError::PendingException(PpcException::Trace {
            next_pc: 0x1000
        }))
    );
}

#[test]
fn maskable_interrupt_is_latent_until_enabled() {
    let mut cpu = PpcInterpreter::default();
    let mut memory = nop_memory();
    cpu.state.pc = 0x1000;
    cpu.request_external_interrupt();
    cpu.step(&mut memory).unwrap();
    assert_eq!(cpu.state.pc, 0x1004);
    cpu.state.msr |= PPC_MSR_EE;
    assert_eq!(
        cpu.step(&mut memory),
        Err(PpcError::PendingException(
            PpcException::ExternalInterrupt { next_pc: 0x1004 }
        ))
    );
}

#[test]
fn machine_check_checkstop_never_executes_guest_instruction() {
    let mut cpu = PpcInterpreter::default();
    let mut memory = nop_memory();
    cpu.state.pc = 0x1000;
    cpu.request_machine_check();
    assert_eq!(cpu.step(&mut memory), Err(PpcError::MachineCheckCheckstop));
    assert_eq!(cpu.state.pc, 0x1000);
    assert_eq!(cpu.pending_exception(), None);
}

#[test]
fn hypervisor_decrementer_saves_hsrr_not_srr() {
    let mut cpu = PpcInterpreter::default();
    cpu.state.msr = PPC_MSR_EE;
    cpu.state.srr0 = 0x9876;
    cpu.restore_pending_exception(Some(PpcException::HypervisorDecrementer {
        next_pc: 0x1004,
    }));
    cpu.enter_pending_exception();
    assert_eq!(cpu.state.pc, PPC_HYPERVISOR_DECREMENTER_VECTOR);
    assert_eq!(cpu.state.hsrr0, 0x1004);
    assert_eq!(cpu.state.srr0, 0x9876);
    assert_eq!(cpu.state.msr, PPC_MSR_SF | PPC_MSR_HV);
}
