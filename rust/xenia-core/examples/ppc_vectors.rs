//! Runs the instruction vectors produced by `scripts/ppc-instruction-tests.py` and reports, per
//! instruction, how many disagree with the expected state.
//!
//! Usage: `cargo run --release -p xenia-core --example ppc_vectors -- VECTORS [FILTER]`
//! With a filter, every mismatch of the matching instructions is printed. `XENIA_VECTORS_JIT=1`
//! runs the vectors through the recompiler instead of the interpreter.
#![allow(unsafe_code)]

use std::collections::BTreeMap;

use xenia_core::GuestAddress;
use xenia_core::address_space::{GuestAddressSpace, MemoryPermissions};
use xenia_core::cpu::{PPC_MSR_EE, PPC_MSR_FP, PPC_MSR_VP, PpcError, PpcInterpreter};
use xenia_core::jit::{Jit, JitRun};

const CODE: u32 = 0x8000_0000;
const CODE_SIZE: usize = 0x100_0000;
const DATA: u32 = 0x1000_0000;
const DATA_USED: usize = 0x3000;
const RETURN: u32 = 0xBCBC_BCBC;

struct Machine {
    memory: GuestAddressSpace,
    jit: Option<Jit>,
    /// Where the next test's code goes: every test gets fresh addresses.
    code: u32,
}

struct StepContext<'a> {
    cpu: &'a mut PpcInterpreter,
    memory: &'a mut GuestAddressSpace,
    error: Option<PpcError>,
}

unsafe extern "C" fn step(run: *mut JitRun, pc: u32, _budget: i64) -> u32 {
    // SAFETY: `context` is the `StepContext` of the running test.
    let context = unsafe { &mut *(*run).context.cast::<StepContext<'_>>() };
    context.cpu.state.pc = pc;
    context.error = context.cpu.step(context.memory).err();
    u32::from(context.error.is_some() || context.cpu.state.pc != pc.wrapping_add(4))
}

fn execute(machine: &mut Machine, cpu: &mut PpcInterpreter) -> Result<(), PpcError> {
    for _ in 0..100_000 {
        if cpu.state.pc == RETURN {
            break;
        }
        if let Some(jit) = &mut machine.jit {
            let state = &raw mut cpu.state;
            let mut context = StepContext {
                cpu,
                memory: &mut machine.memory,
                error: None,
            };
            let mut run = JitRun {
                step,
                context: (&raw mut context).cast(),
            };
            // SAFETY: everything outlives the call; the step function matches the context.
            unsafe { jit.run(state, &mut run, 1000, 1) }.expect("region compiles");
            if let Some(error) = context.error {
                return Err(error);
            }
        } else {
            cpu.step(&mut machine.memory)?;
        }
    }
    Ok(())
}

fn bytes(hex: &str) -> Vec<u8> {
    (0..hex.len() / 2)
        .map(|index| u8::from_str_radix(&hex[index * 2..index * 2 + 2], 16).expect("hex"))
        .collect()
}

fn word(hex: &str) -> u64 {
    u64::from_str_radix(hex, 16).expect("hex")
}

fn read_register(cpu: &PpcInterpreter, name: &str) -> String {
    if name == "cr" {
        let cr = cpu
            .state
            .cr
            .iter()
            .fold(0_u32, |value, field| value << 4 | u32::from(*field));
        return format!("{cr:016X}");
    }
    let index: usize = name[1..].parse().expect("register");
    match &name[..1] {
        "r" => format!("{:016X}", cpu.state.gpr[index]),
        "f" => format!("{:016X}", cpu.state.fpr[index].to_bits()),
        _ => cpu.state.vr[index]
            .iter()
            .map(|byte| format!("{byte:02X}"))
            .collect(),
    }
}

fn run(machine: &mut Machine, name: &str, code: &str, state: &[&str]) -> Result<(), String> {
    let start = machine.code;
    let code = bytes(code);
    machine.code += code.len() as u32;
    let write = |machine: &mut Machine, address: u32, data: &[u8]| {
        machine
            .memory
            .write_bytes(GuestAddress(address), data)
            .expect("mapped test memory");
    };
    write(machine, start, &code);
    write(machine, DATA, &[0; DATA_USED]);
    write(machine, 0x1000, &[0; 0x1000]);
    let mut cpu = PpcInterpreter::default();
    cpu.state.msr = PPC_MSR_FP | PPC_MSR_VP | PPC_MSR_EE;
    cpu.state.pc = start;
    cpu.state.lr = u64::from(RETURN);
    // Titles start with the vector unit in non-Java mode (denormals are zero).
    cpu.state.vscr = 1 << 16;
    for line in state {
        let mut fields = line.split(' ');
        let (kind, target, value) = (
            fields.next().unwrap_or(""),
            fields.next().unwrap_or(""),
            fields.next().unwrap_or(""),
        );
        match kind {
            "I" if target == "cr" => {
                let cr = word(value) as u32;
                cpu.state.cr = std::array::from_fn(|field| (cr >> (28 - field * 4)) as u8 & 0xF);
            }
            "I" => {
                let index: usize = target[1..].parse().expect("register");
                match &target[..1] {
                    "r" => cpu.state.gpr[index] = word(value),
                    "f" => cpu.state.fpr[index] = f64::from_bits(word(value)),
                    _ => cpu.state.vr[index].copy_from_slice(&bytes(value)),
                }
            }
            "M" => {
                write(machine, word(target) as u32, &bytes(value));
            }
            _ => {}
        }
    }
    execute(machine, &mut cpu).map_err(|error| format!("{name}: {error:?}"))?;
    for line in state {
        let mut fields = line.split(' ');
        let (kind, target, value) = (
            fields.next().unwrap_or(""),
            fields.next().unwrap_or(""),
            fields.next().unwrap_or(""),
        );
        let actual = match kind {
            "O" => read_register(&cpu, target),
            "N" => machine
                .memory
                .read_bytes(GuestAddress(word(target) as u32), value.len() / 2)
                .expect("mapped test memory")
                .iter()
                .map(|byte| format!("{byte:02X}"))
                .collect(),
            _ => continue,
        };
        // Hand-written tests compare scalars as numbers, so either zero will do.
        if target.starts_with('f') && word(value) == 0 && word(&actual) == 1 << 63 {
            continue;
        }
        if !actual.eq_ignore_ascii_case(value) {
            let inputs: Vec<_> = state.iter().filter(|line| line.starts_with('I')).collect();
            return Err(format!(
                "{name}: {target} expected {value} actual {actual}; {inputs:?}"
            ));
        }
    }
    Ok(())
}

fn main() {
    let mut arguments = std::env::args().skip(1);
    let path = arguments.next().expect("vector file");
    let filter = arguments.next();
    let text = std::fs::read_to_string(path).expect("vector file");
    let lines: Vec<&str> = text.lines().collect();
    let mut memory = GuestAddressSpace::new();
    for (base, size) in [(CODE, CODE_SIZE), (DATA, 0x10_0000), (0x1000, 0x1000)] {
        memory
            .map(
                GuestAddress(base),
                size,
                MemoryPermissions::READ_WRITE_EXECUTE,
            )
            .expect("test memory");
    }
    let jit = std::env::var_os("XENIA_VECTORS_JIT")
        .map(|_| Jit::new(memory.flat_memory().arena().clone()).expect("supported host"));
    let mut machine = Machine {
        memory,
        jit,
        code: CODE,
    };
    let mut totals: BTreeMap<String, (u32, u32, String)> = BTreeMap::new();
    let mut index = 0;
    while index < lines.len() {
        let mut header = lines[index].split(' ').skip(1);
        let name = header.next().unwrap_or("");
        let code = header.next().unwrap_or("");
        let end = lines[index + 1..]
            .iter()
            .position(|line| line.starts_with('T'))
            .map_or(lines.len(), |offset| index + 1 + offset);
        let group = name.split('_').next().unwrap_or("").to_owned();
        if filter.as_ref().is_none_or(|filter| *filter == group) {
            let entry = totals.entry(group).or_default();
            entry.0 += 1;
            if let Err(message) = run(&mut machine, name, code, &lines[index + 1..end]) {
                entry.1 += 1;
                if filter.is_some() {
                    println!("{message}");
                } else if entry.2.is_empty() {
                    entry.2 = message;
                }
            }
        }
        index = end;
    }
    let (count, failed) = totals
        .values()
        .fold((0, 0), |sum, entry| (sum.0 + entry.0, sum.1 + entry.1));
    for (group, (count, failed, example)) in totals.iter().filter(|(_, entry)| entry.1 != 0) {
        println!("{group}: {failed}/{count} {example}");
    }
    println!("total: {failed} of {count} vectors disagree");
}
