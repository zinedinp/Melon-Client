//! The Vulkan instance Melon makes: majestix-vk's, with Melon's layers,
//! its crash diagnostic folder and its log for the layers' messages.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use majestix_vk::{Instance, InstanceDesc, Severity};
use raw_window_handle::RawDisplayHandle;

/// Where the crash diagnostic layer writes, once asked for.
static CRASH_DIAGNOSTIC: OnceLock<PathBuf> = OnceLock::new();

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
    let _ = CRASH_DIAGNOSTIC.set(dir.to_path_buf());
}

/// The instance: for `display`'s surfaces (none without), with
/// `VK_LAYER_KHRONOS_validation` and synchronization validation if asked
/// for and installed, the crash diagnostic layer after
/// [`crash_diagnostic_to`], and the colour spaces HDR needs.
///
/// # Errors
///
/// Without a Vulkan loader, or when `vkCreateInstance` fails.
pub fn create(
    display: Option<RawDisplayHandle>,
    enable_validation: bool,
) -> anyhow::Result<Instance> {
    super::loader::prepare();
    let crash = CRASH_DIAGNOSTIC.get();
    let instance = Instance::new(InstanceDesc {
        app: c"Melon",
        ceiling: super::api::ceiling(),
        display,
        validation: enable_validation,
        sync_validation: true,
        crash_dump: crash.map(|dir| (dir.as_path(), WATCHDOG_MS)),
        color_spaces: cfg!(feature = "hdr"),
        headless: false,
        on_message: Some(Box::new(|severity, text| match severity {
            Severity::Error => crate::warn!("[vulkan] error: {text}"),
            Severity::Warning => crate::warn!("[vulkan] {text}"),
        })),
    })?;
    if enable_validation && !instance.validated() {
        crate::warn!("vulkan: VK_LAYER_KHRONOS_validation not found, going on without validation");
    }
    if instance.validated() {
        crate::info!(
            "vulkan: validation on, with synchronization validation where the layer takes settings"
        );
    }
    if let Some(dir) = crash {
        crate::info!(
            "vulkan: crash diagnostic asked for, dumps to {} ({WATCHDOG_MS} ms watchdog) where the SDK's layer is installed",
            dir.display()
        );
    }
    Ok(instance)
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    /// With validation and the crash diagnostic layer, both with their
    /// settings, an instance comes up (the SDK's layers, where installed).
    #[test]
    fn an_instance_takes_the_layers_settings() {
        let dir = std::env::temp_dir().join(format!("melon-cdl-{}", std::process::id()));
        crash_diagnostic_to(&dir);
        let display = RawDisplayHandle::Windows(raw_window_handle::WindowsDisplayHandle::new());
        match create(Some(display), true) {
            Ok(instance) => drop(instance),
            Err(e) if e.downcast_ref() == Some(&majestix_vk::Error::NoLoader) => {
                eprintln!("no Vulkan loader: skipped");
            }
            Err(e) => panic!("{e}"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
