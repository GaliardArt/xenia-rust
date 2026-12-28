//! Vulkan 1.3 device, images and per-frame resources of the general renderer.

use std::sync::{Arc, Mutex};

use ash::{Device, Entry, Instance, vk};

use super::blocks::{BLOCK_BYTES, Space};
use super::recorder::{Recorder, Step};

pub type GpuResult<T> = Result<T, vk::Result>;

/// Bytes each frame may upload before the renderer has to submit and wait.
pub const UPLOAD_BYTES: u64 = 128 << 20;
const DESCRIPTOR_SETS: u32 = 8192;
const DESCRIPTOR_IMAGES: u32 = 65536;

pub struct Gpu {
    _entry: Entry,
    instance: Instance,
    pub device: Device,
    pub queue: vk::Queue,
    pub family: u32,
    pub name: String,
    memory: vk::PhysicalDeviceMemoryProperties,
    /// What images are placed in.
    blocks: Mutex<Vec<Block>>,
    /// Nanoseconds per timestamp tick.
    pub timestamp_period: f32,
    /// Where uniform data may start.
    pub uniform_alignment: u64,
}

struct Block {
    memory: vk::DeviceMemory,
    kind: u32,
    space: Space,
}

/// The memory of an image.
#[derive(Clone, Copy)]
struct Place {
    memory: vk::DeviceMemory,
    offset: u64,
    /// The bytes taken from a block; `None` if the memory is the image's own.
    shared: Option<u64>,
}

pub struct Image {
    pub image: vk::Image,
    place: Place,
    pub format: vk::Format,
    pub width: u32,
    pub height: u32,
    pub kind: vk::ImageViewType,
    pub levels: u32,
    pub usage: vk::ImageUsageFlags,
    views: Vec<(vk::ComponentMapping, vk::ImageView)>,
    /// Of the depth alone.
    depth_view: Option<vk::ImageView>,
}

pub struct Buffer {
    pub buffer: vk::Buffer,
    memory: vk::DeviceMemory,
    pub mapped: *mut u8,
    pub size: u64,
}

// SAFETY: the mapping is owned by the buffer, which one thread has at a time: the renderer's, or
// the one showing pictures once the GPU is done with it.
unsafe impl Send for Buffer {}

pub struct ImageRequest {
    pub format: vk::Format,
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    pub kind: vk::ImageViewType,
    pub levels: u32,
    pub usage: vk::ImageUsageFlags,
}

impl Gpu {
    pub fn new() -> Result<Self, String> {
        // SAFETY: plain loader and instance creation; every handle is owned by the result.
        unsafe {
            let entry = Entry::load().map_err(|error| format!("Vulkan loader: {error}"))?;
            let application = vk::ApplicationInfo::default()
                .application_name(c"Xenia Rust")
                .api_version(vk::API_VERSION_1_3);
            let instance = entry
                .create_instance(
                    &vk::InstanceCreateInfo::default().application_info(&application),
                    None,
                )
                .map_err(|error| format!("Vulkan instance: {error}"))?;
            let devices = instance
                .enumerate_physical_devices()
                .map_err(|error| format!("Vulkan devices: {error}"))?;
            let mut best: Option<(u32, vk::PhysicalDevice, u32, vk::PhysicalDeviceProperties)> =
                None;
            for physical in devices {
                let properties = instance.get_physical_device_properties(physical);
                if properties.api_version < vk::API_VERSION_1_3 {
                    continue;
                }
                let family = instance
                    .get_physical_device_queue_family_properties(physical)
                    .iter()
                    .position(|family| family.queue_flags.contains(vk::QueueFlags::GRAPHICS));
                let rank = match properties.device_type {
                    vk::PhysicalDeviceType::DISCRETE_GPU => 0,
                    vk::PhysicalDeviceType::INTEGRATED_GPU => 1,
                    _ => 2,
                };
                if let Some(family) = family {
                    if best.as_ref().is_none_or(|best| rank < best.0) {
                        best = Some((rank, physical, family as u32, properties));
                    }
                }
            }
            let (_, physical, family, properties) = best.ok_or("no Vulkan 1.3 graphics device")?;
            let supported = instance.get_physical_device_features(physical);
            let features = vk::PhysicalDeviceFeatures::default()
                .independent_blend(supported.independent_blend != 0)
                .depth_clamp(supported.depth_clamp != 0)
                .depth_bias_clamp(supported.depth_bias_clamp != 0)
                .sampler_anisotropy(supported.sampler_anisotropy != 0)
                .texture_compression_bc(supported.texture_compression_bc != 0);
            let mut features13 = vk::PhysicalDeviceVulkan13Features::default()
                .dynamic_rendering(true)
                .synchronization2(true);
            let mut features12 =
                vk::PhysicalDeviceVulkan12Features::default().sampler_mirror_clamp_to_edge(true);
            let priorities = [1.0];
            let queues = [vk::DeviceQueueCreateInfo::default()
                .queue_family_index(family)
                .queue_priorities(&priorities)];
            let device = instance
                .create_device(
                    physical,
                    &vk::DeviceCreateInfo::default()
                        .queue_create_infos(&queues)
                        .enabled_features(&features)
                        .push_next(&mut features12)
                        .push_next(&mut features13),
                    None,
                )
                .map_err(|error| format!("Vulkan device: {error}"))?;
            Ok(Self {
                queue: device.get_device_queue(family, 0),
                memory: instance.get_physical_device_memory_properties(physical),
                blocks: Mutex::default(),
                name: properties.device_name_as_c_str().map_or_else(
                    |_| "?".to_owned(),
                    |name| name.to_string_lossy().into_owned(),
                ),
                timestamp_period: properties.limits.timestamp_period,
                uniform_alignment: properties
                    .limits
                    .min_uniform_buffer_offset_alignment
                    .max(16),
                _entry: entry,
                instance,
                device,
                family,
            })
        }
    }

    fn memory_type(
        &self,
        requirements: vk::MemoryRequirements,
        flags: vk::MemoryPropertyFlags,
    ) -> Option<u32> {
        (0..self.memory.memory_type_count).find(|&index| {
            requirements.memory_type_bits & (1 << index) != 0
                && self.memory.memory_types[index as usize]
                    .property_flags
                    .contains(flags)
        })
    }

    /// Room for an image: in a block, or memory of its own if it is large or no block can be had.
    fn place(&self, requirements: vk::MemoryRequirements) -> GpuResult<Place> {
        let local = vk::MemoryPropertyFlags::DEVICE_LOCAL;
        let (size, alignment) = (requirements.size, requirements.alignment);
        if size <= BLOCK_BYTES / 8
            && let Some(kind) = self.memory_type(requirements, local)
        {
            let mut blocks = self.blocks.lock().expect("image blocks poisoned");
            let shared = |memory, offset| Place {
                memory,
                offset,
                shared: Some(size),
            };
            for block in blocks.iter_mut().filter(|block| block.kind == kind) {
                if let Some(offset) = block.space.take(size, alignment) {
                    return Ok(shared(block.memory, offset));
                }
            }
            let info = vk::MemoryAllocateInfo::default()
                .allocation_size(BLOCK_BYTES)
                .memory_type_index(kind);
            // SAFETY: the type index was reported by this device.
            if let Ok(memory) = unsafe { self.device.allocate_memory(&info, None) } {
                let mut space = Space::new(BLOCK_BYTES);
                let offset = space.take(size, alignment).expect("the block is empty");
                blocks.push(Block {
                    memory,
                    kind,
                    space,
                });
                return Ok(shared(memory, offset));
            }
        }
        let memory = self.allocate(requirements, local, vk::MemoryPropertyFlags::empty())?;
        Ok(Place {
            memory,
            offset: 0,
            shared: None,
        })
    }

    /// Gives back what [`Self::place`] took. One empty block is kept for what comes next.
    fn vacate(&self, place: Place) {
        let mut memory = place.memory;
        if let Some(size) = place.shared {
            let mut blocks = self.blocks.lock().expect("image blocks poisoned");
            let block = blocks.iter_mut().find(|block| block.memory == memory);
            let block = block.expect("a shared place is in a block");
            block.space.give_back(place.offset, size);
            let unused = |block: &Block| block.space.is_unused(BLOCK_BYTES);
            if blocks.iter().filter(|block| unused(block)).count() < 2 {
                return;
            }
            let at = blocks.iter().position(unused).expect("counted above");
            memory = blocks.swap_remove(at).memory;
        }
        // SAFETY: nothing is placed in this memory any more.
        unsafe { self.device.free_memory(memory, None) };
    }

    fn allocate(
        &self,
        requirements: vk::MemoryRequirements,
        wanted: vk::MemoryPropertyFlags,
        required: vk::MemoryPropertyFlags,
    ) -> GpuResult<vk::DeviceMemory> {
        let mut result = Err(vk::Result::ERROR_OUT_OF_DEVICE_MEMORY);
        for flags in [wanted, required] {
            let Some(index) = self.memory_type(requirements, flags) else {
                continue;
            };
            let info = vk::MemoryAllocateInfo::default()
                .allocation_size(requirements.size)
                .memory_type_index(index);
            // SAFETY: the type index was reported by this device.
            result = unsafe { self.device.allocate_memory(&info, None) };
            if result.is_ok() {
                break;
            }
        }
        result
    }

    pub fn image(&self, request: &ImageRequest) -> GpuResult<Image> {
        let volume = request.kind == vk::ImageViewType::TYPE_3D;
        let cube = request.kind == vk::ImageViewType::CUBE;
        let info = vk::ImageCreateInfo::default()
            .flags(if cube {
                vk::ImageCreateFlags::CUBE_COMPATIBLE
            } else {
                vk::ImageCreateFlags::empty()
            })
            .image_type(if volume {
                vk::ImageType::TYPE_3D
            } else {
                vk::ImageType::TYPE_2D
            })
            .format(request.format)
            .extent(vk::Extent3D {
                width: request.width,
                height: request.height,
                depth: if volume { request.depth } else { 1 },
            })
            .mip_levels(request.levels)
            .array_layers(if cube { 6 } else { 1 })
            .samples(vk::SampleCountFlags::TYPE_1)
            .usage(request.usage);
        // SAFETY: creation, binding and failure cleanup of handles this function owns.
        unsafe {
            let image = self.device.create_image(&info, None)?;
            let requirements = self.device.get_image_memory_requirements(image);
            let place = match self.place(requirements) {
                Ok(place) => place,
                Err(error) => {
                    self.device.destroy_image(image, None);
                    return Err(error);
                }
            };
            self.device
                .bind_image_memory(image, place.memory, place.offset)?;
            Ok(Image {
                image,
                place,
                format: request.format,
                width: request.width,
                height: request.height,
                kind: request.kind,
                levels: request.levels,
                usage: request.usage,
                views: Vec::new(),
                depth_view: None,
            })
        }
    }

    /// The view of `image` with the given component mapping, created on first use.
    pub fn view(
        &self,
        image: &mut Image,
        components: vk::ComponentMapping,
    ) -> GpuResult<vk::ImageView> {
        let same = |known: &vk::ComponentMapping| {
            (known.r, known.g, known.b, known.a)
                == (components.r, components.g, components.b, components.a)
        };
        if let Some((_, view)) = image.views.iter().find(|(known, _)| same(known)) {
            return Ok(*view);
        }
        let info = vk::ImageViewCreateInfo::default()
            .image(image.image)
            .view_type(image.kind)
            .format(image.format)
            .components(components)
            .subresource_range(whole(image.format));
        // SAFETY: the image is alive and the range covers it.
        let view = unsafe { self.device.create_image_view(&info, None)? };
        image.views.push((components, view));
        Ok(view)
    }

    /// To sample the depth of a depth and stencil image.
    pub fn depth_view(&self, image: &mut Image) -> GpuResult<vk::ImageView> {
        if let Some(view) = image.depth_view {
            return Ok(view);
        }
        let info = vk::ImageViewCreateInfo::default()
            .image(image.image)
            .view_type(image.kind)
            .format(image.format)
            .subresource_range(vk::ImageSubresourceRange {
                aspect_mask: vk::ImageAspectFlags::DEPTH,
                ..whole(image.format)
            });
        // SAFETY: the image is alive and the range covers it.
        let view = unsafe { self.device.create_image_view(&info, None)? };
        image.depth_view = Some(view);
        Ok(view)
    }

    pub fn destroy_image(&self, image: Image) {
        // SAFETY: callers only pass images no submitted work uses any more.
        unsafe {
            let views = image.views.into_iter().map(|(_, view)| view);
            for view in views.chain(image.depth_view) {
                self.device.destroy_image_view(view, None);
            }
            self.device.destroy_image(image.image, None);
        }
        self.vacate(image.place);
    }

    pub fn buffer(&self, size: u64, usage: vk::BufferUsageFlags, read: bool) -> GpuResult<Buffer> {
        let info = vk::BufferCreateInfo::default().size(size).usage(usage);
        let host = vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
        let wanted = if read {
            host | vk::MemoryPropertyFlags::HOST_CACHED
        } else {
            host
        };
        // SAFETY: creation, binding and mapping of handles this function owns.
        unsafe {
            let buffer = self.device.create_buffer(&info, None)?;
            let requirements = self.device.get_buffer_memory_requirements(buffer);
            let memory = self.allocate(requirements, wanted, host)?;
            self.device.bind_buffer_memory(buffer, memory, 0)?;
            let mapped =
                self.device
                    .map_memory(memory, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty())?;
            Ok(Buffer {
                buffer,
                memory,
                mapped: mapped.cast(),
                size,
            })
        }
    }

    /// A buffer only the GPU touches.
    pub fn local_buffer(&self, size: u64, usage: vk::BufferUsageFlags) -> GpuResult<Buffer> {
        let info = vk::BufferCreateInfo::default().size(size).usage(usage);
        // SAFETY: creation and binding of handles this function owns.
        unsafe {
            let buffer = self.device.create_buffer(&info, None)?;
            let requirements = self.device.get_buffer_memory_requirements(buffer);
            let local = vk::MemoryPropertyFlags::DEVICE_LOCAL;
            let memory = self.allocate(requirements, local, vk::MemoryPropertyFlags::empty())?;
            self.device.bind_buffer_memory(buffer, memory, 0)?;
            Ok(Buffer {
                buffer,
                memory,
                mapped: std::ptr::null_mut(),
                size,
            })
        }
    }

    pub fn destroy_buffer(&self, buffer: &Buffer) {
        // SAFETY: callers only pass buffers no submitted work uses any more.
        unsafe {
            self.device.destroy_buffer(buffer.buffer, None);
            self.device.free_memory(buffer.memory, None);
        }
    }

    /// `base`: where in the shared buffer this frame's uploads go.
    pub fn frame(&self, base: u64, recorder: Arc<Recorder>) -> GpuResult<Frame> {
        // SAFETY: plain creation of handles owned by the frame.
        unsafe {
            // Two pools: the buffers are recorded by different threads.
            let commands = || {
                let pool = self.device.create_command_pool(
                    &vk::CommandPoolCreateInfo::default()
                        .queue_family_index(self.family)
                        .flags(vk::CommandPoolCreateFlags::TRANSIENT),
                    None,
                )?;
                let commands = self.device.allocate_command_buffers(
                    &vk::CommandBufferAllocateInfo::default()
                        .command_pool(pool)
                        .level(vk::CommandBufferLevel::PRIMARY)
                        .command_buffer_count(1),
                )?;
                GpuResult::Ok((pool, commands[0]))
            };
            let (pool, uploads) = commands()?;
            let (draw_pool, draws) = commands()?;
            let sizes = [
                size(vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC, 16),
                size(vk::DescriptorType::STORAGE_BUFFER, 16),
                size(vk::DescriptorType::SAMPLED_IMAGE, DESCRIPTOR_IMAGES),
                size(vk::DescriptorType::SAMPLER, DESCRIPTOR_IMAGES),
                size(vk::DescriptorType::STORAGE_IMAGE, 1024),
            ];
            let descriptors = self.device.create_descriptor_pool(
                &vk::DescriptorPoolCreateInfo::default()
                    .max_sets(DESCRIPTOR_SETS)
                    .pool_sizes(&sizes),
                None,
            )?;
            Ok(Frame {
                pool,
                draw_pool,
                uploads,
                draws,
                recorder,
                fence: self
                    .device
                    .create_fence(&vk::FenceCreateInfo::default(), None)?,
                descriptors,
                upload: self.buffer(
                    UPLOAD_BYTES,
                    vk::BufferUsageFlags::UNIFORM_BUFFER
                        | vk::BufferUsageFlags::STORAGE_BUFFER
                        | vk::BufferUsageFlags::INDEX_BUFFER
                        | vk::BufferUsageFlags::TRANSFER_SRC,
                    false,
                )?,
                base,
                used: 0,
                sets: 0,
                images: 0,
                system_set: vk::DescriptorSet::null(),
                edram_set: vk::DescriptorSet::null(),
                garbage: Vec::new(),
                readback: None,
                submitted: false,
            })
        }
    }

    pub fn destroy_frame(&self, frame: Frame) {
        // SAFETY: called with the device idle.
        unsafe {
            self.device.destroy_command_pool(frame.pool, None);
            self.device.destroy_command_pool(frame.draw_pool, None);
            self.device.destroy_fence(frame.fence, None);
            self.device.destroy_descriptor_pool(frame.descriptors, None);
        }
        self.destroy_buffer(&frame.upload);
        for image in frame.garbage {
            self.destroy_image(image);
        }
        if let Some(readback) = frame.readback {
            self.destroy_buffer(&readback.buffer);
        }
    }
}

impl Drop for Gpu {
    fn drop(&mut self) {
        // SAFETY: the renderer destroyed everything created from the device first.
        unsafe {
            for block in self.blocks.lock().expect("image blocks poisoned").drain(..) {
                self.device.free_memory(block.memory, None);
            }
            self.device.destroy_device(None);
            self.instance.destroy_instance(None);
        }
    }
}

fn size(kind: vk::DescriptorType, count: u32) -> vk::DescriptorPoolSize {
    vk::DescriptorPoolSize::default()
        .ty(kind)
        .descriptor_count(count)
}

/// A guest frame on its way back to the host for presentation.
pub struct Readback {
    pub buffer: Buffer,
    pub width: u32,
    pub height: u32,
    /// Source component of each output channel (4 = zero, 5 = one).
    pub swizzle: [u8; 4],
}

impl Readback {
    /// The picture. The GPU must be done with it: it is, once the renderer gives this away.
    pub fn texels(&self) -> &[u8] {
        let length = self.width as usize * self.height as usize * 4;
        // SAFETY: the mapped, coherent buffer was made for that many bytes.
        unsafe { std::slice::from_raw_parts(self.buffer.mapped, length) }
    }
}

pub struct Frame {
    pub pool: vk::CommandPool,
    pub draw_pool: vk::CommandPool,
    /// Texture uploads, submitted ahead of `draws`.
    pub uploads: vk::CommandBuffer,
    draws: vk::CommandBuffer,
    recorder: Arc<Recorder>,
    pub fence: vk::Fence,
    pub descriptors: vk::DescriptorPool,
    pub upload: Buffer,
    /// Where in the renderer's `memory` draws find the content of `upload`.
    pub base: u64,
    pub used: u64,
    pub sets: u32,
    pub images: u32,
    pub system_set: vk::DescriptorSet,
    pub edram_set: vk::DescriptorSet,
    /// Images replaced while this frame may still use them.
    pub garbage: Vec<Image>,
    pub readback: Option<Readback>,
    pub submitted: bool,
}

impl Frame {
    /// The commands after `uploads`, once every step noted so far is recorded in them.
    pub fn draws(&self) -> vk::CommandBuffer {
        self.recorder.finish();
        self.draws
    }

    /// Has a step of a pass recorded into [`Self::draws`], some time soon.
    pub fn record(&self, step: Step) {
        self.recorder.push(self.draws, step);
    }

    /// Whether `bytes` more uploads and one more draw fit.
    pub fn has_room(&self, bytes: u64) -> bool {
        self.used + bytes + 4096 <= self.upload.size
            && self.sets + 2 <= DESCRIPTOR_SETS
            && self.images + 64 <= DESCRIPTOR_IMAGES
    }

    /// Reserves upload space; the caller has checked [`Self::has_room`].
    pub fn reserve(&mut self, bytes: usize, alignment: u64) -> (u64, &mut [u8]) {
        let offset = self.used.next_multiple_of(alignment);
        self.used = offset + bytes as u64;
        assert!(self.used <= self.upload.size, "upload buffer overflow");
        // SAFETY: the range lies inside the mapping and is handed out once per frame.
        let slice = unsafe {
            std::slice::from_raw_parts_mut(self.upload.mapped.add(offset as usize), bytes)
        };
        (offset, slice)
    }

    pub fn upload_words(&mut self, words: &[u32], alignment: u64) -> u64 {
        let (offset, target) = self.reserve(words.len() * 4, alignment);
        for (target, word) in target.chunks_exact_mut(4).zip(words) {
            target.copy_from_slice(&word.to_le_bytes());
        }
        offset
    }
}

/// Everything before is done, and seen, before anything after begins.
pub fn whole_barrier(device: &ash::Device, commands: vk::CommandBuffer) {
    let barrier = [vk::MemoryBarrier::default()
        .src_access_mask(vk::AccessFlags::MEMORY_WRITE)
        .dst_access_mask(vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE)];
    let all = vk::PipelineStageFlags::ALL_COMMANDS;
    // SAFETY: recording command buffer, outside a pass.
    unsafe {
        device.cmd_pipeline_barrier(
            commands,
            all,
            all,
            vk::DependencyFlags::empty(),
            &barrier,
            &[],
            &[],
        );
    }
}

pub fn aspect(format: vk::Format) -> vk::ImageAspectFlags {
    if format == vk::Format::D32_SFLOAT_S8_UINT {
        vk::ImageAspectFlags::DEPTH | vk::ImageAspectFlags::STENCIL
    } else {
        vk::ImageAspectFlags::COLOR
    }
}

/// Every level and layer of an image of `format`.
pub fn whole(format: vk::Format) -> vk::ImageSubresourceRange {
    vk::ImageSubresourceRange {
        aspect_mask: aspect(format),
        base_mip_level: 0,
        level_count: vk::REMAINING_MIP_LEVELS,
        base_array_layer: 0,
        layer_count: vk::REMAINING_ARRAY_LAYERS,
    }
}

/// Level 0, layer 0 of one aspect.
pub fn first_layer(aspect: vk::ImageAspectFlags) -> vk::ImageSubresourceLayers {
    vk::ImageSubresourceLayers {
        aspect_mask: aspect,
        mip_level: 0,
        base_array_layer: 0,
        layer_count: 1,
    }
}
