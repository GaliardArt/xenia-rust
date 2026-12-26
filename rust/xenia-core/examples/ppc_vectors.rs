//! Runs the instruction vectors produced by `scripts/ppc-instruction-tests.py` and reports, per
//! instruction, how many disagree with the expected state.
//!
//! Usage: `cargo run --release -p xenia-core --example ppc_vectors -- VECTORS [FILTER]`
//! With a filter, every mismatch of the matching instructions is printed.

use std::collections::{BTreeMap, HashMap};

use xenia_core::GuestAddress;
use xenia_core::cpu::{PPC_MSR_EE, PPC_MSR_FP, PPC_MSR_VP, PpcError, PpcInterpreter};
use xenia_core::memory::GuestMemoryAccess;

const CODE: u32 = 0x8000_0000;
const RETURN: u32 = 0xBCBC_BCBC;

/// Sparse, zero-filled memory: any address is valid.
#[derive(Default)]
struct Memory(HashMap<u32, u8>);

#[derive(Debug)]
struct Fault;

impl From<Fault> for PpcError {
    fn from(_: Fault) -> Self {
        unreachable!("sparse memory never faults")
    }
}

impl GuestMemoryAccess for Memory {
    type Error = Fault;

    fn read_u8(&self, address: GuestAddress) -> Result<u8, Fault> {
        Ok(self.0.get(&address.0).copied().unwrap_or(0))
    }

    fn write_u8(&mut self, address: GuestAddress, value: u8) -> Result<(), Fault> {
        self.0.insert(address.0, value);
        Ok(())
    }

    fn read_u32_be(&self, address: GuestAddress) -> Result<u32, Fault> {
        let mut data = [0; 4];
        self.read_bytes(address, &mut data)?;
        Ok(u32::from_be_bytes(data))
    }

    fn write_u32_be(&mut self, address: GuestAddress, value: u32) -> Result<(), Fault> {
        self.write_bytes(address, &value.to_be_bytes())
    }

    fn read_u64_be(&self, address: GuestAddress) -> Result<u64, Fault> {
        let mut data = [0; 8];
        self.read_bytes(address, &mut data)?;
        Ok(u64::from_be_bytes(data))
    }

    fn write_u64_be(&mut self, address: GuestAddress, value: u64) -> Result<(), Fault> {
        self.write_bytes(address, &value.to_be_bytes())
    }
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

fn run(name: &str, code: &str, state: &[&str]) -> Result<(), String> {
    let mut memory = Memory::default();
    for (offset, byte) in bytes(code).into_iter().enumerate() {
        memory.0.insert(CODE + offset as u32, byte);
    }
    let mut cpu = PpcInterpreter::default();
    cpu.state.msr = PPC_MSR_FP | PPC_MSR_VP | PPC_MSR_EE;
    cpu.state.pc = CODE;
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
                for (offset, byte) in bytes(value).into_iter().enumerate() {
                    memory.0.insert(word(target) as u32 + offset as u32, byte);
                }
            }
            _ => {}
        }
    }
    for _ in 0..100_000 {
        if cpu.state.pc == RETURN & !3 {
            break;
        }
        let pc = cpu.state.pc;
        if let Err(error) = cpu.step(&mut memory) {
            return Err(format!("{name}: pc={pc:08X} {error:?}"));
        }
    }
    for line in state {
        let mut fields = line.split(' ');
        let (kind, target, value) = (
            fields.next().unwrap_or(""),
            fields.next().unwrap_or(""),
            fields.next().unwrap_or(""),
        );
        let actual = match kind {
            "O" => read_register(&cpu, target),
            "N" => (0..value.len() as u32 / 2)
                .map(|offset| {
                    let address = GuestAddress(word(target) as u32 + offset);
                    format!("{:02X}", memory.read_u8(address).unwrap_or(0))
                })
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
            if let Err(message) = run(name, code, &lines[index + 1..end]) {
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
