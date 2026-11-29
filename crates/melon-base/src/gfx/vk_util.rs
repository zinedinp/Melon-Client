//! Small Vulkan helpers.

use ash::vk;
use numerobis::vulkan::alloc::{AllocationCount, Usage};
use numerobis::vulkan::format::{self, Depth};
use numerobis::vulkan::memory::Memory;
use numerobis::vulkan::swapchain::{self, Encoding, SurfaceFormat};
use std::ffi::CStr;

/// A sampler filtering with `filter`, between levels too when
/// `mipmapped`, addressing with `address`.
///
/// # Errors
///
/// Out of memory.
pub fn create_sampler(
    device: &majestix_vk::Device,
    filter: vk::Filter,
    mipmapped: bool,
    address: vk::SamplerAddressMode,
) -> anyhow::Result<majestix_vk::Sampler> {
    let (mode, max_lod) = if mipmapped {
        (vk::SamplerMipmapMode::LINEAR, vk::LOD_CLAMP_NONE)
    } else {
        (vk::SamplerMipmapMode::NEAREST, 0.0)
    };
    Ok(device.create_sampler(
        &vk::SamplerCreateInfo::default()
            .mag_filter(filter)
            .min_filter(filter)
            .mipmap_mode(mode)
            .address_mode_u(address)
            .address_mode_v(address)
            .address_mode_w(address)
            .max_lod(max_lod),
    )?)
}

/// Where a resource's memory goes: numerobis's waterfall for `usage`, host
/// memory first when `host_first` (VRAM past its budget, or a staging copy
/// the BAR window is better kept for).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub usage: Usage,
    pub host_first: bool,
}

impl Place {
    /// Written by the CPU every frame, read by the GPU: VRAM it maps, else host memory.
    pub const UPLOAD: Self = Self::new(Usage::Upload);
    /// Written by the CPU once, copied by the GPU: host memory, so the BAR stays for [`Self::UPLOAD`].
    pub const STAGING: Self = Self {
        usage: Usage::Upload,
        host_first: true,
    };
    /// Written by the GPU, read back by the CPU: cached host memory.
    pub const READBACK: Self = Self::new(Usage::Readback);
    /// Only the GPU touches it, a copy fills it: VRAM, else host memory.
    pub const DEVICE: Self = Self::new(Usage::Device);

    pub const fn new(usage: Usage) -> Self {
        Self {
            usage,
            host_first: false,
        }
    }
}

/// A buffer with its own memory from `place`, bound.
///
/// # Safety
///
/// `device` must be live, `mem_props` its physical device's.
pub unsafe fn create_buffer(
    device: &ash::Device,
    mem_props: &vk::PhysicalDeviceMemoryProperties,
    size: u64,
    usage: vk::BufferUsageFlags,
    place: Place,
) -> anyhow::Result<(vk::Buffer, vk::DeviceMemory)> {
    // SAFETY: `device` is live, and the infos name only its own live handles.
    unsafe { create_buffer_placed(device, mem_props, size, usage, place) }
        .map(|(buffer, memory, _)| (buffer, memory))
}

/// [`create_buffer`], and the flags of the memory type it took.
///
/// # Safety
///
/// `device` must be live, `mem_props` its physical device's.
pub unsafe fn create_buffer_placed(
    device: &ash::Device,
    mem_props: &vk::PhysicalDeviceMemoryProperties,
    size: u64,
    usage: vk::BufferUsageFlags,
    place: Place,
) -> anyhow::Result<(vk::Buffer, vk::DeviceMemory, vk::MemoryPropertyFlags)> {
    // SAFETY: `device` is live, and the infos name only its own live handles.
    let buffer = unsafe {
        device.create_buffer(
            &vk::BufferCreateInfo::default()
                .size(size)
                .usage(usage)
                .sharing_mode(vk::SharingMode::EXCLUSIVE),
            None,
        )
    }?;
    // SAFETY: `device` is live, and the infos name only its own live handles.
    let requirements = unsafe { device.get_buffer_memory_requirements(buffer) };
    // SAFETY: `device` is live, and the infos name only its own live handles.
    let bound = unsafe { allocate_for(device, mem_props, requirements, place) }.and_then(
        |(memory, flags)| {
            // SAFETY: `device` is live, and the infos name only its own live handles.
            match unsafe { device.bind_buffer_memory(buffer, memory, 0) } {
                Ok(()) => Ok((memory, flags)),
                Err(e) => {
                    // SAFETY: made by this device, and nothing uses it yet.
                    unsafe { free_memory(device, memory) };
                    Err(e.into())
                }
            }
        },
    );
    match bound {
        Ok((memory, flags)) => Ok((buffer, memory, flags)),
        Err(e) => {
            // SAFETY: made by this device, and nothing uses it yet.
            unsafe { device.destroy_buffer(buffer, None) };
            Err(e)
        }
    }
}

/// Memory for `requirements` from the first of `place`'s memory types that
/// has room, and that type's flags: a full heap (the VRAM, the BAR window)
/// falls through to the next type.
///
/// # Safety
///
/// `device` must be live, `mem_props` its physical device's.
pub unsafe fn allocate_for(
    device: &ash::Device,
    mem_props: &vk::PhysicalDeviceMemoryProperties,
    requirements: vk::MemoryRequirements,
    place: Place,
) -> anyhow::Result<(vk::DeviceMemory, vk::MemoryPropertyFlags)> {
    let mut last = anyhow::anyhow!("no suitable Vulkan memory type found");
    let mut out_of_memory = false;
    for index in memory_types(mem_props, requirements.memory_type_bits, place) {
        let info = vk::MemoryAllocateInfo::default()
            .allocation_size(requirements.size)
            .memory_type_index(index);
        // SAFETY: `device` is live, and the infos name only its own live handles.
        match unsafe { allocate_memory(device, &info) } {
            Ok(memory) => {
                let flags = mem_props.memory_types[index as usize].property_flags;
                if out_of_memory {
                    note_memory_fallback(flags);
                }
                return Ok((memory, flags));
            }
            Err(e) => {
                out_of_memory |= is_out_of_memory(e);
                last = e.into();
            }
        }
    }
    Err(last)
}

/// The memory types among `type_bits` for `place`, in the order to try them.
pub fn memory_types(
    mem_props: &vk::PhysicalDeviceMemoryProperties,
    type_bits: u32,
    place: Place,
) -> Vec<u32> {
    // SAFETY: ash's `PhysicalDeviceMemoryProperties` is the C struct numerobis reads.
    let memory = unsafe { Memory::from_properties(std::ptr::from_ref(mem_props).cast()) };
    memory.map_or_else(Vec::new, |memory| {
        memory
            .types_for(type_bits, place.usage, place.host_first)
            .to_vec()
    })
}

/// Whether `e` says a heap is full, so the next memory type may still have room.
pub fn is_out_of_memory(e: vk::Result) -> bool {
    matches!(
        e,
        vk::Result::ERROR_OUT_OF_DEVICE_MEMORY | vk::Result::ERROR_OUT_OF_HOST_MEMORY
    )
}

/// A UNORM format, as vanilla's GL framebuffer stores colour (an `_SRGB` one
/// would encode it a second time), by numerobis's order.
pub fn choose_surface_format(
    surface_loader: &ash::khr::surface::Instance,
    physical_device: vk::PhysicalDevice,
    surface: vk::SurfaceKHR,
) -> anyhow::Result<vk::SurfaceFormatKHR> {
    let formats =
        // SAFETY: `instance` is live, and the physical device and surface are its own.
        unsafe { surface_loader.get_physical_device_surface_formats(physical_device, surface)? };
    let offered: Vec<SurfaceFormat> = formats
        .iter()
        .map(|f| SurfaceFormat {
            format: f.format.as_raw() as u32,
            color_space: f.color_space.as_raw() as u32,
        })
        .collect();
    let chosen = swapchain::surface_format(&offered, Encoding::Unorm)
        .ok_or_else(|| anyhow::anyhow!("the surface offers no format"))?;
    Ok(vk::SurfaceFormatKHR {
        format: vk::Format::from_raw(chosen.format as i32),
        color_space: vk::ColorSpaceKHR::from_raw(chosen.color_space as i32),
    })
}

/// How a frame's render pass starts.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PassStart {
    /// Clears colour and depth: the scene.
    Clear,
    /// Paints over every pixel itself (the blur's last draw), so nothing is cleared.
    Overwrite,
    /// The scene's pass when a post chain follows.
    SceneSplit,
    /// What follows a post chain.
    Resume,
    /// terrain's occlusion culling: loads the scene and keeps
    /// its depth for a post chain to read, as [`Self::SceneSplit`] does.
    ResumeKeep,
    /// A [`super::PictureDraw`]'s own target: clears, and leaves the colour
    /// as an attachment for the barrier that hands it to the UI.
    Picture,
}

/// The depth format: numerobis's first candidate shaders can also sample,
/// else the first the device can attach at all.
///
/// # Safety
///
/// `physical_device` must belong to `instance`.
pub unsafe fn find_depth_format(
    instance: &ash::Instance,
    physical_device: vk::PhysicalDevice,
) -> anyhow::Result<vk::Format> {
    let optimal = |raw: u32| {
        let format = vk::Format::from_raw(raw as i32);
        // SAFETY: `instance` is live, and the physical device and surface are its own.
        let props =
            unsafe { instance.get_physical_device_format_properties(physical_device, format) };
        props.optimal_tiling_features.as_raw()
    };
    let sampled = Depth {
        stencil: false,
        sampled: true,
    };
    format::depth(sampled, optimal)
        .or_else(|| format::depth(Depth::default(), optimal))
        .map(|raw| vk::Format::from_raw(raw as i32))
        .ok_or_else(|| anyhow::anyhow!("no supported depth buffer format"))
}

/// The aspects of a view of all of `format`: depth, and stencil when it has one.
pub fn aspect_mask(format: vk::Format) -> vk::ImageAspectFlags {
    vk::ImageAspectFlags::from_raw(format::aspect_mask(format.as_raw() as u32))
}

/// A depth image and its view; `sampled` lets shaders read it. One nothing
/// samples is transient: tilers may never back it.
///
/// # Errors
///
/// Out of memory.
pub fn create_depth_image(
    device: &majestix_vk::Device,
    format: vk::Format,
    extent: vk::Extent2D,
    sampled: bool,
) -> anyhow::Result<(majestix_vk::Image, majestix_vk::ImageView)> {
    let mut desc = majestix_vk::ImageDesc::d2(
        format,
        extent.width,
        extent.height,
        if sampled {
            vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT | vk::ImageUsageFlags::SAMPLED
        } else {
            vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT
                | vk::ImageUsageFlags::TRANSIENT_ATTACHMENT
        },
    );
    if !sampled {
        desc.memory = majestix_vk::MemoryUse::Transient;
    }
    // Read every frame: the last to page out.
    desc.priority = majestix_vk::Priority::High;
    let image = device.create_image(&desc)?;
    match device.create_image_view(&majestix_vk::ViewDesc::d2(image)) {
        Ok(view) => Ok((image, view)),
        Err(e) => {
            device.retire(image);
            Err(e.into())
        }
    }
}

/// Once per run: a buffer went to a fallback memory because the preferred
/// one was full (another program on the GPU), which can cost frame time.
pub(super) fn note_memory_fallback(flags: vk::MemoryPropertyFlags) {
    static NOTED: std::sync::Once = std::sync::Once::new();
    NOTED.call_once(|| {
        crate::warn!(
            "vulkan: preferred memory full (another program using the GPU?), \
             falling back to {flags:?}"
        );
    });
}

/// Live `vkAllocateMemory` allocations, of every device, against the
/// device's `maxMemoryAllocationCount`.
static ALLOCATIONS: AllocationCount = AllocationCount::new(AllocationCount::DEFAULT_LIMIT);

/// Sets the limit [`allocate_memory`] warns against.
pub fn set_allocation_limit(limit: u32) {
    ALLOCATIONS.set_limit(limit);
}

/// `vkAllocateMemory`, counted; warns once the count nears `maxMemoryAllocationCount`.
///
/// # Safety
///
/// `device` must be live.
pub unsafe fn allocate_memory(
    device: &ash::Device,
    info: &vk::MemoryAllocateInfo<'_>,
) -> ash::prelude::VkResult<vk::DeviceMemory> {
    // SAFETY: `device` is live, and the infos name only its own live handles.
    let memory = unsafe { device.allocate_memory(info, None) }?;
    if let Some(live) = ALLOCATIONS.allocated() {
        crate::warn!(
            "vulkan: {live} memory allocations live, the device allows {}",
            ALLOCATIONS.limit()
        );
    }
    Ok(memory)
}

/// `vkFreeMemory` of memory from [`allocate_memory`]; null is skipped.
///
/// # Safety
///
/// `memory` must be from `device` and no longer in use.
pub unsafe fn free_memory(device: &ash::Device, memory: vk::DeviceMemory) {
    if memory == vk::DeviceMemory::null() {
        return;
    }
    // SAFETY: made by this device, and no frame in flight uses it any more.
    unsafe { device.free_memory(memory, None) };
    ALLOCATIONS.freed();
}

/// The debug messenger's callback: the validation layer's warnings and errors to the log.
///
/// # Safety
///
/// Only the Vulkan loader calls it, with a valid `data`.
pub unsafe extern "system" fn debug_callback(
    _severity: vk::DebugUtilsMessageSeverityFlagsEXT,
    _types: vk::DebugUtilsMessageTypeFlagsEXT,
    data: *const vk::DebugUtilsMessengerCallbackDataEXT,
    _user_data: *mut std::ffi::c_void,
) -> vk::Bool32 {
    // SAFETY: Vulkan's fixed-size name arrays are NUL-terminated.
    let message = unsafe { CStr::from_ptr((*data).p_message) }.to_string_lossy();
    crate::warn!("[vulkan] {message}");
    vk::FALSE
}
