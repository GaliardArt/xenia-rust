//! A single sampled 2D RGBA8 texture for a diagnostic draw: a linear host-visible image, a
//! nearest/clamp sampler and one combined-image-sampler descriptor (set 0, binding 0).
//!
//! Sampling state is fixed (nearest filtering, clamp to edge, no mips) because the only accepted
//! Xenos fetch is the plain `tfetch2D`; honoring a fetch constant's own filter/clamp fields is not
//! implemented and the caller must not claim it.

use crate::{VulkanBackend, select_memory_type};
use ash::{Device, vk};

/// RGBA8 texels, row-major, already in the order the shader should see them (the fetch
/// constant's swizzle is applied by the caller).
#[derive(Clone, Copy, Debug)]
pub struct SampledTexture<'a> {
    pub width: u32,
    pub height: u32,
    pub rgba8: &'a [u8],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TextureResourceError {
    InvalidSize,
    /// The device cannot sample a linear RGBA8 2D image of this size.
    Unsupported,
    NoHostVisibleMemory,
    Vulkan(vk::Result),
}

pub(crate) const TEXTURE_FORMAT: vk::Format = vk::Format::R8G8B8A8_UNORM;

/// One host-visible linear image with its view.
pub(crate) struct TextureImage {
    pub(crate) image: vk::Image,
    memory: vk::DeviceMemory,
    view: vk::ImageView,
}

/// A host-visible uniform buffer holding one stage's 256 float constants.
struct ConstantBuffer {
    buffer: vk::Buffer,
    memory: vk::DeviceMemory,
}

/// Float constants of the draw's two stages: 256 `vec4` (1024 floats) each, in register order.
#[derive(Clone, Copy, Debug)]
pub struct FloatConstantBlocks<'a> {
    pub vertex: &'a [f32],
    pub pixel: &'a [f32],
}

pub(crate) struct TextureResources {
    device: Device,
    pub(crate) images: Vec<TextureImage>,
    constant_buffers: Vec<ConstantBuffer>,
    sampler: vk::Sampler,
    pub(crate) set_layout: vk::DescriptorSetLayout,
    pool: vk::DescriptorPool,
    pub(crate) set: vk::DescriptorSet,
}

impl Drop for TextureResources {
    fn drop(&mut self) {
        // SAFETY: all handles belong to this device; the caller has waited for the queue.
        unsafe {
            let _ = self.device.device_wait_idle();
            if self.pool != vk::DescriptorPool::null() {
                self.device.destroy_descriptor_pool(self.pool, None);
            }
            if self.set_layout != vk::DescriptorSetLayout::null() {
                self.device
                    .destroy_descriptor_set_layout(self.set_layout, None);
            }
            if self.sampler != vk::Sampler::null() {
                self.device.destroy_sampler(self.sampler, None);
            }
            for image in &self.images {
                if image.view != vk::ImageView::null() {
                    self.device.destroy_image_view(image.view, None);
                }
                if image.image != vk::Image::null() {
                    self.device.destroy_image(image.image, None);
                }
                if image.memory != vk::DeviceMemory::null() {
                    self.device.free_memory(image.memory, None);
                }
            }
            for constants in &self.constant_buffers {
                if constants.buffer != vk::Buffer::null() {
                    self.device.destroy_buffer(constants.buffer, None);
                }
                if constants.memory != vk::DeviceMemory::null() {
                    self.device.free_memory(constants.memory, None);
                }
            }
        }
    }
}

impl VulkanBackend {
    /// One texture at binding 0, no constants (the original single-texture form).
    #[cfg(test)]
    pub(crate) fn create_texture_resources(
        &self,
        texture: &SampledTexture<'_>,
    ) -> Result<TextureResources, TextureResourceError> {
        self.create_draw_resources(std::slice::from_ref(texture), None)
    }

    /// Create the images (contents written, layout `PREINITIALIZED`, binding = index), a shared
    /// sampler, the optional float-constant uniform buffers (bindings 16 and 17) and the
    /// descriptor set. The draw's command buffer must transition every image to
    /// `SHADER_READ_ONLY_OPTIMAL`.
    pub(crate) fn create_draw_resources(
        &self,
        textures: &[SampledTexture<'_>],
        constants: Option<FloatConstantBlocks<'_>>,
    ) -> Result<TextureResources, TextureResourceError> {
        if textures.len() > 16 {
            return Err(TextureResourceError::Unsupported);
        }
        for texture in textures {
            let expected = u64::from(texture.width) * u64::from(texture.height) * 4;
            if texture.width == 0 || texture.height == 0 || expected != texture.rgba8.len() as u64 {
                return Err(TextureResourceError::InvalidSize);
            }
        }
        if let Some(blocks) = constants
            && (blocks.vertex.len() != 1024 || blocks.pixel.len() != 1024)
        {
            return Err(TextureResourceError::InvalidSize);
        }
        let device = self.device.as_ref().expect("Vulkan device initialized");
        // SAFETY: live instance and physical device.
        let format = unsafe {
            self.instance.get_physical_device_image_format_properties(
                self.physical_device,
                TEXTURE_FORMAT,
                vk::ImageType::TYPE_2D,
                vk::ImageTiling::LINEAR,
                vk::ImageUsageFlags::SAMPLED,
                vk::ImageCreateFlags::empty(),
            )
        }
        .map_err(|_| TextureResourceError::Unsupported)?;
        for texture in textures {
            if format.max_extent.width < texture.width || format.max_extent.height < texture.height
            {
                return Err(TextureResourceError::Unsupported);
            }
        }
        let mut resources = TextureResources {
            device: device.clone(),
            images: Vec::new(),
            constant_buffers: Vec::new(),
            sampler: vk::Sampler::null(),
            set_layout: vk::DescriptorSetLayout::null(),
            pool: vk::DescriptorPool::null(),
            set: vk::DescriptorSet::null(),
        };
        let properties = unsafe {
            self.instance
                .get_physical_device_memory_properties(self.physical_device)
        };
        for texture in textures {
            resources.images.push(TextureImage {
                image: vk::Image::null(),
                memory: vk::DeviceMemory::null(),
                view: vk::ImageView::null(),
            });
            let slot = resources.images.len() - 1;
            let image_info = vk::ImageCreateInfo::default()
                .image_type(vk::ImageType::TYPE_2D)
                .format(TEXTURE_FORMAT)
                .extent(vk::Extent3D {
                    width: texture.width,
                    height: texture.height,
                    depth: 1,
                })
                .mip_levels(1)
                .array_layers(1)
                .samples(vk::SampleCountFlags::TYPE_1)
                .tiling(vk::ImageTiling::LINEAR)
                .usage(vk::ImageUsageFlags::SAMPLED)
                .sharing_mode(vk::SharingMode::EXCLUSIVE)
                .initial_layout(vk::ImageLayout::PREINITIALIZED);
            // SAFETY: valid create info on a live device; every handle is owned by `resources`.
            let image = unsafe { device.create_image(&image_info, None) }
                .map_err(TextureResourceError::Vulkan)?;
            resources.images[slot].image = image;
            let requirements = unsafe { device.get_image_memory_requirements(image) };
            let memory_type = select_memory_type(
                &properties,
                requirements.memory_type_bits,
                vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
            )
            .ok_or(TextureResourceError::NoHostVisibleMemory)?;
            let allocate = vk::MemoryAllocateInfo::default()
                .allocation_size(requirements.size)
                .memory_type_index(memory_type);
            let memory = unsafe { device.allocate_memory(&allocate, None) }
                .map_err(TextureResourceError::Vulkan)?;
            resources.images[slot].memory = memory;
            unsafe { device.bind_image_memory(image, memory, 0) }
                .map_err(TextureResourceError::Vulkan)?;
            let layout = unsafe {
                device.get_image_subresource_layout(
                    image,
                    vk::ImageSubresource {
                        aspect_mask: vk::ImageAspectFlags::COLOR,
                        mip_level: 0,
                        array_layer: 0,
                    },
                )
            };
            let mapped = unsafe {
                device.map_memory(memory, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty())
            }
            .map_err(TextureResourceError::Vulkan)?;
            let row_bytes = texture.width as usize * 4;
            for row in 0..texture.height as usize {
                let source = &texture.rgba8[row * row_bytes..(row + 1) * row_bytes];
                // SAFETY: `layout.offset + row * row_pitch + row_bytes` is inside the mapped
                // allocation by the image's own subresource layout.
                unsafe {
                    std::ptr::copy_nonoverlapping(
                        source.as_ptr(),
                        mapped
                            .cast::<u8>()
                            .add(layout.offset as usize + row * layout.row_pitch as usize),
                        row_bytes,
                    );
                }
            }
            unsafe { device.unmap_memory(memory) };
            let view_info = vk::ImageViewCreateInfo::default()
                .image(image)
                .view_type(vk::ImageViewType::TYPE_2D)
                .format(TEXTURE_FORMAT)
                .subresource_range(
                    vk::ImageSubresourceRange::default()
                        .aspect_mask(vk::ImageAspectFlags::COLOR)
                        .level_count(1)
                        .layer_count(1),
                );
            resources.images[slot].view = unsafe { device.create_image_view(&view_info, None) }
                .map_err(TextureResourceError::Vulkan)?;
        }
        if let Some(blocks) = constants {
            for floats in [blocks.vertex, blocks.pixel] {
                resources.constant_buffers.push(ConstantBuffer {
                    buffer: vk::Buffer::null(),
                    memory: vk::DeviceMemory::null(),
                });
                let slot = resources.constant_buffers.len() - 1;
                let info = vk::BufferCreateInfo::default()
                    .size(4096)
                    .usage(vk::BufferUsageFlags::UNIFORM_BUFFER)
                    .sharing_mode(vk::SharingMode::EXCLUSIVE);
                let buffer = unsafe { device.create_buffer(&info, None) }
                    .map_err(TextureResourceError::Vulkan)?;
                resources.constant_buffers[slot].buffer = buffer;
                let requirements = unsafe { device.get_buffer_memory_requirements(buffer) };
                let memory_type = select_memory_type(
                    &properties,
                    requirements.memory_type_bits,
                    vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
                )
                .ok_or(TextureResourceError::NoHostVisibleMemory)?;
                let memory = unsafe {
                    device.allocate_memory(
                        &vk::MemoryAllocateInfo::default()
                            .allocation_size(requirements.size)
                            .memory_type_index(memory_type),
                        None,
                    )
                }
                .map_err(TextureResourceError::Vulkan)?;
                resources.constant_buffers[slot].memory = memory;
                unsafe { device.bind_buffer_memory(buffer, memory, 0) }
                    .map_err(TextureResourceError::Vulkan)?;
                let mapped = unsafe {
                    device.map_memory(memory, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty())
                }
                .map_err(TextureResourceError::Vulkan)?;
                // SAFETY: the buffer is 4096 bytes and `floats` holds exactly 1024 `f32`.
                unsafe {
                    std::ptr::copy_nonoverlapping(
                        floats.as_ptr().cast::<u8>(),
                        mapped.cast::<u8>(),
                        4096,
                    );
                    device.unmap_memory(memory);
                }
            }
        }
        let sampler_info = vk::SamplerCreateInfo::default()
            .mag_filter(vk::Filter::NEAREST)
            .min_filter(vk::Filter::NEAREST)
            .mipmap_mode(vk::SamplerMipmapMode::NEAREST)
            .address_mode_u(vk::SamplerAddressMode::CLAMP_TO_EDGE)
            .address_mode_v(vk::SamplerAddressMode::CLAMP_TO_EDGE)
            .address_mode_w(vk::SamplerAddressMode::CLAMP_TO_EDGE)
            .max_lod(0.0);
        resources.sampler = unsafe { device.create_sampler(&sampler_info, None) }
            .map_err(TextureResourceError::Vulkan)?;
        let mut bindings: Vec<vk::DescriptorSetLayoutBinding> = (0..textures.len() as u32)
            .map(|binding| {
                vk::DescriptorSetLayoutBinding::default()
                    .binding(binding)
                    .descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER)
                    .descriptor_count(1)
                    .stage_flags(vk::ShaderStageFlags::FRAGMENT)
            })
            .collect();
        if constants.is_some() {
            bindings.push(
                vk::DescriptorSetLayoutBinding::default()
                    .binding(crate::xenos_translator::VERTEX_CONSTANTS_BINDING)
                    .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER)
                    .descriptor_count(1)
                    .stage_flags(vk::ShaderStageFlags::VERTEX),
            );
            bindings.push(
                vk::DescriptorSetLayoutBinding::default()
                    .binding(crate::xenos_translator::PIXEL_CONSTANTS_BINDING)
                    .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER)
                    .descriptor_count(1)
                    .stage_flags(vk::ShaderStageFlags::FRAGMENT),
            );
        }
        resources.set_layout = unsafe {
            device.create_descriptor_set_layout(
                &vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings),
                None,
            )
        }
        .map_err(TextureResourceError::Vulkan)?;
        let mut sizes = Vec::new();
        if !textures.is_empty() {
            sizes.push(
                vk::DescriptorPoolSize::default()
                    .ty(vk::DescriptorType::COMBINED_IMAGE_SAMPLER)
                    .descriptor_count(textures.len() as u32),
            );
        }
        if constants.is_some() {
            sizes.push(
                vk::DescriptorPoolSize::default()
                    .ty(vk::DescriptorType::UNIFORM_BUFFER)
                    .descriptor_count(2),
            );
        }
        resources.pool = unsafe {
            device.create_descriptor_pool(
                &vk::DescriptorPoolCreateInfo::default()
                    .max_sets(1)
                    .pool_sizes(&sizes),
                None,
            )
        }
        .map_err(TextureResourceError::Vulkan)?;
        let layouts = [resources.set_layout];
        resources.set = unsafe {
            device.allocate_descriptor_sets(
                &vk::DescriptorSetAllocateInfo::default()
                    .descriptor_pool(resources.pool)
                    .set_layouts(&layouts),
            )
        }
        .map_err(TextureResourceError::Vulkan)?[0];
        let image_infos: Vec<[vk::DescriptorImageInfo; 1]> = resources
            .images
            .iter()
            .map(|image| {
                [vk::DescriptorImageInfo::default()
                    .sampler(resources.sampler)
                    .image_view(image.view)
                    .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)]
            })
            .collect();
        let buffer_infos: Vec<[vk::DescriptorBufferInfo; 1]> = resources
            .constant_buffers
            .iter()
            .map(|constants| {
                [vk::DescriptorBufferInfo::default()
                    .buffer(constants.buffer)
                    .offset(0)
                    .range(4096)]
            })
            .collect();
        let mut writes = Vec::new();
        for (binding, info) in image_infos.iter().enumerate() {
            writes.push(
                vk::WriteDescriptorSet::default()
                    .dst_set(resources.set)
                    .dst_binding(binding as u32)
                    .descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER)
                    .image_info(info),
            );
        }
        for (info, binding) in buffer_infos.iter().zip([
            crate::xenos_translator::VERTEX_CONSTANTS_BINDING,
            crate::xenos_translator::PIXEL_CONSTANTS_BINDING,
        ]) {
            writes.push(
                vk::WriteDescriptorSet::default()
                    .dst_set(resources.set)
                    .dst_binding(binding)
                    .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER)
                    .buffer_info(info),
            );
        }
        unsafe { device.update_descriptor_sets(&writes, &[]) };
        Ok(resources)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anarch_fixtures::{ANARCH_QUAD_PS, ANARCH_QUAD_VS};
    use crate::xenos_translator::{translate_pixel_shader, translate_vertex_shader};

    /// Two vec4 attributes per vertex, in the translated shader's fetch order: position (x y z w)
    /// then the texture coordinate (u v). Triangle strip over the whole target.
    fn full_target_quad_stream() -> Vec<u8> {
        let vertices: [([f32; 4], [f32; 4]); 4] = [
            ([-1.0, -1.0, 0.0, 1.0], [0.0, 0.0, 0.0, 0.0]),
            ([1.0, -1.0, 0.0, 1.0], [1.0, 0.0, 0.0, 0.0]),
            ([-1.0, 1.0, 0.0, 1.0], [0.0, 1.0, 0.0, 0.0]),
            ([1.0, 1.0, 0.0, 1.0], [1.0, 1.0, 0.0, 0.0]),
        ];
        vertices
            .iter()
            .flat_map(|(position, uv)| position.iter().chain(uv))
            .flat_map(|value| value.to_le_bytes())
            .collect()
    }

    #[test]
    fn a_translated_textured_quad_shows_each_texel_nearest_filtered() {
        let Ok(mut backend) = VulkanBackend::new() else {
            return; // no Vulkan device on this host
        };
        let vertex = translate_vertex_shader(&ANARCH_QUAD_VS).unwrap();
        let pixel = translate_pixel_shader(&ANARCH_QUAD_PS).unwrap();
        // 4x2 texels with distinct colors and alpha values.
        let texels: [[u8; 4]; 8] = [
            [255, 0, 0, 255],
            [0, 255, 0, 255],
            [0, 0, 255, 255],
            [255, 255, 0, 128],
            [0, 255, 255, 255],
            [255, 0, 255, 64],
            [10, 20, 30, 255],
            [200, 150, 100, 255],
        ];
        let rgba: Vec<u8> = texels.iter().flatten().copied().collect();
        let (target_w, target_h) = (64_u32, 32_u32);
        backend.create_offscreen_target(target_w, target_h).unwrap();
        backend
            .draw_translated_guest_textured_diagnostic(
                &vertex.spirv,
                &pixel.spirv,
                &full_target_quad_stream(),
                vertex.fetches.len() * 16,
                vk::PrimitiveTopology::TRIANGLE_STRIP,
                4,
                &SampledTexture {
                    width: 4,
                    height: 2,
                    rgba8: &rgba,
                },
                None,
            )
            .unwrap();
        let pixels = backend.read_offscreen_rgba8().unwrap();
        // Independent CPU reference: nearest neighbour over the whole target, sampling at the
        // pixel center (every texel covers a 16x16 block, so no pixel sits on a texel edge).
        let mut checked = 0;
        for y in 0..target_h {
            for x in 0..target_w {
                let texel = texels[((y * 2 / target_h) * 4 + x * 4 / target_w) as usize];
                let at = ((y * target_w + x) * 4) as usize;
                assert_eq!(pixels[at..at + 4], texel, "pixel ({x}, {y})");
                checked += 1;
            }
        }
        assert_eq!(checked, 64 * 32);
    }

    #[test]
    fn a_pixel_shader_constant_reaches_the_shader_through_the_uniform_block() {
        let Ok(mut backend) = VulkanBackend::new() else {
            return;
        };
        let vertex = translate_vertex_shader(&ANARCH_QUAD_VS).unwrap();
        // `max r0, r0` with both sources switched to the constant file: `max c0, c0` = c0.
        let mut microcode = ANARCH_QUAD_PS;
        microcode[11] &= !(0b11 << 30);
        let pixel = translate_pixel_shader(&microcode).unwrap();
        assert!(pixel.uses_float_constants && !vertex.uses_float_constants);
        let texel = [9_u8, 9, 9, 255];
        backend.create_offscreen_target(16, 16).unwrap();
        let mut vertex_constants = vec![0.0_f32; 1024];
        let mut pixel_constants = vec![0.0_f32; 1024];
        pixel_constants[..4].copy_from_slice(&[0.25, 0.5, 0.75, 1.0]);
        vertex_constants[0] = 7.0; // unused by this vertex shader, must not disturb the draw
        backend
            .draw_translated_guest_general_diagnostic(
                &vertex.spirv,
                &pixel.spirv,
                &full_target_quad_stream_triangles(),
                vertex.fetches.len() * 16,
                6,
                &[SampledTexture {
                    width: 1,
                    height: 1,
                    rgba8: &texel,
                }],
                Some(FloatConstantBlocks {
                    vertex: &vertex_constants,
                    pixel: &pixel_constants,
                }),
                None,
            )
            .unwrap();
        let pixels = backend.read_offscreen_rgba8().unwrap();
        for at in (0..pixels.len()).step_by(4) {
            let got = &pixels[at..at + 4];
            for (lane, want) in [64_i32, 128, 191, 255].into_iter().enumerate() {
                assert!(
                    (i32::from(got[lane]) - want).abs() <= 1,
                    "pixel {} lane {lane}: {got:?}",
                    at / 4
                );
            }
        }
    }

    /// The full-target quad as a triangle list (two triangles, six vertices).
    fn full_target_quad_stream_triangles() -> Vec<u8> {
        let corners: [([f32; 4], [f32; 4]); 4] = [
            ([-1.0, -1.0, 0.0, 1.0], [0.0, 0.0, 0.0, 0.0]),
            ([1.0, -1.0, 0.0, 1.0], [1.0, 0.0, 0.0, 0.0]),
            ([-1.0, 1.0, 0.0, 1.0], [0.0, 1.0, 0.0, 0.0]),
            ([1.0, 1.0, 0.0, 1.0], [1.0, 1.0, 0.0, 0.0]),
        ];
        [0_usize, 1, 2, 2, 1, 3]
            .iter()
            .flat_map(|&corner| corners[corner].0.iter().chain(&corners[corner].1))
            .flat_map(|value| value.to_le_bytes())
            .collect()
    }

    #[test]
    fn texture_sizes_that_do_not_match_the_data_are_refused() {
        let Ok(backend) = VulkanBackend::new() else {
            return;
        };
        let refuse = |width, height, len| {
            let data = vec![0_u8; len];
            backend
                .create_texture_resources(&SampledTexture {
                    width,
                    height,
                    rgba8: &data,
                })
                .err()
        };
        assert_eq!(refuse(4, 2, 31), Some(TextureResourceError::InvalidSize));
        assert_eq!(refuse(0, 2, 0), Some(TextureResourceError::InvalidSize));
        assert_eq!(refuse(4, 0, 0), Some(TextureResourceError::InvalidSize));
    }
}
