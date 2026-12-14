//! Restricted Xenos scalar ALU reference evaluation.
//!
//! Source operand for ordinary scalar arithmetic is src1.w (and src1.x
//! for two-component instructions) after component-relative swizzle.
//! Previous scalar (ps), address-register updates, predicate changes,
//! pixel discard and scalar constant special forms are not implemented.

use crate::shader::{AluOperands, ShaderRegisterFile};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScalarAluError {
    UnsupportedOpcode(u8),
    RelativeAddressing,
    Predication,
    ExportRequiresDestinationFile,
}

fn scalar_source(
    registers: &ShaderRegisterFile,
    alu: &AluOperands,
    component: usize,
) -> Result<f32, ScalarAluError> {
    let src = alu.sources[0];
    if (src.is_temporary && src.temporary_relative) || (!src.is_temporary && src.constant_relative)
    {
        return Err(ScalarAluError::RelativeAddressing);
    }
    let values = if src.is_temporary {
        registers.temporary[usize::from(src.register)]
    } else {
        registers.constant[usize::from(src.register)]
    };
    let offset = (usize::from(src.swizzle) >> (component * 2)) & 3;
    let mut value = values[(component + offset) & 3];
    if src.is_temporary && src.temporary_absolute {
        value = value.abs();
    }
    if src.negate {
        value = -value;
    }
    Ok(value)
}

/// Evaluate scalar operations without side effects. The scalar result is
/// broadcast to components selected by the caller's scalar write mask.
pub fn evaluate_scalar_alu(
    registers: &ShaderRegisterFile,
    alu: &AluOperands,
) -> Result<f32, ScalarAluError> {
    if alu.predicated {
        return Err(ScalarAluError::Predication);
    }
    // Only pure arithmetic/comparison instructions: no ps, p0, a0, kill.
    if !matches!(alu.scalar_opcode, 0 | 2 | 5..=13 | 25) {
        return Err(ScalarAluError::UnsupportedOpcode(alu.scalar_opcode));
    }
    let w = scalar_source(registers, alu, 3)?;
    let x = if matches!(alu.scalar_opcode, 0 | 2 | 5 | 6 | 25) {
        scalar_source(registers, alu, 0)?
    } else {
        0.0
    };
    let value = match alu.scalar_opcode {
        0 => w + x,
        2 => w * x,
        5 => {
            if w >= x {
                w
            } else {
                x
            }
        }
        6 => {
            if w < x {
                w
            } else {
                x
            }
        }
        7 => f32::from(w == 0.0),
        8 => f32::from(w > 0.0),
        9 => f32::from(w >= 0.0),
        10 => f32::from(w != 0.0),
        11 => w - w.floor(),
        12 => w.trunc(),
        13 => w.floor(),
        25 => w - x,
        _ => unreachable!("opcode subset checked above"),
    };
    Ok(if alu.scalar_clamp {
        value.clamp(0.0, 1.0)
    } else {
        value
    })
}

/// Pure scalar register destination. No co-issued vector result is supported
/// here; export instructions must go through the separate export file.
pub fn evaluate_scalar_alu_in_registers(
    registers: &mut ShaderRegisterFile,
    alu: &AluOperands,
) -> Result<(), ScalarAluError> {
    if alu.export {
        return Err(ScalarAluError::ExportRequiresDestinationFile);
    }
    if alu.scalar_destination_relative {
        return Err(ScalarAluError::RelativeAddressing);
    }
    let result = evaluate_scalar_alu(registers, alu)?;
    let target = &mut registers.temporary[usize::from(alu.scalar_destination)];
    for (component, value) in target.iter_mut().enumerate() {
        if (alu.scalar_mask & (1 << component)) != 0 {
            *value = result;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shader::decode_alu_operands;

    fn alu(opcode: u8) -> AluOperands {
        // Scalar mask all, r1 as temporary src1, scalar destination r3.
        decode_alu_operands([
            (3 << 8) | (15 << 20) | ((u32::from(opcode)) << 26),
            0,
            (1 << 16) | (1 << 31),
        ])
    }

    #[test]
    fn executes_scalar_arithmetic_on_w_and_x_and_broadcasts_masked() {
        let mut state = ShaderRegisterFile::default();
        state.temporary[1] = [2.0, 9.0, 8.0, 3.0];
        state.temporary[3] = [11.0; 4];
        let mut operation = alu(0);
        operation.scalar_mask = 0b0101;
        evaluate_scalar_alu_in_registers(&mut state, &operation).unwrap();
        assert_eq!(state.temporary[3], [5.0, 11.0, 5.0, 11.0]);
        assert_eq!(evaluate_scalar_alu(&state, &alu(2)), Ok(6.0));
        assert_eq!(evaluate_scalar_alu(&state, &alu(25)), Ok(1.0));
    }

    #[test]
    fn scalar_comparison_fraction_and_clamp() {
        let mut state = ShaderRegisterFile::default();
        state.temporary[1][3] = -1.25;
        assert_eq!(evaluate_scalar_alu(&state, &alu(11)), Ok(0.75));
        assert_eq!(evaluate_scalar_alu(&state, &alu(12)), Ok(-1.0));
        assert_eq!(evaluate_scalar_alu(&state, &alu(13)), Ok(-2.0));
        assert_eq!(evaluate_scalar_alu(&state, &alu(7)), Ok(0.0));
        let mut op = alu(11);
        op.scalar_clamp = true;
        assert_eq!(evaluate_scalar_alu(&state, &op), Ok(0.75));
    }

    #[test]
    fn unsupported_or_relative_scalar_is_transactional() {
        let mut state = ShaderRegisterFile::default();
        state.temporary[3] = [7.0; 4];
        let old = state.clone();
        let mut op = alu(1); // needs previous scalar register
        assert_eq!(
            evaluate_scalar_alu_in_registers(&mut state, &op),
            Err(ScalarAluError::UnsupportedOpcode(1))
        );
        assert_eq!(state, old);
        op = alu(0);
        op.sources[0].temporary_relative = true;
        assert_eq!(
            evaluate_scalar_alu_in_registers(&mut state, &op),
            Err(ScalarAluError::RelativeAddressing)
        );
        assert_eq!(state, old);
    }
}
