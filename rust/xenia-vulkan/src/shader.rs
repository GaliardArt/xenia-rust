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
