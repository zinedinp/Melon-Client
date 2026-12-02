//! Loading the Vulkan loader, with OBS's capture hook kept out by default.
//!
//! OBS Studio registers `VK_LAYER_OBS_HOOK` as an implicit layer, which the
//! loader puts into every Vulkan process. Its manifest names Vulkan 1.3, so
//! every 1.4 instance gets a loader warning, and the hook sits in front of
//! instance, device and swapchain calls. [`load`] turns it off through the
//! layer's own `DISABLE_VULKAN_OBS_CAPTURE` switch. OBS's Window and Display
//! Capture still see the game; only Game Capture needs the hook.

use std::sync::atomic::{AtomicBool, Ordering};

/// Set (to anything but `0`) to keep OBS's hook in, for OBS Game Capture.
pub(crate) const OBS_CAPTURE_ENV: &str = "MELON_OBS_CAPTURE";

/// Whether [`driver_defaults`] set turnip to render untiled.
static TURNIP_UNTILED: AtomicBool = AtomicBool::new(false);

/// Driver switches Melon sets unless the user set them; call before any thread starts.
///
/// Turnip (Mesa, Adreno) renders untiled (`TU_DEBUG=sysmem`): tiled (GMEM), which its
/// autotuner picks from the framebuffer's bandwidth alone, replays every terrain draw
/// per tile and took 2.8 times the frame time on an Adreno X1-45. `TU_DEBUG` or
/// `TU_AUTOTUNE_ALGO` set, even empty, leaves the choice to turnip.
pub fn driver_defaults() {
    #[cfg(target_os = "linux")]
    if std::env::var_os("TU_DEBUG").is_none() && std::env::var_os("TU_AUTOTUNE_ALGO").is_none() {
        // SAFETY: no other thread exists yet, so none reads the environment.
        unsafe { std::env::set_var("TU_DEBUG", "sysmem") };
        TURNIP_UNTILED.store(true, Ordering::Relaxed);
    }
}

/// Whether [`driver_defaults`] set turnip to render untiled.
#[must_use]
pub(crate) fn turnip_untiled() -> bool {
    TURNIP_UNTILED.load(Ordering::Relaxed)
}

/// `ash::Entry::load`, with OBS's hook kept out unless [`OBS_CAPTURE_ENV`] asks for it.
///
/// # Safety
///
/// As `ash::Entry::load`: the library found must be a Vulkan loader.
///
/// # Errors
///
/// When no Vulkan loader is installed.
pub unsafe fn load() -> Result<ash::Entry, ash::LoadingError> {
    keep_obs_out();
    // SAFETY: `device` is live, and the infos name only its own live handles.
    unsafe { ash::Entry::load() }
}

/// Sets OBS's off switch, unless the user opted in or set the switch themselves.
fn keep_obs_out() {
    // Only the Windows hook is implicit; Linux's obs-vkcapture is opt-in already.
    #[cfg(windows)]
    {
        /// The off switch in OBS's layer manifest (`disable_environment`).
        const OBS_DISABLE_ENV: &str = "DISABLE_VULKAN_OBS_CAPTURE";
        let wanted = std::env::var_os(OBS_CAPTURE_ENV).is_some_and(|v| v != "0");
        if !wanted && std::env::var_os(OBS_DISABLE_ENV).is_none() {
            // SAFETY: Windows guards its environment with a lock, so setting it
            // is sound with other threads running.
            unsafe { std::env::set_var(OBS_DISABLE_ENV, "1") };
        }
    }
}
