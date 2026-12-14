//! Fail-closed CPU reference for a subset of Xenos ALU exports.
//!
//! Canary ucode.h: vector and scalar export masks share vector_dest.
//! A vector mask with no scalar co-issue selects vector output; when
//! scalar_dest_rel is set, unselected components are constant zero.
//! Mixed scalar/vector exports and predication are deliberately rejected.

use crate::shader::{
    AluOperands, RegisterAluError, ShaderRegisterFile,
    evaluate_vector_alu_in_registers,
};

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
    ScalarCoissueUnsupported,
    UninitializedPartialExport(u8),
    Alu(RegisterAluError),
}

/// Evaluate the vector-only export subset without mutating the input register
/// file. A new partial export without a prior value or explicit zero-fill is
/// refused, rather than treating uninitialized components as zeros.
pub fn evaluate_vector_export(
    input: &ShaderRegisterFile,
    exports: &mut VertexExportFile,
    alu: &AluOperands,
) -> Result<(), VertexExportError> {
    if !alu.export {
        return Err(VertexExportError::NotAnExport);
    }
    if alu.vector_destination_relative {
        return Err(VertexExportError::RelativeDestination);
    }
    if alu.scalar_mask != 0 {
        return Err(VertexExportError::ScalarCoissueUnsupported);
    }
    let destination = usize::from(alu.vector_destination);
    let old = exports.slots[destination];
    if old.is_none() && !alu.scalar_destination_relative && alu.vector_mask != 0b1111 {
        return Err(VertexExportError::UninitializedPartialExport(
            alu.vector_destination,
        ));
    }
    let initial = if alu.scalar_destination_relative {
        [0.0_f32; 4]
    } else {
        old.unwrap_or([0.0_f32; 4])
    };
    // Reuse the already tested register resolver / vector-ALU evaluator.
    // The temporary destination is a scratch register, not a guest write.
    let mut scratch = input.clone();
    let mut operation = *alu;
    operation.export = false;
    let scratch_destination = (0_u8..64)
        .find(|index| {
            !operation
                .sources
                .iter()
                .any(|source| source.is_temporary && source.register == *index)
        })
        .expect("three operands cannot occupy every temporary register");
    operation.vector_destination = scratch_destination;
    scratch.temporary[usize::from(scratch_destination)] = initial;
    evaluate_vector_alu_in_registers(&mut scratch, &operation)
        .map_err(VertexExportError::Alu)?;
    exports.slots[destination] = Some(scratch.temporary[usize::from(scratch_destination)]);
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
        let w2 = (1 << 31) | (1 << 30) | (1 << 16) | (1 << 8);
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
        evaluate_vector_export(&registers, &mut exports, &export_alu(0b0101, false))
            .unwrap();
        assert_eq!(exports.slots[2], Some([2.0, 10.0, 6.0, 10.0]));
        evaluate_vector_export(&registers, &mut exports, &export_alu(0b0101, true))
            .unwrap();
        assert_eq!(exports.slots[2], Some([2.0, 0.0, 6.0, 0.0]));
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
        assert_eq!(
            evaluate_vector_export(&registers, &mut exports, &alu),
            Err(VertexExportError::ScalarCoissueUnsupported)
        );
        assert_eq!(exports.slots[2], None);
    }
}
