//! Interleaved Vulkan vertex stream for expanded Xenos RECTANGLE_LIST strips.
//!
//! Each vertex contains clip-space position (export 62) followed by guest
//! interpolators 0..15. Missing interpolators are encoded as zero only when
//! the entire primitive omits that slot; partial exports are rejected by the
//! rectangle expander before reaching this module. The stream is CPU staging,
//! not a Vulkan submission or PM4 completion signal.

use crate::rectangle_list::RectangleListStrip;
use std::ops::Range;

pub const RECTANGLE_LIST_INTERPOLATOR_COUNT: usize = 16;
pub const RECTANGLE_LIST_ATTRIBUTE_COUNT: usize = 1 + RECTANGLE_LIST_INTERPOLATOR_COUNT;
pub const RECTANGLE_LIST_VERTEX_STRIDE_BYTES: usize = RECTANGLE_LIST_ATTRIBUTE_COUNT * 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RectangleListVertexStreamError {
    Empty,
    SizeOverflow,
    MissingPosition {
        strip: usize,
        vertex: usize,
    },
    NonFiniteAttribute {
        strip: usize,
        vertex: usize,
        location: u8,
        component: u8,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RectangleListVertexStream {
    /// Interleaved [position, interpolator0, ..., interpolator15] vec4 values.
    pub bytes: Vec<u8>,
    /// Four-vertex ranges. Each range must be submitted as its own strip draw;
    /// concatenating ranges into one strip would create connector triangles.
    pub strip_ranges: Vec<Range<u32>>,
}

/// Pack all expanded strips into one interleaved upload stream.
///
/// Every range is exactly four vertices. Callers must issue one TRIANGLE_STRIP
/// draw per range (or use a separately validated primitive-restart path).
pub fn encode_rectangle_list_strips(
    strips: &[RectangleListStrip],
) -> Result<RectangleListVertexStream, RectangleListVertexStreamError> {
    if strips.is_empty() {
        return Err(RectangleListVertexStreamError::Empty);
    }
    let vertex_count = strips
        .len()
        .checked_mul(4)
        .ok_or(RectangleListVertexStreamError::SizeOverflow)?;
    let byte_count = vertex_count
        .checked_mul(RECTANGLE_LIST_VERTEX_STRIDE_BYTES)
        .ok_or(RectangleListVertexStreamError::SizeOverflow)?;
    let mut bytes = Vec::with_capacity(byte_count);
    let mut strip_ranges = Vec::with_capacity(strips.len());

    for (strip_index, strip) in strips.iter().enumerate() {
        let first = u32::try_from(strip_index * 4)
            .map_err(|_| RectangleListVertexStreamError::SizeOverflow)?;
        let end = first
            .checked_add(4)
            .ok_or(RectangleListVertexStreamError::SizeOverflow)?;
        strip_ranges.push(first..end);

        for (vertex_index, exports) in strip.vertices.iter().enumerate() {
            let position =
                exports.slots[62].ok_or(RectangleListVertexStreamError::MissingPosition {
                    strip: strip_index,
                    vertex: vertex_index,
                })?;
            append_vec4(&mut bytes, position, strip_index, vertex_index, 0)?;
            for (location, slot) in exports
                .slots
                .iter()
                .enumerate()
                .take(RECTANGLE_LIST_INTERPOLATOR_COUNT)
            {
                let value = slot.unwrap_or([0.0; 4]);
                append_vec4(
                    &mut bytes,
                    value,
                    strip_index,
                    vertex_index,
                    (location + 1) as u8,
                )?;
            }
        }
    }

    debug_assert_eq!(bytes.len(), byte_count);
    Ok(RectangleListVertexStream {
        bytes,
        strip_ranges,
    })
}

fn append_vec4(
    output: &mut Vec<u8>,
    value: [f32; 4],
    strip: usize,
    vertex: usize,
    location: u8,
) -> Result<(), RectangleListVertexStreamError> {
    for (component, lane) in value.into_iter().enumerate() {
        if !lane.is_finite() {
            return Err(RectangleListVertexStreamError::NonFiniteAttribute {
                strip,
                vertex,
                location,
                component: component as u8,
            });
        }
        output.extend_from_slice(&lane.to_le_bytes());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shader_exports::VertexExportFile;

    fn strip() -> RectangleListStrip {
        let vertices = std::array::from_fn(|index| {
            let mut exports = VertexExportFile::default();
            exports.slots[62] = Some([index as f32, 2.0, 0.0, 1.0]);
            exports.slots[0] = Some([10.0 + index as f32, 11.0, 12.0, 13.0]);
            exports.slots[15] = Some([20.0 + index as f32, 21.0, 22.0, 23.0]);
            exports
        });
        RectangleListStrip {
            guest_vertex_order: [0, 1, 2],
            vertices,
        }
    }

    fn read_vec4(bytes: &[u8], vertex: usize, location: usize) -> [f32; 4] {
        let start = vertex * RECTANGLE_LIST_VERTEX_STRIDE_BYTES + location * 16;
        std::array::from_fn(|lane| {
            let offset = start + lane * 4;
            f32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
        })
    }

    #[test]
    fn packs_position_and_all_interpolators_in_stable_locations() {
        let encoded = encode_rectangle_list_strips(&[strip()]).unwrap();
        assert_eq!(encoded.bytes.len(), 4 * RECTANGLE_LIST_VERTEX_STRIDE_BYTES);
        assert_eq!(encoded.strip_ranges.len(), 1);
        assert_eq!(encoded.strip_ranges[0].start, 0);
        assert_eq!(encoded.strip_ranges[0].end, 4);
        assert_eq!(read_vec4(&encoded.bytes, 2, 0), [2.0, 2.0, 0.0, 1.0]);
        assert_eq!(read_vec4(&encoded.bytes, 2, 1), [12.0, 11.0, 12.0, 13.0]);
        assert_eq!(read_vec4(&encoded.bytes, 2, 16), [22.0, 21.0, 22.0, 23.0]);
        assert_eq!(read_vec4(&encoded.bytes, 2, 8), [0.0; 4]);
    }

    #[test]
    fn keeps_each_rectangle_in_an_independent_strip_range() {
        let encoded = encode_rectangle_list_strips(&[strip(), strip()]).unwrap();
        assert_eq!(encoded.strip_ranges, [0..4, 4..8]);
        assert_eq!(encoded.bytes.len(), 8 * RECTANGLE_LIST_VERTEX_STRIDE_BYTES);
    }

    #[test]
    fn rejects_missing_position_and_nonfinite_interpolator() {
        let mut missing = strip();
        missing.vertices[1].slots[62] = None;
        assert_eq!(
            encode_rectangle_list_strips(&[missing]),
            Err(RectangleListVertexStreamError::MissingPosition {
                strip: 0,
                vertex: 1
            })
        );

        let mut invalid = strip();
        invalid.vertices[3].slots[7] = Some([0.0, f32::NAN, 0.0, 1.0]);
        assert_eq!(
            encode_rectangle_list_strips(&[invalid]),
            Err(RectangleListVertexStreamError::NonFiniteAttribute {
                strip: 0,
                vertex: 3,
                location: 8,
                component: 1
            })
        );
    }

    #[test]
    fn rejects_empty_stream() {
        assert_eq!(
            encode_rectangle_list_strips(&[]),
            Err(RectangleListVertexStreamError::Empty)
        );
    }
}
