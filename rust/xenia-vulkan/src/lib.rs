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
pub struct VulkanBackend {
    // Entry must remain alive until all handles loaded from it are destroyed.
    _entry: Entry,
    instance: Instance,
    device: Option<Device>,
    command_pool: Option<vk::CommandPool>,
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
    fn vk_device_name_decoding_ends_at_nul() {
        let mut properties = vk::PhysicalDeviceProperties::default();
        for (slot, byte) in properties.device_name.iter_mut().zip(b"GPU X\0bad".iter()) {
            *slot = *byte as i8;
        }
        assert_eq!(device_name(&properties), "GPU X");
    }
}
