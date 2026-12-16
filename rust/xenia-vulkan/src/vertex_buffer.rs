//! Host-visible coherent Vulkan vertex buffer for the reference Xenos position stream.
//! Upload is not a guest draw and never completes PM4 or signals a guest fence.

use crate::vertex_position_stream::{
    POSITION_STRIDE_BYTES, VertexPositionStreamError, encode_vertex_positions,
};
use crate::vertex_shader_reference::VertexReferenceResult;
use crate::{VulkanBackend, select_memory_type};
use ash::vk;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VertexBufferUploadError {
    InvalidStream(VertexPositionStreamError),
    EmptyStream,
    BufferCreation(vk::Result),
    NoHostVisibleVertexMemory,
    MemoryAllocation(vk::Result),
    MemoryBinding(vk::Result),
    MemoryMapping(vk::Result),
    DeviceWait(vk::Result),
}

pub(crate) struct VertexPositionBuffer {
    pub(crate) buffer: vk::Buffer,
    pub(crate) memory: vk::DeviceMemory,
    pub(crate) byte_len: usize,
}

impl VulkanBackend {
    /// Upload evaluated clip-space exports to a real Vulkan VERTEX_BUFFER.
    /// The resource remains alive until replaced or the backend is dropped.
    /// Position order, including repeated guest indices, is preserved.
    pub fn upload_vertex_positions(
        &mut self,
        vertices: &[VertexReferenceResult],
    ) -> Result<usize, VertexBufferUploadError> {
        let bytes =
            encode_vertex_positions(vertices).map_err(VertexBufferUploadError::InvalidStream)?;
        self.upload_position_bytes(&bytes)
    }

    /// Accept only complete packed vec4 positions. This is an internal upload
    /// boundary; public callers must use validated reference VS exports.
    pub(crate) fn upload_position_bytes(
        &mut self,
        bytes: &[u8],
    ) -> Result<usize, VertexBufferUploadError> {
        self.upload_vertex_stream_bytes(bytes, POSITION_STRIDE_BYTES)
    }

    /// Upload a validated interleaved guest vertex stream. Attribute layout is
    /// supplied by the pipeline; this boundary validates only complete strides.
    pub(crate) fn upload_interleaved_vertex_bytes(
        &mut self,
        bytes: &[u8],
        stride: usize,
    ) -> Result<usize, VertexBufferUploadError> {
        self.upload_vertex_stream_bytes(bytes, stride)
    }

    fn upload_vertex_stream_bytes(
        &mut self,
        bytes: &[u8],
        stride: usize,
    ) -> Result<usize, VertexBufferUploadError> {
        let count = validate_vertex_stream(bytes, stride)?;
        let device = self.device.as_ref().expect("Vulkan device initialized");
        let create = vk::BufferCreateInfo::default()
            .size(bytes.len() as vk::DeviceSize)
            .usage(vk::BufferUsageFlags::VERTEX_BUFFER)
            .sharing_mode(vk::SharingMode::EXCLUSIVE);
        // SAFETY: valid buffer create info and a live logical device.
        let buffer = unsafe { device.create_buffer(&create, None) }
            .map_err(VertexBufferUploadError::BufferCreation)?;
        // SAFETY: buffer is owned by the same logical device.
        let requirements = unsafe { device.get_buffer_memory_requirements(buffer) };
        let properties = unsafe {
            self.instance
                .get_physical_device_memory_properties(self.physical_device)
        };
        let Some(memory_type_index) = select_memory_type(
            &properties,
            requirements.memory_type_bits,
            vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
        ) else {
            unsafe { device.destroy_buffer(buffer, None) };
            return Err(VertexBufferUploadError::NoHostVisibleVertexMemory);
        };
        let allocate = vk::MemoryAllocateInfo::default()
            .allocation_size(requirements.size)
            .memory_type_index(memory_type_index);
        // SAFETY: memory requirements and type mask were queried for this buffer.
        let memory = match unsafe { device.allocate_memory(&allocate, None) } {
            Ok(memory) => memory,
            Err(error) => {
                unsafe { device.destroy_buffer(buffer, None) };
                return Err(VertexBufferUploadError::MemoryAllocation(error));
            }
        };
        // SAFETY: allocation matches buffer size, alignment and memory type.
        if let Err(error) = unsafe { device.bind_buffer_memory(buffer, memory, 0) } {
            unsafe {
                device.destroy_buffer(buffer, None);
                device.free_memory(memory, None);
            }
            return Err(VertexBufferUploadError::MemoryBinding(error));
        }
        // SAFETY: selected memory is HOST_VISIBLE and allocation is at least bytes.len().
        let mapped = match unsafe {
            device.map_memory(memory, 0, bytes.len() as u64, vk::MemoryMapFlags::empty())
        } {
            Ok(mapped) => mapped,
            Err(error) => {
                unsafe {
                    device.destroy_buffer(buffer, None);
                    device.free_memory(memory, None);
                }
                return Err(VertexBufferUploadError::MemoryMapping(error));
            }
        };
        // SAFETY: valid non-overlapping mapped destination, and coherent host memory
        // makes the written bytes visible to subsequent queue submissions.
        unsafe {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), mapped.cast::<u8>(), bytes.len());
            device.unmap_memory(memory);
        }
        // Wait before replacing an existing buffer that a future draw may use.
        if let Err(error) = unsafe { device.device_wait_idle() } {
            unsafe {
                device.destroy_buffer(buffer, None);
                device.free_memory(memory, None);
            }
            return Err(VertexBufferUploadError::DeviceWait(error));
        }
        if let Some(previous) = self.vertex_position_buffer.take() {
            unsafe {
                device.destroy_buffer(previous.buffer, None);
                device.free_memory(previous.memory, None);
            }
        }
        self.vertex_position_buffer = Some(VertexPositionBuffer {
            buffer,
            memory,
            byte_len: bytes.len(),
        });
        Ok(count)
    }

    /// Metadata only; does not imply a vertex shader or draw was executed.
    pub fn uploaded_position_buffer_size(&self) -> Option<usize> {
        self.vertex_position_buffer
            .as_ref()
            .map(|resource| resource.byte_len)
    }
}

fn validate_vertex_stream(bytes: &[u8], stride: usize) -> Result<usize, VertexBufferUploadError> {
    if stride == 0 || bytes.is_empty() || bytes.len() % stride != 0 {
        Err(VertexBufferUploadError::EmptyStream)
    } else {
        Ok(bytes.len() / stride)
    }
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
        exports.slots[62] = position;
        VertexReferenceResult {
            vertex_index: index,
            registers: ShaderRegisterFile::default(),
            exports,
            predicate: ScalarPredicate::default(),
            address: ShaderAddressRegisters::default(),
        }
    }

    #[test]
    fn rejects_empty_and_incomplete_stream_without_gpu_access() {
        // Validation must happen before Vulkan handle access.
        assert_eq!(
            validate_vertex_stream(&[], POSITION_STRIDE_BYTES),
            Err(VertexBufferUploadError::EmptyStream)
        );
        assert_eq!(
            validate_vertex_stream(&[0; 15], POSITION_STRIDE_BYTES),
            Err(VertexBufferUploadError::EmptyStream)
        );
        assert_eq!(
            validate_vertex_stream(&[0; 32], POSITION_STRIDE_BYTES),
            Ok(2)
        );
    }

    #[test]
    fn reference_export_rejects_missing_and_nonfinite_positions() {
        assert_eq!(
            encode_vertex_positions(&[vertex(5, None)]),
            Err(VertexPositionStreamError::MissingPositionExport { vertex_index: 5 })
        );
        assert_eq!(
            encode_vertex_positions(&[vertex(7, Some([0.0, f32::INFINITY, 0.0, 1.0]))]),
            Err(VertexPositionStreamError::NonFinitePosition {
                vertex_index: 7,
                component: 1
            })
        );
    }

    #[test]
    fn native_buffer_upload_when_vulkan_is_available() {
        let Ok(mut backend) = VulkanBackend::new() else {
            // CI without a Vulkan loader/device cannot validate native GPU execution.
            return;
        };
        let vertices = [
            vertex(3, Some([1.0, 2.0, 3.0, 1.0])),
            vertex(3, Some([1.0, 2.0, 3.0, 1.0])),
        ];
        assert_eq!(backend.upload_vertex_positions(&vertices), Ok(2));
        assert_eq!(backend.uploaded_position_buffer_size(), Some(32));
        assert_eq!(
            backend.upload_vertex_positions(&[vertex(9, None)]),
            Err(VertexBufferUploadError::InvalidStream(
                VertexPositionStreamError::MissingPositionExport { vertex_index: 9 }
            ))
        );
        assert_eq!(backend.uploaded_position_buffer_size(), Some(32));
        assert_eq!(
            backend.upload_vertex_positions(&[vertex(1, Some([0.0, 0.0, 0.0, 1.0]))]),
            Ok(1)
        );
        assert_eq!(backend.uploaded_position_buffer_size(), Some(16));
    }
}
