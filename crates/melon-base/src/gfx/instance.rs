//! The Vulkan instance, its debug messenger and the window's surface.

use std::ffi::{CStr, CString, c_char};
use std::path::Path;
use std::sync::OnceLock;

use ash::vk;
use numerobis::vulkan::ApiVersion;
use raw_window_handle::{RawDisplayHandle, RawWindowHandle};

use crate::gfx::debug_callback;

/// The instance and what came up with it.
pub struct Instance {
    pub instance: ash::Instance,
    /// The validation messenger, when the layer is on.
    pub debug: Option<(ash::ext::debug_utils::Instance, vk::DebugUtilsMessengerEXT)>,
    /// `VK_EXT_debug_utils` is on: passes get labels for GPU profilers.
    pub labels: bool,
    /// The `apiVersion` it was made with ([`crate::gfx::api`]).
    pub api: ApiVersion,
    /// The extensions it was made with, for the device plan
    /// ([`crate::gfx::features::probe`]).
    pub extensions: Vec<&'static CStr>,
    /// `VK_EXT_swapchain_colorspace` is on: surfaces list HDR and wide-gamut formats.
    pub color_spaces: bool,
}

/// Where the crash diagnostic layer writes, once asked for.
static CRASH_DIAGNOSTIC: OnceLock<CString> = OnceLock::new();

/// How long the crash diagnostic layer waits for a submission before it
/// dumps what the GPU was doing: under Windows' two seconds, so the dump
/// is written before a hang resets the driver (or takes the system down).
const WATCHDOG_MS: u64 = 1500;

/// Turns on `VK_LAYER_LUNARG_crash_diagnostic` (Vulkan SDK) for the
/// instances made from now on: on a lost device or a hang it writes what
/// each queue was running, command by command, into `dir`.
pub fn crash_diagnostic_to(dir: &Path) {
    if let Err(e) = std::fs::create_dir_all(dir) {
        crate::warn!("vulkan: no crash diagnostic folder {}: {e}", dir.display());
        return;
    }
    if let Ok(path) = CString::new(dir.to_string_lossy().into_owned()) {
        let _ = CRASH_DIAGNOSTIC.set(path);
    }
}

/// The instance, with `VK_LAYER_KHRONOS_validation` if asked for and
/// installed, and the crash diagnostic layer after
/// [`crash_diagnostic_to`].
///
/// # Safety
///
/// `entry` must be loaded; `display` must outlive the instance's surfaces.
pub unsafe fn create(
    entry: &ash::Entry,
    display: RawDisplayHandle,
    enable_validation: bool,
) -> anyhow::Result<Instance> {
    let mut extension_names = ash_window::enumerate_required_extensions(display)?.to_vec();
    let mut layer_names: Vec<*const c_char> = Vec::new();
    let validation_layer = c"VK_LAYER_KHRONOS_validation";
    let crash_layer = c"VK_LAYER_LUNARG_crash_diagnostic";
    // SAFETY: `entry` is loaded.
    let layers = unsafe { entry.enumerate_instance_layer_properties() }?;
    let has_layer = |name: &CStr| {
        layers
            .iter()
            // SAFETY: Vulkan's fixed-size name arrays are NUL-terminated.
            .any(|l| unsafe { CStr::from_ptr(l.layer_name.as_ptr()) } == name)
    };
    let validation_available = has_layer(validation_layer);
    let use_validation = enable_validation && validation_available;
    if enable_validation && !validation_available {
        crate::warn!("vulkan: VK_LAYER_KHRONOS_validation not found, going on without validation");
    }
    let crash_dir = CRASH_DIAGNOSTIC.get().filter(|_| has_layer(crash_layer));
    if CRASH_DIAGNOSTIC.get().is_some() && crash_dir.is_none() {
        crate::warn!(
            "vulkan: VK_LAYER_LUNARG_crash_diagnostic not found (Vulkan SDK), going on without it"
        );
    }
    // SAFETY: `instance` is live, and the physical device and surface are its own.
    let available = unsafe { entry.enumerate_instance_extension_properties(None) }?;
    let offers = |name: &CStr| {
        available
            .iter()
            // SAFETY: Vulkan's fixed-size name arrays are NUL-terminated.
            .any(|e| unsafe { CStr::from_ptr(e.extension_name.as_ptr()) } == name)
    };
    // Debug utils also name the passes for GPU profilers (Nsight Graphics,
    // RenderDoc), so they are on whenever the driver offers them.
    let debug_utils = offers(ash::ext::debug_utils::NAME);
    // Without it a loader from 1.3.216 on hides MoltenVK. Apple only, so a
    // layered driver (Dozen) never competes with a native one elsewhere.
    let portability =
        cfg!(target_vendor = "apple") && offers(ash::khr::portability_enumeration::NAME);
    if portability {
        extension_names.push(ash::khr::portability_enumeration::NAME.as_ptr());
    }
    if use_validation {
        layer_names.push(validation_layer.as_ptr());
    }
    if crash_dir.is_some() {
        layer_names.push(crash_layer.as_ptr());
    }
    // The layers' own settings: synchronization validation on too (hazards
    // between commands and submissions, which may hang a GPU), and where
    // and when the crash diagnostic layer dumps.
    let layer_settings_name = c"VK_EXT_layer_settings";
    let layer_offers_settings = |layer: &CStr| {
        // SAFETY: `entry` is loaded and the layer was listed above.
        unsafe { entry.enumerate_instance_extension_properties(Some(layer)) }
            .unwrap_or_default()
            .iter()
            // SAFETY: Vulkan's fixed-size name arrays are NUL-terminated.
            .any(|e| unsafe { CStr::from_ptr(e.extension_name.as_ptr()) } == layer_settings_name)
    };
    let settings = (use_validation && layer_offers_settings(validation_layer))
        || (crash_dir.is_some() && layer_offers_settings(crash_layer));
    if settings {
        extension_names.push(layer_settings_name.as_ptr());
    }
    if let Some(dir) = crash_dir {
        crate::info!(
            "vulkan: crash diagnostic on, dumps to {} ({WATCHDOG_MS} ms watchdog)",
            dir.to_string_lossy()
        );
    }
    if use_validation {
        crate::info!(
            "vulkan: validation on, synchronization validation {}",
            if settings {
                "on"
            } else {
                "off (no VK_EXT_layer_settings)"
            }
        );
    }
    let labels = debug_utils || use_validation;
    if labels {
        extension_names.push(ash::ext::debug_utils::NAME.as_ptr());
    }
    // Without it a surface lists sRGB only; HDR10, scRGB, HLG and Display
    // P3 outputs need it (an extra path: SDR works without).
    let color_spaces =
        cfg!(feature = "hdr") && offers(numerobis::vulkan::color_space::SWAPCHAIN_COLORSPACE);
    if color_spaces {
        extension_names.push(numerobis::vulkan::color_space::SWAPCHAIN_COLORSPACE.as_ptr());
        // AMD FreeSync 2 (`VK_AMD_display_native_hdr`) needs both.
        for name in [
            ash::khr::get_surface_capabilities2::NAME,
            ash::khr::get_physical_device_properties2::NAME,
        ] {
            if offers(name) {
                extension_names.push(name.as_ptr());
            }
        }
    }
    let extensions: Vec<&'static CStr> = extension_names
        .iter()
        // SAFETY: ash_window's and ash's names are NUL-terminated statics.
        .map(|&name| unsafe { CStr::from_ptr(name) })
        .collect();

    let api = crate::gfx::api::instance_version(entry);
    let app_name = c"Melon";
    let app_info = vk::ApplicationInfo::default()
        .application_name(app_name)
        .application_version(0)
        .engine_name(app_name)
        .engine_version(0)
        .api_version(api.raw());
    let flags = if portability {
        vk::InstanceCreateFlags::ENUMERATE_PORTABILITY_KHR
    } else {
        vk::InstanceCreateFlags::empty()
    };
    let on = 1u32.to_ne_bytes();
    let watchdog = WATCHDOG_MS.to_ne_bytes();
    let output: [*const c_char; 1] = [crash_dir.map_or(c"".as_ptr(), |d| d.as_ptr())];
    let on_crash: [*const c_char; 1] = [c"on_crash".as_ptr()];
    // One value each (ash's `values` would count bytes).
    let one = |layer: &'static CStr,
               name: &'static CStr,
               ty: vk::LayerSettingTypeEXT,
               values: *const std::ffi::c_void| {
        let mut setting = vk::LayerSettingEXT::default()
            .layer_name(layer)
            .setting_name(name)
            .ty(ty);
        setting.value_count = 1;
        setting.p_values = values;
        setting
    };
    let (bool32, uint64, string) = (
        vk::LayerSettingTypeEXT::BOOL32,
        vk::LayerSettingTypeEXT::UINT64,
        vk::LayerSettingTypeEXT::STRING,
    );
    let mut list = Vec::new();
    if use_validation {
        list.push(one(
            validation_layer,
            c"validate_sync",
            bool32,
            on.as_ptr().cast(),
        ));
    }
    if crash_dir.is_some() {
        list.extend([
            one(crash_layer, c"output_path", string, output.as_ptr().cast()),
            one(
                crash_layer,
                c"watchdog_timeout_ms",
                uint64,
                watchdog.as_ptr().cast(),
            ),
            one(
                crash_layer,
                c"instrument_all_commands",
                bool32,
                on.as_ptr().cast(),
            ),
            one(
                crash_layer,
                c"dump_shaders",
                string,
                on_crash.as_ptr().cast(),
            ),
        ]);
    }
    let mut layer_settings = vk::LayerSettingsCreateInfoEXT::default().settings(&list);
    let mut instance_info = vk::InstanceCreateInfo::default()
        .flags(flags)
        .application_info(&app_info)
        .enabled_layer_names(&layer_names)
        .enabled_extension_names(&extension_names);
    if settings {
        instance_info = instance_info.push_next(&mut layer_settings);
    }
    // SAFETY: `instance` is live, and the physical device and surface are its own.
    let instance = unsafe { entry.create_instance(&instance_info, None) }?;

    let debug = if use_validation {
        // SAFETY: `device` is live, and the infos name only its own live handles.
        Some(unsafe { create_messenger(entry, &instance) }?)
    } else {
        None
    };
    Ok(Instance {
        instance,
        debug,
        labels,
        api,
        extensions,
        color_spaces,
    })
}

/// Warnings and errors of every kind to [`debug_callback`].
unsafe fn create_messenger(
    entry: &ash::Entry,
    instance: &ash::Instance,
) -> anyhow::Result<(ash::ext::debug_utils::Instance, vk::DebugUtilsMessengerEXT)> {
    let debug_instance = ash::ext::debug_utils::Instance::new(entry, instance);
    let messenger_info = vk::DebugUtilsMessengerCreateInfoEXT::default()
        .message_severity(
            vk::DebugUtilsMessageSeverityFlagsEXT::WARNING
                | vk::DebugUtilsMessageSeverityFlagsEXT::ERROR,
        )
        .message_type(
            vk::DebugUtilsMessageTypeFlagsEXT::GENERAL
                | vk::DebugUtilsMessageTypeFlagsEXT::VALIDATION
                | vk::DebugUtilsMessageTypeFlagsEXT::PERFORMANCE,
        )
        .pfn_user_callback(Some(debug_callback));
    // SAFETY: `device` is live, and the infos name only its own live handles.
    let messenger = unsafe { debug_instance.create_debug_utils_messenger(&messenger_info, None) }?;
    Ok((debug_instance, messenger))
}

/// The window's surface and its loader.
///
/// # Safety
///
/// `instance` must be made from `entry`; `display` and `window` must be live and outlive the surface.
pub unsafe fn create_surface(
    entry: &ash::Entry,
    instance: &ash::Instance,
    display: RawDisplayHandle,
    window: RawWindowHandle,
) -> anyhow::Result<(ash::khr::surface::Instance, vk::SurfaceKHR)> {
    let loader = ash::khr::surface::Instance::new(entry, instance);
    // SAFETY: `instance` is live, and the physical device and surface are its own.
    let surface = unsafe { ash_window::create_surface(entry, instance, display, window, None) }?;
    Ok((loader, surface))
}

/// What a renderer gives up last, after every clone of its device: the
/// surface, the debug messenger, the instance, and the loader they came
/// from. A renderer keeps it as its last field, so it drops after the
/// others (which may hold the device).
pub struct Teardown {
    surface: (ash::khr::surface::Instance, vk::SurfaceKHR),
    debug: Option<(ash::ext::debug_utils::Instance, vk::DebugUtilsMessengerEXT)>,
    instance: ash::Instance,
    /// Dropped last: it unloads the Vulkan loader.
    _entry: ash::Entry,
}

impl Teardown {
    /// # Safety
    ///
    /// `surface` and `debug` were made on `instance`, `instance` from
    /// `entry`; nothing else destroys them, and every device of `instance`
    /// is gone before this drops.
    #[must_use]
    pub unsafe fn new(
        entry: ash::Entry,
        instance: ash::Instance,
        debug: Option<(ash::ext::debug_utils::Instance, vk::DebugUtilsMessengerEXT)>,
        surface: (ash::khr::surface::Instance, vk::SurfaceKHR),
    ) -> Self {
        Self {
            surface,
            debug,
            instance,
            _entry: entry,
        }
    }
}

impl Drop for Teardown {
    fn drop(&mut self) {
        let (loader, surface) = &self.surface;
        // SAFETY: made on this instance, which no device outlives (the
        // promise of `new`); each is destroyed once, here.
        unsafe {
            loader.destroy_surface(*surface, None);
            if let Some((debug, messenger)) = self.debug.take() {
                debug.destroy_debug_utils_messenger(messenger, None);
            }
            self.instance.destroy_instance(None);
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    /// With validation and the crash diagnostic layer, both with their
    /// settings, an instance comes up (the SDK's layers, where installed).
    #[test]
    fn an_instance_takes_the_layers_settings() {
        // SAFETY: the loader is loaded once here.
        let Ok(entry) = (unsafe { crate::gfx::loader::load() }) else {
            eprintln!("no Vulkan loader: skipped");
            return;
        };
        let dir = std::env::temp_dir().join(format!("melon-cdl-{}", std::process::id()));
        crash_diagnostic_to(&dir);
        let display = RawDisplayHandle::Windows(raw_window_handle::WindowsDisplayHandle::new());
        // SAFETY: no surface is made, so no display has to outlive it.
        let made = unsafe { create(&entry, display, true) }.expect("instance");
        // SAFETY: made here, destroyed once.
        unsafe {
            if let Some((debug, messenger)) = made.debug {
                debug.destroy_debug_utils_messenger(messenger, None);
            }
            made.instance.destroy_instance(None);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
