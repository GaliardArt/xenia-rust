//! Native Vulkan device bootstrap for the Xenia Rust GPU.
//!
//! This is intentionally not yet a graphics renderer. We create and own a
//! graphics-capable Vulkan device and command pool, but refuse guest draws
//! until shader translation, resource upload and a real graphics pipeline
//! exist. Returning success before those stages would corrupt guest fences.
//!
//! # Safety
//! Native Vulkan calls are unsafe FFI and must remain confined to this crate.
//! GPU command parsing, guest memory and the kernel remain safe Rust.

#![deny(unsafe_op_in_unsafe_fn)]

pub mod alu_pipeline;
#[cfg(test)]
mod anarch_fixtures;
mod diagnostic_pipeline;
pub mod draw_guest_memory;
pub mod draw_resources;
pub mod edram_persistence;
pub mod edram_tiled;
pub use diagnostic_pipeline::DiagnosticDrawError;
#[cfg(target_os = "linux")]
pub mod game_window;
pub mod gpu_draw_bridge;
pub mod guest_color_target;
pub mod guest_draw_preflight;
pub mod guest_draw_snapshot;
pub mod guest_pm4_target;
pub mod guest_resolve;
pub mod guest_rt_draw;
pub mod guest_rt_evidence;
pub mod guest_trace_gate;
pub mod guest_translated_draw;
pub mod guest_vertex_fetch;
pub mod pixel_alu;
pub mod pixel_spirv;
pub mod pm4_color_clear;
pub mod pm4_raster_proof;
pub mod pm4_raster_state;
#[cfg(target_os = "linux")]
pub mod present_xlib;
pub mod rectangle_list;
pub mod rectangle_list_preflight;
pub mod rectangle_list_spirv;
pub mod rectangle_list_vertex_stream;
pub mod renderer;
pub mod sampled_texture;
pub mod scalar_alu;
pub mod shader;
pub mod shader_addressing;
pub mod shader_exports;
pub mod shader_loop;
pub mod spirv_validation;
pub mod textured_strip_proof;
mod vertex_buffer;
pub mod vertex_fetch;
pub mod vertex_fetch_spirv;
pub mod vertex_position_stream;
pub mod xenos_texture;
pub mod xenos_translator;
pub use vertex_buffer::VertexBufferUploadError;
pub mod vertex_shader_reference;
pub mod vertex_spirv;
pub mod xsdk_first_pixel;
pub mod xsdk_first_vertex;

use ash::{Device, Entry, Instance, vk};
use std::fmt;
use xenia_core::{GpuDrawBackend, GpuDrawBackendError, GpuDrawCommand};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VulkanInitError {
    LoaderUnavailable,
    InstanceCreation(vk::Result),
    DeviceEnumeration(vk::Result),
    NoGraphicsDevice,
    DeviceCreation(vk::Result),
    CommandPoolCreation(vk::Result),
    ImageCreation(vk::Result),
    ImageMemoryAllocation(vk::Result),
    ImageMemoryBinding(vk::Result),
    ImageViewCreation(vk::Result),
    NoCompatibleImageMemory,
    InvalidImageExtent,
    CommandBufferAllocation(vk::Result),
    CommandBufferBegin(vk::Result),
    CommandBufferEnd(vk::Result),
    QueueSubmit(vk::Result),
    QueueWait(vk::Result),
    NoOffscreenTarget,
    ReadbackSizeOverflow,
    ReadbackBufferCreation(vk::Result),
    ReadbackMemoryAllocation(vk::Result),
    ReadbackMemoryBinding(vk::Result),
    ReadbackMemoryMapping(vk::Result),
    NoHostVisibleReadbackMemory,
    UploadLengthMismatch,
}

impl fmt::Display for VulkanInitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for VulkanInitError {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VulkanDeviceInfo {
    pub name: String,
    pub vendor_id: u32,
    pub device_id: u32,
    pub api_version: u32,
    pub queue_family_index: u32,
    pub device_type: vk::PhysicalDeviceType,
}

fn device_rank(device_type: vk::PhysicalDeviceType) -> u8 {
    if device_type == vk::PhysicalDeviceType::DISCRETE_GPU {
        0
    } else if device_type == vk::PhysicalDeviceType::INTEGRATED_GPU {
        1
    } else if device_type == vk::PhysicalDeviceType::VIRTUAL_GPU {
        2
    } else if device_type == vk::PhysicalDeviceType::CPU {
        3
    } else {
        4
    }
}

fn device_name(properties: &vk::PhysicalDeviceProperties) -> String {
    let bytes = properties
        .device_name
        .iter()
        .take_while(|byte| **byte != 0)
        .map(|byte| *byte as u8)
        .collect::<Vec<_>>();
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Owns the Vulkan entry, instance, device, graphics queue and command pool.
///
/// A loader or Vulkan graphics device is not necessary to compile the core.
/// Call `new` only when a host application actually requests a Vulkan device.
struct OffscreenTarget {
    image: vk::Image,
    memory: vk::DeviceMemory,
    view: vk::ImageView,
    width: u32,
    height: u32,
    layout: vk::ImageLayout,
}

/// Selects host-visible or device-local memory strictly from Vulkan's
/// advertised memory-type mask. An incompatible type must never be used.
fn select_memory_type(
    properties: &vk::PhysicalDeviceMemoryProperties,
    allowed_bits: u32,
    required: vk::MemoryPropertyFlags,
) -> Option<u32> {
    (0..properties.memory_type_count).find(|&index| {
        (allowed_bits & (1_u32 << index)) != 0
            && properties.memory_types[index as usize]
                .property_flags
                .contains(required)
    })
}

pub struct VulkanBackend {
    // Entry must remain alive until all handles loaded from it are destroyed.
    _entry: Entry,
    instance: Instance,
    device: Option<Device>,
    command_pool: Option<vk::CommandPool>,
    offscreen_target: Option<OffscreenTarget>,
    vertex_position_buffer: Option<vertex_buffer::VertexPositionBuffer>,
    physical_device: vk::PhysicalDevice,
    graphics_queue: vk::Queue,
    info: Option<VulkanDeviceInfo>,
    /// Standard alpha blend (SRC_ALPHA, ONE_MINUS_SRC_ALPHA) for the next textured draw.
    alpha_blend: bool,
}

impl VulkanBackend {
    pub fn new() -> Result<Self, VulkanInitError> {
        // SAFETY: Loading the Vulkan library performs driver FFI. Its lifetime
        // is extended by the _entry field for all loaded function pointers.
        let entry = unsafe { Entry::load() }.map_err(|_| VulkanInitError::LoaderUnavailable)?;
        let application_info = vk::ApplicationInfo::default()
            .application_name(c"Xenia Rust")
            .engine_name(c"Xenia Rust")
            .api_version(vk::API_VERSION_1_0);
        let create_info = vk::InstanceCreateInfo::default().application_info(&application_info);
        // SAFETY: No enabled instance extensions, valid pointers borrowed
        // from application_info, and no custom allocator.
        let instance = unsafe { entry.create_instance(&create_info, None) }
            .map_err(VulkanInitError::InstanceCreation)?;

        let mut backend = Self {
            _entry: entry,
            instance,
            device: None,
            command_pool: None,
            offscreen_target: None,
            vertex_position_buffer: None,
            alpha_blend: false,
            physical_device: vk::PhysicalDevice::null(),
            graphics_queue: vk::Queue::null(),
            info: None,
        };

        // SAFETY: A valid live instance is owned by backend.
        let devices = unsafe { backend.instance.enumerate_physical_devices() }
            .map_err(VulkanInitError::DeviceEnumeration)?;
        let mut selected = None;
        for physical_device in devices {
            // SAFETY: The physical device was returned by this live instance.
            let properties = unsafe {
                backend
                    .instance
                    .get_physical_device_properties(physical_device)
            };
            // SAFETY: Queue properties are queried from the same live instance.
            let families = unsafe {
                backend
                    .instance
                    .get_physical_device_queue_family_properties(physical_device)
            };
            let queue_family_index = families
                .iter()
                .position(|family| {
                    family.queue_count > 0 && family.queue_flags.contains(vk::QueueFlags::GRAPHICS)
                })
                .map(|index| index as u32);
            let Some(queue_family_index) = queue_family_index else {
                continue;
            };
            let rank = device_rank(properties.device_type);
            if selected
                .as_ref()
                .is_none_or(|(best_rank, _, _, _)| rank < *best_rank)
            {
                selected = Some((rank, physical_device, queue_family_index, properties));
            }
        }
        let Some((_, physical_device, queue_family_index, properties)) = selected else {
            return Err(VulkanInitError::NoGraphicsDevice);
        };

        let priorities = [1.0_f32];
        let queue_infos = [vk::DeviceQueueCreateInfo::default()
            .queue_family_index(queue_family_index)
            .queue_priorities(&priorities)];
        let device_info = vk::DeviceCreateInfo::default().queue_create_infos(&queue_infos);
        // SAFETY: A graphics family with at least one queue was enumerated
        // above, and the borrowed priority array lives across this call.
        let device = unsafe {
            backend
                .instance
                .create_device(physical_device, &device_info, None)
        }
        .map_err(VulkanInitError::DeviceCreation)?;
        backend.device = Some(device);
        let device_ref = backend.device.as_ref().expect("created Vulkan device");
        // SAFETY: Queue 0 was requested for the selected graphics family.
        backend.graphics_queue = unsafe { device_ref.get_device_queue(queue_family_index, 0) };
        let command_pool_info = vk::CommandPoolCreateInfo::default()
            .queue_family_index(queue_family_index)
            .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER);
        // SAFETY: command_pool_info refers to an existing queue family on
        // the device. The pool will be destroyed before the device.
        let command_pool = unsafe { device_ref.create_command_pool(&command_pool_info, None) }
            .map_err(VulkanInitError::CommandPoolCreation)?;
        backend.command_pool = Some(command_pool);
        backend.physical_device = physical_device;
        backend.info = Some(VulkanDeviceInfo {
            name: device_name(&properties),
            vendor_id: properties.vendor_id,
            device_id: properties.device_id,
            api_version: properties.api_version,
            queue_family_index,
            device_type: properties.device_type,
        });
        Ok(backend)
    }

    /// Allocates an offscreen RGBA8 color attachment in actual Vulkan device
    /// memory. This does NOT submit a guest draw or signal any guest fence.
    /// The target is owned by this backend and replaced transactionally.
    pub fn create_offscreen_target(
        &mut self,
        width: u32,
        height: u32,
    ) -> Result<(), VulkanInitError> {
        if width == 0 || height == 0 {
            return Err(VulkanInitError::InvalidImageExtent);
        }
        let device = self.device.as_ref().expect("Vulkan device initialized");
        let properties = unsafe {
            self.instance
                .get_physical_device_properties(self.physical_device)
        };
        if width > properties.limits.max_image_dimension2_d
            || height > properties.limits.max_image_dimension2_d
        {
            return Err(VulkanInitError::InvalidImageExtent);
        }
        let image_info = vk::ImageCreateInfo::default()
            .image_type(vk::ImageType::TYPE_2D)
            .format(vk::Format::R8G8B8A8_UNORM)
            .extent(vk::Extent3D {
                width,
                height,
                depth: 1,
            })
            .mip_levels(1)
            .array_layers(1)
            .samples(vk::SampleCountFlags::TYPE_1)
            .tiling(vk::ImageTiling::OPTIMAL)
            .usage(
                vk::ImageUsageFlags::COLOR_ATTACHMENT
                    | vk::ImageUsageFlags::TRANSFER_SRC
                    | vk::ImageUsageFlags::TRANSFER_DST,
            )
            .sharing_mode(vk::SharingMode::EXCLUSIVE)
            .initial_layout(vk::ImageLayout::UNDEFINED);
        // SAFETY: Valid image create info, live logical device and no custom allocator.
        let image = unsafe { device.create_image(&image_info, None) }
            .map_err(VulkanInitError::ImageCreation)?;
        // SAFETY: image is owned by the same live device.
        let requirements = unsafe { device.get_image_memory_requirements(image) };
        let memory_properties = unsafe {
            self.instance
                .get_physical_device_memory_properties(self.physical_device)
        };
        let Some(memory_type_index) = select_memory_type(
            &memory_properties,
            requirements.memory_type_bits,
            vk::MemoryPropertyFlags::DEVICE_LOCAL,
        ) else {
            unsafe { device.destroy_image(image, None) };
            return Err(VulkanInitError::NoCompatibleImageMemory);
        };
        let allocation_info = vk::MemoryAllocateInfo::default()
            .allocation_size(requirements.size)
            .memory_type_index(memory_type_index);
        // SAFETY: memory type is in the image requirements mask.
        let memory = match unsafe { device.allocate_memory(&allocation_info, None) } {
            Ok(memory) => memory,
            Err(error) => {
                unsafe { device.destroy_image(image, None) };
                return Err(VulkanInitError::ImageMemoryAllocation(error));
            }
        };
        // SAFETY: allocation meets the queried image size, alignment and type.
        if let Err(error) = unsafe { device.bind_image_memory(image, memory, 0) } {
            unsafe {
                device.destroy_image(image, None);
                device.free_memory(memory, None);
            }
            return Err(VulkanInitError::ImageMemoryBinding(error));
        }
        let subresource_range = vk::ImageSubresourceRange::default()
            .aspect_mask(vk::ImageAspectFlags::COLOR)
            .level_count(1)
            .layer_count(1);
        let view_info = vk::ImageViewCreateInfo::default()
            .image(image)
            .view_type(vk::ImageViewType::TYPE_2D)
            .format(vk::Format::R8G8B8A8_UNORM)
            .subresource_range(subresource_range);
        // SAFETY: image is live and the view format matches the attachment.
        let view = match unsafe { device.create_image_view(&view_info, None) } {
            Ok(view) => view,
            Err(error) => {
                unsafe {
                    device.destroy_image(image, None);
                    device.free_memory(memory, None);
                }
                return Err(VulkanInitError::ImageViewCreation(error));
            }
        };
        // No commands have been recorded against the previous attachment yet;
        // wait for idle nevertheless so future consumers cannot race replacement.
        unsafe { device.device_wait_idle() }.map_err(|error| {
            unsafe {
                device.destroy_image_view(view, None);
                device.destroy_image(image, None);
                device.free_memory(memory, None);
            }
            VulkanInitError::ImageMemoryBinding(error)
        })?;
        if let Some(previous) = self.offscreen_target.take() {
            unsafe {
                device.destroy_image_view(previous.view, None);
                device.destroy_image(previous.image, None);
                device.free_memory(previous.memory, None);
            }
        }
        self.offscreen_target = Some(OffscreenTarget {
            image,
            memory,
            view,
            width,
            height,
            layout: vk::ImageLayout::UNDEFINED,
        });
        Ok(())
    }

    /// Performs a real Vulkan clear on the offscreen color image and waits for
    /// GPU completion. This is a host-side renderer diagnostic, NOT an Xenos
    /// draw or presentation: it never advances the guest PM4 ring or fence.
    /// Enables standard alpha blending for the following textured diagnostic draws.
    pub fn set_alpha_blend(&mut self, enabled: bool) {
        self.alpha_blend = enabled;
    }

    pub fn clear_offscreen_target(&mut self, rgba: [f32; 4]) -> Result<(), VulkanInitError> {
        let target = self
            .offscreen_target
            .as_mut()
            .ok_or(VulkanInitError::NoOffscreenTarget)?;
        let device = self.device.as_ref().expect("Vulkan device initialized");
        let pool = self.command_pool.expect("Vulkan command pool initialized");
        let allocation = vk::CommandBufferAllocateInfo::default()
            .command_pool(pool)
            .level(vk::CommandBufferLevel::PRIMARY)
            .command_buffer_count(1);
        // SAFETY: pool belongs to this device; allocated buffer stays valid
        // until the submitted queue has become idle.
        let commands = unsafe { device.allocate_command_buffers(&allocation) }
            .map_err(VulkanInitError::CommandBufferAllocation)?;
        let command = commands[0];
        let recording = (|| {
            let begin = vk::CommandBufferBeginInfo::default()
                .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
            // SAFETY: command is newly allocated and not pending.
            unsafe { device.begin_command_buffer(command, &begin) }
                .map_err(VulkanInitError::CommandBufferBegin)?;
            let (source_stage, source_access) = match target.layout {
                vk::ImageLayout::UNDEFINED => (
                    vk::PipelineStageFlags::TOP_OF_PIPE,
                    vk::AccessFlags::empty(),
                ),
                vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL => (
                    vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
                    vk::AccessFlags::COLOR_ATTACHMENT_WRITE,
                ),
                _ => unreachable!("offscreen target layout is owned by this backend"),
            };
            let range = vk::ImageSubresourceRange::default()
                .aspect_mask(vk::ImageAspectFlags::COLOR)
                .level_count(1)
                .layer_count(1);
            let to_transfer = vk::ImageMemoryBarrier::default()
                .old_layout(target.layout)
                .new_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .image(target.image)
                .subresource_range(range)
                .src_access_mask(source_access)
                .dst_access_mask(vk::AccessFlags::TRANSFER_WRITE);
            // SAFETY: barriers refer to our live image and valid command buffer.
            unsafe {
                device.cmd_pipeline_barrier(
                    command,
                    source_stage,
                    vk::PipelineStageFlags::TRANSFER,
                    vk::DependencyFlags::empty(),
                    &[],
                    &[],
                    &[to_transfer],
                );
            }
            let clear = vk::ClearColorValue { float32: rgba };
            // SAFETY: image has TRANSFER_DST usage and transitioned to
            // TRANSFER_DST_OPTIMAL before this command executes.
            unsafe {
                device.cmd_clear_color_image(
                    command,
                    target.image,
                    vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                    &clear,
                    &[range],
                );
            }
            let to_attachment = vk::ImageMemoryBarrier::default()
                .old_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                .new_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .image(target.image)
                .subresource_range(range)
                .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                .dst_access_mask(
                    vk::AccessFlags::COLOR_ATTACHMENT_READ
                        | vk::AccessFlags::COLOR_ATTACHMENT_WRITE,
                );
            // SAFETY: the barrier orders the transfer write before subsequent
            // color attachment access on the same graphics queue.
            unsafe {
                device.cmd_pipeline_barrier(
                    command,
                    vk::PipelineStageFlags::TRANSFER,
                    vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
                    vk::DependencyFlags::empty(),
                    &[],
                    &[],
                    &[to_attachment],
                );
                device.end_command_buffer(command)
            }
            .map_err(VulkanInitError::CommandBufferEnd)?;
            let submit = vk::SubmitInfo::default().command_buffers(&commands);
            // SAFETY: recording completed successfully; the queue belongs to
            // the same device and command pool family.
            unsafe { device.queue_submit(self.graphics_queue, &[submit], vk::Fence::null()) }
                .map_err(VulkanInitError::QueueSubmit)?;
            // SAFETY: synchronously wait before recycling this command buffer.
            unsafe { device.queue_wait_idle(self.graphics_queue) }
                .map_err(VulkanInitError::QueueWait)?;
            Ok(())
        })();
        if recording.is_err() {
            // A queue failure can leave submitted commands in flight. Wait
            // for the whole device before releasing the command buffer.
            // If device idle also fails, retain the command buffer until the
            // command pool is destroyed instead of freeing pending work.
            if unsafe { device.device_wait_idle() }.is_err() {
                return recording;
            }
        }
        // SAFETY: successful submission was awaited or a failed operation
        // was followed by device idle; the buffer is no longer pending.
        unsafe { device.free_command_buffers(pool, &commands) };
        if recording.is_ok() {
            target.layout = vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL;
        } else {
            // A failed queue operation may have executed part of the clear.
            // Never reuse an image with uncertain Vulkan layout.
            target.layout = vk::ImageLayout::UNDEFINED;
        }
        recording
    }

    /// Reads the real offscreen Vulkan image into tightly packed RGBA8 bytes.
    ///
    /// The caller must have initialized the image (for example by executing
    /// clear_offscreen_target). No guest frame, fence or PM4 retirement is
    /// implied by this host diagnostic.
    pub fn read_offscreen_rgba8(&mut self) -> Result<Vec<u8>, VulkanInitError> {
        let target = self
            .offscreen_target
            .as_mut()
            .ok_or(VulkanInitError::NoOffscreenTarget)?;
        if target.layout != vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL {
            return Err(VulkanInitError::NoOffscreenTarget);
        }
        let bytes = u64::from(target.width)
            .checked_mul(u64::from(target.height))
            .and_then(|pixels| pixels.checked_mul(4))
            .ok_or(VulkanInitError::ReadbackSizeOverflow)?;
        let length = usize::try_from(bytes).map_err(|_| VulkanInitError::ReadbackSizeOverflow)?;
        let device = self.device.as_ref().expect("Vulkan device initialized");
        let pool = self.command_pool.expect("Vulkan command pool initialized");
        let create = vk::BufferCreateInfo::default()
            .size(bytes)
            .usage(vk::BufferUsageFlags::TRANSFER_DST)
            .sharing_mode(vk::SharingMode::EXCLUSIVE);
        // SAFETY: valid live device and a nonzero bounded staging buffer size.
        let buffer = unsafe { device.create_buffer(&create, None) }
            .map_err(VulkanInitError::ReadbackBufferCreation)?;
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
            return Err(VulkanInitError::NoHostVisibleReadbackMemory);
        };
        let allocation_info = vk::MemoryAllocateInfo::default()
            .allocation_size(requirements.size)
            .memory_type_index(memory_type_index);
        let memory = match unsafe { device.allocate_memory(&allocation_info, None) } {
            Ok(memory) => memory,
            Err(error) => {
                unsafe { device.destroy_buffer(buffer, None) };
                return Err(VulkanInitError::ReadbackMemoryAllocation(error));
            }
        };
        if let Err(error) = unsafe { device.bind_buffer_memory(buffer, memory, 0) } {
            unsafe {
                device.destroy_buffer(buffer, None);
                device.free_memory(memory, None);
            }
            return Err(VulkanInitError::ReadbackMemoryBinding(error));
        }

        let allocation = vk::CommandBufferAllocateInfo::default()
            .command_pool(pool)
            .level(vk::CommandBufferLevel::PRIMARY)
            .command_buffer_count(1);
        let commands = match unsafe { device.allocate_command_buffers(&allocation) } {
            Ok(commands) => commands,
            Err(error) => {
                unsafe {
                    device.destroy_buffer(buffer, None);
                    device.free_memory(memory, None);
                }
                return Err(VulkanInitError::CommandBufferAllocation(error));
            }
        };
        let command = commands[0];
        let recording = (|| {
            let begin = vk::CommandBufferBeginInfo::default()
                .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
            unsafe { device.begin_command_buffer(command, &begin) }
                .map_err(VulkanInitError::CommandBufferBegin)?;
            let range = vk::ImageSubresourceRange::default()
                .aspect_mask(vk::ImageAspectFlags::COLOR)
                .level_count(1)
                .layer_count(1);
            let to_source = vk::ImageMemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::COLOR_ATTACHMENT_WRITE)
                .dst_access_mask(vk::AccessFlags::TRANSFER_READ)
                .old_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                .new_layout(vk::ImageLayout::TRANSFER_SRC_OPTIMAL)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .image(target.image)
                .subresource_range(range);
            // SAFETY: command and image belong to this device. The barrier
            // orders previous color writes before transfer reads.
            unsafe {
                device.cmd_pipeline_barrier(
                    command,
                    vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
                    vk::PipelineStageFlags::TRANSFER,
                    vk::DependencyFlags::empty(),
                    &[],
                    &[],
                    &[to_source],
                );
            }
            let region = vk::BufferImageCopy::default()
                .image_subresource(
                    vk::ImageSubresourceLayers::default()
                        .aspect_mask(vk::ImageAspectFlags::COLOR)
                        .layer_count(1),
                )
                .image_extent(vk::Extent3D {
                    width: target.width,
                    height: target.height,
                    depth: 1,
                });
            // SAFETY: staging buffer is sized for the tightly packed RGBA8
            // image, and target was created with TRANSFER_SRC usage.
            unsafe {
                device.cmd_copy_image_to_buffer(
                    command,
                    target.image,
                    vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                    buffer,
                    &[region],
                );
            }
            let to_attachment = vk::ImageMemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::TRANSFER_READ)
                .dst_access_mask(
                    vk::AccessFlags::COLOR_ATTACHMENT_READ
                        | vk::AccessFlags::COLOR_ATTACHMENT_WRITE,
                )
                .old_layout(vk::ImageLayout::TRANSFER_SRC_OPTIMAL)
                .new_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .image(target.image)
                .subresource_range(range);
            let to_host = vk::BufferMemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                .dst_access_mask(vk::AccessFlags::HOST_READ)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .buffer(buffer)
                .size(bytes);
            // SAFETY: restore the image layout and make transfer output
            // available for coherent host reads before queue completion.
            unsafe {
                device.cmd_pipeline_barrier(
                    command,
                    vk::PipelineStageFlags::TRANSFER,
                    vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT | vk::PipelineStageFlags::HOST,
                    vk::DependencyFlags::empty(),
                    &[],
                    &[to_host],
                    &[to_attachment],
                );
                device.end_command_buffer(command)
            }
            .map_err(VulkanInitError::CommandBufferEnd)?;
            let submit = vk::SubmitInfo::default().command_buffers(&commands);
            unsafe { device.queue_submit(self.graphics_queue, &[submit], vk::Fence::null()) }
                .map_err(VulkanInitError::QueueSubmit)?;
            unsafe { device.queue_wait_idle(self.graphics_queue) }
                .map_err(VulkanInitError::QueueWait)?;
            // SAFETY: the transfer has completed; memory is HOST_VISIBLE
            // and HOST_COHERENT. The mapped pointer is valid for bytes.
            let pointer =
                unsafe { device.map_memory(memory, 0, bytes, vk::MemoryMapFlags::empty()) }
                    .map_err(VulkanInitError::ReadbackMemoryMapping)?;
            let mut rgba = vec![0_u8; length];
            unsafe {
                std::ptr::copy_nonoverlapping(pointer.cast::<u8>(), rgba.as_mut_ptr(), length);
                device.unmap_memory(memory);
            }
            Ok(rgba)
        })();
        // Device idle is a conservative fallback if recording or queue
        // submission failed. Never free resources while work may be pending.
        if recording.is_err() && unsafe { device.device_wait_idle() }.is_err() {
            target.layout = vk::ImageLayout::UNDEFINED;
            return recording;
        }
        unsafe {
            device.free_command_buffers(pool, &commands);
            device.destroy_buffer(buffer, None);
            device.free_memory(memory, None);
        }
        if recording.is_err() {
            // An error may leave the layout uncertain: prevent subsequent
            // reads/clears from assuming the previous attachment state.
            target.layout = vk::ImageLayout::UNDEFINED;
        }
        recording
    }

    /// Upload tightly packed guest EDRAM RGBA8 samples into the existing
    /// Vulkan color attachment, preserving them for an explicit LOAD draw.
    /// A completed queue wait is required before this method returns.
    /// This is a diagnostic attachment operation, NOT PM4 retirement.
    pub fn upload_offscreen_rgba8(&mut self, rgba: &[u8]) -> Result<(), VulkanInitError> {
        let target = self
            .offscreen_target
            .as_mut()
            .ok_or(VulkanInitError::NoOffscreenTarget)?;
        let bytes = u64::from(target.width)
            .checked_mul(u64::from(target.height))
            .and_then(|pixels| pixels.checked_mul(4))
            .ok_or(VulkanInitError::ReadbackSizeOverflow)?;
        if usize::try_from(bytes).ok() != Some(rgba.len()) {
            return Err(VulkanInitError::UploadLengthMismatch);
        }
        let device = self.device.as_ref().expect("Vulkan device initialized");
        let pool = self.command_pool.expect("Vulkan command pool initialized");
        let info = vk::BufferCreateInfo::default()
            .size(bytes)
            .usage(vk::BufferUsageFlags::TRANSFER_SRC)
            .sharing_mode(vk::SharingMode::EXCLUSIVE);
        // SAFETY: live Vulkan device, validated nonzero buffer length.
        let buffer = unsafe { device.create_buffer(&info, None) }
            .map_err(VulkanInitError::ReadbackBufferCreation)?;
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
            return Err(VulkanInitError::NoHostVisibleReadbackMemory);
        };
        let alloc = vk::MemoryAllocateInfo::default()
            .allocation_size(requirements.size)
            .memory_type_index(memory_type_index);
        let memory = match unsafe { device.allocate_memory(&alloc, None) } {
            Ok(memory) => memory,
            Err(error) => {
                unsafe { device.destroy_buffer(buffer, None) };
                return Err(VulkanInitError::ReadbackMemoryAllocation(error));
            }
        };
        if let Err(error) = unsafe { device.bind_buffer_memory(buffer, memory, 0) } {
            unsafe {
                device.destroy_buffer(buffer, None);
                device.free_memory(memory, None);
            }
            return Err(VulkanInitError::ReadbackMemoryBinding(error));
        }
        let mapped = unsafe { device.map_memory(memory, 0, bytes, vk::MemoryMapFlags::empty()) };
        match mapped {
            Ok(ptr) => unsafe {
                std::ptr::copy_nonoverlapping(rgba.as_ptr(), ptr.cast::<u8>(), rgba.len());
                device.unmap_memory(memory);
            },
            Err(error) => {
                unsafe {
                    device.destroy_buffer(buffer, None);
                    device.free_memory(memory, None);
                }
                return Err(VulkanInitError::ReadbackMemoryMapping(error));
            }
        }
        let allocate = vk::CommandBufferAllocateInfo::default()
            .command_pool(pool)
            .level(vk::CommandBufferLevel::PRIMARY)
            .command_buffer_count(1);
        let commands = match unsafe { device.allocate_command_buffers(&allocate) } {
            Ok(commands) => commands,
            Err(error) => {
                unsafe {
                    device.destroy_buffer(buffer, None);
                    device.free_memory(memory, None);
                }
                return Err(VulkanInitError::CommandBufferAllocation(error));
            }
        };
        let command = commands[0];
        let upload = (|| {
            let begin = vk::CommandBufferBeginInfo::default()
                .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
            unsafe { device.begin_command_buffer(command, &begin) }
                .map_err(VulkanInitError::CommandBufferBegin)?;
            let range = vk::ImageSubresourceRange::default()
                .aspect_mask(vk::ImageAspectFlags::COLOR)
                .level_count(1)
                .layer_count(1);
            let old_layout = target.layout;
            if old_layout != vk::ImageLayout::UNDEFINED
                && old_layout != vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL
            {
                return Err(VulkanInitError::NoOffscreenTarget);
            }
            let src_access = if old_layout == vk::ImageLayout::UNDEFINED {
                vk::AccessFlags::empty()
            } else {
                vk::AccessFlags::COLOR_ATTACHMENT_WRITE
            };
            let src_stage = if old_layout == vk::ImageLayout::UNDEFINED {
                vk::PipelineStageFlags::TOP_OF_PIPE
            } else {
                vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT
            };
            let to_transfer = vk::ImageMemoryBarrier::default()
                .src_access_mask(src_access)
                .dst_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                .old_layout(old_layout)
                .new_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .image(target.image)
                .subresource_range(range);
            unsafe {
                device.cmd_pipeline_barrier(
                    command,
                    src_stage,
                    vk::PipelineStageFlags::TRANSFER,
                    vk::DependencyFlags::empty(),
                    &[],
                    &[],
                    &[to_transfer],
                );
            }
            let region = vk::BufferImageCopy::default()
                .image_subresource(
                    vk::ImageSubresourceLayers::default()
                        .aspect_mask(vk::ImageAspectFlags::COLOR)
                        .layer_count(1),
                )
                .image_extent(vk::Extent3D {
                    width: target.width,
                    height: target.height,
                    depth: 1,
                });
            unsafe {
                device.cmd_copy_buffer_to_image(
                    command,
                    buffer,
                    target.image,
                    vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                    &[region],
                );
            }
            let to_attachment = vk::ImageMemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                .dst_access_mask(
                    vk::AccessFlags::COLOR_ATTACHMENT_READ
                        | vk::AccessFlags::COLOR_ATTACHMENT_WRITE,
                )
                .old_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                .new_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .image(target.image)
                .subresource_range(range);
            unsafe {
                device.cmd_pipeline_barrier(
                    command,
                    vk::PipelineStageFlags::TRANSFER,
                    vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
                    vk::DependencyFlags::empty(),
                    &[],
                    &[],
                    &[to_attachment],
                );
                device.end_command_buffer(command)
            }
            .map_err(VulkanInitError::CommandBufferEnd)?;
            let submit = vk::SubmitInfo::default().command_buffers(&commands);
            unsafe { device.queue_submit(self.graphics_queue, &[submit], vk::Fence::null()) }
                .map_err(VulkanInitError::QueueSubmit)?;
            unsafe { device.queue_wait_idle(self.graphics_queue) }
                .map_err(VulkanInitError::QueueWait)?;
            Ok(())
        })();
        if upload.is_err() && unsafe { device.device_wait_idle() }.is_err() {
            target.layout = vk::ImageLayout::UNDEFINED;
            return upload;
        }
        unsafe {
            device.free_command_buffers(pool, &commands);
            device.destroy_buffer(buffer, None);
            device.free_memory(memory, None);
        }
        target.layout = if upload.is_ok() {
            vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL
        } else {
            vk::ImageLayout::UNDEFINED
        };
        upload
    }

    /// Resource allocation is not guest rasterization or presentation.
    pub fn offscreen_target_extent(&self) -> Option<(u32, u32)> {
        self.offscreen_target
            .as_ref()
            .map(|target| (target.width, target.height))
    }

    /// Execute a device-wide memory dependency for Xenos MakeCoherent.
    /// All guest-facing Vulkan work currently uses this backend's graphics
    /// queue and is synchronously completed before a PM4 operation retires;
    /// guest resources are fetched from guest physical memory rather than
    /// retained in an implicit host-side texture/shader cache.
    pub fn make_coherent(&self) -> Result<(), GpuDrawBackendError> {
        let device = self
            .device
            .as_ref()
            .ok_or(GpuDrawBackendError::DeviceLost)?;
        let pool = self.command_pool.ok_or(GpuDrawBackendError::DeviceLost)?;
        let allocate = vk::CommandBufferAllocateInfo::default()
            .command_pool(pool)
            .level(vk::CommandBufferLevel::PRIMARY)
            .command_buffer_count(1);
        let commands = unsafe { device.allocate_command_buffers(&allocate) }
            .map_err(|_| GpuDrawBackendError::DeviceLost)?;
        let command = commands[0];
        let result = (|| {
            let begin = vk::CommandBufferBeginInfo::default()
                .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
            unsafe { device.begin_command_buffer(command, &begin) }
                .map_err(|_| GpuDrawBackendError::DeviceLost)?;
            let memory = vk::MemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::MEMORY_WRITE)
                .dst_access_mask(vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE);
            // SAFETY: The barrier is global to this device queue and orders
            // all prior memory writes before subsequent reads/writes.
            unsafe {
                device.cmd_pipeline_barrier(
                    command,
                    vk::PipelineStageFlags::ALL_COMMANDS,
                    vk::PipelineStageFlags::ALL_COMMANDS,
                    vk::DependencyFlags::empty(),
                    &[memory],
                    &[],
                    &[],
                );
                device.end_command_buffer(command)
            }
            .map_err(|_| GpuDrawBackendError::DeviceLost)?;
            let submit = vk::SubmitInfo::default().command_buffers(&commands);
            unsafe { device.queue_submit(self.graphics_queue, &[submit], vk::Fence::null()) }
                .map_err(|_| GpuDrawBackendError::DeviceLost)?;
            unsafe { device.queue_wait_idle(self.graphics_queue) }
                .map_err(|_| GpuDrawBackendError::DeviceLost)?;
            Ok(())
        })();
        unsafe { device.free_command_buffers(pool, &commands) };
        result
    }

    pub fn device_info(&self) -> &VulkanDeviceInfo {
        self.info.as_ref().expect("Vulkan device initialized")
    }

    /// True only for native host device setup. Guest shaders and drawing are
    /// not implemented, so this MUST NOT be interpreted as a rendered frame.
    pub fn is_device_initialized(&self) -> bool {
        self.device.is_some() && self.command_pool.is_some()
    }
}

impl GpuDrawBackend for VulkanBackend {
    fn execute_draw(
        &self,
        draw: &GpuDrawCommand,
        vertex_microcode: &[u32],
        pixel_microcode: &[u32],
        indices: &[u32],
        registers: &[u32],
    ) -> Result<(), GpuDrawBackendError> {
        use draw_resources::{DrawPreparationError, prepare_draw_resources};
        let preparation =
            prepare_draw_resources(draw, vertex_microcode, pixel_microcode, indices, registers);
        match preparation {
            Err(
                DrawPreparationError::MissingVertexShader
                | DrawPreparationError::MissingPixelShader,
            ) => Err(GpuDrawBackendError::MissingShader),
            Err(DrawPreparationError::FetchConstant(_)) => {
                Err(GpuDrawBackendError::ResourceUnavailable)
            }
            Err(_) | Ok(_) => {
                // A resource plan is not a rasterized draw. The vertex data
                // still requires guest memory access, shader translation,
                // Vulkan pipeline execution and completion synchronization.
                // Never falsely retire PM4 or signal a guest fence.
                Err(GpuDrawBackendError::UnsupportedState)
            }
        }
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
        use guest_draw_preflight::{GuestDrawPreflightError, prepare_guest_triangle};

        match prepare_guest_triangle(
            draw,
            vertex_microcode,
            pixel_microcode,
            indices,
            registers,
            read_physical,
        ) {
            Err(GuestDrawPreflightError::Resource(
                draw_resources::DrawPreparationError::MissingVertexShader
                | draw_resources::DrawPreparationError::MissingPixelShader,
            )) => Err(GpuDrawBackendError::MissingShader),
            Err(GuestDrawPreflightError::UnsupportedPrimitive) => {
                Err(GpuDrawBackendError::UnsupportedPrimitive)
            }
            Err(
                GuestDrawPreflightError::VertexReference(_)
                | GuestDrawPreflightError::InvalidVertexPositions(_)
                | GuestDrawPreflightError::Resource(
                    draw_resources::DrawPreparationError::FetchConstant(_),
                ),
            ) => Err(GpuDrawBackendError::ResourceUnavailable),
            // A positive preflight cannot retire PM4. The current GpuDrawBackend
            // contract uses &self, while buffer/target ownership and queue
            // synchronization require a per-draw mutable renderer transaction.
            // Neither translation nor staging is draw completion.
            Ok(_) | Err(_) => Err(GpuDrawBackendError::UnsupportedState),
        }
    }
}

impl Drop for VulkanBackend {
    fn drop(&mut self) {
        if let Some(device) = self.device.take() {
            // SAFETY: All device handles were created by this exact device.
            // Waiting for idle before destroying the pool prevents use-after-
            // free for future command-buffer workloads.
            unsafe {
                let _ = device.device_wait_idle();
                if let Some(buffer) = self.vertex_position_buffer.take() {
                    device.destroy_buffer(buffer.buffer, None);
                    device.free_memory(buffer.memory, None);
                }
                if let Some(target) = self.offscreen_target.take() {
                    device.destroy_image_view(target.view, None);
                    device.destroy_image(target.image, None);
                    device.free_memory(target.memory, None);
                }
                if let Some(pool) = self.command_pool.take() {
                    device.destroy_command_pool(pool, None);
                }
                device.destroy_device(None);
            }
        }
        // SAFETY: All child device handles are destroyed above, and Entry
        // is still alive until after this destructor completes.
        unsafe {
            self.instance.destroy_instance(None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offscreen_upload_roundtrips_pixels_and_rejects_invalid_sizes() {
        let Ok(mut gpu) = VulkanBackend::new() else {
            return;
        };
        gpu.create_offscreen_target(2, 2).unwrap();
        assert_eq!(
            gpu.upload_offscreen_rgba8(&[0; 15]),
            Err(VulkanInitError::UploadLengthMismatch)
        );
        let pixels = [
            0_u8, 0, 0, 255, 255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255,
        ];
        gpu.upload_offscreen_rgba8(&pixels).unwrap();
        assert_eq!(gpu.read_offscreen_rgba8().unwrap(), pixels);
        let next = [9_u8; 16];
        gpu.upload_offscreen_rgba8(&next).unwrap();
        assert_eq!(gpu.read_offscreen_rgba8().unwrap(), next);
    }

    #[test]
    fn hardware_device_selection_prefers_dedicated_graphics() {
        assert!(
            device_rank(vk::PhysicalDeviceType::DISCRETE_GPU)
                < device_rank(vk::PhysicalDeviceType::INTEGRATED_GPU)
        );
        assert!(
            device_rank(vk::PhysicalDeviceType::INTEGRATED_GPU)
                < device_rank(vk::PhysicalDeviceType::CPU)
        );
    }

    #[test]
    fn image_memory_type_selection_honors_allowed_bits_and_flags() {
        let mut properties = vk::PhysicalDeviceMemoryProperties {
            memory_type_count: 3,
            ..Default::default()
        };
        properties.memory_types[0].property_flags = vk::MemoryPropertyFlags::HOST_VISIBLE;
        properties.memory_types[1].property_flags = vk::MemoryPropertyFlags::DEVICE_LOCAL;
        properties.memory_types[2].property_flags =
            vk::MemoryPropertyFlags::DEVICE_LOCAL | vk::MemoryPropertyFlags::HOST_VISIBLE;
        assert_eq!(
            select_memory_type(&properties, 0b110, vk::MemoryPropertyFlags::DEVICE_LOCAL),
            Some(1)
        );
        assert_eq!(
            select_memory_type(&properties, 0b100, vk::MemoryPropertyFlags::DEVICE_LOCAL),
            Some(2)
        );
        assert_eq!(
            select_memory_type(&properties, 0b001, vk::MemoryPropertyFlags::DEVICE_LOCAL),
            None
        );
        assert_eq!(
            select_memory_type(&properties, 0, vk::MemoryPropertyFlags::empty()),
            None
        );
    }

    #[test]
    fn vk_device_name_decoding_ends_at_nul() {
        let mut properties = vk::PhysicalDeviceProperties::default();
        for (slot, byte) in properties.device_name.iter_mut().zip(b"GPU X\0bad".iter()) {
            *slot = *byte as i8;
        }
        assert_eq!(device_name(&properties), "GPU X");
    }
}
