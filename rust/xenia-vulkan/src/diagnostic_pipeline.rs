//! Vulkan 1.0 diagnostic graphics pipeline. This is NOT a Xenos shader translator:
//! fixed-function passthrough of already-evaluated VS positions and opaque white
//! pixel output provide a causal GPU draw/readback proof without retiring PM4.

use crate::{VulkanBackend, vertex_position_stream::POSITION_STRIDE_BYTES};
use ash::{Device, vk};
use std::ops::Range;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiagnosticDrawError {
    MissingTarget,
    PixelTranslation(crate::pixel_spirv::PixelSpirvError),
    VertexTranslation(crate::vertex_spirv::VertexSpirvError),
    InvalidSpirv(crate::spirv_validation::SpirvStructureError),
    InvalidPreparation,
    InvalidVertexShader(crate::vertex_fetch_spirv::VertexFetchSpirvError),
    Upload(crate::vertex_buffer::VertexBufferUploadError),
    MissingVertexBuffer,
    UnsupportedVertexCount,
    ShaderModule(vk::Result),
    Texture(crate::sampled_texture::TextureResourceError),
    RenderPass(vk::Result),
    Framebuffer(vk::Result),
    PipelineLayout(vk::Result),
    GraphicsPipeline(vk::Result),
    CommandAllocation(vk::Result),
    CommandBegin(vk::Result),
    CommandEnd(vk::Result),
    QueueSubmit(vk::Result),
    QueueWait(vk::Result),
}

/// Validate two CPU-predicted pixels against a synchronized GPU readback.
/// This is a diagnostic prerequisite, NOT PM4 retirement: the positions and
/// the render target must still be causally bound to the guest draw.
#[allow(dead_code)] // reserved for internal guest-raster sample selection, not PM4 retirement
fn verify_guest_pixel_reference(
    readback: &[u8],
    width: u32,
    height: u32,
    foreground: (u32, u32),
    background: (u32, u32),
    expected_foreground: [u8; 4],
    expected_background: [u8; 4],
) -> Result<(), DiagnosticDrawError> {
    if foreground == background || expected_foreground == expected_background {
        return Err(DiagnosticDrawError::InvalidPreparation);
    }
    let size = u64::from(width) * u64::from(height) * 4;
    if size != readback.len() as u64 {
        return Err(DiagnosticDrawError::InvalidPreparation);
    }
    for (x, y, expected) in [
        (foreground.0, foreground.1, expected_foreground),
        (background.0, background.1, expected_background),
    ] {
        if x >= width || y >= height {
            return Err(DiagnosticDrawError::InvalidPreparation);
        }
        let index = (y as usize * width as usize + x as usize) * 4;
        if readback[index..index + 4] != expected {
            return Err(DiagnosticDrawError::InvalidPreparation);
        }
    }
    Ok(())
}

/// Emit one SPIR-V instruction with the standard (word_count << 16 | opcode)
/// first word. This emitter is intentionally restricted to two known shaders.
fn emit(words: &mut Vec<u32>, opcode: u16, operands: &[u32]) {
    words.push(((operands.len() as u32 + 1) << 16) | u32::from(opcode));
    words.extend_from_slice(operands);
}

fn spirv_name(name: &str) -> Vec<u32> {
    let mut bytes = name.as_bytes().to_vec();
    bytes.push(0);
    bytes.resize(bytes.len().div_ceil(4) * 4, 0);
    bytes
        .chunks_exact(4)
        .map(|chunk| u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
        .collect()
}

fn vertex_spirv() -> Vec<u32> {
    // IDs: 1 void, 2 fn, 3 float, 4 vec4, 5 gl_PerVertex, 6 input ptr,
    // 7 output-block ptr, 8 output-vec ptr, 9 input, 10 output,
    // 11 uint, 12 zero, 13 main, 14 label, 15 access chain, 16 loaded.
    let mut w = vec![0x0723_0203, 0x0001_0000, 0, 17, 0];
    emit(&mut w, 17, &[1]); // Shader capability
    emit(&mut w, 14, &[0, 1]); // Logical / GLSL450
    let mut ep = vec![0, 13];
    ep.extend(spirv_name("main"));
    ep.extend([9, 10]);
    emit(&mut w, 15, &ep);
    emit(&mut w, 71, &[9, 30, 0]); // input Location 0
    emit(&mut w, 71, &[5, 2]); // Block
    emit(&mut w, 72, &[5, 0, 11, 0]); // member 0 BuiltIn Position
    emit(&mut w, 19, &[1]); // void
    emit(&mut w, 33, &[2, 1]); // fn type
    emit(&mut w, 22, &[3, 32]); // float
    emit(&mut w, 23, &[4, 3, 4]); // vec4
    emit(&mut w, 30, &[5, 4]); // gl_PerVertex struct
    emit(&mut w, 32, &[6, 1, 4]); // ptr Input vec4
    emit(&mut w, 32, &[7, 3, 5]); // ptr Output block
    emit(&mut w, 32, &[8, 3, 4]); // ptr Output vec4
    emit(&mut w, 59, &[6, 9, 1]); // input position
    emit(&mut w, 59, &[7, 10, 3]); // output gl_PerVertex
    emit(&mut w, 21, &[11, 32, 0]); // uint
    emit(&mut w, 43, &[11, 12, 0]); // zero
    emit(&mut w, 54, &[1, 13, 0, 2]); // main()
    emit(&mut w, 248, &[14]); // label
    emit(&mut w, 65, &[8, 15, 10, 12]); // output.Position ptr
    emit(&mut w, 61, &[4, 16, 9]); // load input
    emit(&mut w, 62, &[15, 16]); // store output
    emit(&mut w, 253, &[]); // return
    emit(&mut w, 56, &[]); // function end
    w
}

fn fragment_spirv() -> Vec<u32> {
    // IDs: 1 void, 2 fn, 3 float, 4 vec4, 5 ptr Output, 6 color,
    // 7 one, 8 white vec4, 9 main, 10 label.
    let mut w = vec![0x0723_0203, 0x0001_0000, 0, 11, 0];
    emit(&mut w, 17, &[1]);
    emit(&mut w, 14, &[0, 1]);
    let mut ep = vec![4, 9]; // Fragment
    ep.extend(spirv_name("main"));
    ep.push(6);
    emit(&mut w, 15, &ep);
    emit(&mut w, 16, &[9, 7]); // OriginUpperLeft
    emit(&mut w, 71, &[6, 30, 0]); // Location 0
    emit(&mut w, 19, &[1]);
    emit(&mut w, 33, &[2, 1]);
    emit(&mut w, 22, &[3, 32]);
    emit(&mut w, 23, &[4, 3, 4]);
    emit(&mut w, 32, &[5, 3, 4]);
    emit(&mut w, 59, &[5, 6, 3]);
    emit(&mut w, 43, &[3, 7, 1.0_f32.to_bits()]);
    emit(&mut w, 44, &[4, 8, 7, 7, 7, 7]);
    emit(&mut w, 54, &[1, 9, 0, 2]);
    emit(&mut w, 248, &[10]);
    emit(&mut w, 62, &[6, 8]);
    emit(&mut w, 253, &[]);
    emit(&mut w, 56, &[]);
    w
}

#[cfg(test)]
fn valid_spirv_structure(words: &[u32]) -> bool {
    if words.len() < 6
        || words[0] != 0x0723_0203
        || words[1] != 0x0001_0000
        || words[3] == 0
        || words[4] != 0
    {
        return false;
    }
    let mut i = 5;
    while i < words.len() {
        let len = (words[i] >> 16) as usize;
        if len == 0 || len > words.len() - i {
            return false;
        }
        i += len;
    }
    i == words.len()
}

struct DrawObjects<'a> {
    device: &'a Device,
    pool: vk::CommandPool,
    command: vk::CommandBuffer,
    vs: vk::ShaderModule,
    fs: vk::ShaderModule,
    render_pass: vk::RenderPass,
    framebuffer: vk::Framebuffer,
    layout: vk::PipelineLayout,
    pipeline: vk::Pipeline,
}

impl<'a> DrawObjects<'a> {
    fn new(device: &'a Device, pool: vk::CommandPool) -> Self {
        Self {
            device,
            pool,
            command: vk::CommandBuffer::null(),
            vs: vk::ShaderModule::null(),
            fs: vk::ShaderModule::null(),
            render_pass: vk::RenderPass::null(),
            framebuffer: vk::Framebuffer::null(),
            layout: vk::PipelineLayout::null(),
            pipeline: vk::Pipeline::null(),
        }
    }
}

impl Drop for DrawObjects<'_> {
    fn drop(&mut self) {
        // SAFETY: all handles belong to this device. The caller waits for the
        // submitted queue before this guard drops; on errors, wait for idle.
        unsafe {
            let _ = self.device.device_wait_idle();
            if self.command != vk::CommandBuffer::null() {
                self.device.free_command_buffers(self.pool, &[self.command]);
            }
            if self.pipeline != vk::Pipeline::null() {
                self.device.destroy_pipeline(self.pipeline, None);
            }
            if self.layout != vk::PipelineLayout::null() {
                self.device.destroy_pipeline_layout(self.layout, None);
            }
            if self.framebuffer != vk::Framebuffer::null() {
                self.device.destroy_framebuffer(self.framebuffer, None);
            }
            if self.render_pass != vk::RenderPass::null() {
                self.device.destroy_render_pass(self.render_pass, None);
            }
            if self.vs != vk::ShaderModule::null() {
                self.device.destroy_shader_module(self.vs, None);
            }
            if self.fs != vk::ShaderModule::null() {
                self.device.destroy_shader_module(self.fs, None);
            }
        }
    }
}

impl VulkanBackend {
    /// Native host-only raster proof. Requires precisely three evaluated guest
    /// positions already uploaded. This does not translate Xenos shaders and
    /// MUST NOT be called by GpuDrawBackend/PM4 as guest draw completion.
    pub fn draw_uploaded_triangle_diagnostic(&mut self) -> Result<(), DiagnosticDrawError> {
        self.draw_uploaded_triangle_with_shaders(&vertex_spirv(), &fragment_spirv(), false)
    }

    /// Uses an explicitly validated Xenos pixel ADDv export while keeping the
    /// host-only vertex passthrough. No guest PM4 completion is implied.
    pub fn draw_uploaded_triangle_xenos_pixel(
        &mut self,
        microcode: &[u32],
        constants: &[[f32; 4]; 256],
    ) -> Result<(), DiagnosticDrawError> {
        let shader = crate::pixel_spirv::translate_pixel_add_export(microcode, constants)
            .map_err(DiagnosticDrawError::PixelTranslation)?;
        self.draw_uploaded_triangle_with_shaders(&vertex_spirv(), &shader, false)
    }

    /// Only the restrictive constant+constant Xenos vertex export subset is
    /// supported. This is a host diagnostic and NOT a guest PM4 retirement.
    pub fn draw_uploaded_triangle_xenos_shaders(
        &mut self,
        vertex_microcode: &[u32],
        pixel_microcode: &[u32],
        vertex_constants: &[[f32; 4]; 256],
        pixel_constants: &[[f32; 4]; 256],
    ) -> Result<(), DiagnosticDrawError> {
        let vertex =
            crate::vertex_spirv::translate_vertex_add_export(vertex_microcode, vertex_constants)
                .map_err(DiagnosticDrawError::VertexTranslation)?;
        let pixel =
            crate::pixel_spirv::translate_pixel_add_export(pixel_microcode, pixel_constants)
                .map_err(DiagnosticDrawError::PixelTranslation)?;
        self.draw_uploaded_triangle_with_shaders(&vertex, &pixel, false)
    }

    /// Execute a synchronous host-only Vulkan transaction from staged guest
    /// vertex fetch/ALU exports and restricted Xenos pixel SPIR-V. This never
    /// returns from GpuDrawBackend and never retires a PM4 packet or guest fence.
    /// Callers must own the backend mutably and provide an offscreen target.
    pub fn draw_staged_guest_triangle_diagnostic(
        &mut self,
        prepared: &crate::guest_draw_preflight::StagedGuestTriangle,
    ) -> Result<(), DiagnosticDrawError> {
        if self.offscreen_target.is_none() {
            return Err(DiagnosticDrawError::MissingTarget);
        }
        if prepared.vertices.len() != 3 {
            return Err(DiagnosticDrawError::UnsupportedVertexCount);
        }
        let encoded = crate::vertex_position_stream::encode_vertex_positions(&prepared.vertices)
            .map_err(|_| DiagnosticDrawError::InvalidPreparation)?;
        if encoded != prepared.position_bytes {
            return Err(DiagnosticDrawError::InvalidPreparation);
        }
        crate::spirv_validation::validate_spirv_structure(&prepared.pixel_spirv)
            .map_err(DiagnosticDrawError::InvalidSpirv)?;
        self.upload_vertex_positions(&prepared.vertices)
            .map_err(DiagnosticDrawError::Upload)?;
        self.draw_uploaded_triangle_with_shaders(&vertex_spirv(), &prepared.pixel_spirv, false)
    }

    /// Real host-only Vulkan transaction: uploads fetched RGBA32 vertices,
    /// executes guest ALU temp/export operations on GPU, and waits for queue
    /// completion. This does NOT target guest EDRAM or retire any PM4 draw.
    pub fn draw_guest_fetch_triangle_diagnostic(
        &mut self,
        prepared: &crate::guest_draw_preflight::GuestGpuFetchTriangle,
    ) -> Result<(), DiagnosticDrawError> {
        self.draw_guest_fetch_triangle_with_load(prepared, false, None, None)
    }

    /// Clear the attachment and apply the RT0 channel mask to the first
    /// guest-fetched draw. Disabled components retain clear color values.
    /// This is a diagnostic rendering path and cannot retire a PM4 packet.
    pub fn draw_guest_fetch_triangle_color_mask_diagnostic(
        &mut self,
        prepared: &crate::guest_draw_preflight::GuestGpuFetchTriangle,
        rgba_mask: u8,
    ) -> Result<(), DiagnosticDrawError> {
        if rgba_mask & !0xf != 0 {
            return Err(DiagnosticDrawError::InvalidPreparation);
        }
        self.draw_guest_fetch_triangle_with_load(prepared, false, Some(rgba_mask), None)
    }

    /// Draw into the already uploaded EDRAM color attachment without
    /// clearing untouched pixels. Requires upload_offscreen_rgba8 to have
    /// initialized the image and synchronized it with COLOR_ATTACHMENT usage.
    /// Host diagnostic only; PM4 must not treat this as guest completion.
    pub fn draw_guest_fetch_triangle_preserving_target_diagnostic(
        &mut self,
        prepared: &crate::guest_draw_preflight::GuestGpuFetchTriangle,
    ) -> Result<(), DiagnosticDrawError> {
        if self
            .offscreen_target
            .as_ref()
            .is_none_or(|target| target.layout != vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
        {
            return Err(DiagnosticDrawError::MissingTarget);
        }
        self.draw_guest_fetch_triangle_with_load(prepared, true, None, None)
    }

    /// Apply the RT0 Xenos channel enables to the guest-fetched shader
    /// draw while preserving the uploaded EDRAM attachment. This remains
    /// diagnostic; only the caller can validate the other guest raster state.
    pub fn draw_guest_fetch_triangle_preserving_color_mask_diagnostic(
        &mut self,
        prepared: &crate::guest_draw_preflight::GuestGpuFetchTriangle,
        rgba_mask: u8,
    ) -> Result<(), DiagnosticDrawError> {
        if rgba_mask & !0xf != 0 {
            return Err(DiagnosticDrawError::InvalidPreparation);
        }
        if self
            .offscreen_target
            .as_ref()
            .is_none_or(|target| target.layout != vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
        {
            return Err(DiagnosticDrawError::MissingTarget);
        }
        self.draw_guest_fetch_triangle_with_load(prepared, true, Some(rgba_mask), None)
    }

    /// Guest-fetched draw using the conservatively decoded Xenos scissor and
    /// setup-unit face-culling state. This is a diagnostic pipeline only:
    /// depth/blend/viewport translation and causal PM4 retirement remain gated.
    pub fn draw_guest_fetch_triangle_with_raster_diagnostic(
        &mut self,
        prepared: &crate::guest_draw_preflight::GuestGpuFetchTriangle,
        preserve: bool,
        rgba_mask: u8,
        raster: crate::pm4_raster_state::SupportedRasterSubset,
    ) -> Result<(), DiagnosticDrawError> {
        if rgba_mask & !0xf != 0 {
            return Err(DiagnosticDrawError::InvalidPreparation);
        }
        let Some(target) = self.offscreen_target.as_ref() else {
            return Err(DiagnosticDrawError::MissingTarget);
        };
        if raster
            .x
            .checked_add(raster.width)
            .is_none_or(|end| end > target.width)
            || raster
                .y
                .checked_add(raster.height)
                .is_none_or(|end| end > target.height)
            || raster.width == 0
            || raster.height == 0
            || (preserve && target.layout != vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
        {
            return Err(DiagnosticDrawError::InvalidPreparation);
        }
        self.draw_guest_fetch_triangle_with_load(prepared, preserve, Some(rgba_mask), Some(raster))
    }

    fn draw_guest_fetch_triangle_with_load(
        &mut self,
        prepared: &crate::guest_draw_preflight::GuestGpuFetchTriangle,
        preserve: bool,
        mask: Option<u8>,
        raster: Option<crate::pm4_raster_state::SupportedRasterSubset>,
    ) -> Result<(), DiagnosticDrawError> {
        if self.offscreen_target.is_none() {
            return Err(DiagnosticDrawError::MissingTarget);
        }
        if prepared.input_bytes.len() != 3 * POSITION_STRIDE_BYTES
            || prepared.expected_position_bytes.len() != 3 * POSITION_STRIDE_BYTES
        {
            return Err(DiagnosticDrawError::UnsupportedVertexCount);
        }
        crate::spirv_validation::validate_spirv_structure(&prepared.vertex_spirv)
            .map_err(DiagnosticDrawError::InvalidSpirv)?;
        crate::spirv_validation::validate_spirv_structure(&prepared.pixel_spirv)
            .map_err(DiagnosticDrawError::InvalidSpirv)?;
        for chunk in prepared.input_bytes.chunks_exact(4) {
            let value = f32::from_le_bytes(chunk.try_into().expect("exact f32 chunk"));
            if !value.is_finite() {
                return Err(DiagnosticDrawError::InvalidPreparation);
            }
        }
        // Upload is the actual fetched r2, not the precomputed CPU reference
        // position. Both OpFAdd operations must be performed by the VS.
        self.upload_position_bytes(&prepared.input_bytes)
            .map_err(DiagnosticDrawError::Upload)?;
        if let Some(mask) = mask {
            let channels = [
                vk::ColorComponentFlags::R,
                vk::ColorComponentFlags::G,
                vk::ColorComponentFlags::B,
                vk::ColorComponentFlags::A,
            ];
            let mut translated = vk::ColorComponentFlags::empty();
            for (index, channel) in channels.iter().enumerate() {
                if mask & (1 << index) != 0 {
                    translated |= *channel;
                }
            }
            self.draw_uploaded_triangle_with_raster(
                &prepared.vertex_spirv,
                &prepared.pixel_spirv,
                preserve,
                translated,
                raster,
            )
        } else {
            self.draw_uploaded_triangle_with_shaders(
                &prepared.vertex_spirv,
                &prepared.pixel_spirv,
                preserve,
            )
        }
    }

    fn draw_uploaded_triangle_with_shaders(
        &mut self,
        vertex_words: &[u32],
        pixel_words: &[u32],
        preserve: bool,
    ) -> Result<(), DiagnosticDrawError> {
        self.draw_uploaded_triangle_with_color_mask(
            vertex_words,
            pixel_words,
            preserve,
            vk::ColorComponentFlags::RGBA,
        )
    }

    /// Run only the two previously translated authentic XSDK shaders through
    /// the existing Vulkan diagnostic pipeline. Their guest VS produces the
    /// same clip-space position for every input; a POINT_LIST is required to
    /// avoid an artificial triangle with zero area. This does not complete PM4,
    /// modify guest memory, or prove a frame from the real XEX.
    pub fn draw_first_xsdk_shader_pair_diagnostic(
        &mut self,
        vertex: &[u32],
        pixel: &[u32],
    ) -> Result<(), DiagnosticDrawError> {
        let vs = crate::xsdk_first_vertex::translate_first_xsdk_vertex(vertex)
            .map_err(|_| DiagnosticDrawError::InvalidPreparation)?;
        let fs = crate::xsdk_first_pixel::translate_first_xsdk_pixel(pixel)
            .map_err(|_| DiagnosticDrawError::InvalidPreparation)?;
        self.draw_uploaded_with_raster(
            &vs,
            &fs,
            true,
            vk::ColorComponentFlags::RGBA,
            None,
            (vk::PrimitiveTopology::POINT_LIST, 1),
        )
    }

    /// Rasterize one translated guest triangle (M3.6.2) into the host offscreen
    /// target through a real Vulkan vertex-input layout. `stream` holds one
    /// `vec4` per attribute location per vertex. Diagnostic only: this never
    /// retires PM4, writes guest memory or models Xenos viewport/EDRAM state.
    pub fn draw_translated_guest_triangle_diagnostic(
        &mut self,
        vertex_words: &[u32],
        pixel_words: &[u32],
        stream: &[u8],
        stride_bytes: usize,
        preserve: bool,
        guest_raster: Option<crate::pm4_raster_state::SupportedRasterSubset>,
    ) -> Result<(), DiagnosticDrawError> {
        if stride_bytes == 0 || stride_bytes % 16 != 0 {
            return Err(DiagnosticDrawError::InvalidPreparation);
        }
        self.upload_interleaved_vertex_bytes(stream, stride_bytes)
            .map_err(DiagnosticDrawError::Upload)?;
        let range = 0..3_u32;
        self.draw_uploaded_with_vertex_layout(
            vertex_words,
            pixel_words,
            preserve,
            vk::ColorComponentFlags::RGBA,
            guest_raster,
            vk::PrimitiveTopology::TRIANGLE_LIST,
            stride_bytes,
            stride_bytes / 16,
            std::slice::from_ref(&range),
        )
    }

    /// GPU-side pixel write-mask verification for the supported RT0 path.
    /// PM4 retirement remains disabled until the other Xenos states and the
    /// independent readback proof are supported.
    pub fn draw_uploaded_triangle_color_mask_diagnostic(
        &mut self,
        rgba_mask: u8,
    ) -> Result<(), DiagnosticDrawError> {
        if rgba_mask & !0xf != 0 {
            return Err(DiagnosticDrawError::InvalidPreparation);
        }
        let channels = [
            vk::ColorComponentFlags::R,
            vk::ColorComponentFlags::G,
            vk::ColorComponentFlags::B,
            vk::ColorComponentFlags::A,
        ];
        let mut mask = vk::ColorComponentFlags::empty();
        for (index, channel) in channels.iter().enumerate() {
            if rgba_mask & (1 << index) != 0 {
                mask |= *channel;
            }
        }
        self.draw_uploaded_triangle_with_color_mask(&vertex_spirv(), &fragment_spirv(), true, mask)
    }

    fn draw_uploaded_triangle_with_color_mask(
        &mut self,
        vertex_words: &[u32],
        pixel_words: &[u32],
        preserve: bool,
        color_mask: vk::ColorComponentFlags,
    ) -> Result<(), DiagnosticDrawError> {
        self.draw_uploaded_triangle_with_raster(
            vertex_words,
            pixel_words,
            preserve,
            color_mask,
            None,
        )
    }

    fn draw_uploaded_triangle_with_raster(
        &mut self,
        vertex_words: &[u32],
        pixel_words: &[u32],
        preserve: bool,
        color_mask: vk::ColorComponentFlags,
        guest_raster: Option<crate::pm4_raster_state::SupportedRasterSubset>,
    ) -> Result<(), DiagnosticDrawError> {
        self.draw_uploaded_with_raster(
            vertex_words,
            pixel_words,
            preserve,
            color_mask,
            guest_raster,
            (vk::PrimitiveTopology::TRIANGLE_LIST, 3),
        )
    }

    /// Rasterize staged guest RECTANGLE_LIST strips through a real Vulkan
    /// vertex-input layout. This remains diagnostic and never retires PM4.
    pub fn draw_staged_guest_rectangle_list_diagnostic(
        &mut self,
        prepared: &crate::rectangle_list_preflight::StagedGuestRectangleList,
        guest_raster: crate::pm4_raster_state::SupportedRasterSubset,
    ) -> Result<(), DiagnosticDrawError> {
        if self.offscreen_target.is_none() {
            return Err(DiagnosticDrawError::MissingTarget);
        }
        let mut stream =
            crate::rectangle_list_vertex_stream::encode_rectangle_list_strips(&prepared.strips)
                .map_err(|_| DiagnosticDrawError::InvalidPreparation)?;
        let staged_exports: Vec<_> = prepared
            .strips
            .iter()
            .flat_map(|strip| strip.vertices.iter().cloned())
            .collect();
        let mut staged_positions = Vec::with_capacity(stream.strip_ranges.len() * 4 * 16);
        for strip in &prepared.strips {
            for vertex in &strip.vertices {
                let position = vertex.slots[62].ok_or(DiagnosticDrawError::InvalidPreparation)?;
                for component in position {
                    staged_positions.extend_from_slice(&component.to_le_bytes());
                }
            }
        }
        if staged_exports != prepared.expanded_exports
            || staged_positions != prepared.position_bytes
        {
            return Err(DiagnosticDrawError::InvalidPreparation);
        }
        if guest_raster.flip_y {
            for vertex in stream.bytes.chunks_exact_mut(
                crate::rectangle_list_vertex_stream::RECTANGLE_LIST_VERTEX_STRIDE_BYTES,
            ) {
                let y = f32::from_le_bytes(vertex[4..8].try_into().expect("clip-space Y"));
                vertex[4..8].copy_from_slice(&(-y).to_le_bytes());
            }
        }
        crate::spirv_validation::validate_spirv_structure(
            &crate::rectangle_list_spirv::rectangle_list_vertex_spirv(),
        )
        .map_err(DiagnosticDrawError::InvalidSpirv)?;
        crate::spirv_validation::validate_spirv_structure(&prepared.pixel_spirv)
            .map_err(DiagnosticDrawError::InvalidSpirv)?;
        self.upload_interleaved_vertex_bytes(
            &stream.bytes,
            crate::rectangle_list_vertex_stream::RECTANGLE_LIST_VERTEX_STRIDE_BYTES,
        )
        .map_err(DiagnosticDrawError::Upload)?;
        self.draw_uploaded_with_vertex_layout(
            &crate::rectangle_list_spirv::rectangle_list_vertex_spirv(),
            &prepared.pixel_spirv,
            true,
            vk::ColorComponentFlags::RGBA,
            Some(guest_raster),
            vk::PrimitiveTopology::TRIANGLE_STRIP,
            crate::rectangle_list_vertex_stream::RECTANGLE_LIST_VERTEX_STRIDE_BYTES,
            crate::rectangle_list_vertex_stream::RECTANGLE_LIST_ATTRIBUTE_COUNT,
            &stream.strip_ranges,
        )
    }

    fn draw_uploaded_with_raster(
        &mut self,
        vertex_words: &[u32],
        pixel_words: &[u32],
        preserve: bool,
        color_mask: vk::ColorComponentFlags,
        guest_raster: Option<crate::pm4_raster_state::SupportedRasterSubset>,
        topology_and_vertices: (vk::PrimitiveTopology, u32),
    ) -> Result<(), DiagnosticDrawError> {
        let (topology, vertex_count) = topology_and_vertices;
        let draw_range = 0..vertex_count;
        self.draw_uploaded_with_vertex_layout(
            vertex_words,
            pixel_words,
            preserve,
            color_mask,
            guest_raster,
            topology,
            POSITION_STRIDE_BYTES,
            1,
            std::slice::from_ref(&draw_range),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_uploaded_with_vertex_layout(
        &mut self,
        vertex_words: &[u32],
        pixel_words: &[u32],
        preserve: bool,
        color_mask: vk::ColorComponentFlags,
        guest_raster: Option<crate::pm4_raster_state::SupportedRasterSubset>,
        topology: vk::PrimitiveTopology,
        vertex_stride: usize,
        attribute_count: usize,
        draw_ranges: &[Range<u32>],
    ) -> Result<(), DiagnosticDrawError> {
        self.draw_uploaded_with_texture(
            vertex_words,
            pixel_words,
            preserve,
            color_mask,
            guest_raster,
            topology,
            vertex_stride,
            attribute_count,
            draw_ranges,
            &[],
            None,
        )
    }

    /// Diagnostic draw of an already uploaded vertex stream with one sampled texture
    /// (descriptor set 0, binding 0). Not PM4 retirement.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_translated_guest_textured_diagnostic(
        &mut self,
        vertex_words: &[u32],
        pixel_words: &[u32],
        stream: &[u8],
        stride_bytes: usize,
        topology: vk::PrimitiveTopology,
        vertex_count: u32,
        texture: &crate::sampled_texture::SampledTexture<'_>,
        guest_raster: Option<crate::pm4_raster_state::SupportedRasterSubset>,
    ) -> Result<(), DiagnosticDrawError> {
        if stride_bytes == 0 || stride_bytes % 16 != 0 {
            return Err(DiagnosticDrawError::InvalidPreparation);
        }
        self.upload_interleaved_vertex_bytes(stream, stride_bytes)
            .map_err(DiagnosticDrawError::Upload)?;
        let range = 0..vertex_count;
        // A blended draw must keep the target's previous contents (the destination of the blend).
        let preserve = self.alpha_blend;
        self.draw_uploaded_with_texture(
            vertex_words,
            pixel_words,
            preserve,
            vk::ColorComponentFlags::RGBA,
            guest_raster,
            topology,
            stride_bytes,
            stride_bytes / 16,
            std::slice::from_ref(&range),
            std::slice::from_ref(texture),
            None,
        )
    }

    /// Diagnostic draw of an interleaved `vec4`-per-attribute vertex stream as a triangle list
    /// with any number of sampled textures (descriptor set 0, binding = index) and optional
    /// float-constant blocks (bindings 16/17). Used by the `--lenient-edram` general guest-draw
    /// path, whose result is read back as the guest target's new contents (no per-pixel proof).
    #[allow(clippy::too_many_arguments)]
    pub fn draw_translated_guest_general_diagnostic(
        &mut self,
        vertex_words: &[u32],
        pixel_words: &[u32],
        stream: &[u8],
        stride_bytes: usize,
        vertex_count: u32,
        textures: &[crate::sampled_texture::SampledTexture<'_>],
        constants: Option<crate::sampled_texture::FloatConstantBlocks<'_>>,
        guest_raster: Option<crate::pm4_raster_state::SupportedRasterSubset>,
    ) -> Result<(), DiagnosticDrawError> {
        if stride_bytes == 0 || stride_bytes % 16 != 0 {
            return Err(DiagnosticDrawError::InvalidPreparation);
        }
        self.upload_interleaved_vertex_bytes(stream, stride_bytes)
            .map_err(DiagnosticDrawError::Upload)?;
        let range = 0..vertex_count;
        let preserve = true;
        self.draw_uploaded_with_texture(
            vertex_words,
            pixel_words,
            preserve,
            vk::ColorComponentFlags::RGBA,
            guest_raster,
            vk::PrimitiveTopology::TRIANGLE_LIST,
            stride_bytes,
            stride_bytes / 16,
            std::slice::from_ref(&range),
            textures,
            constants,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_uploaded_with_texture(
        &mut self,
        vertex_words: &[u32],
        pixel_words: &[u32],
        preserve: bool,
        color_mask: vk::ColorComponentFlags,
        guest_raster: Option<crate::pm4_raster_state::SupportedRasterSubset>,
        topology: vk::PrimitiveTopology,
        vertex_stride: usize,
        attribute_count: usize,
        draw_ranges: &[Range<u32>],
        textures: &[crate::sampled_texture::SampledTexture<'_>],
        constants: Option<crate::sampled_texture::FloatConstantBlocks<'_>>,
    ) -> Result<(), DiagnosticDrawError> {
        let texture_resources = if textures.is_empty() && constants.is_none() {
            None
        } else {
            Some(
                self.create_draw_resources(textures, constants)
                    .map_err(DiagnosticDrawError::Texture)?,
            )
        };
        let buffer = self
            .vertex_position_buffer
            .as_ref()
            .ok_or(DiagnosticDrawError::MissingVertexBuffer)?;
        if vertex_stride == 0
            || attribute_count == 0
            || buffer.byte_len == 0
            || buffer.byte_len % vertex_stride != 0
            || draw_ranges.is_empty()
            || draw_ranges.iter().any(|range| {
                range.start >= range.end || range.end as usize > buffer.byte_len / vertex_stride
            })
        {
            return Err(DiagnosticDrawError::UnsupportedVertexCount);
        }
        let target = self
            .offscreen_target
            .as_mut()
            .ok_or(DiagnosticDrawError::MissingTarget)?;
        let device = self.device.as_ref().expect("Vulkan device initialized");
        let pool = self.command_pool.expect("Vulkan pool initialized");
        let mut objects = DrawObjects::new(device, pool);
        crate::spirv_validation::validate_spirv_structure(vertex_words)
            .map_err(DiagnosticDrawError::InvalidSpirv)?;
        crate::spirv_validation::validate_spirv_structure(pixel_words)
            .map_err(DiagnosticDrawError::InvalidSpirv)?;
        let vs_info = vk::ShaderModuleCreateInfo::default().code(vertex_words);
        let fs_info = vk::ShaderModuleCreateInfo::default().code(pixel_words);
        // SAFETY: owned words remain alive for creation.
        objects.vs = unsafe { device.create_shader_module(&vs_info, None) }
            .map_err(DiagnosticDrawError::ShaderModule)?;
        objects.fs = unsafe { device.create_shader_module(&fs_info, None) }
            .map_err(DiagnosticDrawError::ShaderModule)?;
        let attachment = vk::AttachmentDescription::default()
            .format(vk::Format::R8G8B8A8_UNORM)
            .samples(vk::SampleCountFlags::TYPE_1)
            .load_op(if preserve {
                vk::AttachmentLoadOp::LOAD
            } else {
                vk::AttachmentLoadOp::CLEAR
            })
            .store_op(vk::AttachmentStoreOp::STORE)
            .initial_layout(target.layout)
            .final_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL);
        let color_ref = [vk::AttachmentReference {
            attachment: 0,
            layout: vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
        }];
        let subpasses = [vk::SubpassDescription::default()
            .pipeline_bind_point(vk::PipelineBindPoint::GRAPHICS)
            .color_attachments(&color_ref)];
        let dependencies = [vk::SubpassDependency::default()
            .src_subpass(vk::SUBPASS_EXTERNAL)
            .dst_subpass(0)
            .src_stage_mask(vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT)
            .dst_stage_mask(vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT)
            .src_access_mask(vk::AccessFlags::COLOR_ATTACHMENT_WRITE)
            .dst_access_mask(
                vk::AccessFlags::COLOR_ATTACHMENT_READ | vk::AccessFlags::COLOR_ATTACHMENT_WRITE,
            )];
        let attachments = [attachment];
        let rp_info = vk::RenderPassCreateInfo::default()
            .attachments(&attachments)
            .subpasses(&subpasses)
            .dependencies(&dependencies);
        // SAFETY: the offscreen attachment format matches the render pass.
        objects.render_pass = unsafe { device.create_render_pass(&rp_info, None) }
            .map_err(DiagnosticDrawError::RenderPass)?;
        let views = [target.view];
        let fb_info = vk::FramebufferCreateInfo::default()
            .render_pass(objects.render_pass)
            .attachments(&views)
            .width(target.width)
            .height(target.height)
            .layers(1);
        objects.framebuffer = unsafe { device.create_framebuffer(&fb_info, None) }
            .map_err(DiagnosticDrawError::Framebuffer)?;
        let set_layouts: Vec<vk::DescriptorSetLayout> = texture_resources
            .iter()
            .map(|resources| resources.set_layout)
            .collect();
        objects.layout = unsafe {
            device.create_pipeline_layout(
                &vk::PipelineLayoutCreateInfo::default().set_layouts(&set_layouts),
                None,
            )
        }
        .map_err(DiagnosticDrawError::PipelineLayout)?;
        let name = c"main";
        let stages = [
            vk::PipelineShaderStageCreateInfo::default()
                .stage(vk::ShaderStageFlags::VERTEX)
                .module(objects.vs)
                .name(name),
            vk::PipelineShaderStageCreateInfo::default()
                .stage(vk::ShaderStageFlags::FRAGMENT)
                .module(objects.fs)
                .name(name),
        ];
        let binding = [vk::VertexInputBindingDescription {
            binding: 0,
            stride: vertex_stride as u32,
            input_rate: vk::VertexInputRate::VERTEX,
        }];
        let attributes: Vec<_> = (0..attribute_count)
            .map(|location| vk::VertexInputAttributeDescription {
                location: location as u32,
                binding: 0,
                format: vk::Format::R32G32B32A32_SFLOAT,
                offset: (location * 16) as u32,
            })
            .collect();
        let vertex_input = vk::PipelineVertexInputStateCreateInfo::default()
            .vertex_binding_descriptions(&binding)
            .vertex_attribute_descriptions(&attributes);
        let assembly = vk::PipelineInputAssemblyStateCreateInfo::default().topology(topology);
        let viewport = [if let Some(guest) = guest_raster {
            vk::Viewport {
                x: guest.viewport_x as f32,
                y: guest.viewport_y as f32,
                width: guest.viewport_width as f32,
                height: guest.viewport_height as f32,
                min_depth: 0.0,
                max_depth: 1.0,
            }
        } else {
            vk::Viewport {
                x: 0.0,
                y: 0.0,
                width: target.width as f32,
                height: target.height as f32,
                min_depth: 0.0,
                max_depth: 1.0,
            }
        }];
        let scissor = [if let Some(guest) = guest_raster {
            vk::Rect2D {
                offset: vk::Offset2D {
                    x: guest.x as i32,
                    y: guest.y as i32,
                },
                extent: vk::Extent2D {
                    width: guest.width,
                    height: guest.height,
                },
            }
        } else {
            vk::Rect2D {
                offset: vk::Offset2D { x: 0, y: 0 },
                extent: vk::Extent2D {
                    width: target.width,
                    height: target.height,
                },
            }
        }];
        let viewport_state = vk::PipelineViewportStateCreateInfo::default()
            .viewports(&viewport)
            .scissors(&scissor);
        let cull = match guest_raster {
            Some(state) => match (state.cull_front, state.cull_back) {
                (false, false) => vk::CullModeFlags::NONE,
                (true, false) => vk::CullModeFlags::FRONT,
                (false, true) => vk::CullModeFlags::BACK,
                (true, true) => vk::CullModeFlags::FRONT_AND_BACK,
            },
            None => vk::CullModeFlags::NONE,
        };
        let winding = if guest_raster.is_some_and(|state| state.front_clockwise) {
            vk::FrontFace::CLOCKWISE
        } else {
            vk::FrontFace::COUNTER_CLOCKWISE
        };
        let raster = vk::PipelineRasterizationStateCreateInfo::default()
            .polygon_mode(vk::PolygonMode::FILL)
            .cull_mode(cull)
            .front_face(winding)
            .line_width(1.0);
        let multisample = vk::PipelineMultisampleStateCreateInfo::default()
            .rasterization_samples(vk::SampleCountFlags::TYPE_1);
        let color_attach = if self.alpha_blend {
            [vk::PipelineColorBlendAttachmentState::default()
                .color_write_mask(color_mask)
                .blend_enable(true)
                .src_color_blend_factor(vk::BlendFactor::SRC_ALPHA)
                .dst_color_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
                .color_blend_op(vk::BlendOp::ADD)
                .src_alpha_blend_factor(vk::BlendFactor::SRC_ALPHA)
                .dst_alpha_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
                .alpha_blend_op(vk::BlendOp::ADD)]
        } else {
            [vk::PipelineColorBlendAttachmentState::default().color_write_mask(color_mask)]
        };
        let color_blend =
            vk::PipelineColorBlendStateCreateInfo::default().attachments(&color_attach);
        let info = [vk::GraphicsPipelineCreateInfo::default()
            .stages(&stages)
            .vertex_input_state(&vertex_input)
            .input_assembly_state(&assembly)
            .viewport_state(&viewport_state)
            .rasterization_state(&raster)
            .multisample_state(&multisample)
            .color_blend_state(&color_blend)
            .layout(objects.layout)
            .render_pass(objects.render_pass)
            .subpass(0)];
        let pipelines =
            unsafe { device.create_graphics_pipelines(vk::PipelineCache::null(), &info, None) }
                .map_err(|(_, error)| DiagnosticDrawError::GraphicsPipeline(error))?;
        objects.pipeline = pipelines[0];
        let alloc = vk::CommandBufferAllocateInfo::default()
            .command_pool(pool)
            .level(vk::CommandBufferLevel::PRIMARY)
            .command_buffer_count(1);
        objects.command = unsafe { device.allocate_command_buffers(&alloc) }
            .map_err(DiagnosticDrawError::CommandAllocation)?[0];
        // SAFETY: valid command buffer, framebuffer and compatible pipeline.
        let submission = (|| {
            unsafe {
                device.begin_command_buffer(
                    objects.command,
                    &vk::CommandBufferBeginInfo::default()
                        .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
                )
            }
            .map_err(DiagnosticDrawError::CommandBegin)?;
            if let Some(resources) = &texture_resources {
                // The host wrote the linear images in PREINITIALIZED; make them readable.
                let to_shader: Vec<vk::ImageMemoryBarrier> = resources
                    .images
                    .iter()
                    .map(|texture| {
                        vk::ImageMemoryBarrier::default()
                            .src_access_mask(vk::AccessFlags::HOST_WRITE)
                            .dst_access_mask(vk::AccessFlags::SHADER_READ)
                            .old_layout(vk::ImageLayout::PREINITIALIZED)
                            .new_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)
                            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                            .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                            .image(texture.image)
                            .subresource_range(
                                vk::ImageSubresourceRange::default()
                                    .aspect_mask(vk::ImageAspectFlags::COLOR)
                                    .level_count(1)
                                    .layer_count(1),
                            )
                    })
                    .collect();
                unsafe {
                    device.cmd_pipeline_barrier(
                        objects.command,
                        vk::PipelineStageFlags::HOST,
                        vk::PipelineStageFlags::FRAGMENT_SHADER
                            | vk::PipelineStageFlags::VERTEX_SHADER,
                        vk::DependencyFlags::empty(),
                        &[],
                        &[],
                        &to_shader,
                    );
                }
            }
            let clear = [vk::ClearValue {
                color: vk::ClearColorValue {
                    float32: [0.0, 0.0, 0.0, 1.0],
                },
            }];
            let begin = vk::RenderPassBeginInfo::default()
                .render_pass(objects.render_pass)
                .framebuffer(objects.framebuffer)
                .render_area(scissor[0])
                .clear_values(&clear);
            unsafe {
                device.cmd_begin_render_pass(objects.command, &begin, vk::SubpassContents::INLINE);
                device.cmd_bind_pipeline(
                    objects.command,
                    vk::PipelineBindPoint::GRAPHICS,
                    objects.pipeline,
                );
                if let Some(resources) = &texture_resources {
                    device.cmd_bind_descriptor_sets(
                        objects.command,
                        vk::PipelineBindPoint::GRAPHICS,
                        objects.layout,
                        0,
                        &[resources.set],
                        &[],
                    );
                }
                device.cmd_bind_vertex_buffers(objects.command, 0, &[buffer.buffer], &[0]);
                for range in draw_ranges {
                    device.cmd_draw(objects.command, range.end - range.start, 1, range.start, 0);
                }
                device.cmd_end_render_pass(objects.command);
                device.end_command_buffer(objects.command)
            }
            .map_err(DiagnosticDrawError::CommandEnd)?;
            let commands = [objects.command];
            let submit = [vk::SubmitInfo::default().command_buffers(&commands)];
            unsafe { device.queue_submit(self.graphics_queue, &submit, vk::Fence::null()) }
                .map_err(DiagnosticDrawError::QueueSubmit)?;
            unsafe { device.queue_wait_idle(self.graphics_queue) }
                .map_err(DiagnosticDrawError::QueueWait)?;
            Ok(())
        })();
        if submission.is_ok() {
            target.layout = vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL;
        } else {
            target.layout = vk::ImageLayout::UNDEFINED;
        }
        submission
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scalar_alu::ScalarPredicate;
    use crate::shader::ShaderRegisterFile;
    use crate::shader_addressing::ShaderAddressRegisters;
    use crate::shader_exports::VertexExportFile;
    use crate::vertex_shader_reference::VertexReferenceResult;

    fn vertex(index: u32, coords: [f32; 4]) -> VertexReferenceResult {
        let mut exports = VertexExportFile::default();
        exports.slots[62] = Some(coords);
        VertexReferenceResult {
            vertex_index: index,
            registers: ShaderRegisterFile::default(),
            exports,
            predicate: ScalarPredicate::default(),
            address: ShaderAddressRegisters::default(),
        }
    }

    #[test]
    fn emitted_shader_streams_are_well_formed_and_stage_specific() {
        let vertex = vertex_spirv();
        let pixel = fragment_spirv();
        assert!(valid_spirv_structure(&vertex));
        assert!(valid_spirv_structure(&pixel));
        assert_ne!(vertex, pixel);
        assert!(!valid_spirv_structure(&[
            0x0723_0203,
            0x0001_0000,
            0,
            1,
            0,
            0
        ]));
        let mut broken = vertex.clone();
        broken[5] = 0;
        assert!(!valid_spirv_structure(&broken));
    }

    #[test]
    fn authentic_xsdk_shader_pair_rejects_mutated_microcode_without_gpu_work() {
        let vertex = crate::xsdk_first_vertex::XSDK_FIRST_VERTEX_SHADER;
        let pixel = crate::xsdk_first_pixel::XSDK_FIRST_PIXEL_SHADER;
        assert!(crate::xsdk_first_vertex::translate_first_xsdk_vertex(&vertex).is_ok());
        assert!(crate::xsdk_first_pixel::translate_first_xsdk_pixel(&pixel).is_ok());
        let mut changed = pixel;
        changed[3] ^= 1 << 20;
        assert!(crate::xsdk_first_pixel::translate_first_xsdk_pixel(&changed).is_err());
        let mut changed_vertex = vertex;
        changed_vertex[15] ^= 1 << 20;
        assert!(crate::xsdk_first_vertex::translate_first_xsdk_vertex(&changed_vertex).is_err());
    }

    #[test]
    fn authentic_xsdk_pair_requires_physical_vulkan_and_readback() {
        // Explicit opt-in. CI without a discrete/integrated device does not
        // silently count as a hardware differential. Run on the Linux GPU:
        // XENIA_REQUIRE_PHYSICAL_XSDK_DIFFERENTIAL=1 cargo test -p xenia-vulkan
        // authentic_xsdk_pair_requires_physical_vulkan_and_readback -- --nocapture
        if std::env::var_os("XENIA_REQUIRE_PHYSICAL_XSDK_DIFFERENTIAL").is_none() {
            eprintln!("BLOCKED: physical XSDK Vulkan differential not requested");
            return;
        }
        let mut backend = VulkanBackend::new()
            .expect("BLOCKED: no Vulkan graphics device available for physical differential");
        let device = backend.device_info();
        assert!(
            matches!(
                device.device_type,
                vk::PhysicalDeviceType::DISCRETE_GPU | vk::PhysicalDeviceType::INTEGRATED_GPU
            ),
            "BLOCKED: Vulkan device is not a physical discrete/integrated GPU: {} ({:?})",
            device.name,
            device.device_type
        );
        eprintln!(
            "XSDK physical GPU: {} vendor={:04x} device={:04x}",
            device.name, device.vendor_id, device.device_id
        );
        backend.create_offscreen_target(32, 32).unwrap();
        let untouched = [37_u8, 53, 71, 89];
        let seed = untouched.repeat(32 * 32);
        backend.upload_offscreen_rgba8(&seed).unwrap();
        // Uploaded host vertices only satisfy the common graphics pipeline's
        // vertex buffer binding. The genuine XSDK VS ignores these coordinates
        // and exports fixed gl_Position=(0,0,0,1).
        backend
            .upload_vertex_positions(&[
                vertex(0, [0.8, 0.8, 0.0, 1.0]),
                vertex(1, [-0.8, 0.8, 0.0, 1.0]),
                vertex(2, [0.0, -0.8, 0.0, 1.0]),
            ])
            .unwrap();
        backend
            .draw_first_xsdk_shader_pair_diagnostic(
                &crate::xsdk_first_vertex::XSDK_FIRST_VERTEX_SHADER,
                &crate::xsdk_first_pixel::XSDK_FIRST_PIXEL_SHADER,
            )
            .unwrap();
        let pixels = backend.read_offscreen_rgba8().unwrap();
        let expected = crate::xsdk_first_pixel::first_pixel_export_reference(
            &crate::xsdk_first_pixel::XSDK_FIRST_PIXEL_SHADER,
            [0_u32; 4],
        )
        .unwrap();
        assert_eq!(expected, [0; 4]);
        let mut changed = 0;
        for (index, pixel) in pixels.chunks_exact(4).enumerate() {
            if pixel != untouched {
                changed += 1;
                assert_eq!(pixel, &[0, 0, 0, 0], "CPU/GPU color divergence at {index}");
                let x = index % 32;
                let y = index / 32;
                assert!(
                    (15..=16).contains(&x) && (15..=16).contains(&y),
                    "VS position divergence: pixel ({x},{y})"
                );
            }
        }
        assert_eq!(changed, 1, "VS point coverage or PS output unavailable");
        eprintln!(
            "XSDK physical differential PASS: one center pixel rgba=00000000; background intact"
        );
    }

    #[test]
    fn rectangle_list_physical_gpu_submits_all_attributes_and_independent_strips() {
        // Explicit opt-in on a Linux machine with a discrete/integrated GPU:
        // XENIA_REQUIRE_PHYSICAL_RECTANGLE_LIST=1 cargo test -p xenia-vulkan rectangle_list_physical_gpu_submits_all_attributes_and_independent_strips -- --nocapture
        if std::env::var_os("XENIA_REQUIRE_PHYSICAL_RECTANGLE_LIST").is_none() {
            eprintln!("BLOCKED: physical RECTANGLE_LIST Vulkan differential not requested");
            return;
        }
        let mut backend = VulkanBackend::new()
            .expect("BLOCKED: no Vulkan graphics device for RECTANGLE_LIST differential");
        let device = backend.device_info();
        assert!(
            matches!(
                device.device_type,
                vk::PhysicalDeviceType::DISCRETE_GPU | vk::PhysicalDeviceType::INTEGRATED_GPU
            ),
            "BLOCKED: not a physical GPU: {} ({:?})",
            device.name,
            device.device_type
        );
        backend.create_offscreen_target(32, 32).unwrap();
        let background = [37_u8, 53, 71, 89];
        backend
            .upload_offscreen_rgba8(&background.repeat(32 * 32))
            .unwrap();

        let positions = [
            [-0.9_f32, -0.8, 0.0, 1.0],
            [-0.1, -0.8, 0.0, 1.0],
            [-0.9, 0.0, 0.0, 1.0],
            [-0.1, 0.0, 0.0, 1.0],
            [0.1, -0.8, 0.0, 1.0],
            [0.9, -0.8, 0.0, 1.0],
            [0.1, 0.0, 0.0, 1.0],
            [0.9, 0.0, 0.0, 1.0],
        ];
        let vertices: [VertexExportFile; 8] = std::array::from_fn(|index| {
            let mut exports = VertexExportFile::default();
            exports.slots[62] = Some(positions[index]);
            exports.slots[0] = Some([1.0, 0.0, 0.0, 1.0]);
            exports
        });
        let mut position_bytes = Vec::with_capacity(8 * 16);
        for position in positions {
            for component in position {
                position_bytes.extend_from_slice(&component.to_le_bytes());
            }
        }
        let prepared = crate::rectangle_list_preflight::StagedGuestRectangleList {
            strips: vec![
                crate::rectangle_list::RectangleListStrip {
                    guest_vertex_order: [0, 1, 2],
                    vertices: std::array::from_fn(|index| vertices[index].clone()),
                },
                crate::rectangle_list::RectangleListStrip {
                    guest_vertex_order: [3, 4, 5],
                    vertices: std::array::from_fn(|index| vertices[index + 4].clone()),
                },
            ],
            expanded_exports: vertices.to_vec(),
            position_bytes,
            pixel_spirv: crate::rectangle_list_spirv::rectangle_list_fragment_spirv(),
            reference_pixel_rgba8: Some([255, 0, 0, 255]),
            reference_interpolator0_double: false,
            reference_interpolator0_passthrough: false,
        };
        let guest_raster = crate::pm4_raster_state::SupportedRasterSubset {
            x: 0,
            y: 0,
            width: 32,
            height: 32,
            viewport_x: 0,
            viewport_y: 0,
            viewport_width: 32,
            viewport_height: 32,
            flip_y: true,
            cull_front: false,
            cull_back: false,
            front_clockwise: false,
        };
        backend
            .draw_staged_guest_rectangle_list_diagnostic(&prepared, guest_raster)
            .unwrap();
        let pixels = backend.read_offscreen_rgba8().unwrap();
        for x in [8_usize, 24] {
            let sample = (24 * 32 + x) * 4;
            assert_eq!(&pixels[sample..sample + 4], &[255, 0, 0, 255]);
        }
        let gap = (16 * 32 + 16) * 4;
        assert_eq!(&pixels[gap..gap + 4], &background);
        let corner = 0;
        assert_eq!(&pixels[corner..corner + 4], &background);
        eprintln!(
            "RECTANGLE_LIST physical GPU PASS: 17 attributes, two independent four-vertex TRIANGLE_STRIP draws, interpolated red pixels and untouched gap"
        );
    }

    #[test]
    fn diagnostic_requires_resources_and_three_vertices() {
        let Ok(mut backend) = VulkanBackend::new() else {
            return;
        };
        assert_eq!(
            backend.draw_uploaded_triangle_diagnostic(),
            Err(DiagnosticDrawError::MissingVertexBuffer)
        );
        backend
            .upload_vertex_positions(&[vertex(0, [0.0, 0.0, 0.0, 1.0])])
            .unwrap();
        assert_eq!(
            backend.draw_uploaded_triangle_diagnostic(),
            Err(DiagnosticDrawError::UnsupportedVertexCount)
        );
        let triangle = [
            vertex(0, [-0.8, -0.8, 0.0, 1.0]),
            vertex(1, [0.8, -0.8, 0.0, 1.0]),
            vertex(2, [0.0, 0.8, 0.0, 1.0]),
        ];
        backend.upload_vertex_positions(&triangle).unwrap();
        assert_eq!(
            backend.draw_uploaded_triangle_diagnostic(),
            Err(DiagnosticDrawError::MissingTarget)
        );
    }

    #[test]
    fn internal_pixel_reference_rejects_stale_or_forged_readback() {
        let mut rgba = vec![0_u8; 4 * 4 * 4];
        for pixel in rgba.chunks_exact_mut(4) {
            pixel[3] = 255;
        }
        rgba[20..20 + 4].copy_from_slice(&[255, 255, 255, 255]);
        let check = |bytes: &[u8]| {
            verify_guest_pixel_reference(
                bytes,
                4,
                4,
                (1, 1),
                (0, 0),
                [255, 255, 255, 255],
                [0, 0, 0, 255],
            )
        };
        assert_eq!(check(&rgba), Ok(()));
        rgba[20] = 0;
        assert_eq!(check(&rgba), Err(DiagnosticDrawError::InvalidPreparation));
        rgba[20] = 255;
        rgba[3] = 0;
        assert_eq!(check(&rgba), Err(DiagnosticDrawError::InvalidPreparation));
        assert_eq!(
            check(&rgba[..8]),
            Err(DiagnosticDrawError::InvalidPreparation)
        );
        assert_eq!(
            verify_guest_pixel_reference(
                &rgba,
                4,
                4,
                (1, 1),
                (1, 1),
                [255, 255, 255, 255],
                [0, 0, 0, 255],
            ),
            Err(DiagnosticDrawError::InvalidPreparation)
        );
    }

    #[test]
    fn preserved_attachment_keeps_background_after_real_vulkan_triangle() {
        let Ok(mut backend) = VulkanBackend::new() else {
            return;
        };
        backend.create_offscreen_target(32, 32).unwrap();
        let seeded = vec![33_u8; 32 * 32 * 4];
        backend.upload_offscreen_rgba8(&seeded).unwrap();
        backend
            .upload_vertex_positions(&[
                vertex(0, [-0.8, -0.8, 0.0, 1.0]),
                vertex(1, [0.8, -0.8, 0.0, 1.0]),
                vertex(2, [0.0, 0.8, 0.0, 1.0]),
            ])
            .unwrap();
        backend
            .draw_uploaded_triangle_with_shaders(&vertex_spirv(), &fragment_spirv(), true)
            .unwrap();
        let pixels = backend.read_offscreen_rgba8().unwrap();
        let center = (16 * 32 + 16) * 4;
        assert_eq!(&pixels[center..center + 4], &[255, 255, 255, 255]);
        assert_eq!(&pixels[0..4], &[33, 33, 33, 33]);
    }

    #[test]
    fn guest_scissor_and_both_face_culling_change_real_vulkan_pixels() {
        use crate::pm4_raster_state::SupportedRasterSubset;
        let Ok(mut backend) = VulkanBackend::new() else {
            return;
        };
        backend.create_offscreen_target(32, 32).unwrap();
        backend
            .upload_vertex_positions(&[
                vertex(0, [-0.8, -0.8, 0.0, 1.0]),
                vertex(1, [0.8, -0.8, 0.0, 1.0]),
                vertex(2, [0.0, 0.8, 0.0, 1.0]),
            ])
            .unwrap();
        let full = SupportedRasterSubset {
            x: 0,
            y: 0,
            width: 32,
            height: 32,
            viewport_x: 0,
            viewport_y: 0,
            viewport_width: 32,
            viewport_height: 32,
            flip_y: false,
            cull_front: false,
            cull_back: false,
            front_clockwise: false,
        };
        let base = [21_u8; 32 * 32 * 4];
        backend.upload_offscreen_rgba8(&base).unwrap();
        // The viewport shifts rasterization into the lower-right region.
        // A pixel in the original center must remain untouched.
        let shifted = SupportedRasterSubset {
            viewport_x: 20,
            viewport_y: 20,
            viewport_width: 12,
            viewport_height: 12,
            ..full
        };
        backend
            .draw_uploaded_triangle_with_raster(
                &vertex_spirv(),
                &fragment_spirv(),
                true,
                vk::ColorComponentFlags::RGBA,
                Some(shifted),
            )
            .unwrap();
        let shifted_pixels = backend.read_offscreen_rgba8().unwrap();
        let center_before = (16 * 32 + 16) * 4;
        assert_eq!(
            &shifted_pixels[center_before..center_before + 4],
            &[21, 21, 21, 21]
        );
        backend.upload_offscreen_rgba8(&base).unwrap();
        let clipped = SupportedRasterSubset {
            x: 24,
            y: 24,
            width: 8,
            height: 8,
            ..full
        };
        backend
            .draw_uploaded_triangle_with_raster(
                &vertex_spirv(),
                &fragment_spirv(),
                true,
                vk::ColorComponentFlags::RGBA,
                Some(clipped),
            )
            .unwrap();
        let pixels = backend.read_offscreen_rgba8().unwrap();
        let center = (16 * 32 + 16) * 4;
        assert_eq!(&pixels[center..center + 4], &[21, 21, 21, 21]);
        backend
            .draw_uploaded_triangle_with_raster(
                &vertex_spirv(),
                &fragment_spirv(),
                true,
                vk::ColorComponentFlags::RGBA,
                Some(SupportedRasterSubset {
                    cull_front: true,
                    cull_back: true,
                    ..full
                }),
            )
            .unwrap();
        assert_eq!(backend.read_offscreen_rgba8().unwrap(), pixels);
        backend
            .draw_uploaded_triangle_with_raster(
                &vertex_spirv(),
                &fragment_spirv(),
                true,
                vk::ColorComponentFlags::RGBA,
                Some(full),
            )
            .unwrap();
        let image = backend.read_offscreen_rgba8().unwrap();
        assert_eq!(&image[center..center + 4], &[255, 255, 255, 255]);
    }

    #[test]
    fn color_write_mask_preserves_disabled_rgba_channels_on_vulkan() {
        let Ok(mut backend) = VulkanBackend::new() else {
            return;
        };
        backend.create_offscreen_target(32, 32).unwrap();
        let mut base = vec![0_u8; 32 * 32 * 4];
        for pixel in base.chunks_exact_mut(4) {
            pixel.copy_from_slice(&[17, 31, 47, 63]);
        }
        backend.upload_offscreen_rgba8(&base).unwrap();
        backend
            .upload_vertex_positions(&[
                vertex(0, [-0.8, -0.8, 0.0, 1.0]),
                vertex(1, [0.8, -0.8, 0.0, 1.0]),
                vertex(2, [0.0, 0.8, 0.0, 1.0]),
            ])
            .unwrap();
        assert_eq!(
            backend.draw_uploaded_triangle_color_mask_diagnostic(0x10),
            Err(DiagnosticDrawError::InvalidPreparation)
        );
        assert_eq!(backend.read_offscreen_rgba8().unwrap(), base);
        // Only R and B are writable in RT0.
        backend
            .draw_uploaded_triangle_color_mask_diagnostic(0b0101)
            .unwrap();
        let image = backend.read_offscreen_rgba8().unwrap();
        let center = (16 * 32 + 16) * 4;
        assert_eq!(&image[center..center + 4], &[255, 31, 255, 63]);
        assert_eq!(&image[0..4], &[17, 31, 47, 63]);
    }

    #[test]
    fn native_pipeline_draws_white_triangle_over_black_when_vulkan_available() {
        let Ok(mut backend) = VulkanBackend::new() else {
            return;
        };
        backend.create_offscreen_target(32, 32).unwrap();
        backend
            .upload_vertex_positions(&[
                vertex(0, [-0.8, -0.8, 0.0, 1.0]),
                vertex(1, [0.8, -0.8, 0.0, 1.0]),
                vertex(2, [0.0, 0.8, 0.0, 1.0]),
            ])
            .unwrap();
        backend.draw_uploaded_triangle_diagnostic().unwrap();
        let pixels = backend.read_offscreen_rgba8().unwrap();
        let center = (16 * 32 + 16) * 4;
        assert_eq!(&pixels[center..center + 4], &[255, 255, 255, 255]);
        assert_eq!(&pixels[0..4], &[0, 0, 0, 255]);
    }
    #[test]
    fn staged_transaction_rejects_mutated_data_without_upload() {
        let Ok(mut backend) = VulkanBackend::new() else {
            return;
        };
        backend.create_offscreen_target(32, 32).unwrap();
        let vertices = vec![
            vertex(0, [-0.8, -0.8, 0.0, 1.0]),
            vertex(1, [0.8, -0.8, 0.0, 1.0]),
            vertex(2, [0.0, 0.8, 0.0, 1.0]),
        ];
        let mut position_bytes =
            crate::vertex_position_stream::encode_vertex_positions(&vertices).unwrap();
        position_bytes[0] ^= 1;
        let prep = crate::guest_draw_preflight::StagedGuestTriangle {
            vertices,
            position_bytes,
            pixel_spirv: fragment_spirv(),
            reference_pixel_rgba8: None,
        };
        assert_eq!(
            backend.draw_staged_guest_triangle_diagnostic(&prep),
            Err(DiagnosticDrawError::InvalidPreparation)
        );
        assert_eq!(backend.uploaded_position_buffer_size(), None);
    }

    #[test]
    fn staged_transaction_rasterizes_only_if_vulkan_available() {
        let Ok(mut backend) = VulkanBackend::new() else {
            return;
        };
        backend.create_offscreen_target(32, 32).unwrap();
        let vertices = vec![
            vertex(0, [-0.8, -0.8, 0.0, 1.0]),
            vertex(1, [0.8, -0.8, 0.0, 1.0]),
            vertex(2, [0.0, 0.8, 0.0, 1.0]),
        ];
        let prep = crate::guest_draw_preflight::StagedGuestTriangle {
            position_bytes: crate::vertex_position_stream::encode_vertex_positions(&vertices)
                .unwrap(),
            vertices,
            pixel_spirv: fragment_spirv(),
            reference_pixel_rgba8: None,
        };
        backend
            .draw_staged_guest_triangle_diagnostic(&prep)
            .unwrap();
        let pixels = backend.read_offscreen_rgba8().unwrap();
        assert_eq!(
            &pixels[(16 * 32 + 16) * 4..(16 * 32 + 16) * 4 + 4],
            &[255, 255, 255, 255]
        );
        assert_eq!(&pixels[0..4], &[0, 0, 0, 255]);
    }
    #[test]
    fn native_draw_readback_stages_only_verified_linear_guest_words() {
        use crate::guest_color_target::{
            GuestColorLayout, GuestColorSurface, PixelSample, stage_guest_color_resolve,
        };
        let Ok(mut backend) = VulkanBackend::new() else {
            return;
        };
        backend.create_offscreen_target(32, 32).unwrap();
        backend
            .upload_vertex_positions(&[
                vertex(0, [-0.8, -0.8, 0.0, 1.0]),
                vertex(1, [0.8, -0.8, 0.0, 1.0]),
                vertex(2, [0.0, 0.8, 0.0, 1.0]),
            ])
            .unwrap();
        backend.draw_uploaded_triangle_diagnostic().unwrap();
        let pixels = backend.read_offscreen_rgba8().unwrap();
        let surface = GuestColorSurface {
            physical_base: 0x2000,
            width: 32,
            height: 32,
            pitch_bytes: 128,
            layout: GuestColorLayout::LinearRgba8,
        };
        let samples = [
            PixelSample {
                x: 0,
                y: 0,
                rgba: [0, 0, 0, 255],
            },
            PixelSample {
                x: 16,
                y: 16,
                rgba: [255, 255, 255, 255],
            },
        ];
        let planned = stage_guest_color_resolve(surface, &pixels, samples).unwrap();
        assert_eq!(planned.writes.len(), 32 * 32);
        assert_eq!(planned.writes[0].value, 0x0000_00ff);
        assert_eq!(planned.writes[16 * 32 + 16].value, 0xffff_ffff);
        let mut tampered = pixels;
        let center = (16 * 32 + 16) * 4;
        tampered[center] = 0;
        assert_eq!(
            stage_guest_color_resolve(surface, &tampered, samples),
            Err(crate::guest_color_target::GuestColorResolveError::PixelMismatch)
        );
    }
}
