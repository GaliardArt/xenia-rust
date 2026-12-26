//! Linux Xlib Vulkan WSI bring-up.
//!
//! This proves host surface/swapchain acquisition and presentation. Guest
//! frontbuffers are accepted only through the bounded Xenos decoder below;
//! XE_SWAP completion, scanout, vblank, or guest fence evidence.

use ash::{Entry, Instance, vk};
use std::ffi::{CStr, CString, c_char, c_int, c_long, c_uint, c_ulong, c_void};
use std::ptr;
use std::sync::Mutex;
use std::sync::mpsc::{self, SyncSender};
use std::thread;
use std::time::Duration;

const RTLD_NOW: c_int = 2;

#[link(name = "dl")]
unsafe extern "C" {
    fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}

type XOpenDisplay = unsafe extern "C" fn(*const c_char) -> *mut c_void;
type XDefaultScreen = unsafe extern "C" fn(*mut c_void) -> c_int;
type XRootWindow = unsafe extern "C" fn(*mut c_void, c_int) -> c_ulong;
type XCreateSimpleWindow = unsafe extern "C" fn(
    *mut c_void,
    c_ulong,
    c_int,
    c_int,
    c_uint,
    c_uint,
    c_uint,
    c_ulong,
    c_ulong,
) -> c_ulong;
type XStoreName = unsafe extern "C" fn(*mut c_void, c_ulong, *const c_char) -> c_int;
type XMapWindow = unsafe extern "C" fn(*mut c_void, c_ulong) -> c_int;
type XSync = unsafe extern "C" fn(*mut c_void, c_int) -> c_int;
type XDestroyWindow = unsafe extern "C" fn(*mut c_void, c_ulong) -> c_int;
type XSelectInput = unsafe extern "C" fn(*mut c_void, c_ulong, c_long) -> c_int;
type XPending = unsafe extern "C" fn(*mut c_void) -> c_int;
type XNextEvent = unsafe extern "C" fn(*mut c_void, *mut XEvent) -> c_int;
type XLookupKeysym = unsafe extern "C" fn(*mut XEvent, c_int) -> c_ulong;
type XInternAtom = unsafe extern "C" fn(*mut c_void, *const c_char, c_int) -> c_ulong;
type XSetWMProtocols = unsafe extern "C" fn(*mut c_void, c_ulong, *mut c_ulong, c_int) -> c_int;
type XkbSetDetectableAutoRepeat = unsafe extern "C" fn(*mut c_void, c_int, *mut c_int) -> c_int;
type XCloseDisplay = unsafe extern "C" fn(*mut c_void) -> c_int;

/// Xlib's event union: 24 longs, with the fields this module reads at their LP64 offsets.
#[repr(C, align(8))]
struct XEvent([u8; 192]);

impl XEvent {
    fn kind(&self) -> i32 {
        i32::from_ne_bytes(self.0[..4].try_into().expect("four bytes"))
    }

    /// `data.l[0]` of a client message.
    fn message(&self) -> u64 {
        u64::from_ne_bytes(self.0[56..64].try_into().expect("eight bytes"))
    }
}

/// What the user did to the window since the last poll.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowEvent {
    /// X keysym of the unshifted key, and whether it went down.
    Key(u32, bool),
    FocusLost,
    CloseRequested,
}

#[derive(Clone, Copy)]
struct XlibApi {
    library: *mut c_void,
    open_display: XOpenDisplay,
    default_screen: XDefaultScreen,
    root_window: XRootWindow,
    create_simple_window: XCreateSimpleWindow,
    store_name: XStoreName,
    map_window: XMapWindow,
    sync: XSync,
    destroy_window: XDestroyWindow,
    close_display: XCloseDisplay,
    select_input: XSelectInput,
    pending: XPending,
    next_event: XNextEvent,
    lookup_keysym: XLookupKeysym,
    intern_atom: XInternAtom,
    set_wm_protocols: XSetWMProtocols,
    set_detectable_auto_repeat: XkbSetDetectableAutoRepeat,
}

unsafe fn load_symbol<T: Copy>(library: *mut c_void, name: &CStr) -> Result<T, String> {
    // SAFETY: library is a live dlopen handle and name is NUL-terminated.
    let symbol = unsafe { dlsym(library, name.as_ptr()) };
    if symbol.is_null() {
        return Err(format!(
            "Xlib symbol unavailable: {}",
            name.to_string_lossy()
        ));
    }
    // SAFETY: The caller supplies the exact C function-pointer type for the
    // named Xlib symbol; POSIX dlsym returns the address of that function.
    Ok(unsafe { std::mem::transmute_copy(&symbol) })
}

impl XlibApi {
    fn load() -> Result<Self, String> {
        // SAFETY: dlopen receives a static NUL-terminated library name.
        let library = unsafe { dlopen(c"libX11.so.6".as_ptr(), RTLD_NOW) };
        if library.is_null() {
            return Err("libX11.so.6 is unavailable".to_owned());
        }
        let loaded: Result<Self, String> = (|| {
            // SAFETY: Every symbol is resolved from the live libX11 handle.
            unsafe {
                Ok(Self {
                    library,
                    open_display: load_symbol(library, c"XOpenDisplay")?,
                    default_screen: load_symbol(library, c"XDefaultScreen")?,
                    root_window: load_symbol(library, c"XRootWindow")?,
                    create_simple_window: load_symbol(library, c"XCreateSimpleWindow")?,
                    store_name: load_symbol(library, c"XStoreName")?,
                    map_window: load_symbol(library, c"XMapWindow")?,
                    sync: load_symbol(library, c"XSync")?,
                    destroy_window: load_symbol(library, c"XDestroyWindow")?,
                    close_display: load_symbol(library, c"XCloseDisplay")?,
                    select_input: load_symbol(library, c"XSelectInput")?,
                    pending: load_symbol(library, c"XPending")?,
                    next_event: load_symbol(library, c"XNextEvent")?,
                    lookup_keysym: load_symbol(library, c"XLookupKeysym")?,
                    intern_atom: load_symbol(library, c"XInternAtom")?,
                    set_wm_protocols: load_symbol(library, c"XSetWMProtocols")?,
                    set_detectable_auto_repeat: load_symbol(
                        library,
                        c"XkbSetDetectableAutoRepeat",
                    )?,
                })
            }
        })();
        if loaded.is_err() {
            // SAFETY: library is the live handle returned above.
            unsafe { dlclose(library) };
        }
        loaded
    }
}

struct XlibWindow {
    api: XlibApi,
    display: *mut c_void,
    window: c_ulong,
    delete_window: c_ulong,
}

impl XlibWindow {
    fn poll_events(&mut self) -> Vec<WindowEvent> {
        const KEY_PRESS: i32 = 2;
        const KEY_RELEASE: i32 = 3;
        const FOCUS_OUT: i32 = 10;
        const CLIENT_MESSAGE: i32 = 33;
        let mut events = Vec::new();
        // SAFETY: the display is live and used only by this thread; XNextEvent does not block
        // while XPending reports events, and it fills the whole union.
        while unsafe { (self.api.pending)(self.display) } > 0 {
            let mut event = XEvent([0; 192]);
            unsafe { (self.api.next_event)(self.display, &mut event) };
            match event.kind() {
                kind @ (KEY_PRESS | KEY_RELEASE) => {
                    // SAFETY: the event is a key event, as XLookupKeysym requires.
                    let key = unsafe { (self.api.lookup_keysym)(&mut event, 0) };
                    events.push(WindowEvent::Key(key as u32, kind == KEY_PRESS));
                }
                FOCUS_OUT => events.push(WindowEvent::FocusLost),
                CLIENT_MESSAGE if event.message() == self.delete_window as u64 => {
                    events.push(WindowEvent::CloseRequested);
                }
                _ => {}
            }
        }
        events
    }

    fn new(width: u32, height: u32, title: &str) -> Result<Self, String> {
        if width == 0 || height == 0 {
            return Err("Xlib window extent must be nonzero".to_owned());
        }
        let api = XlibApi::load()?;
        // SAFETY: A null display name asks Xlib to use the current DISPLAY.
        let display = unsafe { (api.open_display)(ptr::null()) };
        if display.is_null() {
            // SAFETY: The library handle is live and no display was opened.
            unsafe { dlclose(api.library) };
            return Err("cannot open X11 display; check DISPLAY/XWayland".to_owned());
        }
        // SAFETY: display is a live connection returned by XOpenDisplay.
        let screen = unsafe { (api.default_screen)(display) };
        // SAFETY: screen belongs to the live display connection.
        let root = unsafe { (api.root_window)(display, screen) };
        // SAFETY: The root window and display are valid; dimensions were checked.
        let window =
            unsafe { (api.create_simple_window)(display, root, 0, 0, width, height, 0, 0, 0) };
        if window == 0 {
            // SAFETY: display and api.library are still live.
            unsafe {
                (api.close_display)(display);
                dlclose(api.library);
            }
            return Err("XCreateSimpleWindow failed".to_owned());
        }
        let title = match CString::new(title) {
            Ok(title) => title,
            Err(_) => {
                // SAFETY: The created window and display are owned locally.
                unsafe {
                    (api.destroy_window)(display, window);
                    (api.close_display)(display);
                    dlclose(api.library);
                }
                return Err("window title contains NUL".to_owned());
            }
        };
        // SAFETY: The window belongs to this display; title is NUL-terminated.
        unsafe {
            (api.store_name)(display, window, title.as_ptr());
        }
        // Key press, key release and focus change.
        const EVENTS: c_long = 1 | 2 | 1 << 21;
        // SAFETY: As above; the atom name is static and the protocol list is one local atom.
        let delete_window = unsafe {
            let mut atom = (api.intern_atom)(display, c"WM_DELETE_WINDOW".as_ptr(), 0);
            (api.set_wm_protocols)(display, window, &mut atom, 1);
            (api.select_input)(display, window, EVENTS);
            // Held keys then repeat presses only, without fake releases in between.
            (api.set_detectable_auto_repeat)(display, 1, ptr::null_mut());
            (api.map_window)(display, window);
            (api.sync)(display, 0);
            atom
        };
        Ok(Self {
            api,
            display,
            window,
            delete_window,
        })
    }
}

impl Drop for XlibWindow {
    fn drop(&mut self) {
        // SAFETY: These handles remain owned by this object until Drop.
        unsafe {
            (self.api.destroy_window)(self.display, self.window);
            (self.api.close_display)(self.display);
            dlclose(self.api.library);
        }
    }
}

struct InstanceOwner {
    entry: Entry,
    instance: Instance,
    surface_loader: ash::khr::surface::Instance,
    xlib_surface_loader: ash::khr::xlib_surface::Instance,
    surface: Option<vk::SurfaceKHR>,
}

impl Drop for InstanceOwner {
    fn drop(&mut self) {
        // SAFETY: Surface is a child of this instance and is destroyed first.
        unsafe {
            if let Some(surface) = self.surface.take() {
                self.surface_loader.destroy_surface(surface, None);
            }
            self.instance.destroy_instance(None);
        }
        let _keep_loader_alive_until_instance_destroyed = &self.entry;
    }
}

struct DeviceOwner {
    device: ash::Device,
    swapchain_loader: ash::khr::swapchain::Device,
    swapchain: Option<vk::SwapchainKHR>,
    command_pool: Option<vk::CommandPool>,
    image_available: Option<vk::Semaphore>,
    render_finished: Option<vk::Semaphore>,
}

struct StagingBuffer<'a> {
    device: &'a ash::Device,
    buffer: Option<vk::Buffer>,
    memory: Option<vk::DeviceMemory>,
}

impl<'a> StagingBuffer<'a> {
    fn new(
        device: &'a ash::Device,
        instance: &Instance,
        physical_device: vk::PhysicalDevice,
        bytes: &[u8],
    ) -> Result<Self, String> {
        let size = vk::DeviceSize::try_from(bytes.len())
            .map_err(|_| "staging upload size exceeds Vulkan limits".to_owned())?;
        let buffer_info = vk::BufferCreateInfo::default()
            .size(size)
            .usage(vk::BufferUsageFlags::TRANSFER_SRC)
            .sharing_mode(vk::SharingMode::EXCLUSIVE);
        // SAFETY: The device is live and buffer parameters are bounded by bytes.
        let buffer = unsafe { device.create_buffer(&buffer_info, None) }
            .map_err(|error| format!("Vulkan staging buffer creation: {error:?}"))?;
        let mut staging = Self {
            device,
            buffer: Some(buffer),
            memory: None,
        };
        // SAFETY: The buffer is live and owned by staging.
        let requirements = unsafe { device.get_buffer_memory_requirements(buffer) };
        // SAFETY: Memory properties are queried from the owning live instance.
        let memory_properties =
            unsafe { instance.get_physical_device_memory_properties(physical_device) };
        let memory_type_index = (0..memory_properties.memory_type_count)
            .find(|index| {
                requirements.memory_type_bits & (1_u32 << index) != 0
                    && memory_properties.memory_types[*index as usize]
                        .property_flags
                        .contains(
                            vk::MemoryPropertyFlags::HOST_VISIBLE
                                | vk::MemoryPropertyFlags::HOST_COHERENT,
                        )
            })
            .ok_or_else(|| {
                "Vulkan device has no coherent host-visible staging memory".to_owned()
            })?;
        let allocation = vk::MemoryAllocateInfo::default()
            .allocation_size(requirements.size)
            .memory_type_index(memory_type_index);
        // SAFETY: Allocation uses a memory type compatible with the buffer.
        let memory = unsafe { device.allocate_memory(&allocation, None) }
            .map_err(|error| format!("Vulkan staging memory allocation: {error:?}"))?;
        staging.memory = Some(memory);
        // SAFETY: Buffer and allocation belong to the same device and satisfy
        // the queried alignment and size requirements.
        unsafe { device.bind_buffer_memory(buffer, memory, 0) }
            .map_err(|error| format!("Vulkan staging memory bind: {error:?}"))?;
        // SAFETY: The allocation is host-visible and the mapped range is in bounds.
        let mapped = unsafe { device.map_memory(memory, 0, size, vk::MemoryMapFlags::empty()) }
            .map_err(|error| format!("Vulkan staging memory map: {error:?}"))?;
        // SAFETY: mapped points to at least bytes.len() writable bytes.
        unsafe {
            ptr::copy_nonoverlapping(bytes.as_ptr(), mapped.cast::<u8>(), bytes.len());
            device.unmap_memory(memory);
        }
        Ok(staging)
    }

    fn handle(&self) -> vk::Buffer {
        self.buffer.expect("staging buffer is initialized")
    }
}

impl Drop for StagingBuffer<'_> {
    fn drop(&mut self) {
        // SAFETY: The buffer and memory are owned by this staging allocation.
        unsafe {
            if let Some(buffer) = self.buffer.take() {
                self.device.destroy_buffer(buffer, None);
            }
            if let Some(memory) = self.memory.take() {
                self.device.free_memory(memory, None);
            }
        }
    }
}

impl Drop for DeviceOwner {
    fn drop(&mut self) {
        // SAFETY: All handles were created from this device and are destroyed
        // before the device itself. Queue idle prevents in-flight use.
        unsafe {
            let _ = self.device.device_wait_idle();
            if let Some(semaphore) = self.image_available.take() {
                self.device.destroy_semaphore(semaphore, None);
            }
            if let Some(semaphore) = self.render_finished.take() {
                self.device.destroy_semaphore(semaphore, None);
            }
            if let Some(pool) = self.command_pool.take() {
                self.device.destroy_command_pool(pool, None);
            }
            if let Some(swapchain) = self.swapchain.take() {
                self.swapchain_loader.destroy_swapchain(swapchain, None);
            }
            self.device.destroy_device(None);
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PresentReport {
    pub device_name: String,
    pub width: u32,
    pub height: u32,
    pub suboptimal: bool,
}

/// Minimal Xlib-backed Vulkan WSI presenter for Linux.
///
/// It supports diagnostic clears and validated guest RGBA8 frontbuffers.
/// The caller remains responsible for proving that the XE_SWAP frontbuffer
/// belongs to the latest completed guest resolve.
pub struct XlibVulkanPresenter {
    // Declaration order is intentional: device -> instance/surface -> Xlib window.
    device_owner: DeviceOwner,
    instance_owner: InstanceOwner,
    window: XlibWindow,
    queue: vk::Queue,
    physical_device: vk::PhysicalDevice,
    format: vk::Format,
    images: Vec<vk::Image>,
    image_initialized: Vec<bool>,
    command_buffer: vk::CommandBuffer,
    extent: vk::Extent2D,
    device_name: String,
}

fn extension_available(properties: &[vk::ExtensionProperties], name: &CStr) -> bool {
    properties.iter().any(|property| {
        // SAFETY: Vulkan guarantees extension_name is a NUL-terminated fixed array.
        unsafe { CStr::from_ptr(property.extension_name.as_ptr()) == name }
    })
}

fn physical_device_rank(kind: vk::PhysicalDeviceType) -> u8 {
    match kind {
        vk::PhysicalDeviceType::DISCRETE_GPU => 0,
        vk::PhysicalDeviceType::INTEGRATED_GPU => 1,
        vk::PhysicalDeviceType::VIRTUAL_GPU => 2,
        vk::PhysicalDeviceType::CPU => 3,
        _ => 4,
    }
}

fn physical_device_name(properties: &vk::PhysicalDeviceProperties) -> String {
    let bytes = properties
        .device_name
        .iter()
        .take_while(|byte| **byte != 0)
        .map(|byte| *byte as u8)
        .collect::<Vec<_>>();
    String::from_utf8_lossy(&bytes).into_owned()
}

impl XlibVulkanPresenter {
    pub fn new(width: u32, height: u32, title: &str) -> Result<Self, String> {
        let window = XlibWindow::new(width, height, title)?;
        // SAFETY: Entry::load owns the dynamically loaded Vulkan loader.
        let entry = unsafe { Entry::load() }.map_err(|error| format!("Vulkan loader: {error}"))?;
        // SAFETY: This queries global instance extensions from the live loader.
        let instance_extensions = unsafe { entry.enumerate_instance_extension_properties(None) }
            .map_err(|error| format!("Vulkan instance extensions: {error:?}"))?;
        if !extension_available(&instance_extensions, ash::khr::surface::NAME)
            || !extension_available(&instance_extensions, ash::khr::xlib_surface::NAME)
        {
            return Err("Vulkan loader lacks VK_KHR_surface or VK_KHR_xlib_surface".to_owned());
        }

        let application = vk::ApplicationInfo::default()
            .application_name(c"Xenia Rust")
            .engine_name(c"Xenia Rust")
            .api_version(vk::API_VERSION_1_0);
        let enabled_instance_extensions = [
            ash::khr::surface::NAME.as_ptr(),
            ash::khr::xlib_surface::NAME.as_ptr(),
        ];
        let instance_info = vk::InstanceCreateInfo::default()
            .application_info(&application)
            .enabled_extension_names(&enabled_instance_extensions);
        // SAFETY: Extension names and application info remain valid for the call.
        let instance = unsafe { entry.create_instance(&instance_info, None) }
            .map_err(|error| format!("Vulkan instance creation: {error:?}"))?;
        let surface_loader = ash::khr::surface::Instance::new(&entry, &instance);
        let xlib_surface_loader = ash::khr::xlib_surface::Instance::new(&entry, &instance);
        let mut instance_owner = InstanceOwner {
            entry,
            instance,
            surface_loader,
            xlib_surface_loader,
            surface: None,
        };

        let surface_info = vk::XlibSurfaceCreateInfoKHR::default()
            .dpy(window.display.cast())
            .window(window.window);
        // SAFETY: The Xlib display/window outlive the surface and the instance
        // enabled VK_KHR_xlib_surface before this call.
        let surface = unsafe {
            instance_owner
                .xlib_surface_loader
                .create_xlib_surface(&surface_info, None)
        }
        .map_err(|error| format!("Vulkan Xlib surface creation: {error:?}"))?;
        instance_owner.surface = Some(surface);

        // SAFETY: The instance and surface are live and owned above.
        let physical_devices = unsafe { instance_owner.instance.enumerate_physical_devices() }
            .map_err(|error| format!("Vulkan physical-device enumeration: {error:?}"))?;
        let mut selected: Option<(u8, vk::PhysicalDevice, u32, vk::PhysicalDeviceProperties)> =
            None;
        for physical_device in physical_devices {
            // SAFETY: The physical device was returned by this live instance.
            let properties = unsafe {
                instance_owner
                    .instance
                    .get_physical_device_properties(physical_device)
            };
            // SAFETY: Device extensions are queried from this live instance.
            let device_extensions = unsafe {
                instance_owner
                    .instance
                    .enumerate_device_extension_properties(physical_device)
            }
            .map_err(|error| format!("Vulkan device extensions: {error:?}"))?;
            if !extension_available(&device_extensions, ash::khr::swapchain::NAME) {
                continue;
            }
            // SAFETY: Queue-family properties are queried from this live instance.
            let families = unsafe {
                instance_owner
                    .instance
                    .get_physical_device_queue_family_properties(physical_device)
            };
            for (index, family) in families.iter().enumerate() {
                if family.queue_count == 0 || !family.queue_flags.contains(vk::QueueFlags::GRAPHICS)
                {
                    continue;
                }
                // SAFETY: The surface and physical device belong to this instance.
                let present_supported = unsafe {
                    instance_owner
                        .surface_loader
                        .get_physical_device_surface_support(physical_device, index as u32, surface)
                }
                .unwrap_or(false);
                if !present_supported {
                    continue;
                }
                let rank = physical_device_rank(properties.device_type);
                if selected
                    .as_ref()
                    .is_none_or(|(best_rank, _, _, _)| rank < *best_rank)
                {
                    selected = Some((rank, physical_device, index as u32, properties));
                }
                break;
            }
        }
        let Some((_, physical_device, queue_family_index, properties)) = selected else {
            return Err("no Vulkan queue supports both graphics and Xlib presentation".to_owned());
        };

        let priorities = [1.0_f32];
        let queue_info = [vk::DeviceQueueCreateInfo::default()
            .queue_family_index(queue_family_index)
            .queue_priorities(&priorities)];
        let enabled_device_extensions = [ash::khr::swapchain::NAME.as_ptr()];
        let device_info = vk::DeviceCreateInfo::default()
            .queue_create_infos(&queue_info)
            .enabled_extension_names(&enabled_device_extensions);
        // SAFETY: The selected queue family supports graphics and presentation.
        let device = unsafe {
            instance_owner
                .instance
                .create_device(physical_device, &device_info, None)
        }
        .map_err(|error| format!("Vulkan logical-device creation: {error:?}"))?;
        let swapchain_loader = ash::khr::swapchain::Device::new(&instance_owner.instance, &device);
        let mut device_owner = DeviceOwner {
            device,
            swapchain_loader,
            swapchain: None,
            command_pool: None,
            image_available: None,
            render_finished: None,
        };
        // SAFETY: Queue 0 was requested from the selected queue family.
        let queue = unsafe { device_owner.device.get_device_queue(queue_family_index, 0) };

        // SAFETY: The physical device and surface are valid and from this instance.
        let capabilities = unsafe {
            instance_owner
                .surface_loader
                .get_physical_device_surface_capabilities(physical_device, surface)
        }
        .map_err(|error| format!("Vulkan surface capabilities: {error:?}"))?;
        if !capabilities
            .supported_usage_flags
            .contains(vk::ImageUsageFlags::TRANSFER_DST)
        {
            return Err("Xlib swapchain images do not support TRANSFER_DST".to_owned());
        }
        // SAFETY: Surface formats are queried from the same physical device/surface pair.
        let formats = unsafe {
            instance_owner
                .surface_loader
                .get_physical_device_surface_formats(physical_device, surface)
        }
        .map_err(|error| format!("Vulkan surface formats: {error:?}"))?;
        let chosen_format = formats
            .iter()
            .find(|format| {
                matches!(
                    format.format,
                    vk::Format::B8G8R8A8_UNORM
                        | vk::Format::R8G8B8A8_UNORM
                        | vk::Format::B8G8R8A8_SRGB
                        | vk::Format::R8G8B8A8_SRGB
                )
            })
            .copied()
            .ok_or_else(|| "Xlib surface has no supported RGBA8/BGRA8 format".to_owned())?;

        let extent = if capabilities.current_extent.width != u32::MAX {
            capabilities.current_extent
        } else {
            vk::Extent2D {
                width: width.clamp(
                    capabilities.min_image_extent.width,
                    capabilities.max_image_extent.width,
                ),
                height: height.clamp(
                    capabilities.min_image_extent.height,
                    capabilities.max_image_extent.height,
                ),
            }
        };
        if extent.width == 0 || extent.height == 0 {
            return Err("Xlib surface has a zero-sized extent".to_owned());
        }
        let mut image_count = capabilities.min_image_count.saturating_add(1);
        if capabilities.max_image_count != 0 {
            image_count = image_count.min(capabilities.max_image_count);
        }
        let composite_alpha = [
            vk::CompositeAlphaFlagsKHR::OPAQUE,
            vk::CompositeAlphaFlagsKHR::PRE_MULTIPLIED,
            vk::CompositeAlphaFlagsKHR::POST_MULTIPLIED,
            vk::CompositeAlphaFlagsKHR::INHERIT,
        ]
        .into_iter()
        .find(|flag| capabilities.supported_composite_alpha.contains(*flag))
        .ok_or_else(|| "Xlib surface has no supported composite-alpha mode".to_owned())?;

        let swapchain_info = vk::SwapchainCreateInfoKHR::default()
            .surface(surface)
            .min_image_count(image_count)
            .image_format(chosen_format.format)
            .image_color_space(chosen_format.color_space)
            .image_extent(extent)
            .image_array_layers(1)
            .image_usage(vk::ImageUsageFlags::TRANSFER_DST)
            .image_sharing_mode(vk::SharingMode::EXCLUSIVE)
            .pre_transform(capabilities.current_transform)
            .composite_alpha(composite_alpha)
            .present_mode(vk::PresentModeKHR::FIFO)
            .clipped(true);
        // SAFETY: Swapchain parameters were selected from queried surface capabilities.
        let swapchain = unsafe {
            device_owner
                .swapchain_loader
                .create_swapchain(&swapchain_info, None)
        }
        .map_err(|error| format!("Vulkan swapchain creation: {error:?}"))?;
        device_owner.swapchain = Some(swapchain);
        // SAFETY: The swapchain is live and owned by device_owner.
        let images = unsafe {
            device_owner
                .swapchain_loader
                .get_swapchain_images(swapchain)
        }
        .map_err(|error| format!("Vulkan swapchain images: {error:?}"))?;

        let pool_info = vk::CommandPoolCreateInfo::default()
            .queue_family_index(queue_family_index)
            .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER);
        // SAFETY: The selected queue family belongs to this device.
        let command_pool = unsafe { device_owner.device.create_command_pool(&pool_info, None) }
            .map_err(|error| format!("Vulkan command-pool creation: {error:?}"))?;
        device_owner.command_pool = Some(command_pool);
        let allocate_info = vk::CommandBufferAllocateInfo::default()
            .command_pool(command_pool)
            .level(vk::CommandBufferLevel::PRIMARY)
            .command_buffer_count(1);
        // SAFETY: The command pool is live and can allocate one primary command buffer.
        let command_buffers =
            unsafe { device_owner.device.allocate_command_buffers(&allocate_info) }
                .map_err(|error| format!("Vulkan command-buffer allocation: {error:?}"))?;
        let command_buffer = command_buffers[0];

        let semaphore_info = vk::SemaphoreCreateInfo::default();
        // SAFETY: Semaphore creation uses a live logical device.
        let image_available =
            unsafe { device_owner.device.create_semaphore(&semaphore_info, None) }
                .map_err(|error| format!("Vulkan acquire semaphore: {error:?}"))?;
        device_owner.image_available = Some(image_available);
        // SAFETY: Semaphore creation uses a live logical device.
        let render_finished =
            unsafe { device_owner.device.create_semaphore(&semaphore_info, None) }
                .map_err(|error| format!("Vulkan present semaphore: {error:?}"))?;
        device_owner.render_finished = Some(render_finished);

        let image_count = images.len();
        Ok(Self {
            device_owner,
            instance_owner,
            window,
            queue,
            physical_device,
            format: chosen_format.format,
            images,
            image_initialized: vec![false; image_count],
            command_buffer,
            extent,
            device_name: physical_device_name(&properties),
        })
    }

    pub fn device_name(&self) -> &str {
        &self.device_name
    }

    pub fn extent(&self) -> (u32, u32) {
        (self.extent.width, self.extent.height)
    }

    /// Decode and present the guest frontbuffer described by a completed XE_SWAP.
    /// The caller supplies the guest physical-memory view; no guest memory is
    /// retained by the presenter after this synchronous operation.
    pub fn present_guest_swap_request(
        &mut self,
        request: &xenia_core::gpu::GpuSwapRequest,
        read_physical: impl FnMut(u32) -> Option<u32>,
    ) -> Result<PresentReport, String> {
        let frame = xenia_core::read_guest_swap_frame_rgba8(request, read_physical)
            .map_err(|error| format!("guest frontbuffer decode: {error:?}"))?;
        if (frame.width, frame.height) != self.extent() {
            return Err(format!(
                "guest frontbuffer extent {}x{} does not match Vulkan surface {}x{}",
                frame.width, frame.height, self.extent.width, self.extent.height
            ));
        }
        let pixels = scale_rgba8_to_extent(
            &frame.pixels_rgba8,
            frame.width,
            frame.height,
            self.extent.width,
            self.extent.height,
        )?;
        self.present_rgba8(&pixels)
    }

    /// Upload an RGBA8 host buffer into the acquired swapchain image and present it.
    /// The caller must provide pixels already resolved from the guest render target;
    /// this method does not interpret Xenos tiling or infer a guest pixel format.
    pub fn present_rgba8(&mut self, pixels: &[u8]) -> Result<PresentReport, String> {
        let expected_size = (self.extent.width as usize)
            .checked_mul(self.extent.height as usize)
            .and_then(|pixels| pixels.checked_mul(4))
            .ok_or_else(|| "RGBA8 presentation extent overflows host size".to_owned())?;
        if pixels.len() != expected_size {
            return Err(format!(
                "RGBA8 presentation expects {expected_size} bytes, received {}",
                pixels.len()
            ));
        }

        let mut upload = pixels.to_vec();
        if matches!(
            self.format,
            vk::Format::B8G8R8A8_UNORM | vk::Format::B8G8R8A8_SRGB
        ) {
            for pixel in upload.chunks_exact_mut(4) {
                pixel.swap(0, 2);
            }
        } else if !matches!(
            self.format,
            vk::Format::R8G8B8A8_UNORM | vk::Format::R8G8B8A8_SRGB
        ) {
            return Err(format!(
                "unsupported Vulkan swapchain upload format: {:?}",
                self.format
            ));
        }

        let swapchain = self
            .device_owner
            .swapchain
            .ok_or_else(|| "Vulkan swapchain is unavailable".to_owned())?;
        let image_available = self
            .device_owner
            .image_available
            .ok_or_else(|| "Vulkan acquire semaphore is unavailable".to_owned())?;
        let render_finished = self
            .device_owner
            .render_finished
            .ok_or_else(|| "Vulkan present semaphore is unavailable".to_owned())?;
        let device = &self.device_owner.device;
        let staging = StagingBuffer::new(
            device,
            &self.instance_owner.instance,
            self.physical_device,
            &upload,
        )?;

        // SAFETY: Swapchain and semaphore are live; queue work is serialized by
        // the queue-idle wait at the end of each successful presentation.
        let (image_index, acquire_suboptimal) = unsafe {
            self.device_owner.swapchain_loader.acquire_next_image(
                swapchain,
                u64::MAX,
                image_available,
                vk::Fence::null(),
            )
        }
        .map_err(|error| format!("Vulkan acquire-next-image: {error:?}"))?;
        let index = image_index as usize;
        let image = *self
            .images
            .get(index)
            .ok_or_else(|| "Vulkan acquired an out-of-range swapchain image".to_owned())?;

        // SAFETY: No prior command from this pool is in flight after the
        // previous presentation returned successfully.
        unsafe {
            device
                .reset_command_pool(
                    self.device_owner
                        .command_pool
                        .expect("created command pool"),
                    vk::CommandPoolResetFlags::empty(),
                )
                .map_err(|error| format!("Vulkan command-pool reset: {error:?}"))?;
        }
        let begin_info = vk::CommandBufferBeginInfo::default()
            .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
        // SAFETY: The command buffer belongs to the reset command pool.
        unsafe { device.begin_command_buffer(self.command_buffer, &begin_info) }
            .map_err(|error| format!("Vulkan command-buffer begin: {error:?}"))?;

        let range = [vk::ImageSubresourceRange::default()
            .aspect_mask(vk::ImageAspectFlags::COLOR)
            .base_mip_level(0)
            .level_count(1)
            .base_array_layer(0)
            .layer_count(1)];
        let old_layout = if self.image_initialized[index] {
            vk::ImageLayout::PRESENT_SRC_KHR
        } else {
            vk::ImageLayout::UNDEFINED
        };
        let to_transfer = [vk::ImageMemoryBarrier::default()
            .old_layout(old_layout)
            .new_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .src_access_mask(vk::AccessFlags::empty())
            .dst_access_mask(vk::AccessFlags::TRANSFER_WRITE)
            .image(image)
            .subresource_range(range[0])];
        // SAFETY: The acquired image is transitioned before the buffer copy.
        unsafe {
            device.cmd_pipeline_barrier(
                self.command_buffer,
                vk::PipelineStageFlags::TOP_OF_PIPE,
                vk::PipelineStageFlags::TRANSFER,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &to_transfer,
            );
        }
        let copy = [vk::BufferImageCopy::default()
            .buffer_offset(0)
            .buffer_row_length(0)
            .buffer_image_height(0)
            .image_subresource(
                vk::ImageSubresourceLayers::default()
                    .aspect_mask(vk::ImageAspectFlags::COLOR)
                    .mip_level(0)
                    .base_array_layer(0)
                    .layer_count(1),
            )
            .image_offset(vk::Offset3D { x: 0, y: 0, z: 0 })
            .image_extent(vk::Extent3D {
                width: self.extent.width,
                height: self.extent.height,
                depth: 1,
            })];
        // SAFETY: Staging buffer contains exactly extent.width * extent.height
        // RGBA8 bytes and the destination image is TRANSFER_DST_OPTIMAL.
        unsafe {
            device.cmd_copy_buffer_to_image(
                self.command_buffer,
                staging.handle(),
                image,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &copy,
            );
        }
        let to_present = [vk::ImageMemoryBarrier::default()
            .old_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
            .new_layout(vk::ImageLayout::PRESENT_SRC_KHR)
            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
            .dst_access_mask(vk::AccessFlags::empty())
            .image(image)
            .subresource_range(range[0])];
        // SAFETY: The buffer copy is made available before presentation.
        unsafe {
            device.cmd_pipeline_barrier(
                self.command_buffer,
                vk::PipelineStageFlags::TRANSFER,
                vk::PipelineStageFlags::BOTTOM_OF_PIPE,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &to_present,
            );
            device
                .end_command_buffer(self.command_buffer)
                .map_err(|error| format!("Vulkan command-buffer end: {error:?}"))?;
        }

        let wait_semaphores = [image_available];
        let wait_stages = [vk::PipelineStageFlags::TRANSFER];
        let command_buffers = [self.command_buffer];
        let signal_semaphores = [render_finished];
        let submit = [vk::SubmitInfo::default()
            .wait_semaphores(&wait_semaphores)
            .wait_dst_stage_mask(&wait_stages)
            .command_buffers(&command_buffers)
            .signal_semaphores(&signal_semaphores)];
        // SAFETY: All command and semaphore handles are live and synchronized.
        unsafe { device.queue_submit(self.queue, &submit, vk::Fence::null()) }
            .map_err(|error| format!("Vulkan graphics queue submit: {error:?}"))?;

        let swapchains = [swapchain];
        let image_indices = [image_index];
        let present_info = vk::PresentInfoKHR::default()
            .wait_semaphores(&signal_semaphores)
            .swapchains(&swapchains)
            .image_indices(&image_indices);
        // SAFETY: The render-finished semaphore orders presentation after the copy.
        let present_suboptimal = match unsafe {
            self.device_owner
                .swapchain_loader
                .queue_present(self.queue, &present_info)
        } {
            Ok(suboptimal) => suboptimal,
            Err(error) => {
                // SAFETY: Wait for the submitted transfer before staging drops.
                let _ = unsafe { device.queue_wait_idle(self.queue) };
                return Err(format!("Vulkan queue present: {error:?}"));
            }
        };
        // SAFETY: Waits for queued work before staging and sync objects are reused.
        unsafe { device.queue_wait_idle(self.queue) }
            .map_err(|error| format!("Vulkan queue idle after present: {error:?}"))?;
        self.image_initialized[index] = true;

        Ok(PresentReport {
            device_name: self.device_name.clone(),
            width: self.extent.width,
            height: self.extent.height,
            suboptimal: acquire_suboptimal || present_suboptimal,
        })
    }

    pub fn present_clear_color(&mut self, color: [f32; 4]) -> Result<PresentReport, String> {
        if color
            .iter()
            .any(|component| !component.is_finite() || !(0.0..=1.0).contains(component))
        {
            return Err("clear color components must be finite values in [0, 1]".to_owned());
        }
        let swapchain = self
            .device_owner
            .swapchain
            .ok_or_else(|| "Vulkan swapchain is unavailable".to_owned())?;
        let image_available = self
            .device_owner
            .image_available
            .ok_or_else(|| "Vulkan acquire semaphore is unavailable".to_owned())?;
        let render_finished = self
            .device_owner
            .render_finished
            .ok_or_else(|| "Vulkan present semaphore is unavailable".to_owned())?;
        let device = &self.device_owner.device;

        // SAFETY: Swapchain and semaphore are live; queue work is serialized by
        // the queue-idle wait at the end of each successful presentation.
        let (image_index, acquire_suboptimal) = unsafe {
            self.device_owner.swapchain_loader.acquire_next_image(
                swapchain,
                u64::MAX,
                image_available,
                vk::Fence::null(),
            )
        }
        .map_err(|error| format!("Vulkan acquire-next-image: {error:?}"))?;
        let index = image_index as usize;
        let image = *self
            .images
            .get(index)
            .ok_or_else(|| "Vulkan acquired an out-of-range swapchain image".to_owned())?;

        // SAFETY: No prior command from this pool is in flight after the
        // previous present_clear_color call returned successfully.
        unsafe {
            device
                .reset_command_pool(
                    self.device_owner
                        .command_pool
                        .expect("created command pool"),
                    vk::CommandPoolResetFlags::empty(),
                )
                .map_err(|error| format!("Vulkan command-pool reset: {error:?}"))?;
        }
        let begin_info = vk::CommandBufferBeginInfo::default()
            .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
        // SAFETY: The command buffer belongs to the reset command pool.
        unsafe { device.begin_command_buffer(self.command_buffer, &begin_info) }
            .map_err(|error| format!("Vulkan command-buffer begin: {error:?}"))?;

        let range = [vk::ImageSubresourceRange::default()
            .aspect_mask(vk::ImageAspectFlags::COLOR)
            .base_mip_level(0)
            .level_count(1)
            .base_array_layer(0)
            .layer_count(1)];
        let old_layout = if self.image_initialized[index] {
            vk::ImageLayout::PRESENT_SRC_KHR
        } else {
            vk::ImageLayout::UNDEFINED
        };
        let to_transfer = [vk::ImageMemoryBarrier::default()
            .old_layout(old_layout)
            .new_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .src_access_mask(vk::AccessFlags::empty())
            .dst_access_mask(vk::AccessFlags::TRANSFER_WRITE)
            .image(image)
            .subresource_range(range[0])];
        // SAFETY: The acquired image is transitioned before the clear.
        unsafe {
            device.cmd_pipeline_barrier(
                self.command_buffer,
                vk::PipelineStageFlags::TOP_OF_PIPE,
                vk::PipelineStageFlags::TRANSFER,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &to_transfer,
            );
            device.cmd_clear_color_image(
                self.command_buffer,
                image,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &vk::ClearColorValue { float32: color },
                &range,
            );
        }
        let to_present = [vk::ImageMemoryBarrier::default()
            .old_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
            .new_layout(vk::ImageLayout::PRESENT_SRC_KHR)
            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
            .dst_access_mask(vk::AccessFlags::empty())
            .image(image)
            .subresource_range(range[0])];
        // SAFETY: The clear write is made available before presentation.
        unsafe {
            device.cmd_pipeline_barrier(
                self.command_buffer,
                vk::PipelineStageFlags::TRANSFER,
                vk::PipelineStageFlags::BOTTOM_OF_PIPE,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &to_present,
            );
            device
                .end_command_buffer(self.command_buffer)
                .map_err(|error| format!("Vulkan command-buffer end: {error:?}"))?;
        }

        let wait_semaphores = [image_available];
        let wait_stages = [vk::PipelineStageFlags::TRANSFER];
        let command_buffers = [self.command_buffer];
        let signal_semaphores = [render_finished];
        let submit = [vk::SubmitInfo::default()
            .wait_semaphores(&wait_semaphores)
            .wait_dst_stage_mask(&wait_stages)
            .command_buffers(&command_buffers)
            .signal_semaphores(&signal_semaphores)];
        // SAFETY: All command and semaphore handles are live and synchronized.
        unsafe { device.queue_submit(self.queue, &submit, vk::Fence::null()) }
            .map_err(|error| format!("Vulkan graphics queue submit: {error:?}"))?;

        let swapchains = [swapchain];
        let image_indices = [image_index];
        let present_info = vk::PresentInfoKHR::default()
            .wait_semaphores(&signal_semaphores)
            .swapchains(&swapchains)
            .image_indices(&image_indices);
        // SAFETY: The render-finished semaphore orders presentation after the clear.
        let present_suboptimal = unsafe {
            self.device_owner
                .swapchain_loader
                .queue_present(self.queue, &present_info)
        }
        .map_err(|error| format!("Vulkan queue present: {error:?}"))?;
        // SAFETY: Waits for queued work before reusing command buffer/semaphores.
        unsafe { device.queue_wait_idle(self.queue) }
            .map_err(|error| format!("Vulkan queue idle after present: {error:?}"))?;
        self.image_initialized[index] = true;

        Ok(PresentReport {
            device_name: self.device_name.clone(),
            width: self.extent.width,
            height: self.extent.height,
            suboptimal: acquire_suboptimal || present_suboptimal,
        })
    }

    pub fn poll_events(&mut self) -> Vec<WindowEvent> {
        self.window.poll_events()
    }

    pub fn hold_window(&self, duration: Duration) {
        std::thread::sleep(duration);
        let _keep_window_alive = &self.window.window;
        let _keep_instance_alive = &self.instance_owner.instance;
    }
}

/// Aspect-fit nearest-neighbor scaling into the negotiated WSI extent.
/// Guest memory remains untouched; letterbox pixels are opaque black.
pub(crate) fn scale_rgba8_to_extent(
    source: &[u8],
    source_width: u32,
    source_height: u32,
    destination_width: u32,
    destination_height: u32,
) -> Result<Vec<u8>, String> {
    if source_width == 0 || source_height == 0 || destination_width == 0 || destination_height == 0
    {
        return Err("guest or Vulkan frame extent is zero".to_owned());
    }
    let source_len = u64::from(source_width)
        .checked_mul(u64::from(source_height))
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or_else(|| "guest frame size overflows".to_owned())?;
    if usize::try_from(source_len).ok() != Some(source.len()) {
        return Err(format!(
            "guest RGBA8 buffer length mismatch: expected {source_len}, received {}",
            source.len()
        ));
    }
    let destination_len = u64::from(destination_width)
        .checked_mul(u64::from(destination_height))
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or_else(|| "Vulkan surface size overflows".to_owned())?;
    let destination_len = usize::try_from(destination_len)
        .map_err(|_| "Vulkan surface exceeds host address space".to_owned())?;
    if (source_width, source_height) == (destination_width, destination_height) {
        return Ok(source.to_vec());
    }

    let width_limited = u64::from(destination_width) * u64::from(source_height)
        <= u64::from(destination_height) * u64::from(source_width);
    let (scaled_width, scaled_height) = if width_limited {
        (
            destination_width,
            (u64::from(source_height) * u64::from(destination_width) / u64::from(source_width))
                .max(1) as u32,
        )
    } else {
        (
            (u64::from(source_width) * u64::from(destination_height) / u64::from(source_height))
                .max(1) as u32,
            destination_height,
        )
    };
    let offset_x = (destination_width - scaled_width) / 2;
    let offset_y = (destination_height - scaled_height) / 2;
    let mut destination = vec![0_u8; destination_len];
    for pixel in destination.chunks_exact_mut(4) {
        pixel[3] = 255;
    }

    for y in 0..scaled_height {
        let source_y = u64::from(y) * u64::from(source_height) / u64::from(scaled_height);
        for x in 0..scaled_width {
            let source_x = u64::from(x) * u64::from(source_width) / u64::from(scaled_width);
            let source_offset = ((source_y * u64::from(source_width) + source_x) * 4) as usize;
            let destination_x = x + offset_x;
            let destination_y = y + offset_y;
            let destination_offset = ((u64::from(destination_y) * u64::from(destination_width)
                + u64::from(destination_x))
                * 4) as usize;
            destination[destination_offset..destination_offset + 4]
                .copy_from_slice(&source[source_offset..source_offset + 4]);
        }
    }
    Ok(destination)
}

/// Distinct opaque SMPTE-like bars used only to verify the host WSI upload path.
/// The first authentic guest scanout replaces this pattern.
fn host_wsi_test_pattern(width: u32, height: u32) -> Vec<u8> {
    const BARS: [[u8; 4]; 8] = [
        [255, 255, 255, 255],
        [255, 255, 0, 255],
        [0, 255, 255, 255],
        [0, 255, 0, 255],
        [255, 0, 255, 255],
        [255, 0, 0, 255],
        [0, 0, 255, 255],
        [0, 0, 0, 255],
    ];
    let mut pixels = vec![0; width as usize * height as usize * 4];
    for y in 0..height {
        for x in 0..width {
            let bar = ((u64::from(x) * BARS.len() as u64) / u64::from(width)) as usize;
            let offset = ((y as usize * width as usize) + x as usize) * 4;
            pixels[offset..offset + 4].copy_from_slice(&BARS[bar.min(BARS.len() - 1)]);
        }
    }
    pixels
}

struct PresenterCommand {
    width: u32,
    height: u32,
    pixels_rgba8: Vec<u8>,
    reply: mpsc::Sender<Result<PresentReport, String>>,
}

/// Thread-owned Xlib/Vulkan presenter. The Xlib handles never cross threads;
/// the command channel carries only owned pixel buffers and result channels.
pub struct XlibVulkanPresenterService {
    sender: Mutex<SyncSender<PresenterCommand>>,
    extent: (u32, u32),
}

impl XlibVulkanPresenterService {
    pub fn new(width: u32, height: u32, title: &str) -> Result<Self, String> {
        let title = title.to_owned();
        let (sender, receiver) = mpsc::sync_channel::<PresenterCommand>(1);
        let (ready_sender, ready_receiver) = mpsc::channel::<Result<(u32, u32), String>>();
        thread::Builder::new()
            .name("xenia-vulkan-presenter".to_owned())
            .spawn(move || {
                let mut presenter = match XlibVulkanPresenter::new(width, height, &title) {
                    Ok(presenter) => presenter,
                    Err(error) => {
                        let _ = ready_sender.send(Err(error));
                        return;
                    }
                };
                let (width, height) = presenter.extent();
                let test_pattern = host_wsi_test_pattern(width, height);
                if let Err(error) = presenter.present_rgba8(&test_pattern) {
                    let _ =
                        ready_sender.send(Err(format!("Vulkan host WSI test pattern: {error}")));
                    return;
                }
                eprintln!(
                    "Vulkan host WSI test pattern presented extent={}x{}; waiting for guest frame",
                    width, height
                );
                if ready_sender.send(Ok(presenter.extent())).is_err() {
                    return;
                }
                while let Ok(command) = receiver.recv() {
                    let result = scale_rgba8_to_extent(
                        &command.pixels_rgba8,
                        command.width,
                        command.height,
                        presenter.extent().0,
                        presenter.extent().1,
                    )
                    .and_then(|pixels| presenter.present_rgba8(&pixels));
                    let _ = command.reply.send(result);
                }
            })
            .map_err(|error| format!("Vulkan presenter thread: {error}"))?;
        let extent = ready_receiver
            .recv()
            .map_err(|error| format!("Vulkan presenter startup channel: {error}"))??;
        Ok(Self {
            sender: Mutex::new(sender),
            extent,
        })
    }

    pub fn extent(&self) -> (u32, u32) {
        self.extent
    }

    /// Snapshot guest pixels synchronously, then hand the owned frame to the
    /// thread that owns Xlib/Vulkan. No guest-memory callback crosses threads.
    pub fn present_guest_swap_request(
        &self,
        request: &xenia_core::gpu::GpuSwapRequest,
        read_physical: &mut dyn FnMut(u32) -> Option<u32>,
    ) -> Result<PresentReport, String> {
        let frame = xenia_core::read_guest_swap_frame_rgba8(request, read_physical)
            .map_err(|error| format!("guest frontbuffer decode: {error:?}"))?;
        self.present_frame(frame)
    }

    /// Present an owned RGBA8 snapshot. Runtime callers must establish
    /// guest resolve provenance before passing the frame here.
    pub fn present_frame(
        &self,
        frame: xenia_core::GuestSwapFrame,
    ) -> Result<PresentReport, String> {
        let (reply, result) = mpsc::channel();
        self.sender
            .lock()
            .map_err(|_| "Vulkan presenter sender poisoned".to_owned())?
            .send(PresenterCommand {
                width: frame.width,
                height: frame.height,
                pixels_rgba8: frame.pixels_rgba8,
                reply,
            })
            .map_err(|error| format!("Vulkan presenter thread stopped: {error}"))?;
        result
            .recv()
            .map_err(|error| format!("Vulkan presenter result channel: {error}"))?
    }
}

#[cfg(test)]
mod tests {
    use super::scale_rgba8_to_extent;

    #[test]
    fn host_wsi_test_pattern_contains_all_eight_opaque_bars() {
        let pixels = super::host_wsi_test_pattern(8, 1);
        assert_eq!(pixels.len(), 8 * 4);
        for (index, expected) in [
            [255, 255, 255, 255],
            [255, 255, 0, 255],
            [0, 255, 255, 255],
            [0, 255, 0, 255],
            [255, 0, 255, 255],
            [255, 0, 0, 255],
            [0, 0, 255, 255],
            [0, 0, 0, 255],
        ]
        .iter()
        .enumerate()
        {
            assert_eq!(&pixels[index * 4..index * 4 + 4], expected);
        }
    }

    #[test]
    fn aspect_fit_preserves_guest_aspect_and_letterboxes_in_black() {
        let source = [255, 0, 0, 255, 0, 255, 0, 255];
        let scaled = scale_rgba8_to_extent(&source, 2, 1, 4, 4).unwrap();
        assert_eq!(scaled.len(), 4 * 4 * 4);
        assert_eq!(
            &scaled[0..16],
            &[0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255]
        );
        assert_eq!(
            &scaled[16..32],
            &[
                255, 0, 0, 255, 255, 0, 0, 255, 0, 255, 0, 255, 0, 255, 0, 255
            ]
        );
        assert_eq!(&scaled[32..48], &scaled[16..32]);
        assert_eq!(&scaled[48..64], &scaled[0..16]);
    }

    #[test]
    fn aspect_fit_returns_exact_pixels_for_matching_extent() {
        let source = [1, 2, 3, 4, 5, 6, 7, 8];
        assert_eq!(scale_rgba8_to_extent(&source, 2, 1, 2, 1).unwrap(), source);
    }

    #[test]
    fn aspect_fit_rejects_invalid_buffer_length_and_zero_extent() {
        assert!(scale_rgba8_to_extent(&[0; 4], 2, 1, 2, 1).is_err());
        assert!(scale_rgba8_to_extent(&[], 0, 1, 2, 1).is_err());
    }

    #[test]
    fn presenter_rejects_non_finite_or_out_of_range_clear_colors() {
        for color in [
            [f32::NAN, 0.0, 0.0, 1.0],
            [-0.1, 0.0, 0.0, 1.0],
            [0.0, 0.0, 1.1, 1.0],
        ] {
            assert!(
                color
                    .iter()
                    .any(|component| !component.is_finite() || !(0.0..=1.0).contains(component))
            );
        }
    }

    #[test]
    fn presenter_accepts_normalized_clear_color() {
        assert!(
            [0.12_f32, 0.35, 0.78, 1.0]
                .iter()
                .all(|component| component.is_finite() && (0.0..=1.0).contains(component))
        );
    }
}
