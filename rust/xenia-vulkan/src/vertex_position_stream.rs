//! Strict CPU-reference bridge from Xenos vertex position exports to an
//! upload-ready byte stream. No Vulkan resources or guest draws are created.
//!
//! Position export 62 contains clip-space xyzw; do not divide by w or
//! fabricate missing attributes. The stream uses little-endian float32 words,
//! suitable for an R32G32B32A32_SFLOAT vertex attribute after host upload.

use crate::vertex_shader_reference::VertexReferenceResult;

pub const XENOS_POSITION_EXPORT_SLOT: usize = 62;
pub const POSITION_STRIDE_BYTES: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VertexPositionStreamError {
    SizeOverflow,
    MissingPositionExport { vertex_index: u32 },
    NonFinitePosition { vertex_index: u32, component: u8 },
}

/// Preserve the *draw order*, including duplicate indices. The operation is
/// all-or-nothing: no bytes are returned for a partially valid vertex batch.
pub fn encode_vertex_positions(
    vertices: &[VertexReferenceResult],
) -> Result<Vec<u8>, VertexPositionStreamError> {
    let byte_count = vertices
        .len()
        .checked_mul(POSITION_STRIDE_BYTES)
        .ok_or(VertexPositionStreamError::SizeOverflow)?;
    let mut output = Vec::with_capacity(byte_count);
    for vertex in vertices {
        let position = vertex.exports.slots[XENOS_POSITION_EXPORT_SLOT].ok_or(
            VertexPositionStreamError::MissingPositionExport {
                vertex_index: vertex.vertex_index,
            },
        )?;
        for (component, value) in position.into_iter().enumerate() {
            if !value.is_finite() {
                return Err(VertexPositionStreamError::NonFinitePosition {
                    vertex_index: vertex.vertex_index,
                    component: component as u8,
                });
            }
            output.extend_from_slice(&value.to_le_bytes());
        }
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scalar_alu::ScalarPredicate;
    use crate::shader::ShaderRegisterFile;
    use crate::shader_addressing::ShaderAddressRegisters;
    use crate::shader_exports::VertexExportFile;

    fn vertex(index: u32, position: Option<[f32; 4]>) -> VertexReferenceResult {
        let mut exports = VertexExportFile::default();
        exports.slots[XENOS_POSITION_EXPORT_SLOT] = position;
        VertexReferenceResult {
            vertex_index: index,
            registers: ShaderRegisterFile::default(),
            exports,
            predicate: ScalarPredicate::default(),
            address: ShaderAddressRegisters::default(),
        }
    }

    #[test]
    fn packs_guest_clip_positions_in_index_order_with_duplicates() {
        let stream = encode_vertex_positions(&[
            vertex(3, Some([1.0, 2.0, 3.0, 4.0])),
            vertex(1, Some([-1.0, 0.0, 0.5, 1.0])),
            vertex(3, Some([1.0, 2.0, 3.0, 4.0])),
        ])
        .unwrap();
        assert_eq!(stream.len(), POSITION_STRIDE_BYTES * 3);
        for (vertex_number, expected) in [
            [1.0_f32, 2.0, 3.0, 4.0],
            [-1.0, 0.0, 0.5, 1.0],
            [1.0, 2.0, 3.0, 4.0],
        ]
        .into_iter()
        .enumerate()
        {
            for (component, value) in expected.into_iter().enumerate() {
                let offset = vertex_number * POSITION_STRIDE_BYTES + component * 4;
                assert_eq!(&stream[offset..offset + 4], &value.to_le_bytes());
            }
        }
    }

    #[test]
    fn missing_export_is_not_replaced_with_zero_position() {
        assert_eq!(
            encode_vertex_positions(&[
                vertex(2, Some([0.0, 1.0, 0.0, 1.0])),
                vertex(5, None),
            ]),
            Err(VertexPositionStreamError::MissingPositionExport { vertex_index: 5 })
        );
    }

    #[test]
    fn nonfinite_export_fails_closed_without_any_output() {
        assert_eq!(
            encode_vertex_positions(&[
                vertex(1, Some([0.0, 1.0, 0.0, 1.0])),
                vertex(7, Some([0.0, f32::NAN, 0.0, 1.0])),
            ]),
            Err(VertexPositionStreamError::NonFinitePosition {
                vertex_index: 7,
                component: 1,
            })
        );
        assert_eq!(
            encode_vertex_positions(&[vertex(9, Some([f32::INFINITY, 0.0, 0.0, 1.0]))]),
            Err(VertexPositionStreamError::NonFinitePosition {
                vertex_index: 9,
                component: 0,
            })
        );
    }

    #[test]
    fn empty_batch_encodes_as_empty_stream() {
        assert!(encode_vertex_positions(&[]).unwrap().is_empty());
    }
}
