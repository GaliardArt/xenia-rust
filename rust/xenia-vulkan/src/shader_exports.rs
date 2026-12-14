//! Fail-closed CPU reference for a subset of Xenos ALU exports.
//!
//! Canary ucode.h: vector and scalar export masks share vector_dest.
//! A vector mask with no scalar co-issue selects vector output; when
//! scalar_dest_rel is set, unselected components are constant zero.
//! Mixed scalar/vector exports and predication are deliberately rejected.

use crate::scalar_alu::{
    PreviousScalar, ScalarAluError, ScalarPredicate, evaluate_scalar_alu,
    evaluate_scalar_with_address, evaluate_scalar_with_previous,
};
use crate::shader::{
    AluOperands, RegisterAluError, ShaderRegisterFile, evaluate_vector_alu_in_registers,
};
use crate::shader_addressing::ShaderAddressRegisters;

#[derive(Clone, Debug, PartialEq)]
pub struct VertexExportFile {
    pub slots: [Option<[f32; 4]>; 64],
}

impl Default for VertexExportFile {
    fn default() -> Self {
        Self { slots: [None; 64] }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VertexExportError {
    NotAnExport,
    RelativeDestination,
    Scalar(ScalarAluError),
    UninitializedPartialExport(u8),
    Alu(RegisterAluError),
}

/// Combine vector and scalar output masks using Canary's AluInstruction
/// export rules. Overlap writes constant 1; unclaimed lanes optionally fill
/// with zero. Each operation reads from the same original register snapshot.
/// Export state is updated only after every required operation succeeds.
pub fn evaluate_vector_export(
    input: &ShaderRegisterFile,
    exports: &mut VertexExportFile,
    alu: &AluOperands,
) -> Result<(), VertexExportError> {
    evaluate_vector_export_impl(input, exports, alu, None, None, None)
}

/// Execute vector/scalar exports sharing the same previous-scalar state as
/// standalone scalar ALU operations in the reference shader executor.
pub fn evaluate_vector_export_with_previous(
    input: &ShaderRegisterFile,
    exports: &mut VertexExportFile,
    alu: &AluOperands,
    previous: &mut PreviousScalar,
) -> Result<(), VertexExportError> {
    evaluate_vector_export_impl(input, exports, alu, Some(previous), None, None)
}

/// Stateful vector/scalar export path for the checked CPU ALU executor.
/// a0, p0, ps and export buffers are committed only after successful
/// evaluation of every co-issued operation.
pub fn evaluate_vector_export_with_state(
    input: &ShaderRegisterFile,
    exports: &mut VertexExportFile,
    alu: &AluOperands,
    previous: &mut PreviousScalar,
    predicate: &mut ScalarPredicate,
    address: &mut ShaderAddressRegisters,
) -> Result<(), VertexExportError> {
    let mut pending_exports = exports.clone();
    let mut pending_previous = *previous;
    let mut pending_predicate = *predicate;
    let mut pending_address = *address;
    evaluate_vector_export_impl(
        input,
        &mut pending_exports,
        alu,
        Some(&mut pending_previous),
        Some(&mut pending_predicate),
        Some(&mut pending_address),
    )?;
    *exports = pending_exports;
    *previous = pending_previous;
    *predicate = pending_predicate;
    *address = pending_address;
    Ok(())
}

fn evaluate_vector_export_impl(
    input: &ShaderRegisterFile,
    exports: &mut VertexExportFile,
    alu: &AluOperands,
    previous: Option<&mut PreviousScalar>,
    predicate: Option<&mut ScalarPredicate>,
    address: Option<&mut ShaderAddressRegisters>,
) -> Result<(), VertexExportError> {
    if !alu.export {
        return Err(VertexExportError::NotAnExport);
    }
    if alu.vector_destination_relative {
        return Err(VertexExportError::RelativeDestination);
    }
    let destination = usize::from(alu.vector_destination);
    let vector_mask = alu.vector_mask & !alu.scalar_mask;
    let scalar_mask = alu.scalar_mask & !alu.vector_mask;
    let constant_one_mask = alu.vector_mask & alu.scalar_mask;
    let written_mask = alu.vector_mask | alu.scalar_mask;
    let old = exports.slots[destination];
    if old.is_none() && !alu.scalar_destination_relative && written_mask != 0b1111 {
        return Err(VertexExportError::UninitializedPartialExport(
            alu.vector_destination,
        ));
    }

    let mut result = if alu.scalar_destination_relative {
        [0.0_f32; 4]
    } else {
        old.unwrap_or([0.0_f32; 4])
    };
    if vector_mask != 0 {
        let mut scratch = input.clone();
        let mut operation = *alu;
        operation.export = false;
        operation.scalar_mask = 0;
        operation.vector_mask = vector_mask;
        // Select a scratch temporary register that cannot alias any ALU
        // input. Source operands continue to use the original snapshot.
        let scratch_destination = (0_u8..64)
            .find(|index| {
                !operation
                    .sources
                    .iter()
                    .any(|source| source.is_temporary && source.register == *index)
            })
            .expect("three operands cannot occupy every temporary register");
        operation.vector_destination = scratch_destination;
        scratch.temporary[usize::from(scratch_destination)] = result;
        evaluate_vector_alu_in_registers(&mut scratch, &operation)
            .map_err(VertexExportError::Alu)?;
        result = scratch.temporary[usize::from(scratch_destination)];
    }
    // Stateful exports update ps even when the scalar mask is empty.
    if scalar_mask != 0 || (predicate.is_some() && alu.scalar_opcode != 50) {
        let value = match (previous, predicate, address) {
            (Some(previous), Some(predicate), Some(address)) => {
                evaluate_scalar_with_address(input, alu, previous, predicate, address)
            }
            (Some(previous), _, _) => evaluate_scalar_with_previous(input, alu, previous),
            _ => evaluate_scalar_alu(input, alu),
        }
        .map_err(VertexExportError::Scalar)?;
        for (component, lane) in result.iter_mut().enumerate() {
            if (scalar_mask & (1 << component)) != 0 {
                *lane = value;
            }
        }
    }
    for (component, lane) in result.iter_mut().enumerate() {
        if (constant_one_mask & (1 << component)) != 0 {
            *lane = 1.0;
        }
    }
    exports.slots[destination] = Some(result);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shader::decode_alu_operands;

    fn export_alu(mask: u32, zero_fill: bool) -> AluOperands {
        let mut w0 = 2 | (1 << 15) | (mask << 16);
        if zero_fill {
            w0 |= 1 << 14;
        }
        let w2 = (1 << 31) | (1 << 30) | (1 << 29) | (1 << 16) | (1 << 8) | 1;
        decode_alu_operands([w0, 0, w2])
    }

    #[test]
    fn exports_vector_result_to_explicit_slot() {
        let mut registers = ShaderRegisterFile::default();
        registers.temporary[1] = [1.0, 2.0, 3.0, 4.0];
        let snapshot = registers.clone();
        let mut exports = VertexExportFile::default();
        evaluate_vector_export(&registers, &mut exports, &export_alu(15, false)).unwrap();
        assert_eq!(exports.slots[2], Some([2.0, 4.0, 6.0, 8.0]));
        assert_eq!(registers, snapshot);
    }

    #[test]
    fn supports_masked_update_and_explicit_zero_fill() {
        let mut registers = ShaderRegisterFile::default();
        registers.temporary[1] = [1.0, 2.0, 3.0, 4.0];
        let mut exports = VertexExportFile::default();
        exports.slots[2] = Some([10.0; 4]);
        evaluate_vector_export(&registers, &mut exports, &export_alu(0b0101, false)).unwrap();
        assert_eq!(exports.slots[2], Some([2.0, 10.0, 6.0, 10.0]));
        evaluate_vector_export(&registers, &mut exports, &export_alu(0b0101, true)).unwrap();
        assert_eq!(exports.slots[2], Some([2.0, 0.0, 6.0, 0.0]));
    }

    #[test]
    fn mixed_vector_scalar_export_uses_disjoint_lanes_and_overlap_constant_one() {
        let mut registers = ShaderRegisterFile::default();
        registers.temporary[1] = [2.0, 3.0, 4.0, 5.0];
        let mut exports = VertexExportFile::default();
        let mut alu = export_alu(0b0101, true);
        alu.scalar_mask = 0b1010;
        alu.scalar_opcode = 0; // ADDs: src3.w + src3.x -> 7
        evaluate_vector_export(&registers, &mut exports, &alu).unwrap();
        assert_eq!(exports.slots[2], Some([4.0, 7.0, 8.0, 7.0]));

        alu.vector_mask = 0b0111;
        alu.scalar_mask = 0b1110; // y and z overlap -> 1
        evaluate_vector_export(&registers, &mut exports, &alu).unwrap();
        assert_eq!(exports.slots[2], Some([4.0, 1.0, 1.0, 7.0]));
    }

    #[test]
    fn mixed_export_consumes_and_updates_previous_scalar() {
        let mut input = ShaderRegisterFile::default();
        input.temporary[1] = [2.0, 0.0, 0.0, 3.0];
        let mut exports = VertexExportFile::default();
        let mut previous = PreviousScalar { value: Some(5.0) };
        let mut operation = export_alu(0b1101, false);
        operation.scalar_mask = 0b0010;
        operation.scalar_opcode = 1;
        evaluate_vector_export_with_previous(&input, &mut exports, &operation, &mut previous)
            .unwrap();
        assert_eq!(exports.slots[2], Some([4.0, 8.0, 0.0, 6.0]));
        assert_eq!(previous.value, Some(8.0));
    }

    #[test]
    fn rejects_unknown_previous_components_and_scalar_coissue_atomically() {
        let registers = ShaderRegisterFile::default();
        let mut exports = VertexExportFile::default();
        assert_eq!(
            evaluate_vector_export(&registers, &mut exports, &export_alu(1, false)),
            Err(VertexExportError::UninitializedPartialExport(2))
        );
        assert_eq!(exports.slots[2], None);
        let mut alu = export_alu(15, false);
        alu.scalar_mask = 1;
        // The Xenos overlap bit exports constant 1, not an ALU result.
        assert_eq!(
            evaluate_vector_export(&registers, &mut exports, &alu),
            Ok(())
        );
        assert_eq!(exports.slots[2], Some([1.0, 0.0, 0.0, 0.0]));
        exports.slots[2] = None;
        alu.vector_mask = 0b1101;
        alu.scalar_mask = 0b0010;
        alu.scalar_opcode = 1; // Previous scalar: explicitly unsupported.
        assert_eq!(
            evaluate_vector_export(&registers, &mut exports, &alu),
            Err(VertexExportError::Scalar(
                ScalarAluError::UnsupportedOpcode(1)
            ))
        );
        assert_eq!(exports.slots[2], None);
    }
}
