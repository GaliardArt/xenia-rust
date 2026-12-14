//! Reproducible Rust-side observations for the Canary source-differential CI.
//! Deliberately prints stable semantic values, never wall-clock timestamps.
use std::time::Duration;
use xenia_core::{
    GUEST_APC_SIZE, GUEST_DPC_SIZE, GUEST_KMUTANT_SIZE, GUEST_KPCR_SIZE, GUEST_KPRCB_SIZE,
    GUEST_KSEMAPHORE_SIZE, GUEST_KTHREAD_SIZE, GUEST_KTIMER_SIZE, GUEST_KWAIT_BLOCK_SIZE,
    GuestScheduler, GuestThread, KernelDpc, KernelImportSymbol, KernelRuntime, ObjectTable,
    PpcState, WaitResult,
};

fn observation(name: &str, value: impl std::fmt::Display) {
    println!("{name}={value}");
}

fn main() {
    for (key, value) in [
        ("abi.apc.size", GUEST_APC_SIZE),
        ("abi.dpc.size", GUEST_DPC_SIZE),
        ("abi.mutant.size", GUEST_KMUTANT_SIZE),
        ("abi.kpcr.size", GUEST_KPCR_SIZE),
        ("abi.kprcb.size", GUEST_KPRCB_SIZE),
        ("abi.semaphore.size", GUEST_KSEMAPHORE_SIZE),
        ("abi.thread.size", GUEST_KTHREAD_SIZE),
        ("abi.timer.size", GUEST_KTIMER_SIZE),
        ("abi.waitblock.size", GUEST_KWAIT_BLOCK_SIZE),
    ] {
        observation(key, value);
    }

    let scheduler = GuestScheduler::new();
    let mut variable = GuestThread::new(101, 0x40000, 0x1000, 0x1000, 0, 8, 1).unwrap();
    variable.make_ready().unwrap();
    scheduler.register_thread(variable).unwrap();
    scheduler.set_dynamic_priority(101, 31).unwrap();
    observation(
        "priority.variable.peak",
        scheduler.thread(101).unwrap().priority,
    );
    scheduler.decay_priority(101).unwrap();
    observation(
        "priority.variable.first_decay",
        scheduler.thread(101).unwrap().priority,
    );
    let realtime = GuestThread::new(102, 0x50000, 0x1000, 0x1000, 0, 20, 1).unwrap();
    scheduler.register_thread(realtime).unwrap();
    scheduler.set_dynamic_priority(102, 30).unwrap();
    scheduler.decay_priority(102).unwrap();
    observation(
        "priority.realtime.after_decay",
        scheduler.thread(102).unwrap().priority,
    );
    let negative = GuestThread::new(103, 0x60000, 0x1000, 0x1000, 0, -5, 1).unwrap();
    observation("priority.negative_base", negative.base_priority);

    let objects = ObjectTable::new();
    let event = objects.create_event(false, true, None).unwrap();
    observation(
        "dispatcher.auto_event.first",
        matches!(
            objects.wait_one(event, 999, Some(Duration::ZERO)).unwrap(),
            WaitResult::Signaled(0)
        ) as u8,
    );
    observation(
        "dispatcher.auto_event.second",
        matches!(
            objects.wait_one(event, 999, Some(Duration::ZERO)).unwrap(),
            WaitResult::Timeout
        ) as u8,
    );

    let timer = objects.create_timer(false, None).unwrap();
    objects
        .arm_timer(timer, Duration::from_secs(30), None)
        .unwrap();
    observation("timer.armed", objects.timer_armed(timer).unwrap() as u8);
    observation("timer.cancel", objects.cancel_timer(timer).unwrap() as u8);
    observation(
        "timer.disarmed",
        (!objects.timer_armed(timer).unwrap()) as u8,
    );

    let kernel = KernelRuntime::with_tick_frequency(1_000_000_000).unwrap();
    let process = kernel
        .create_process(0xCAFE, 0x8200_0000, 0x8200_1000)
        .unwrap();
    let thread_id = 0xA11;
    kernel
        .create_thread(
            process,
            GuestThread::new(thread_id, 0x70000, 0x1000, 0x1000, 0, 8, 1).unwrap(),
        )
        .unwrap();
    let lookup = |name: &str| {
        kernel
            .modules
            .resolve("xboxkrnl.exe", &KernelImportSymbol::Name(name.to_owned()))
            .unwrap()
            .syscall_id
    };
    let mut ppc = PpcState::default();
    kernel.dispatch_ppc_syscall_for_thread(
        &mut ppc,
        thread_id,
        lookup("KeQueryPerformanceFrequency"),
    );
    observation("syscalls.performance_frequency", ppc.gpr[3]);
    ppc.gpr[3] = 2;
    kernel.dispatch_ppc_syscall_for_thread(&mut ppc, thread_id, lookup("KfRaiseIrql"));
    observation("syscalls.raise.previous", ppc.gpr[3]);
    observation("syscalls.raise.current", kernel.current_irql(thread_id));
    ppc.gpr[3] = 1;
    kernel.dispatch_ppc_syscall_for_thread(&mut ppc, thread_id, lookup("KfRaiseIrql"));
    observation("syscalls.inverted_raise.previous", ppc.gpr[3]);
    observation(
        "syscalls.inverted_raise.current",
        kernel.current_irql(thread_id),
    );
    ppc.gpr[3] = 0;
    kernel.dispatch_ppc_syscall_for_thread(&mut ppc, thread_id, lookup("KfLowerIrql"));
    observation("syscalls.lower.current", kernel.current_irql(thread_id));

    let dpc = |address, importance| KernelDpc {
        dpc_address: address,
        target_cpu: 1,
        importance,
        routine: 0x1000,
        context: 0,
        argument1: 0,
        argument2: 0,
    };
    scheduler.insert_dpc(dpc(0x100, 0)).unwrap();
    scheduler.insert_dpc(dpc(0x200, 2)).unwrap();
    scheduler.insert_dpc(dpc(0x300, 2)).unwrap();
    observation(
        "dpc.first",
        scheduler.dequeue_dpc(1).unwrap().unwrap().dpc_address,
    );
    observation(
        "dpc.second",
        scheduler.dequeue_dpc(1).unwrap().unwrap().dpc_address,
    );
    observation(
        "dpc.third",
        scheduler.dequeue_dpc(1).unwrap().unwrap().dpc_address,
    );
}
