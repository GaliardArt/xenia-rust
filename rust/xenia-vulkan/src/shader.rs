//! First stage of the Xenos shader frontend: lossless control-flow decoding.
//!
//! Xenos stores two 48-bit CF instructions in each three-dword group.
//! This decoder is based on the packing and opcode fields in Canary's
//! `src/xenia/gpu/ucode.h`. It does not translate ALU/fetch instructions,
//! and successful decoding must NOT be treated as executable SPIR-V.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShaderStage {
    Vertex,
    Pixel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CfOpcode {
    Nop,
    Exec,
    ExecEnd,
    CondExec,
    CondExecEnd,
    CondExecPred,
    CondExecPredEnd,
    LoopStart,
    LoopEnd,
    CondCall,
    Return,
    CondJump,
    Alloc,
    CondExecPredClean,
    CondExecPredCleanEnd,
    MarkVsFetchDone,
}

impl CfOpcode {
    fn from_nibble(nibble: u8) -> Self {
        match nibble {
            0 => Self::Nop,
            1 => Self::Exec,
            2 => Self::ExecEnd,
            3 => Self::CondExec,
            4 => Self::CondExecEnd,
            5 => Self::CondExecPred,
            6 => Self::CondExecPredEnd,
            7 => Self::LoopStart,
            8 => Self::LoopEnd,
            9 => Self::CondCall,
            10 => Self::Return,
            11 => Self::CondJump,
            12 => Self::Alloc,
            13 => Self::CondExecPredClean,
            14 => Self::CondExecPredCleanEnd,
            _ => Self::MarkVsFetchDone,
        }
    }

    pub fn is_execution(self) -> bool {
        matches!(
            self,
            Self::Exec
                | Self::ExecEnd
                | Self::CondExec
                | Self::CondExecEnd
                | Self::CondExecPred
                | Self::CondExecPredEnd
                | Self::CondExecPredClean
                | Self::CondExecPredCleanEnd
        )
    }

    pub fn unconditionally_ends_shader(self) -> bool {
        self == Self::ExecEnd
    }

    pub fn conditionally_ends_shader(self) -> bool {
        matches!(
            self,
            Self::CondExecEnd | Self::CondExecPredEnd | Self::CondExecPredCleanEnd
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CfInstruction {
    /// Index in the packed 48-bit control-flow stream.
    pub index: usize,
    pub raw: u64,
    pub opcode: CfOpcode,
}

impl CfInstruction {
    /// Instruction address in units of three dwords, for an EXEC clause.
    pub fn clause_address(self) -> Option<usize> {
        self.opcode
            .is_execution()
            .then_some((self.raw & 0xFFF) as usize)
    }

    /// Number of fetch/ALU instructions in the EXEC clause.
    pub fn clause_count(self) -> Option<usize> {
        self.opcode
            .is_execution()
            .then_some(((self.raw >> 12) & 0x7) as usize)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShaderControlFlow {
    pub stage: ShaderStage,
    pub instructions: Vec<CfInstruction>,
    pub has_unconditional_end: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShaderDecodeError {
    Empty,
    UnalignedDwordCount {
        count: usize,
    },
    MissingUnconditionalEnd,
    ClauseOutOfBounds {
        cf_index: usize,
        address: usize,
        count: usize,
        available: usize,
    },
}

/// Decode up to (and including) the unconditional EXEC_END that no jump leads past: the other
/// side of a branch may have an end of its own.
///
/// Conditional end opcodes do not terminate the decoder, because execution
/// may continue on the path where their condition evaluates to false.
/// A valid stream may contain further ALU/fetch words beyond the CF stream.
pub fn decode_control_flow(
    stage: ShaderStage,
    microcode: &[u32],
) -> Result<ShaderControlFlow, ShaderDecodeError> {
    if microcode.is_empty() {
        return Err(ShaderDecodeError::Empty);
    }
    if microcode.len() % 3 != 0 {
        return Err(ShaderDecodeError::UnalignedDwordCount {
            count: microcode.len(),
        });
    }
    let available = microcode.len() / 3;
    let mut instructions = Vec::new();
    // Where the first end leaves the shader, should what follows not decode.
    let mut ended = None;
    let mut furthest = 0;
    'stream: for group in microcode.chunks_exact(3) {
        let words = [
            u64::from(group[0]) | (u64::from(group[1] & 0xFFFF) << 32),
            u64::from(group[1] >> 16) | (u64::from(group[2]) << 16),
        ];
        for raw in words {
            let opcode = CfOpcode::from_nibble(((raw >> 44) & 0xF) as u8);
            let index = instructions.len();
            let instruction = CfInstruction { index, raw, opcode };
            if let (Some(address), Some(count)) =
                (instruction.clause_address(), instruction.clause_count())
            {
                if address > available || count > available - address {
                    if ended.is_some() {
                        break 'stream;
                    }
                    return Err(ShaderDecodeError::ClauseOutOfBounds {
                        cf_index: index,
                        address,
                        count,
                        available,
                    });
                }
            }
            instructions.push(instruction);
            if matches!(opcode, CfOpcode::CondJump | CfOpcode::CondCall) {
                furthest = furthest.max((raw & 0x1FFF) as usize);
            }
            if opcode.unconditionally_ends_shader() {
                if index >= furthest {
                    ended = Some(index + 1);
                    break 'stream;
                }
                ended.get_or_insert(index + 1);
            }
        }
    }
    let Some(length) = ended else {
        return Err(ShaderDecodeError::MissingUnconditionalEnd);
    };
    instructions.truncate(length);
    Ok(ShaderControlFlow {
        stage,
        instructions,
        has_unconditional_end: true,
    })
}

/// An operand decoded from a 96-bit Xenos ALU instruction.
///
/// Temporary references use the low six register bits and retain the
/// relative and absolute-value modifiers separately. Constant references
/// preserve all eight bits and their relative addressing mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AluOperand {
    pub register: u8,
    pub is_temporary: bool,
    pub temporary_relative: bool,
    pub temporary_absolute: bool,
    pub constant_relative: bool,
    pub swizzle: u8,
    pub negate: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AluOperands {
    pub vector_opcode: u8,
    pub scalar_opcode: u8,
    pub vector_destination: u8,
    pub scalar_destination: u8,
    pub vector_destination_relative: bool,
    pub abs_constants: bool,
    pub scalar_destination_relative: bool,
    pub const_address_register_relative: bool,
    pub vector_mask: u8,
    pub scalar_mask: u8,
    /// The scalar CONST_* family treats src3 as a constant regardless of src3_sel.
    pub scalar_special_const_register: u8,
    pub scalar_special_temp_register: u8,
    pub scalar_special_const_relative: bool,
    pub export: bool,
    pub predicated: bool,
    pub predicate_condition: bool,
    pub vector_clamp: bool,
    pub scalar_clamp: bool,
    pub sources: [AluOperand; 3],
}

/// Decode the structural ALU fields defined by Canary's AluInstruction.
/// Decoding an opcode is not equivalent to implementing its semantics.
pub fn decode_alu_operands(words: [u32; 3]) -> AluOperands {
    let [w0, w1, w2] = words;
    let source_registers = [
        ((w2 >> 16) & 0xFF) as u8,
        ((w2 >> 8) & 0xFF) as u8,
        (w2 & 0xFF) as u8,
    ];
    let temporary = [
        ((w2 >> 31) & 1) != 0,
        ((w2 >> 30) & 1) != 0,
        ((w2 >> 29) & 1) != 0,
    ];
    let swizzles = [
        ((w1 >> 16) & 0xFF) as u8,
        ((w1 >> 8) & 0xFF) as u8,
        (w1 & 0xFF) as u8,
    ];
    let negates = [
        ((w1 >> 26) & 1) != 0,
        ((w1 >> 25) & 1) != 0,
        ((w1 >> 24) & 1) != 0,
    ];
    let const_relative_0 = ((w1 >> 31) & 1) != 0;
    let const_relative_1 = ((w1 >> 30) & 1) != 0;
    let mut previous_constants = 0;
    let sources = std::array::from_fn(|i| {
        let reg = source_registers[i];
        let is_temporary = temporary[i];
        let constant_relative = if previous_constants == 0 {
            const_relative_0
        } else {
            const_relative_1
        };
        if !is_temporary {
            previous_constants += 1;
        }
        AluOperand {
            register: if is_temporary { reg & 0x3F } else { reg },
            is_temporary,
            temporary_relative: is_temporary && (reg & 0x40) != 0,
            temporary_absolute: is_temporary && (reg & 0x80) != 0,
            constant_relative: !is_temporary && constant_relative,
            swizzle: swizzles[i],
            negate: negates[i],
        }
    });
    AluOperands {
        vector_opcode: ((w2 >> 24) & 0x1F) as u8,
        scalar_opcode: ((w0 >> 26) & 0x3F) as u8,
        vector_destination: (w0 & 0x3F) as u8,
        scalar_destination: ((w0 >> 8) & 0x3F) as u8,
        vector_destination_relative: ((w0 >> 6) & 1) != 0,
        abs_constants: ((w0 >> 7) & 1) != 0,
        scalar_destination_relative: ((w0 >> 14) & 1) != 0,
        const_address_register_relative: ((w1 >> 29) & 1) != 0,
        vector_mask: ((w0 >> 16) & 0xF) as u8,
        scalar_mask: ((w0 >> 20) & 0xF) as u8,
        scalar_special_const_register: source_registers[2],
        scalar_special_temp_register: (((w0 >> 26) & 1) as u8)
            | (u8::from(temporary[2]) << 1)
            | (swizzles[2] & 0x3C),
        scalar_special_const_relative: if temporary[0] && temporary[1] {
            const_relative_0
        } else {
            const_relative_1
        },
        export: ((w0 >> 15) & 1) != 0,
        predicated: ((w1 >> 28) & 1) != 0,
        predicate_condition: ((w1 >> 27) & 1) != 0,
        vector_clamp: ((w0 >> 24) & 1) != 0,
        scalar_clamp: ((w0 >> 25) & 1) != 0,
        sources,
    }
}

/// Pure reference evaluation of a restricted set of Xenos vector ALU ops.
///
/// This does not execute a guest shader: the caller supplies resolved operands.
/// Register addressing, predication, export and scalar co-issue are deliberately
/// outside this reference evaluator. Unsupported operations fail explicitly.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VectorAluError {
    UnsupportedOpcode(u8),
    ScalarCoissue,
    ExportUnsupported,
    PredicationUnsupported,
}

/// Shader Model 3 / R5xx legacy multiply: a zero or subnormal operand
/// yields positive zero even when the other operand is infinite or NaN.
pub(crate) fn legacy_shader_mul(a: f32, b: f32) -> f32 {
    if a == 0.0 || b == 0.0 || a.is_subnormal() || b.is_subnormal() {
        0.0
    } else {
        a * b
    }
}

pub fn evaluate_vector_alu(
    alu: &AluOperands,
    source_values: [[f32; 4]; 3],
    old_destination: [f32; 4],
) -> Result<[f32; 4], VectorAluError> {
    if alu.export {
        return Err(VectorAluError::ExportUnsupported);
    }
    if alu.predicated {
        return Err(VectorAluError::PredicationUnsupported);
    }
    if alu.scalar_mask != 0 {
        return Err(VectorAluError::ScalarCoissue);
    }
    if !matches!(alu.vector_opcode, 0..=19 | 28) {
        return Err(VectorAluError::UnsupportedOpcode(alu.vector_opcode));
    }
    let mut sources = [[0.0_f32; 4]; 3];
    for i in 0..3 {
        let src = alu.sources[i];
        for (component, destination) in sources[i].iter_mut().enumerate() {
            // Xenos ALU swizzles are relative to the destination component.
            let offset = (usize::from(src.swizzle) >> (2 * component)) & 3;
            let source_index = (offset + component) & 3;
            let mut value = source_values[i][source_index];
            if (src.is_temporary && src.temporary_absolute)
                || (!src.is_temporary && alu.abs_constants)
            {
                value = value.abs();
            }
            if src.negate {
                value = -value;
            }
            *destination = value;
        }
    }
    let dot = match alu.vector_opcode {
        15 => Some(
            (0..4)
                .map(|i| legacy_shader_mul(sources[0][i], sources[1][i]))
                .sum::<f32>(),
        ),
        16 => Some((0..3).map(|i| sources[0][i] * sources[1][i]).sum::<f32>()),
        17 => Some(sources[0][0] * sources[1][0] + sources[0][1] * sources[1][1] + sources[2][0]),
        _ => None,
    };
    // Canary cube expects src0 in Z_ZXY form after its component-relative
    // swizzle. Reconstruct XYZ from src0.z, src0.w, src0.x.
    let cube = if alu.vector_opcode == 18 {
        let x = sources[0][2];
        let y = sources[0][3];
        let z = sources[0][0];
        let value = if z.abs() >= x.abs() && z.abs() >= y.abs() {
            [
                -y,
                if z < 0.0 { -x } else { x },
                2.0 * z,
                if z < 0.0 { 5.0 } else { 4.0 },
            ]
        } else if y.abs() >= x.abs() {
            [
                if y < 0.0 { -z } else { z },
                x,
                2.0 * y,
                if y < 0.0 { 3.0 } else { 2.0 },
            ]
        } else {
            [
                -y,
                if x < 0.0 { z } else { -z },
                2.0 * x,
                if x < 0.0 { 1.0 } else { 0.0 },
            ]
        };
        Some(value)
    } else {
        None
    };
    let max4 = if alu.vector_opcode == 19 {
        Some(
            sources[0]
                .iter()
                .copied()
                .reduce(|a, b| if a >= b { a } else { b })
                .expect("four scalar components"),
        )
    } else {
        None
    };
    let mut result = old_destination;
    for component in 0..4 {
        if (alu.vector_mask & (1 << component)) == 0 {
            continue;
        }
        let a = sources[0][component];
        let b = sources[1][component];
        let value = match alu.vector_opcode {
            0 => a + b,                   // ADDv
            1 => legacy_shader_mul(a, b), // MULv
            2 => {
                if a >= b {
                    a
                } else {
                    b
                }
            }
            3 => {
                if a < b {
                    a
                } else {
                    b
                }
            }
            4 => f32::from(a == b), // SETEv
            5 => f32::from(a > b),  // SETGTv
            6 => f32::from(a >= b), // SETGTEv
            7 => f32::from(a != b), // SETNEv
            8 => a - a.floor(),     // FRACv
            9 => a.trunc(),         // TRUNCv
            10 => a.floor(),        // FLOORv
            11 => legacy_shader_mul(a, b) + sources[2][component],
            12 => {
                if a == 0.0 {
                    b
                } else {
                    sources[2][component]
                }
            }
            13 => {
                if a >= 0.0 {
                    b
                } else {
                    sources[2][component]
                }
            }
            14 => {
                if a > 0.0 {
                    b
                } else {
                    sources[2][component]
                }
            }
            15..=17 => dot.expect("dot product computed"),
            18 => cube.expect("cube value computed")[component],
            19 => max4.expect("maximum computed"),
            28 => match component {
                0 => 1.0,
                1 => legacy_shader_mul(a, b),
                2 => a,
                _ => b,
            },
            _ => unreachable!("the opcode subset was checked above"),
        };
        result[component] = if alu.vector_clamp {
            value.clamp(0.0, 1.0)
        } else {
            value
        };
    }
    Ok(result)
}

/// Minimal register state for evaluating the already-supported vector ALU
/// operations. This is an isolated diagnostic, not a guest shader executor.
#[derive(Clone, Debug, PartialEq)]
pub struct ShaderRegisterFile {
    pub temporary: [[f32; 4]; 64],
    pub constant: [[f32; 4]; 256],
}

impl Default for ShaderRegisterFile {
    fn default() -> Self {
        Self {
            temporary: [[0.0; 4]; 64],
            constant: [[0.0; 4]; 256],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegisterAluError {
    Vector(VectorAluError),
    RelativeAddressingUnsupported,
}

/// Resolve ALU sources against a register snapshot, then atomically commit
/// a masked vector result. No register is changed on any error. Predication,
/// relative addressing, export and scalar co-issue remain explicit blockers.
pub fn evaluate_vector_alu_in_registers(
    registers: &mut ShaderRegisterFile,
    alu: &AluOperands,
) -> Result<(), RegisterAluError> {
    if alu.vector_destination_relative
        || alu.sources.iter().any(|source| {
            (source.is_temporary && source.temporary_relative)
                || (!source.is_temporary && source.constant_relative)
        })
    {
        return Err(RegisterAluError::RelativeAddressingUnsupported);
    }
    // Reject unsupported control before looking up operands or committing.
    if alu.export {
        return Err(RegisterAluError::Vector(VectorAluError::ExportUnsupported));
    }
    if alu.predicated {
        return Err(RegisterAluError::Vector(
            VectorAluError::PredicationUnsupported,
        ));
    }
    if alu.scalar_mask != 0 {
        return Err(RegisterAluError::Vector(VectorAluError::ScalarCoissue));
    }
    if !matches!(alu.vector_opcode, 0..=19 | 28) {
        return Err(RegisterAluError::Vector(VectorAluError::UnsupportedOpcode(
            alu.vector_opcode,
        )));
    }
    let values = std::array::from_fn(|index| {
        let source = alu.sources[index];
        if source.is_temporary {
            registers.temporary[usize::from(source.register)]
        } else {
            registers.constant[usize::from(source.register)]
        }
    });
    let destination = usize::from(alu.vector_destination);
    let result = evaluate_vector_alu(alu, values, registers.temporary[destination])
        .map_err(RegisterAluError::Vector)?;
    registers.temporary[destination] = result;
    Ok(())
}

/// Xenos vertex-fetch header without resource access or format conversion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VertexFetchHeader {
    pub source_register: u8,
    pub destination_register: u8,
    pub source_relative: bool,
    pub destination_relative: bool,
    pub fetch_constant_index: u8,
    pub destination_swizzle: u16,
    pub source_component: u8,
    pub stride_dwords: u8,
    pub offset_dwords: i32,
    pub mini_fetch: bool,
    pub predicated: bool,
    pub predicate_condition: bool,
}

/// Sign-extend a 23-bit packed fetch offset (Canary VertexFetchInstruction).
pub fn decode_vertex_fetch_header(words: [u32; 3]) -> VertexFetchHeader {
    let [w0, w1, w2] = words;
    let raw_offset = ((w2 >> 8) & 0x7F_FFFF) as i32;
    VertexFetchHeader {
        source_register: ((w0 >> 5) & 0x3F) as u8,
        destination_register: ((w0 >> 12) & 0x3F) as u8,
        source_relative: ((w0 >> 11) & 1) != 0,
        destination_relative: ((w0 >> 18) & 1) != 0,
        fetch_constant_index: (((w0 >> 20) & 0x1F) * 3 + ((w0 >> 25) & 3)) as u8,
        destination_swizzle: (w1 & 0xFFF) as u16,
        source_component: ((w0 >> 30) & 3) as u8,
        stride_dwords: (w2 & 0xFF) as u8,
        offset_dwords: (raw_offset << 9) >> 9,
        mini_fetch: ((w1 >> 30) & 1) != 0,
        predicated: ((w1 >> 31) & 1) != 0,
        predicate_condition: ((w2 >> 31) & 1) != 0,
    }
}

/// Raw decoded instruction type. This is an inspection IR, not executable
/// shader bytecode: ALU operands, fetch resources, and predication still need
/// full semantic decoding before SPIR-V generation can be enabled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClauseInstructionKind {
    Alu,
    VertexFetch,
    TextureFetch,
    OtherFetch { opcode: u8 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClauseInstruction {
    pub cf_index: usize,
    /// Address in units of three 32-bit words.
    pub address: usize,
    pub slot: u8,
    pub serialize: bool,
    pub kind: ClauseInstructionKind,
    /// Preserve all bits for future ALU / fetch operand decoding.
    pub words: [u32; 3],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShaderInspectionIr {
    pub stage: ShaderStage,
    pub control_flow: ShaderControlFlow,
    pub clauses: Vec<ClauseInstruction>,
}

/// Build a lossless, bounded inspection IR from the EXEC sequence bits.
/// The Xenos EXEC sequence uses two bits per slot: bit 0 is the ALU/fetch
/// selector, bit 1 is the serialize flag. Fetch opcode is 5 low bits of
/// its first dword, as in Canary's VertexFetchInstruction layout.
///
/// No ALU or fetch operation is executed or translated by this function.
/// Whether the shader allocates export space for memory (`ALLOC` type 3, Canary's
/// `AllocType::kMemory`). Without such an allocation a Xenos shader can only export to the
/// position, point-size and interpolator/color registers, so it cannot write guest memory.
pub fn shader_allocates_memory_export(
    stage: ShaderStage,
    microcode: &[u32],
) -> Result<bool, ShaderDecodeError> {
    let control_flow = decode_control_flow(stage, microcode)?;
    Ok(control_flow
        .instructions
        .iter()
        .any(|cf| cf.opcode == CfOpcode::Alloc && (cf.raw >> 41) & 3 == 3))
}

pub fn decode_shader_inspection_ir(
    stage: ShaderStage,
    microcode: &[u32],
) -> Result<ShaderInspectionIr, ShaderDecodeError> {
    let control_flow = decode_control_flow(stage, microcode)?;
    let mut clauses = Vec::new();
    for cf in &control_flow.instructions {
        let (Some(address), Some(count)) = (cf.clause_address(), cf.clause_count()) else {
            continue;
        };
        // The bounds were already validated by decode_control_flow.
        let sequence = ((cf.raw >> 16) & 0xFFF) as u16;
        for slot in 0..count {
            let sequence_pair = ((sequence >> (slot * 2)) & 0b11) as u8;
            let instruction_offset = (address + slot) * 3;
            let words = [
                microcode[instruction_offset],
                microcode[instruction_offset + 1],
                microcode[instruction_offset + 2],
            ];
            let kind = if sequence_pair & 1 == 0 {
                ClauseInstructionKind::Alu
            } else {
                let opcode = (words[0] & 0x1F) as u8;
                match opcode {
                    0 => ClauseInstructionKind::VertexFetch,
                    1 => ClauseInstructionKind::TextureFetch,
                    opcode => ClauseInstructionKind::OtherFetch { opcode },
                }
            };
            clauses.push(ClauseInstruction {
                cf_index: cf.index,
                address: address + slot,
                slot: slot as u8,
                serialize: sequence_pair & 2 != 0,
                kind,
                words,
            });
        }
    }
    Ok(ShaderInspectionIr {
        stage,
        control_flow,
        clauses,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pack(a: u64, b: u64) -> [u32; 3] {
        [
            a as u32,
            ((a >> 32) as u32 & 0xFFFF) | ((b as u32 & 0xFFFF) << 16),
            (b >> 16) as u32,
        ]
    }

    #[test]
    fn memory_export_allocation_is_found_by_alloc_type() {
        // ALLOC (opcode 12) in the high nibble of the 16-bit upper half; type in bits 9-10.
        let alloc = |kind: u64| (12_u64 << 44) | (kind << 41) | 1;
        let exec_end = 2_u64 << 44; // EXEC_END with no clauses
        for (kind, expected) in [(0_u64, false), (1, false), (2, false), (3, true)] {
            let words = pack(alloc(kind), exec_end);
            assert_eq!(
                shader_allocates_memory_export(ShaderStage::Vertex, &words),
                Ok(expected),
                "alloc type {kind}"
            );
        }
    }

    #[test]
    fn unpack_two_control_flow_instructions_without_losing_bits() {
        let a = (12_u64 << 44) | 0x0234_5678_ABCD;
        let b = (2_u64 << 44) | 0x0000_0010_0000;
        let result = decode_control_flow(ShaderStage::Pixel, &pack(a, b)).unwrap();
        assert_eq!(result.instructions.len(), 2);
        assert_eq!(result.instructions[0].raw, a);
        assert_eq!(result.instructions[0].opcode, CfOpcode::Alloc);
        assert_eq!(result.instructions[1].raw, b);
        assert_eq!(result.instructions[1].opcode, CfOpcode::ExecEnd);
    }

    fn sample_alu(opcode: u8, mask: u8) -> AluOperands {
        let mut alu = decode_alu_operands([0, 0, 0]);
        alu.vector_opcode = opcode;
        alu.vector_mask = mask;
        alu.scalar_mask = 0;
        alu
    }

    #[test]
    fn register_alu_reads_constants_and_temps_and_preserves_unwritten_components() {
        let mut registers = ShaderRegisterFile::default();
        registers.temporary[2] = [1.0, 2.0, 3.0, 4.0];
        registers.temporary[5] = [100.0, 100.0, 100.0, 100.0];
        registers.constant[7] = [10.0, 20.0, 30.0, 40.0];
        let mut alu = sample_alu(0, 0b0101);
        alu.vector_destination = 5;
        alu.sources[0].register = 2;
        alu.sources[0].is_temporary = true;
        alu.sources[1].register = 7;
        alu.sources[1].is_temporary = false;
        evaluate_vector_alu_in_registers(&mut registers, &alu).unwrap();
        assert_eq!(registers.temporary[5], [11.0, 100.0, 33.0, 100.0]);
        assert_eq!(registers.temporary[2], [1.0, 2.0, 3.0, 4.0]);
        assert_eq!(registers.constant[7], [10.0, 20.0, 30.0, 40.0]);
    }

    #[test]
    fn legacy_shader_multiply_zero_and_denormal_are_positive_zero() {
        assert_eq!(legacy_shader_mul(-0.0, f32::INFINITY).to_bits(), 0);
        assert_eq!(legacy_shader_mul(f32::MIN_POSITIVE / 2.0, 4.0).to_bits(), 0);
        assert_eq!(legacy_shader_mul(2.0, 3.0), 6.0);
    }

    #[test]
    fn constant_absolute_mode_is_applied_before_negation() {
        let mut alu = decode_alu_operands([15 << 16 | 1 << 7, 0, 0]);
        alu.sources[0].is_temporary = false;
        alu.sources[0].negate = true;
        alu.sources[1].is_temporary = true;
        let a = [-2.0; 4];
        let b = [1.0; 4];
        assert_eq!(
            evaluate_vector_alu(&alu, [a, b, [0.0; 4]], [0.0; 4]),
            Ok([-1.0; 4])
        );
    }

    #[test]
    fn cube_uses_canary_z_x_y_operand_layout_and_major_axis() {
        let mut alu = decode_alu_operands([15 << 16, 0, 0]);
        alu.vector_opcode = 18;
        let input = [4.0, 4.0, 1.0, 2.0];
        assert_eq!(
            evaluate_vector_alu(&alu, [input, [0.0; 4], [0.0; 4]], [0.0; 4]),
            Ok([-2.0, 1.0, 8.0, 4.0])
        );
        let input = [-4.0, -4.0, 1.0, 2.0];
        assert_eq!(
            evaluate_vector_alu(&alu, [input, [0.0; 4], [0.0; 4]], [0.0; 4]),
            Ok([-2.0, -1.0, -8.0, 5.0])
        );
    }

    #[test]
    fn vector_arithmetic_mad_dot_and_dst_reference() {
        let mut alu = decode_alu_operands([15 << 16, 0, 0]);
        let a = [1.0, 2.0, 3.0, 4.0];
        let b = [5.0, 6.0, 7.0, 8.0];
        let c = [2.0; 4];
        alu.vector_opcode = 11;
        assert_eq!(
            evaluate_vector_alu(&alu, [a, b, c], [0.0; 4]),
            Ok([7.0, 14.0, 23.0, 34.0])
        );
        alu.vector_opcode = 15;
        assert_eq!(
            evaluate_vector_alu(&alu, [a, b, c], [0.0; 4]),
            Ok([70.0; 4])
        );
        alu.vector_opcode = 16;
        assert_eq!(
            evaluate_vector_alu(&alu, [a, b, c], [0.0; 4]),
            Ok([38.0; 4])
        );
        alu.vector_opcode = 17;
        assert_eq!(
            evaluate_vector_alu(&alu, [a, b, c], [0.0; 4]),
            Ok([19.0; 4])
        );
        alu.vector_opcode = 28;
        assert_eq!(
            evaluate_vector_alu(&alu, [a, b, c], [0.0; 4]),
            Ok([1.0, 12.0, 3.0, 8.0])
        );
    }

    #[test]
    fn register_alu_failures_are_transactional() {
        let mut registers = ShaderRegisterFile::default();
        registers.temporary[0] = [5.0, 6.0, 7.0, 8.0];
        let before = registers.clone();
        let mut alu = sample_alu(0, 0b1111);
        alu.vector_destination = 0;
        alu.sources[0].is_temporary = true;
        alu.sources[0].temporary_relative = true;
        assert_eq!(
            evaluate_vector_alu_in_registers(&mut registers, &alu),
            Err(RegisterAluError::RelativeAddressingUnsupported)
        );
        assert_eq!(registers, before);
        alu.sources[0].temporary_relative = false;
        alu.sources[1].is_temporary = false;
        alu.sources[1].constant_relative = true;
        assert_eq!(
            evaluate_vector_alu_in_registers(&mut registers, &alu),
            Err(RegisterAluError::RelativeAddressingUnsupported)
        );
        assert_eq!(registers, before);
        alu.sources[1].constant_relative = false;
        alu.vector_destination_relative = true;
        assert_eq!(
            evaluate_vector_alu_in_registers(&mut registers, &alu),
            Err(RegisterAluError::RelativeAddressingUnsupported)
        );
        assert_eq!(registers, before);
        alu.vector_destination_relative = false;
        alu.vector_opcode = 31;
        assert_eq!(
            evaluate_vector_alu_in_registers(&mut registers, &alu),
            Err(RegisterAluError::Vector(VectorAluError::UnsupportedOpcode(
                31
            )))
        );
        assert_eq!(registers, before);
    }

    #[test]
    fn reference_add_and_mul_respect_masks_and_clamping() {
        let a = [[0.25, 2.0, -3.0, 4.0], [0.5, 4.0, 5.0, 6.0], [0.0; 4]];
        let old = [9.0; 4];
        let mut alu = sample_alu(0, 0b0101);
        assert_eq!(
            evaluate_vector_alu(&alu, a, old).unwrap(),
            [0.75, 9.0, 2.0, 9.0]
        );
        alu.vector_opcode = 1;
        alu.vector_mask = 0b1111;
        alu.vector_clamp = true;
        assert_eq!(
            evaluate_vector_alu(&alu, a, old).unwrap(),
            [0.125, 1.0, 0.0, 1.0]
        );
    }

    #[test]
    fn relative_swizzle_negate_and_abs_are_applied_before_vector_op() {
        let mut alu = sample_alu(0, 0b1111);
        alu.sources[0].swizzle = 0b01_01_01_01; // Rotate components +1.
        alu.sources[0].is_temporary = true;
        alu.sources[0].temporary_absolute = true;
        alu.sources[0].negate = true;
        let sources = [[-2.0, -3.0, 4.0, -5.0], [10.0; 4], [0.0; 4]];
        assert_eq!(
            evaluate_vector_alu(&alu, sources, [0.0; 4]).unwrap(),
            [7.0, 6.0, 5.0, 8.0]
        );
    }

    #[test]
    fn comparisons_and_fractional_operations_are_deterministic() {
        let src = [[-1.25, 2.5, 3.0, 4.0], [0.0, 2.5, 4.0, 1.0], [0.0; 4]];
        let old = [0.0; 4];
        assert_eq!(
            evaluate_vector_alu(&sample_alu(4, 15), src, old).unwrap(),
            [0.0, 1.0, 0.0, 0.0]
        );
        assert_eq!(
            evaluate_vector_alu(&sample_alu(8, 15), src, old).unwrap(),
            [0.75, 0.5, 0.0, 0.0]
        );
        assert_eq!(
            evaluate_vector_alu(&sample_alu(9, 15), src, old).unwrap(),
            [-1.0, 2.0, 3.0, 4.0]
        );
    }

    #[test]
    fn unsupported_operations_do_not_mutate_destination() {
        let sources = [[1.0; 4]; 3];
        let old = [17.0; 4];
        let mut alu = sample_alu(31, 15);
        assert_eq!(
            evaluate_vector_alu(&alu, sources, old),
            Err(VectorAluError::UnsupportedOpcode(31))
        );
        alu.vector_opcode = 0;
        alu.scalar_mask = 1;
        assert_eq!(
            evaluate_vector_alu(&alu, sources, old),
            Err(VectorAluError::ScalarCoissue)
        );
        alu.scalar_mask = 0;
        alu.export = true;
        assert_eq!(
            evaluate_vector_alu(&alu, sources, old),
            Err(VectorAluError::ExportUnsupported)
        );
        alu.export = false;
        alu.predicated = true;
        assert_eq!(
            evaluate_vector_alu(&alu, sources, old),
            Err(VectorAluError::PredicationUnsupported)
        );
    }

    #[test]
    fn alu_fields_match_canary_bitfield_positions() {
        let w0 =
            7 | (9 << 8) | (1 << 15) | (0b1010 << 16) | (0b0101 << 20) | (1 << 24) | (15 << 26);
        // src1 temp (r5, relative, abs), src2 constant c127,
        // src3 temp r2; the second constant-relative bit is not used.
        let w1 = 0x04_08_0C | (1 << 26) | (1 << 28) | (1 << 31);
        let w2 = 0x82 | (127 << 8) | (0xC5 << 16) | (3 << 24) | (1 << 29) | (1 << 31);
        let decoded = decode_alu_operands([w0, w1, w2]);
        assert_eq!(decoded.vector_opcode, 3);
        assert_eq!(decoded.scalar_opcode, 15);
        assert_eq!(decoded.vector_destination, 7);
        assert_eq!(decoded.scalar_destination, 9);
        assert_eq!(decoded.vector_mask, 0b1010);
        assert_eq!(decoded.scalar_mask, 0b0101);
        assert!(decoded.export);
        assert!(decoded.predicated);
        assert!(decoded.vector_clamp);
        assert_eq!(decoded.sources[0].register, 5);
        assert!(decoded.sources[0].temporary_relative);
        assert!(decoded.sources[0].temporary_absolute);
        assert!(decoded.sources[0].negate);
        assert_eq!(decoded.sources[1].register, 127);
        assert!(!decoded.sources[1].is_temporary);
        assert!(decoded.sources[1].constant_relative);
        assert_eq!(decoded.sources[2].register, 2);
        assert!(decoded.sources[2].is_temporary);
    }

    #[test]
    fn vertex_fetch_header_sign_extends_offset_and_preserves_fields() {
        let w0 = (4 << 5) | (8 << 12) | (2 << 20) | (1 << 25) | (3 << 30);
        let w1 = 0xABC | (1 << 30);
        let w2 = 12 | (0x7F_FFFE << 8) | (1 << 31);
        let decoded = decode_vertex_fetch_header([w0, w1, w2]);
        assert_eq!(decoded.source_register, 4);
        assert_eq!(decoded.destination_register, 8);
        assert_eq!(decoded.fetch_constant_index, 7);
        assert_eq!(decoded.destination_swizzle, 0xABC);
        assert_eq!(decoded.source_component, 3);
        assert_eq!(decoded.stride_dwords, 12);
        assert_eq!(decoded.offset_dwords, -2);
        assert!(decoded.mini_fetch);
        assert!(decoded.predicate_condition);
    }

    #[test]
    fn decode_exec_sequence_preserves_alu_and_fetch_words() {
        // First CF: EXEC_END, clauses at group 1, count 3.
        // Slot 0 = ALU, slot 1 = serialized vertex fetch,
        // slot 2 = texture fetch.
        let cf = (2_u64 << 44) | 1 | (3 << 12) | ((0b01_11_00_u64) << 16);
        let mut shader = pack(cf, 0).to_vec();
        shader.extend_from_slice(&[0xDEAD_BEE0, 0x1234_5678, 0xCAFE_BABE]);
        shader.extend_from_slice(&[0, 0xAA, 0xBB]);
        shader.extend_from_slice(&[1, 0xCC, 0xDD]);
        let ir = decode_shader_inspection_ir(ShaderStage::Vertex, &shader).unwrap();
        assert_eq!(ir.clauses.len(), 3);
        assert_eq!(ir.clauses[0].kind, ClauseInstructionKind::Alu);
        assert_eq!(ir.clauses[0].words, [0xDEAD_BEE0, 0x1234_5678, 0xCAFE_BABE]);
        assert_eq!(ir.clauses[1].kind, ClauseInstructionKind::VertexFetch);
        assert!(ir.clauses[1].serialize);
        assert_eq!(ir.clauses[2].kind, ClauseInstructionKind::TextureFetch);
        assert!(!ir.clauses[2].serialize);
        assert_eq!(ir.clauses[2].address, 3);
    }

    #[test]
    fn unknown_fetch_opcode_is_preserved_not_silently_executed() {
        let cf = (2_u64 << 44) | 1 | (1 << 12) | (1 << 16);
        let mut shader = pack(cf, 0).to_vec();
        shader.extend_from_slice(&[31, 0xDEAD_BEEF, 0]);
        let ir = decode_shader_inspection_ir(ShaderStage::Pixel, &shader).unwrap();
        assert_eq!(
            ir.clauses[0].kind,
            ClauseInstructionKind::OtherFetch { opcode: 31 }
        );
        assert_eq!(ir.clauses[0].words[1], 0xDEAD_BEEF);
    }

    #[test]
    fn clause_out_of_bounds_is_rejected_before_ir_access() {
        let cf = (2_u64 << 44) | 1 | (2 << 12);
        let shader = pack(cf, 0);
        assert!(matches!(
            decode_shader_inspection_ir(ShaderStage::Vertex, &shader),
            Err(ShaderDecodeError::ClauseOutOfBounds { .. })
        ));
    }

    #[test]
    fn reject_invalid_length_and_missing_end() {
        assert_eq!(
            decode_control_flow(ShaderStage::Vertex, &[]),
            Err(ShaderDecodeError::Empty)
        );
        assert_eq!(
            decode_control_flow(ShaderStage::Vertex, &[0, 0]),
            Err(ShaderDecodeError::UnalignedDwordCount { count: 2 })
        );
        assert_eq!(
            decode_control_flow(ShaderStage::Pixel, &[0, 0, 0]),
            Err(ShaderDecodeError::MissingUnconditionalEnd)
        );
    }

    #[test]
    fn exec_clause_requires_real_instruction_storage() {
        // Address=2, count=2, but only one triple-word group exists.
        let end = (2_u64 << 44) | (2 << 12) | 2;
        assert_eq!(
            decode_control_flow(ShaderStage::Vertex, &pack(end, 0)),
            Err(ShaderDecodeError::ClauseOutOfBounds {
                cf_index: 0,
                address: 2,
                count: 2,
                available: 1,
            })
        );
    }

    #[test]
    fn a_jump_past_an_end_reaches_the_other_side_of_the_branch() {
        let jump = |target: u64| (11_u64 << 44) | (1 << 14) | target;
        let end = 2_u64 << 44;
        let code = [pack(jump(2), end), pack(end, 0)].concat();
        let flow = decode_control_flow(ShaderStage::Pixel, &code).unwrap();
        assert_eq!(flow.instructions.len(), 3);
        // A target that is not there leaves the shader as it was.
        let code = [pack(jump(9), end), pack(0, 0)].concat();
        let flow = decode_control_flow(ShaderStage::Pixel, &code).unwrap();
        assert_eq!(flow.instructions.len(), 2);
    }

    #[test]
    fn conditional_end_is_not_always_terminal() {
        let conditional = 4_u64 << 44;
        let unconditional = 2_u64 << 44;
        let decoded =
            decode_control_flow(ShaderStage::Pixel, &pack(conditional, unconditional)).unwrap();
        assert_eq!(decoded.instructions.len(), 2);
        assert!(decoded.instructions[0].opcode.conditionally_ends_shader());
        assert!(!decoded.instructions[0].opcode.unconditionally_ends_shader());
    }
}
