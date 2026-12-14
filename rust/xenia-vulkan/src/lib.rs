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
    physical_device: vk::PhysicalDevice,
    graphics_queue: vk::Queue,
    info: Option<VulkanDeviceInfo>,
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
            .usage(vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::TRANSFER_SRC)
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
        });
        Ok(())
    }

    /// Resource allocation is not guest rasterization or presentation.
    pub fn offscreen_target_extent(&self) -> Option<(u32, u32)> {
        self.offscreen_target
            .as_ref()
            .map(|target| (target.width, target.height))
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
        _draw: &GpuDrawCommand,
        _vertex_microcode: &[u32],
        _pixel_microcode: &[u32],
        _indices: &[u32],
        _registers: &[u32],
    ) -> Result<(), GpuDrawBackendError> {
        // No shader translation / resource cache / graphics pipeline yet.
        // This must remain a hard refusal, never a successful no-op.
        Err(GpuDrawBackendError::UnsupportedState)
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
