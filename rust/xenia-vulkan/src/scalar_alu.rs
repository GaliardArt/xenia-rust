//! Restricted Xenos scalar ALU reference evaluation.
//!
//! Source operand for ordinary scalar arithmetic is src3.w (and src3.x
//! for two-component instructions) after component-relative swizzle.
//! Previous scalar (ps), address-register updates, predicate changes,
//! pixel discard and scalar constant special forms are not implemented.

use crate::shader::{AluOperands, ShaderRegisterFile, legacy_shader_mul};
use crate::shader_addressing::ShaderAddressRegisters;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScalarAluError {
    UnsupportedOpcode(u8),
    RelativeAddressing,
    Predication,
    ExportRequiresDestinationFile,
    PreviousScalarUnavailable,
}

fn scalar_source(
    registers: &ShaderRegisterFile,
    alu: &AluOperands,
    component: usize,
) -> Result<f32, ScalarAluError> {
    // Canary's scalar source operand is the third encoded ALU source.
    let src = alu.sources[2];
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
    if (src.is_temporary && src.temporary_absolute) || (!src.is_temporary && alu.abs_constants) {
        value = value.abs();
    }
    if src.negate {
        value = -value;
    }
    Ok(value)
}

/// Scalar two-component inputs use W and X, except when a co-issued
/// vector instruction consumes src3, in which case W and Z are used.
fn scalar_b_component(alu: &AluOperands) -> usize {
    if alu.vector_mask != 0 && matches!(alu.vector_opcode, 11..=14 | 17) {
        2
    } else {
        0
    }
}

/// CONST-family scalar ALU uses an encoded scalar float constant and an
/// independently packed temporary register in the same src3 fields.
fn evaluate_scalar_constant_family(
    registers: &ShaderRegisterFile,
    alu: &AluOperands,
) -> Result<f32, ScalarAluError> {
    let swizzle = usize::from(alu.sources[2].swizzle);
    let constant_component = (3 + ((swizzle >> 6) & 3)) & 3;
    let temporary_component = swizzle & 3;
    let mut a =
        registers.constant[usize::from(alu.scalar_special_const_register)][constant_component];
    let mut b =
        registers.temporary[usize::from(alu.scalar_special_temp_register)][temporary_component];
    if alu.abs_constants {
        a = a.abs();
        b = b.abs();
    }
    if alu.sources[2].negate {
        a = -a;
        b = -b;
    }
    let result = match alu.scalar_opcode {
        42 | 43 => legacy_shader_mul(a, b),
        44 | 45 => a + b,
        46 | 47 => a - b,
        other => return Err(ScalarAluError::UnsupportedOpcode(other)),
    };
    Ok(if alu.scalar_clamp {
        result.clamp(0.0, 1.0)
    } else {
        result
    })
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
    if (42..=47).contains(&alu.scalar_opcode) {
        return evaluate_scalar_constant_family(registers, alu);
    }
    if !matches!(alu.scalar_opcode, 0 | 2 | 5..=22 | 25 | 40 | 48 | 49) {
        return Err(ScalarAluError::UnsupportedOpcode(alu.scalar_opcode));
    }
    let w = scalar_source(registers, alu, 3)?;
    let x = if matches!(alu.scalar_opcode, 0 | 2 | 5 | 6 | 25) {
        scalar_source(registers, alu, scalar_b_component(alu))?
    } else {
        0.0
    };
    let value = match alu.scalar_opcode {
        0 => w + x,
        2 => legacy_shader_mul(w, x),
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
        14 => w.exp2(),
        15 => {
            let result = w.log2();
            if result == f32::NEG_INFINITY {
                -f32::MAX
            } else {
                result
            }
        }
        16 => w.log2(),
        17..=19 => {
            let result = 1.0 / w;
            match alu.scalar_opcode {
                17 if result == f32::INFINITY => f32::MAX,
                17 if result == f32::NEG_INFINITY => -f32::MAX,
                18 if result == f32::INFINITY => 0.0,
                18 if result == f32::NEG_INFINITY => -0.0,
                _ => result,
            }
        }
        20..=22 => {
            let result = 1.0 / w.sqrt();
            match alu.scalar_opcode {
                20 if result == f32::INFINITY => f32::MAX,
                20 if result == f32::NEG_INFINITY => -f32::MAX,
                21 if result == f32::INFINITY => 0.0,
                21 if result == f32::NEG_INFINITY => -0.0,
                _ => result,
            }
        }
        25 => w - x,
        40 => w.sqrt(),
        48 => w.sin(),
        49 => w.cos(),
        _ => unreachable!("opcode subset checked above"),
    };
    Ok(if alu.scalar_clamp {
        value.clamp(0.0, 1.0)
    } else {
        value
    })
}

/// Previous scalar register (ps) for straight-line reference execution.
/// The initial ps value is intentionally unknown until a supported scalar
/// instruction defines it, rather than silently defaulting to zero.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PreviousScalar {
    pub value: Option<f32>,
}

/// Execute a scalar operation using the incoming previous-scalar snapshot.
/// The new ps value is committed only after successful operand resolution.
/// Op 50 (RETAIN_PREV) leaves ps unchanged.
pub fn evaluate_scalar_with_previous(
    registers: &ShaderRegisterFile,
    alu: &AluOperands,
    previous: &mut PreviousScalar,
) -> Result<f32, ScalarAluError> {
    if alu.predicated {
        return Err(ScalarAluError::Predication);
    }
    let result = match alu.scalar_opcode {
        1 | 3 | 4 | 26 => {
            let ps = previous
                .value
                .ok_or(ScalarAluError::PreviousScalarUnavailable)?;
            let w = scalar_source(registers, alu, 3)?;
            match alu.scalar_opcode {
                1 => w + ps,
                3 => legacy_shader_mul(w, ps),
                4 => {
                    let x = scalar_source(registers, alu, 0)?;
                    if ps == -f32::MAX || !ps.is_finite() || !x.is_finite() || x <= 0.0 {
                        -f32::MAX
                    } else {
                        legacy_shader_mul(w, ps)
                    }
                }
                26 => w - ps,
                _ => unreachable!("previous-scalar opcode checked"),
            }
        }
        50 => previous
            .value
            .ok_or(ScalarAluError::PreviousScalarUnavailable)?,
        _ => evaluate_scalar_alu(registers, alu)?,
    };
    let result = if alu.scalar_clamp {
        result.clamp(0.0, 1.0)
    } else {
        result
    };
    if alu.scalar_opcode != 50 {
        previous.value = Some(result);
    }
    Ok(result)
}

/// Scalar predicate register p0. An unset predicate cannot be used to
/// make conditional execution decisions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScalarPredicate {
    pub value: Option<bool>,
}

/// Execute the Canary setp family (27..=34) as a stateful scalar operation.
/// The p0 and ps updates are committed together only after all guest source
/// operands have been read successfully. Predicated ALU execution is still
/// unsupported by this reference function.
pub fn evaluate_scalar_with_predicate(
    registers: &ShaderRegisterFile,
    alu: &AluOperands,
    previous: &mut PreviousScalar,
    predicate: &mut ScalarPredicate,
) -> Result<f32, ScalarAluError> {
    if alu.predicated {
        return Err(ScalarAluError::Predication);
    }
    if !matches!(alu.scalar_opcode, 27..=34) {
        return evaluate_scalar_with_previous(registers, alu, previous);
    }
    let x = if alu.scalar_opcode == 33 {
        0.0
    } else {
        scalar_source(registers, alu, 3)?
    };
    let (value, p0) = match alu.scalar_opcode {
        27 => (f32::from(x != 0.0), x == 0.0),
        28 => (f32::from(x == 0.0), x != 0.0),
        29 => {
            let matched = x > 0.0;
            (f32::from(!matched), matched)
        }
        30 => {
            let matched = x >= 0.0;
            (f32::from(!matched), matched)
        }
        31 => {
            if x == 1.0 {
                (0.0, true)
            } else if x == 0.0 {
                (1.0, false)
            } else {
                (x, false)
            }
        }
        32 => {
            if x - 1.0 <= 0.0 {
                (0.0, true)
            } else {
                (x - 1.0, false)
            }
        }
        33 => (f32::MAX, false),
        34 => (x, x == 0.0),
        _ => unreachable!("predicate opcode checked above"),
    };
    let value = if alu.scalar_clamp {
        value.clamp(0.0, 1.0)
    } else {
        value
    };
    previous.value = Some(value);
    predicate.value = Some(p0);
    Ok(value)
}

/// Stateful scalar ALU reference including a0-producing MAXAs and MOVA_FLOORs.
/// Address effects are committed only after resolving both scalar components.
pub fn evaluate_scalar_with_address(
    registers: &ShaderRegisterFile,
    alu: &AluOperands,
    previous: &mut PreviousScalar,
    predicate: &mut ScalarPredicate,
    address: &mut ShaderAddressRegisters,
) -> Result<f32, ScalarAluError> {
    if !matches!(alu.scalar_opcode, 23 | 24) {
        return evaluate_scalar_with_predicate(registers, alu, previous, predicate);
    }
    if alu.predicated {
        return Err(ScalarAluError::Predication);
    }
    let a = scalar_source(registers, alu, 3)?;
    let b = scalar_source(registers, alu, 0)?;
    let raw = if alu.scalar_opcode == 23 {
        (a + 0.5).floor()
    } else {
        a.floor()
    };
    // Canary's SPIR-V and DXBC translators clamp scalar MAXAs/MAXAsf
    // to [0, 255]; the vector MAXAv has the signed [-256, 255] range.
    let new_a0 = if raw.is_nan() {
        0
    } else {
        raw.clamp(0.0, 255.0) as i32
    };
    let value = if a >= b { a } else { b };
    let value = if alu.scalar_clamp {
        value.clamp(0.0, 1.0)
    } else {
        value
    };
    previous.value = Some(value);
    address.a0 = Some(new_a0);
    Ok(value)
}

/// Transactional scalar destination and scalar/address-register updates.
pub fn evaluate_scalar_with_address_in_registers(
    registers: &mut ShaderRegisterFile,
    alu: &AluOperands,
    previous: &mut PreviousScalar,
    predicate: &mut ScalarPredicate,
    address: &mut ShaderAddressRegisters,
) -> Result<(), ScalarAluError> {
    if alu.export {
        return Err(ScalarAluError::ExportRequiresDestinationFile);
    }
    if alu.scalar_destination_relative {
        return Err(ScalarAluError::RelativeAddressing);
    }
    let value = evaluate_scalar_with_address(registers, alu, previous, predicate, address)?;
    for (component, lane) in registers.temporary[usize::from(alu.scalar_destination)]
        .iter_mut()
        .enumerate()
    {
        if (alu.scalar_mask & (1 << component)) != 0 {
            *lane = value;
        }
    }
    Ok(())
}

/// Scalar-only destination plus p0/ps updates. If a scalar source is
/// unavailable or addressing is unsupported, no state is modified.
pub fn evaluate_scalar_with_predicate_in_registers(
    registers: &mut ShaderRegisterFile,
    alu: &AluOperands,
    previous: &mut PreviousScalar,
    predicate: &mut ScalarPredicate,
) -> Result<(), ScalarAluError> {
    if alu.export {
        return Err(ScalarAluError::ExportRequiresDestinationFile);
    }
    if alu.scalar_destination_relative {
        return Err(ScalarAluError::RelativeAddressing);
    }
    let value = evaluate_scalar_with_predicate(registers, alu, previous, predicate)?;
    for (component, lane) in registers.temporary[usize::from(alu.scalar_destination)]
        .iter_mut()
        .enumerate()
    {
        if (alu.scalar_mask & (1 << component)) != 0 {
            *lane = value;
        }
    }
    Ok(())
}

/// Scalar-only temporary write with transactional ps and register changes.
pub fn evaluate_scalar_with_previous_in_registers(
    registers: &mut ShaderRegisterFile,
    alu: &AluOperands,
    previous: &mut PreviousScalar,
) -> Result<(), ScalarAluError> {
    if alu.export {
        return Err(ScalarAluError::ExportRequiresDestinationFile);
    }
    if alu.scalar_destination_relative {
        return Err(ScalarAluError::RelativeAddressing);
    }
    let value = evaluate_scalar_with_previous(registers, alu, previous)?;
    for (component, lane) in registers.temporary[usize::from(alu.scalar_destination)]
        .iter_mut()
        .enumerate()
    {
        if (alu.scalar_mask & (1 << component)) != 0 {
            *lane = value;
        }
    }
    Ok(())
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
        // Scalar mask all, r1 as temporary src3, scalar destination r3.
        decode_alu_operands([
            (3 << 8) | (15 << 20) | ((u32::from(opcode)) << 26),
            0,
            1 | (1 << 29),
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
    fn scalar_uses_w_and_z_when_vector_consumes_third_operand() {
        let mut regs = ShaderRegisterFile::default();
        regs.temporary[1] = [2.0, 0.0, 7.0, 3.0];
        let mut op = alu(0);
        assert_eq!(evaluate_scalar_alu(&regs, &op), Ok(5.0));
        op.vector_opcode = 11;
        op.vector_mask = 15;
        assert_eq!(evaluate_scalar_alu(&regs, &op), Ok(10.0));
    }

    #[test]
    fn scalar_constant_family_uses_packed_temp_and_const_indices() {
        let mut registers = ShaderRegisterFile::default();
        registers.constant[8][3] = 3.0;
        registers.temporary[2][0] = 4.0;
        let operation = decode_alu_operands([(3 << 8) | (15 << 20) | (42 << 26), 0, 8 | (1 << 29)]);
        assert_eq!(operation.scalar_special_const_register, 8);
        assert_eq!(operation.scalar_special_temp_register, 2);
        assert_eq!(evaluate_scalar_alu(&registers, &operation), Ok(12.0));

        let mut plus = operation;
        plus.scalar_opcode = 44;
        assert_eq!(evaluate_scalar_alu(&registers, &plus), Ok(7.0));
        plus.scalar_opcode = 46;
        assert_eq!(evaluate_scalar_alu(&registers, &plus), Ok(-1.0));
    }

    #[test]
    fn scalar_exponential_log_reciprocal_sqrt_and_trigonometry() {
        let mut state = ShaderRegisterFile::default();
        state.temporary[1][3] = 4.0;
        assert_eq!(evaluate_scalar_alu(&state, &alu(14)), Ok(16.0));
        assert_eq!(evaluate_scalar_alu(&state, &alu(15)), Ok(2.0));
        assert_eq!(evaluate_scalar_alu(&state, &alu(16)), Ok(2.0));
        assert_eq!(evaluate_scalar_alu(&state, &alu(17)), Ok(0.25));
        assert_eq!(evaluate_scalar_alu(&state, &alu(18)), Ok(0.25));
        assert_eq!(evaluate_scalar_alu(&state, &alu(19)), Ok(0.25));
        assert_eq!(evaluate_scalar_alu(&state, &alu(20)), Ok(0.5));
        assert_eq!(evaluate_scalar_alu(&state, &alu(21)), Ok(0.5));
        assert_eq!(evaluate_scalar_alu(&state, &alu(22)), Ok(0.5));
        assert_eq!(evaluate_scalar_alu(&state, &alu(40)), Ok(2.0));
        state.temporary[1][3] = 0.0;
        assert_eq!(evaluate_scalar_alu(&state, &alu(15)), Ok(-f32::MAX));
        assert_eq!(evaluate_scalar_alu(&state, &alu(17)), Ok(f32::MAX));
        assert_eq!(evaluate_scalar_alu(&state, &alu(18)), Ok(0.0));
        assert_eq!(evaluate_scalar_alu(&state, &alu(19)), Ok(f32::INFINITY));
        assert_eq!(evaluate_scalar_alu(&state, &alu(48)), Ok(0.0));
        assert_eq!(evaluate_scalar_alu(&state, &alu(49)), Ok(1.0));
        assert_eq!(evaluate_scalar_alu(&state, &alu(20)), Ok(f32::MAX));
        assert_eq!(evaluate_scalar_alu(&state, &alu(21)), Ok(0.0));
    }

    #[test]
    fn previous_scalar_chains_add_mul_sub_and_retain() {
        let mut registers = ShaderRegisterFile::default();
        registers.temporary[1] = [2.0, 0.0, 0.0, 3.0];
        let mut previous = PreviousScalar::default();
        let initial = previous;
        assert_eq!(
            evaluate_scalar_with_previous(&registers, &alu(1), &mut previous),
            Err(ScalarAluError::PreviousScalarUnavailable)
        );
        assert_eq!(previous, initial);
        assert_eq!(
            evaluate_scalar_with_previous(&registers, &alu(0), &mut previous),
            Ok(5.0)
        );
        assert_eq!(previous.value, Some(5.0));
        assert_eq!(
            evaluate_scalar_with_previous(&registers, &alu(1), &mut previous),
            Ok(8.0)
        );
        assert_eq!(
            evaluate_scalar_with_previous(&registers, &alu(3), &mut previous),
            Ok(24.0)
        );
        assert_eq!(
            evaluate_scalar_with_previous(&registers, &alu(26), &mut previous),
            Ok(-21.0)
        );
        assert_eq!(
            evaluate_scalar_with_previous(&registers, &alu(50), &mut previous),
            Ok(-21.0)
        );
        assert_eq!(previous.value, Some(-21.0));
    }

    #[test]
    fn prior_scalar_and_registers_remain_intact_when_source_fails() {
        let mut registers = ShaderRegisterFile::default();
        registers.temporary[3] = [8.0; 4];
        let snapshot = registers.clone();
        let mut previous = PreviousScalar { value: Some(7.0) };
        let mut op = alu(1);
        op.sources[2].temporary_relative = true;
        assert_eq!(
            evaluate_scalar_with_previous_in_registers(&mut registers, &op, &mut previous),
            Err(ScalarAluError::RelativeAddressing)
        );
        assert_eq!(registers, snapshot);
        assert_eq!(previous.value, Some(7.0));
        op.sources[2].temporary_relative = false;
        op.scalar_mask = 0b0101;
        evaluate_scalar_with_previous_in_registers(&mut registers, &op, &mut previous).unwrap();
        assert_eq!(registers.temporary[3], [7.0, 8.0, 7.0, 8.0]);
        assert_eq!(previous.value, Some(7.0));
    }

    #[test]
    fn maxas_and_flooras_produce_checked_signed_a0() {
        let mut registers = ShaderRegisterFile::default();
        registers.temporary[1] = [1.0, 0.0, 0.0, 2.6];
        let mut ps = PreviousScalar::default();
        let mut p0 = ScalarPredicate::default();
        let mut address = ShaderAddressRegisters::default();
        assert_eq!(
            evaluate_scalar_with_address(&registers, &alu(23), &mut ps, &mut p0, &mut address),
            Ok(2.6)
        );
        assert_eq!(address.a0, Some(3));
        assert_eq!(ps.value, Some(2.6));
        assert_eq!(
            evaluate_scalar_with_address(&registers, &alu(24), &mut ps, &mut p0, &mut address),
            Ok(2.6)
        );
        assert_eq!(address.a0, Some(2));
        registers.temporary[1][3] = -500.0;
        evaluate_scalar_with_address(&registers, &alu(24), &mut ps, &mut p0, &mut address).unwrap();
        assert_eq!(address.a0, Some(0));
    }

    #[test]
    fn predicate_comparisons_follow_canary_zero_and_nonzero_rules() {
        let mut registers = ShaderRegisterFile::default();
        let mut previous = PreviousScalar::default();
        let mut predicate = ScalarPredicate::default();
        for (source, opcode, expected_value, expected_p0) in [
            (0.0, 27, 0.0, true),
            (3.0, 27, 1.0, false),
            (3.0, 28, 0.0, true),
            (-1.0, 29, 1.0, false),
            (2.0, 29, 0.0, true),
            (-1.0, 30, 1.0, false),
            (0.0, 30, 0.0, true),
            (0.0, 34, 0.0, true),
            (2.0, 34, 2.0, false),
        ] {
            registers.temporary[1][3] = source;
            assert_eq!(
                evaluate_scalar_with_predicate(
                    &registers,
                    &alu(opcode),
                    &mut previous,
                    &mut predicate
                ),
                Ok(expected_value)
            );
            assert_eq!(predicate.value, Some(expected_p0));
            assert_eq!(previous.value, Some(expected_value));
        }
    }

    #[test]
    fn predicate_counter_ops_and_clear_modify_state() {
        let mut registers = ShaderRegisterFile::default();
        let mut previous = PreviousScalar::default();
        let mut predicate = ScalarPredicate::default();
        for (input, opcode, result, flag) in [
            (1.0, 31, 0.0, true),
            (0.0, 31, 1.0, false),
            (4.0, 31, 4.0, false),
            (1.0, 32, 0.0, true),
            (3.0, 32, 2.0, false),
        ] {
            registers.temporary[1][3] = input;
            assert_eq!(
                evaluate_scalar_with_predicate(
                    &registers,
                    &alu(opcode),
                    &mut previous,
                    &mut predicate
                ),
                Ok(result)
            );
            assert_eq!(predicate.value, Some(flag));
        }
        let mut clear = alu(33);
        clear.sources[2].temporary_relative = true;
        // CLEAR does not read an operand and must reset the predicate.
        assert_eq!(
            evaluate_scalar_with_predicate(&registers, &clear, &mut previous, &mut predicate),
            Ok(f32::MAX)
        );
        assert_eq!(predicate.value, Some(false));
    }

    #[test]
    fn predicate_state_is_transactional_on_invalid_input() {
        let mut registers = ShaderRegisterFile::default();
        registers.temporary[3] = [7.0; 4];
        let baseline = registers.clone();
        let mut previous = PreviousScalar { value: Some(9.0) };
        let mut predicate = ScalarPredicate { value: Some(true) };
        let mut operation = alu(27);
        operation.sources[2].temporary_relative = true;
        assert_eq!(
            evaluate_scalar_with_predicate_in_registers(
                &mut registers,
                &operation,
                &mut previous,
                &mut predicate
            ),
            Err(ScalarAluError::RelativeAddressing)
        );
        assert_eq!(registers, baseline);
        assert_eq!(previous.value, Some(9.0));
        assert_eq!(predicate.value, Some(true));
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
        op.sources[2].temporary_relative = true;
        assert_eq!(
            evaluate_scalar_alu_in_registers(&mut state, &op),
            Err(ScalarAluError::RelativeAddressing)
        );
        assert_eq!(state, old);
    }
}
