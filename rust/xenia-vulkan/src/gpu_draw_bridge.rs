//! Serialized Vulkan guest-draw bridge. The host diagnostic path can run a
//! real graphics queue transaction, but the PM4 trait is deliberately closed
//! until guest EDRAM target mappings and completion semantics are implemented.

use crate::VulkanBackend;
use crate::diagnostic_pipeline::DiagnosticDrawError;
use crate::guest_draw_preflight::{GuestDrawPreflightError, prepare_guest_gpu_fetch_triangle};
use std::sync::Mutex;
use xenia_core::{GpuDrawBackend, GpuDrawBackendError, GpuDrawCommand};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuestDiagnosticError {
    Preflight(GuestDrawPreflightError),
    Poisoned,
    Vulkan(DiagnosticDrawError),
}

/// A synchronized ownership boundary suitable for sharing with PM4.
/// VulkanBackend remains exclusively borrowed during upload, recording,
/// queue submission and the wait; no second guest command can interleave.
pub struct SynchronizedVulkanDrawBackend {
    renderer: Mutex<VulkanBackend>,
}

impl SynchronizedVulkanDrawBackend {
    pub fn new(backend: VulkanBackend) -> Self {
        Self {
            renderer: Mutex::new(backend),
        }
    }

    /// Synchronous HOST-ONLY Vulkan diagnostic. This cannot be used as
    /// successful PM4 command completion or guest-frame evidence.
    pub fn draw_guest_triangle_diagnostic(
        &self,
        draw: &GpuDrawCommand,
        vertex_microcode: &[u32],
        pixel_microcode: &[u32],
        indices: &[u32],
        registers: &[u32],
        read_physical: &mut dyn FnMut(u32) -> Option<u32>,
    ) -> Result<(), GuestDiagnosticError> {
        let prepared = prepare_guest_gpu_fetch_triangle(
            draw,
            vertex_microcode,
            pixel_microcode,
            indices,
            registers,
            read_physical,
        )
        .map_err(GuestDiagnosticError::Preflight)?;
        self.renderer
            .lock()
            .map_err(|_| GuestDiagnosticError::Poisoned)?
            .draw_guest_fetch_triangle_diagnostic(&prepared)
            .map_err(GuestDiagnosticError::Vulkan)
    }
}

fn map_preflight_error(error: GuestDrawPreflightError) -> GpuDrawBackendError {
    match error {
        GuestDrawPreflightError::Resource(
            crate::draw_resources::DrawPreparationError::MissingVertexShader
            | crate::draw_resources::DrawPreparationError::MissingPixelShader,
        ) => GpuDrawBackendError::MissingShader,
        GuestDrawPreflightError::UnsupportedPrimitive => GpuDrawBackendError::UnsupportedPrimitive,
        GuestDrawPreflightError::VertexReference(_)
        | GuestDrawPreflightError::InvalidVertexPositions(_)
        | GuestDrawPreflightError::InvalidFetchedData
        | GuestDrawPreflightError::Resource(
            crate::draw_resources::DrawPreparationError::FetchConstant(_),
        ) => GpuDrawBackendError::ResourceUnavailable,
        _ => GpuDrawBackendError::UnsupportedState,
    }
}

impl GpuDrawBackend for SynchronizedVulkanDrawBackend {
    fn execute_draw(
        &self,
        _draw: &GpuDrawCommand,
        _vertex_microcode: &[u32],
        _pixel_microcode: &[u32],
        _indices: &[u32],
        _registers: &[u32],
    ) -> Result<(), GpuDrawBackendError> {
        // No physical memory reader and no guest render target.
        Err(GpuDrawBackendError::UnsupportedState)
    }

    fn execute_draw_with_guest_memory(
        &self,
        draw: &GpuDrawCommand,
        vertex_microcode: &[u32],
        pixel_microcode: &[u32],
        indices: &[u32],
        registers: &[u32],
        read_physical: &mut dyn FnMut(u32) -> Option<u32>,
    ) -> Result<(), GpuDrawBackendError> {
        // Analyze and validate real guest inputs but DO NOT submit to the
        // diagnostic host-only render target. A guest EDRAM target, correct
        // pipeline state and resource visibility are not yet implemented.
        // Returning success here would allow false RPTR/fence advancement.
        prepare_guest_gpu_fetch_triangle(
            draw,
            vertex_microcode,
            pixel_microcode,
            indices,
            registers,
            read_physical,
        )
        .map_err(map_preflight_error)?;
        Err(GpuDrawBackendError::UnsupportedState)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsupported_preflight_maps_to_explicit_pm4_errors() {
        assert_eq!(
            map_preflight_error(GuestDrawPreflightError::UnsupportedPrimitive),
            GpuDrawBackendError::UnsupportedPrimitive
        );
        assert_eq!(
            map_preflight_error(GuestDrawPreflightError::InvalidFetchedData),
            GpuDrawBackendError::ResourceUnavailable
        );
        assert_eq!(
            map_preflight_error(GuestDrawPreflightError::UnsupportedCount),
            GpuDrawBackendError::UnsupportedState
        );
    }

    #[test]
    fn bridge_never_accepts_guest_draw_without_render_target() {
        let Ok(vulkan) = VulkanBackend::new() else {
            return;
        };
        let backend = SynchronizedVulkanDrawBackend::new(vulkan);
        let draw = GpuDrawCommand {
            header_opcode: 0x36,
            raw_initiator: 0,
            primitive_type: 4,
            index_count: 3,
            index_size_bytes: 2,
            major_mode_explicit: false,
            not_end_of_packet: false,
            viz_query_condition: None,
            index_source: xenia_core::gpu::GpuDrawIndexSource::AutoIndex,
        };
        assert_eq!(
            backend.execute_draw(&draw, &[], &[], &[0, 1, 2], &[]),
            Err(GpuDrawBackendError::UnsupportedState)
        );
        assert_ne!(
            backend
                .execute_draw_with_guest_memory(&draw, &[], &[], &[0, 1, 2], &[], &mut |_| None,),
            Ok(())
        );
    }
}
