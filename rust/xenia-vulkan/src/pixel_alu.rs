//! CPU-only Xenos pixel discard (KILL) ALU predicate evaluation.
//!
//! This function is a reference for pixel shader lowering, not an executable
//! pixel pipeline. A true result indicates pixel discard, never a successful
//! PM4 draw or pixel export. The vertex shader reference refuses KILL opcodes.

use crate::alu_pipeline::read_component;
use crate::shader::{AluOperands, ShaderRegisterFile};
use crate::shader_addressing::{
    ShaderAddressError, ShaderAddressRegisters, resolve_alu_addressing,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PixelKillError {
    UnsupportedOpcode,
    MissingPredicate,
    Address(ShaderAddressError),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PixelKillOutcome {
    Skipped,
    Continue,
    Discard,
}

/// Evaluate KILLE / KILLGT / KILLGE / KILLNE vector and scalar forms,
/// including KILLONE. Scalar comparisons read the encoded src3 W component.
/// ALU predication is applied before source/address evaluation.
pub fn evaluate_pixel_kill(
    registers: &ShaderRegisterFile,
    alu: &AluOperands,
    address: ShaderAddressRegisters,
    p0: Option<bool>,
) -> Result<PixelKillOutcome, PixelKillError> {
    let vec_kill = (24..=27).contains(&alu.vector_opcode);
    let scalar_kill = (35..=39).contains(&alu.scalar_opcode);
    if !vec_kill && !scalar_kill {
        return Err(PixelKillError::UnsupportedOpcode);
    }
    if alu.predicated {
        let predicate = p0.ok_or(PixelKillError::MissingPredicate)?;
        if predicate != alu.predicate_condition {
            return Ok(PixelKillOutcome::Skipped);
        }
    }
    let decoded = resolve_alu_addressing(alu, address).map_err(PixelKillError::Address)?;
    if vec_kill {
        for component in 0..4 {
            let a = read_component(
                registers,
                decoded.sources[0],
                component,
                decoded.abs_constants,
            );
            let b = read_component(
                registers,
                decoded.sources[1],
                component,
                decoded.abs_constants,
            );
            let discard = match decoded.vector_opcode {
                24 => a == b,
                25 => a > b,
                26 => a >= b,
                27 => a != b,
                _ => unreachable!("vector kill checked"),
            };
            if discard {
                return Ok(PixelKillOutcome::Discard);
            }
        }
    }
    if scalar_kill {
        let a = read_component(registers, decoded.sources[2], 3, decoded.abs_constants);
        let discard = match decoded.scalar_opcode {
            35 => a == 0.0,
            36 => a > 0.0,
            37 => a >= 0.0,
            38 => a != 0.0,
            39 => a == 1.0,
            _ => unreachable!("scalar kill checked"),
        };
        if discard {
            return Ok(PixelKillOutcome::Discard);
        }
    }
    Ok(PixelKillOutcome::Continue)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shader::decode_alu_operands;

    #[test]
    fn vector_discard_matches_any_component() {
        let mut registers = ShaderRegisterFile::default();
        registers.temporary[1] = [3.0, 0.0, -2.0, 4.0];
        registers.temporary[2] = [0.0, 1.0, -2.0, 5.0];
        let mut alu = decode_alu_operands([0, 0, (1 << 16) | (2 << 8) | (1 << 31) | (1 << 30)]);
        alu.vector_opcode = 24;
        assert_eq!(
            evaluate_pixel_kill(&registers, &alu, ShaderAddressRegisters::default(), None),
            Ok(PixelKillOutcome::Discard)
        );
        alu.vector_opcode = 25;
        assert_eq!(
            evaluate_pixel_kill(&registers, &alu, ShaderAddressRegisters::default(), None),
            Ok(PixelKillOutcome::Discard)
        );
        alu.vector_opcode = 26;
        assert_eq!(
            evaluate_pixel_kill(&registers, &alu, ShaderAddressRegisters::default(), None),
            Ok(PixelKillOutcome::Discard)
        );
    }

    #[test]
    fn scalar_kill_one_and_uninitialized_predicate() {
        let mut registers = ShaderRegisterFile::default();
        registers.temporary[1][3] = 1.0;
        let mut alu = decode_alu_operands([0, 0, 1 | (1 << 29)]);
        alu.vector_opcode = 0;
        alu.scalar_opcode = 39;
        assert_eq!(
            evaluate_pixel_kill(&registers, &alu, ShaderAddressRegisters::default(), None),
            Ok(PixelKillOutcome::Discard)
        );
        alu.predicated = true;
        alu.predicate_condition = false;
        assert_eq!(
            evaluate_pixel_kill(&registers, &alu, ShaderAddressRegisters::default(), None),
            Err(PixelKillError::MissingPredicate)
        );
        assert_eq!(
            evaluate_pixel_kill(
                &registers,
                &alu,
                ShaderAddressRegisters::default(),
                Some(true)
            ),
            Ok(PixelKillOutcome::Skipped)
        );
    }
}
