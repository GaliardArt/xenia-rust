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

pub(crate) struct TextureResources {
    device: Device,
    pub(crate) image: vk::Image,
    memory: vk::DeviceMemory,
    view: vk::ImageView,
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
            if self.view != vk::ImageView::null() {
                self.device.destroy_image_view(self.view, None);
            }
            if self.image != vk::Image::null() {
                self.device.destroy_image(self.image, None);
            }
            if self.memory != vk::DeviceMemory::null() {
                self.device.free_memory(self.memory, None);
            }
        }
    }
}

impl VulkanBackend {
    /// Create the image (contents written, layout `PREINITIALIZED`), sampler and descriptor set.
    /// The draw's command buffer must transition the image to `SHADER_READ_ONLY_OPTIMAL`.
    pub(crate) fn create_texture_resources(
        &self,
        texture: &SampledTexture<'_>,
    ) -> Result<TextureResources, TextureResourceError> {
        let expected = u64::from(texture.width) * u64::from(texture.height) * 4;
        if texture.width == 0 || texture.height == 0 || expected != texture.rgba8.len() as u64 {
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
        if format.max_extent.width < texture.width || format.max_extent.height < texture.height {
            return Err(TextureResourceError::Unsupported);
        }
        let mut resources = TextureResources {
            device: device.clone(),
            image: vk::Image::null(),
            memory: vk::DeviceMemory::null(),
            view: vk::ImageView::null(),
            sampler: vk::Sampler::null(),
            set_layout: vk::DescriptorSetLayout::null(),
            pool: vk::DescriptorPool::null(),
            set: vk::DescriptorSet::null(),
        };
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
        resources.image = unsafe { device.create_image(&image_info, None) }
            .map_err(TextureResourceError::Vulkan)?;
        let requirements = unsafe { device.get_image_memory_requirements(resources.image) };
        let properties = unsafe {
            self.instance
                .get_physical_device_memory_properties(self.physical_device)
        };
        let memory_type = select_memory_type(
            &properties,
            requirements.memory_type_bits,
            vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
        )
        .ok_or(TextureResourceError::NoHostVisibleMemory)?;
        let allocate = vk::MemoryAllocateInfo::default()
            .allocation_size(requirements.size)
            .memory_type_index(memory_type);
        resources.memory = unsafe { device.allocate_memory(&allocate, None) }
            .map_err(TextureResourceError::Vulkan)?;
        unsafe { device.bind_image_memory(resources.image, resources.memory, 0) }
            .map_err(TextureResourceError::Vulkan)?;
        let layout = unsafe {
            device.get_image_subresource_layout(
                resources.image,
                vk::ImageSubresource {
                    aspect_mask: vk::ImageAspectFlags::COLOR,
                    mip_level: 0,
                    array_layer: 0,
                },
            )
        };
        let mapped = unsafe {
            device.map_memory(
                resources.memory,
                0,
                vk::WHOLE_SIZE,
                vk::MemoryMapFlags::empty(),
            )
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
        unsafe { device.unmap_memory(resources.memory) };
        let view_info = vk::ImageViewCreateInfo::default()
            .image(resources.image)
            .view_type(vk::ImageViewType::TYPE_2D)
            .format(TEXTURE_FORMAT)
            .subresource_range(
                vk::ImageSubresourceRange::default()
                    .aspect_mask(vk::ImageAspectFlags::COLOR)
                    .level_count(1)
                    .layer_count(1),
            );
        resources.view = unsafe { device.create_image_view(&view_info, None) }
            .map_err(TextureResourceError::Vulkan)?;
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
        let bindings = [vk::DescriptorSetLayoutBinding::default()
            .binding(0)
            .descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER)
            .descriptor_count(1)
            .stage_flags(vk::ShaderStageFlags::FRAGMENT)];
        resources.set_layout = unsafe {
            device.create_descriptor_set_layout(
                &vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings),
                None,
            )
        }
        .map_err(TextureResourceError::Vulkan)?;
        let sizes = [vk::DescriptorPoolSize::default()
            .ty(vk::DescriptorType::COMBINED_IMAGE_SAMPLER)
            .descriptor_count(1)];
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
        let image_info = [vk::DescriptorImageInfo::default()
            .sampler(resources.sampler)
            .image_view(resources.view)
            .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)];
        let write = [vk::WriteDescriptorSet::default()
            .dst_set(resources.set)
            .dst_binding(0)
            .descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER)
            .image_info(&image_info)];
        unsafe { device.update_descriptor_sets(&write, &[]) };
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
