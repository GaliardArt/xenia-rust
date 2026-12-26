//! The kernel's side of the XMA decoder: contexts and the accessors of their fields. Most titles
//! link a library that drives the hardware itself and only create and release contexts here.

use super::*;
use crate::xma::{CONTEXT_COUNT, CONTEXT_SIZE, ContextData, Field, field};

/// The context array lives at the end of physical memory, out of the title's way.
const ARRAY_RANGE: (u32, u64) = (0xAFF0_0000, 0xB000_0000);

type XmaCall = fn(&mut XmaDecoder, &mut GuestAddressSpace, &[u32]) -> u64;

fn physical(address: u32) -> u32 {
    if address == 0 {
        0
    } else {
        address & 0x1FFF_FFFF
    }
}

/// Changes a context in guest memory and returns what `change` does.
fn with_context(
    space: &mut GuestAddressSpace,
    address: u32,
    change: impl FnOnce(&mut ContextData) -> u64,
) -> u64 {
    let address = GuestAddress(address);
    let Some(bytes) = space
        .read_bytes(address, CONTEXT_SIZE)
        .ok()
        .and_then(|bytes| <[u8; CONTEXT_SIZE]>::try_from(bytes).ok())
    else {
        return 0;
    };
    let mut data = ContextData::from_bytes(&bytes);
    let result = change(&mut data);
    let _ = space.write_bytes(address, &data.to_bytes());
    result
}

fn word(space: &GuestAddressSpace, address: u32) -> u32 {
    space.read_u32_be(GuestAddress(address)).unwrap_or(0)
}

fn set_loop(space: &mut GuestAddressSpace, context: u32, source: u32) {
    let (start, end) = (word(space, source), word(space, source + 4));
    let [count, subframe_end, subframe_skip, _] = word(space, source + 8).to_be_bytes();
    with_context(space, context, |data| {
        data.set(field::LOOP_START, start);
        data.set(field::LOOP_END, end);
        data.set(field::LOOP_COUNT, count.into());
        data.set(field::LOOP_SUBFRAME_END, subframe_end.into());
        data.set(field::LOOP_SUBFRAME_SKIP, subframe_skip.into());
        0
    });
}

fn set_input(space: &mut GuestAddressSpace, arguments: &[u32], buffer: usize) -> u64 {
    with_context(space, arguments[0], |data| {
        data.set(field::INPUT_POINTER[buffer], physical(arguments[1]));
        data.set(field::INPUT_PACKETS[buffer], arguments[2]);
        0
    })
}

fn initialize(xma: &mut XmaDecoder, space: &mut GuestAddressSpace, arguments: &[u32]) -> u64 {
    let (context, source) = (arguments[0], arguments[1]);
    let values: [u32; 11] = std::array::from_fn(|index| word(space, source + index as u32 * 4));
    let _ = space.write_bytes(GuestAddress(context), &[0; CONTEXT_SIZE]);
    with_context(space, context, |data| {
        for buffer in 0..2 {
            data.set(field::INPUT_POINTER[buffer], physical(values[2 * buffer]));
            data.set(field::INPUT_PACKETS[buffer], values[2 * buffer + 1]);
        }
        data.set(field::READ_OFFSET, values[4]);
        data.set(field::OUTPUT_POINTER, physical(values[5]));
        data.set(field::OUTPUT_BLOCK_COUNT, values[6]);
        data.set(field::SUBFRAME_DECODE_COUNT, values[8]);
        data.set(field::IS_STEREO, u32::from(values[9] >= 1));
        data.set(field::SAMPLE_RATE, values[10]);
        0
    });
    set_loop(space, context, source + 44);
    if let Some(index) = xma.index_of(physical(context)) {
        xma.clear(index, space);
    }
    0
}

/// Maps the context array on its first use and returns its address. Titles read it from the
/// decoder's register before they create a context.
pub(super) fn map_context_array(
    xma: &mut XmaDecoder,
    space: &mut GuestAddressSpace,
) -> Option<u32> {
    if xma.array() == 0 {
        let array = space
            .map_first_fit(
                (CONTEXT_COUNT * CONTEXT_SIZE).next_multiple_of(0x1000),
                0x1000,
                GuestAddress(ARRAY_RANGE.0),
                ARRAY_RANGE.1,
                MemoryPermissions::READ_WRITE,
            )
            .ok()?;
        xma.set_array(physical(array.0));
    }
    Some(0xA000_0000 | xma.array())
}

impl KernelRuntime {
    pub(super) fn register_xma_exports(&self) -> Result<(), KernelError> {
        let processes = self.processes.clone();
        let allocations = self.physical_allocations.clone();
        let create: ContextualKernelCall = Arc::new(move |context, arguments| {
            let output = arguments.first().copied().unwrap_or(0) as u32;
            let address = processes
                .with_address_space_mut(context.process_id, |space| {
                    let mut xma = processes.xma.lock().ok()?;
                    let array = map_context_array(&mut xma, space)?;
                    // Titles ask for the physical address of their contexts.
                    allocations
                        .lock()
                        .ok()?
                        .insert((context.process_id, array), 4);
                    let address = 0xA000_0000 | xma.allocate()?;
                    let blank = [0; CONTEXT_SIZE];
                    space.write_bytes(GuestAddress(address), &blank).ok()?;
                    Some(address)
                })
                .map_err(kernel_error_status)?;
            processes
                .write_memory(
                    context.process_id,
                    GuestAddress(output),
                    address.unwrap_or(0),
                )
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            Ok(if address.is_some() {
                0
            } else {
                u64::from(STATUS_NO_MEMORY as u32)
            })
        });
        self.exports.bind_contextual_export(
            &self.modules,
            "xboxkrnl.exe",
            &KernelImportSymbol::Name("XMACreateContext".to_owned()),
            create,
        )?;

        macro_rules! get {
            ($field:expr) => {
                |_, space, arguments| {
                    const FIELD: Field = $field;
                    with_context(space, arguments[0], |data| u64::from(data.get(FIELD)))
                }
            };
        }
        macro_rules! set {
            ($field:expr, $value:expr) => {
                |_, space, arguments| {
                    const FIELD: Field = $field;
                    let value: fn(&[u32]) -> u32 = $value;
                    with_context(space, arguments[0], |data| {
                        data.set(FIELD, value(arguments));
                        0
                    })
                }
            };
        }
        let calls: [(&str, XmaCall); 20] = [
            ("XMAInitializeContext", initialize),
            ("XMAReleaseContext", |xma, space, arguments| {
                if let Some(index) = xma.index_of(physical(arguments[0])) {
                    xma.release(index);
                    let _ = space.write_bytes(GuestAddress(arguments[0]), &[0; CONTEXT_SIZE]);
                }
                0
            }),
            ("XMAEnableContext", |xma, space, arguments| {
                if let Some(index) = xma.index_of(physical(arguments[0])) {
                    xma.kick(index, space);
                }
                0
            }),
            // Decoding ends within the kick, so there is never anything to wait for.
            ("XMADisableContext", |_, _, _| 0),
            ("XMABlockWhileInUse", |_, _, _| 0),
            ("XMASetLoopData", |_, space, arguments| {
                set_loop(space, arguments[0], arguments[1]);
                0
            }),
            ("XMASetInputBuffer0", |_, space, arguments| {
                set_input(space, arguments, 0)
            }),
            ("XMASetInputBuffer1", |_, space, arguments| {
                set_input(space, arguments, 1)
            }),
            (
                "XMASetInputBuffer0Valid",
                set!(field::INPUT_VALID[0], |_| 1),
            ),
            (
                "XMASetInputBuffer1Valid",
                set!(field::INPUT_VALID[1], |_| 1),
            ),
            ("XMAIsInputBuffer0Valid", get!(field::INPUT_VALID[0])),
            ("XMAIsInputBuffer1Valid", get!(field::INPUT_VALID[1])),
            ("XMASetOutputBufferValid", set!(field::OUTPUT_VALID, |_| 1)),
            ("XMAIsOutputBufferValid", get!(field::OUTPUT_VALID)),
            (
                "XMASetOutputBufferReadOffset",
                set!(field::OUTPUT_READ_OFFSET, |arguments| arguments[1]),
            ),
            (
                "XMAGetOutputBufferReadOffset",
                get!(field::OUTPUT_READ_OFFSET),
            ),
            (
                "XMAGetOutputBufferWriteOffset",
                get!(field::OUTPUT_WRITE_OFFSET),
            ),
            (
                "XMASetInputBufferReadOffset",
                set!(field::READ_OFFSET, |arguments| arguments[1]),
            ),
            ("XMAGetInputBufferReadOffset", get!(field::READ_OFFSET)),
            ("XMAGetPacketMetadata", get!(field::PACKET_METADATA)),
        ];
        for (name, operation) in calls {
            let processes = self.processes.clone();
            let call: ContextualKernelCall = Arc::new(move |context, arguments| {
                let words: [u32; 3] =
                    std::array::from_fn(|index| arguments.get(index).copied().unwrap_or(0) as u32);
                processes
                    .with_address_space_mut(context.process_id, |space| {
                        // The process table is always locked before the decoder.
                        let mut xma = processes.xma.lock().expect("XMA decoder poisoned");
                        operation(&mut xma, space, &words)
                    })
                    .map_err(kernel_error_status)
            });
            self.exports.bind_contextual_export(
                &self.modules,
                "xboxkrnl.exe",
                &KernelImportSymbol::Name(name.to_owned()),
                call,
            )?;
        }
        Ok(())
    }
}
