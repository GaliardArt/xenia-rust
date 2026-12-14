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

/// Decode up to (and including) the first unconditional EXEC_END.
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
    for group in microcode.chunks_exact(3) {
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
                    return Err(ShaderDecodeError::ClauseOutOfBounds {
                        cf_index: index,
                        address,
                        count,
                        available,
                    });
                }
            }
            instructions.push(instruction);
            if opcode.unconditionally_ends_shader() {
                return Ok(ShaderControlFlow {
                    stage,
                    instructions,
                    has_unconditional_end: true,
                });
            }
        }
    }
    Err(ShaderDecodeError::MissingUnconditionalEnd)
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

    #[test]
    fn decode_exec_sequence_preserves_alu_and_fetch_words() {
        // First CF: EXEC_END, clauses at group 1, count 3.
        // Slot 0 = ALU, slot 1 = serialized vertex fetch,
        // slot 2 = texture fetch.
        let cf = (2_u64 << 44)
            | 1
            | (3 << 12)
            | ((0b01_11_00_u64) << 16);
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
