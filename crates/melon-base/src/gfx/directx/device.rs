//! The GPU Direct3D 12 draws with, its device, and what F3 shows of it.

use std::sync::atomic::{AtomicUsize, Ordering};

use majestix_dx12::numerobis::directx::modern::Capability;
use majestix_dx12::numerobis::directx::{FeatureLevel, Runtime};
use majestix_dx12::numerobis::present::Output;
use majestix_dx12::{Adapter, Device, Factory, Frames, Options, Presenter, WANTED, Window};
use numerobis::pci::{DriverVersion, vendor_driver_version};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use crate::gfx::{DeviceInfo, switches};

/// The debug layer's errors [`log_messages`] took so far.
static ERRORS: AtomicUsize = AtomicUsize::new(0);

/// How many errors the debug layer reported on every device so far: the
/// GPU tests want none.
#[must_use]
pub fn debug_errors() -> usize {
    ERRORS.load(Ordering::Relaxed)
}

/// Direct3D on an adapter.
pub struct Context {
    pub device: Device,
    pub factory: Factory,
    pub info: DeviceInfo,
}

impl Context {
    /// The feature level, e.g. `12_2`.
    #[must_use]
    pub fn version(&self) -> String {
        level(&self.device).name().to_owned()
    }
}

fn level(device: &Device) -> FeatureLevel {
    device.plan().level
}

/// The best adapter's device: Windows' order (the user's choice for the
/// program, then performance), software ones last, unless the GPU switch
/// names one; the next one where none can be made. `debug`: with the debug
/// layer, where Windows has it installed.
///
/// # Errors
///
/// When no adapter has Direct3D 12 with feature level `11_0`.
pub fn create(debug: bool) -> anyhow::Result<Context> {
    let factory = Factory::new(debug)?;
    let mut adapters = factory.adapters();
    for (i, adapter) in adapters.iter().enumerate() {
        crate::info!("directx: GPU {i}: {}", adapter.info().describe());
    }
    let switches = switches::get();
    if let Some(setting) = &switches.gpu {
        let names: Vec<String> = adapters.iter().map(|a| a.info().name.clone()).collect();
        if let Some(at) = switches::named_gpu(&names, setting) {
            adapters[..=at].rotate_right(1);
        } else {
            crate::warn!("directx: GPU {setting} matches none, choosing one");
        }
    }
    if switches.dx_floor {
        crate::info!("directx: feature level 11_0 alone (the floor switch)");
    }
    let options = Options {
        wanted: if switches.dx_floor { &[] } else { WANTED },
        debug,
        gpu_validation: false,
    };
    let mut failed = Vec::new();
    for adapter in &adapters {
        match Device::new(&factory, adapter, &options) {
            Ok(device) => {
                let info = device_info(&device, adapter);
                crate::info!(
                    "directx: {} on {}{} ({}, driver {})",
                    info.backend,
                    info.name,
                    info.type_suffix,
                    info.vendor,
                    info.driver
                );
                crate::info!("directx: {}", device.plan());
                return Ok(Context {
                    device,
                    factory,
                    info,
                });
            }
            Err(e) => {
                crate::warn!("directx: {} unusable: {e}", adapter.info().name);
                failed.push(format!("{}: {e}", adapter.info().name));
            }
        }
    }
    anyhow::bail!("no usable Direct3D 12 GPU found ({})", failed.join("; "))
}

/// `frames` frames in flight and the presenter to `window` in the first of
/// `outputs` its display takes, vsynced.
///
/// # Errors
///
/// When the window isn't a Win32 one, or out of memory.
///
/// # Safety
///
/// `window` outlives the presenter, and nothing else presents to it.
pub unsafe fn present_to(
    context: &Context,
    window: &winit::window::Window,
    frames: u32,
    outputs: &[Output],
) -> anyhow::Result<(Frames, Presenter)> {
    let RawWindowHandle::Win32(handle) = window.window_handle()?.as_raw() else {
        anyhow::bail!("Direct3D draws into Win32 windows only");
    };
    let ring = Frames::new(&context.device, frames)?;
    let to = Window {
        hwnd: handle.hwnd.get(),
        outputs,
        pacing: majestix_core::backend::Pacing::Vsync,
        frames,
        images: majestix_dx12::Images::Auto,
    };
    // SAFETY: a live window of this process; the rest is the caller's.
    let presenter = unsafe { Presenter::new(&context.device, &context.factory, &to) }?;
    Ok((ring, presenter))
}

/// Logs what the debug layer said since the last call.
pub fn log_messages(device: &Device) {
    for message in device.messages() {
        if message.error {
            ERRORS.fetch_add(1, Ordering::Relaxed);
            crate::warn!("directx: {} ({})", message.text, message.id);
        } else {
            crate::info!("directx: {} ({})", message.text, message.id);
        }
    }
}

/// What the F3 overlay shows of `device` on `adapter`.
fn device_info(device: &Device, adapter: &Adapter) -> DeviceInfo {
    let facts = adapter.info();
    let gpu = facts.gpu();
    let plan = device.plan();
    let type_suffix = if facts.software {
        " (software)"
    } else if plan.has(Capability::Uma) {
        " (iGPU)"
    } else {
        " (dGPU)"
    };
    let windows = adapter
        .driver_version()
        .map(|v| DriverVersion::new(&v.map(u32::from)));
    let runtime = device.runtime();
    let model = plan
        .shader_model
        .map_or_else(String::new, |m| format!(", shader model {m}"));
    let layer = match runtime {
        Runtime::Microsoft | Runtime::Warp => String::new(),
        layer => format!(", through {layer}"),
    };
    DeviceInfo {
        name: facts.name.clone(),
        type_suffix,
        vendor: gpu
            .vendor
            .name()
            .map_or_else(|| format!("0x{:04X}", facts.vendor_id), str::to_owned),
        backend: format!("Direct3D 12 ({}{model}{layer})", level(device).name()),
        driver: windows
            .and_then(|v| vendor_driver_version(gpu.vendor, v))
            .or(windows)
            .map_or_else(String::new, |v| v.to_string()),
        driver_detail: windows.map_or_else(String::new, |v| v.to_string()),
        gpu,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Prints what the log would say; passes without Direct3D 12 too.
    #[test]
    fn reads_the_driver() {
        let Ok(context) = create(false) else {
            return;
        };
        let info = &context.info;
        println!(
            "{}{} | {} | {} | {} | {}",
            info.name, info.type_suffix, info.vendor, info.backend, info.driver, info.driver_detail
        );
        assert!(info.backend.starts_with("Direct3D 12 ("));
        assert_ne!(context.version(), "");
    }
}
