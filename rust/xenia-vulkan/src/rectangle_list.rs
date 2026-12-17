//! CPU reference for Xenos RECTANGLE_LIST expansion.
//!
//! A guest rectangle is described by three guest vertices. The host fallback
//! expands it to a four-vertex triangle strip. The first strip vertex is the
//! guest vertex opposite the longest edge (measured after host clip-space
//! conversion); the fourth vertex is v1 - v0 + v2. This module only prepares
//! and validates the reference geometry. It does not submit Vulkan work or
//! authorize PM4 retirement.

use crate::shader_exports::VertexExportFile;

const POSITION_EXPORT: usize = 62;
const INTERPOLATOR_COUNT: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RectangleListExpansionError {
    InvalidHostPosition,
    MissingPosition(u8),
    UnsupportedPosition,
    PartialInterpolator(u8),
    UnsupportedExportSlot(u8),
    NonFiniteExpandedValue,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RectangleListStrip {
    /// Guest vertex indices in the order used for the first three strip
    /// vertices. The fourth vertex is the parallelogram completion.
    pub guest_vertex_order: [usize; 3],
    pub vertices: [VertexExportFile; 4],
}

/// Expand one guest RECTANGLE_LIST primitive.
///
/// `host_clip_xy` must contain the three guest positions after the same
/// clip-space conversion used by the host raster path. Supplying these
/// separately avoids guessing viewport, NDC scale, or W handling here.
/// This first implementation intentionally accepts only the already-proven
/// narrow position form z=0, w=1; unsupported position forms fail closed.
pub fn expand_rectangle_list(
    guest_exports: &[VertexExportFile; 3],
    host_clip_xy: [[f32; 2]; 3],
) -> Result<RectangleListStrip, RectangleListExpansionError> {
    if host_clip_xy
        .iter()
        .flatten()
        .any(|component| !component.is_finite())
    {
        return Err(RectangleListExpansionError::InvalidHostPosition);
    }

    let mut guest_positions = [[0.0_f32; 4]; 3];
    for (index, exports) in guest_exports.iter().enumerate() {
        let position = exports.slots[POSITION_EXPORT]
            .ok_or(RectangleListExpansionError::MissingPosition(index as u8))?;
        if !position.iter().all(|component| component.is_finite()) {
            return Err(RectangleListExpansionError::InvalidHostPosition);
        }
        if position[2] != 0.0 || position[3] != 1.0 {
            return Err(RectangleListExpansionError::UnsupportedPosition);
        }
        guest_positions[index] = position;

        for (slot, value) in exports.slots.iter().enumerate().skip(16) {
            if slot != POSITION_EXPORT && value.is_some() {
                return Err(RectangleListExpansionError::UnsupportedExportSlot(
                    slot as u8,
                ));
            }
        }
    }

    // Match the Xenia fallback: edge_lengths[i] is the edge opposite guest
    // vertex i. Strict comparisons preserve its deterministic tie behavior.
    let edge_length_squared = [
        squared_distance(host_clip_xy[1], host_clip_xy[2]),
        squared_distance(host_clip_xy[2], host_clip_xy[0]),
        squared_distance(host_clip_xy[0], host_clip_xy[1]),
    ];
    let first = if edge_length_squared[0] > edge_length_squared[1]
        && edge_length_squared[0] > edge_length_squared[2]
    {
        0
    } else if edge_length_squared[1] > edge_length_squared[2] {
        1
    } else {
        2
    };
    let order = [first, (first + 1) % 3, (first + 2) % 3];

    let mut vertices = std::array::from_fn(|_| VertexExportFile::default());
    for strip_vertex in 0..3 {
        vertices[strip_vertex] = guest_exports[order[strip_vertex]].clone();
    }

    let p0 = guest_positions[order[0]];
    let p1 = guest_positions[order[1]];
    let p2 = guest_positions[order[2]];
    let fourth_position = parallelogram_completion(p0, p1, p2);
    if !fourth_position
        .iter()
        .all(|component| component.is_finite())
    {
        return Err(RectangleListExpansionError::NonFiniteExpandedValue);
    }
    vertices[3].slots[POSITION_EXPORT] = Some(fourth_position);

    for slot in 0..INTERPOLATOR_COUNT {
        let values = [
            guest_exports[order[0]].slots[slot],
            guest_exports[order[1]].slots[slot],
            guest_exports[order[2]].slots[slot],
        ];
        match values {
            [None, None, None] => {}
            [Some(v0), Some(v1), Some(v2)] => {
                let expanded = parallelogram_completion(v0, v1, v2);
                if !expanded.iter().all(|component| component.is_finite()) {
                    return Err(RectangleListExpansionError::NonFiniteExpandedValue);
                }
                vertices[3].slots[slot] = Some(expanded);
            }
            _ => {
                return Err(RectangleListExpansionError::PartialInterpolator(slot as u8));
            }
        }
    }

    Ok(RectangleListStrip {
        guest_vertex_order: order,
        vertices,
    })
}

fn squared_distance(a: [f32; 2], b: [f32; 2]) -> f64 {
    // Convert before subtracting: finite f32 coordinates can have a
    // difference or squared distance outside the f32 range. f64 safely
    // represents the full squared-distance range of finite f32 inputs.
    let x = f64::from(b[0]) - f64::from(a[0]);
    let y = f64::from(b[1]) - f64::from(a[1]);
    x * x + y * y
}

fn parallelogram_completion(v0: [f32; 4], v1: [f32; 4], v2: [f32; 4]) -> [f32; 4] {
    std::array::from_fn(|lane| (v1[lane] - v0[lane]) + v2[lane])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exports(position: [f32; 4], interpolator: Option<[f32; 4]>) -> VertexExportFile {
        let mut result = VertexExportFile::default();
        result.slots[POSITION_EXPORT] = Some(position);
        result.slots[0] = interpolator;
        result
    }

    #[test]
    fn expands_three_guest_vertices_and_interpolators_to_four_strip_vertices() {
        let guest = [
            exports([0.0, 0.0, 0.0, 1.0], Some([1.0, 2.0, 3.0, 4.0])),
            exports([4.0, 0.0, 0.0, 1.0], Some([5.0, 6.0, 7.0, 8.0])),
            exports([0.0, 3.0, 0.0, 1.0], Some([9.0, 10.0, 11.0, 12.0])),
        ];
        let expanded = expand_rectangle_list(&guest, [[0.0, 0.0], [4.0, 0.0], [0.0, 3.0]]).unwrap();

        assert_eq!(expanded.guest_vertex_order, [0, 1, 2]);
        assert_eq!(
            expanded.vertices[3].slots[POSITION_EXPORT],
            Some([4.0, 3.0, 0.0, 1.0])
        );
        assert_eq!(
            expanded.vertices[3].slots[0],
            Some([13.0, 14.0, 15.0, 16.0])
        );
        assert_eq!(
            expanded.vertices[0].slots[POSITION_EXPORT],
            guest[0].slots[POSITION_EXPORT]
        );
    }

    #[test]
    fn chooses_the_guest_vertex_opposite_the_longest_edge() {
        let guest = [
            exports([0.0, 0.0, 0.0, 1.0], None),
            exports([2.5, 0.1, 0.0, 1.0], None),
            exports([5.0, 0.0, 0.0, 1.0], None),
        ];
        let expanded = expand_rectangle_list(&guest, [[0.0, 0.0], [2.5, 0.1], [5.0, 0.0]]).unwrap();
        assert_eq!(expanded.guest_vertex_order, [1, 2, 0]);
        assert_eq!(
            expanded.vertices[3].slots[POSITION_EXPORT],
            Some([2.5, -0.1, 0.0, 1.0])
        );
    }

    #[test]
    fn longest_edge_comparison_does_not_overflow_for_finite_f32_coordinates() {
        let guest = [
            exports([0.0, 0.0, 0.0, 1.0], None),
            exports([1.0, 0.0, 0.0, 1.0], None),
            exports([0.0, 1.0, 0.0, 1.0], None),
        ];
        let expanded = expand_rectangle_list(
            &guest,
            [
                [-f32::MAX, 0.0],
                [f32::MAX, 0.0],
                [0.0, 1.0],
            ],
        )
        .expect("finite coordinates must remain comparable without f32 overflow");

        // The edge between vertices 0 and 1 is longest, so its opposite
        // vertex (2) is the first strip vertex.
        assert_eq!(expanded.guest_vertex_order, [2, 0, 1]);
    }

    #[test]
    fn rejects_nonfinite_host_coordinates_and_unsupported_clip_position() {
        let guest = [
            exports([0.0, 0.0, 0.0, 1.0], None),
            exports([1.0, 0.0, 0.0, 1.0], None),
            exports([0.0, 1.0, 0.0, 1.0], None),
        ];
        assert_eq!(
            expand_rectangle_list(&guest, [[0.0, 0.0], [f32::NAN, 0.0], [0.0, 1.0]]),
            Err(RectangleListExpansionError::InvalidHostPosition)
        );
        let mut invalid = guest.clone();
        invalid[1].slots[POSITION_EXPORT] = Some([1.0, 0.0, 0.5, 1.0]);
        assert_eq!(
            expand_rectangle_list(&invalid, [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]]),
            Err(RectangleListExpansionError::UnsupportedPosition)
        );
    }

    #[test]
    fn rejects_missing_position_partial_interpolators_and_other_exports() {
        let mut missing = [
            exports([0.0, 0.0, 0.0, 1.0], None),
            exports([1.0, 0.0, 0.0, 1.0], None),
            exports([0.0, 1.0, 0.0, 1.0], None),
        ];
        missing[1].slots[POSITION_EXPORT] = None;
        assert_eq!(
            expand_rectangle_list(&missing, [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]]),
            Err(RectangleListExpansionError::MissingPosition(1))
        );

        let partial = [
            exports([0.0, 0.0, 0.0, 1.0], Some([1.0; 4])),
            exports([1.0, 0.0, 0.0, 1.0], None),
            exports([0.0, 1.0, 0.0, 1.0], Some([2.0; 4])),
        ];
        assert_eq!(
            expand_rectangle_list(&partial, [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]]),
            Err(RectangleListExpansionError::PartialInterpolator(0))
        );

        let mut other_export = missing;
        other_export[1].slots[POSITION_EXPORT] = Some([1.0, 0.0, 0.0, 1.0]);
        other_export[1].slots[20] = Some([1.0; 4]);
        assert_eq!(
            expand_rectangle_list(&other_export, [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]]),
            Err(RectangleListExpansionError::UnsupportedExportSlot(20))
        );
    }

    #[test]
    fn rejects_nonfinite_expanded_interpolators() {
        let guest = [
            exports([0.0, 0.0, 0.0, 1.0], Some([-f32::MAX; 4])),
            exports([1.0, 0.0, 0.0, 1.0], Some([f32::MAX; 4])),
            exports([0.0, 1.0, 0.0, 1.0], Some([f32::MAX; 4])),
        ];
        assert_eq!(
            expand_rectangle_list(&guest, [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]]),
            Err(RectangleListExpansionError::NonFiniteExpandedValue)
        );
    }
}
