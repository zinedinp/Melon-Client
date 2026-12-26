//! What both Direct3D versions do with DXGI's adapters: the order they are
//! tried in, what F3 shows of the one taken, and the debug layer's log.

use std::sync::atomic::{AtomicUsize, Ordering};

use majestix_dxgi::{Adapter, Factory};
use numerobis::directx::Runtime;
use numerobis::directx::modern::{Capability, Plan};
use numerobis::pci::{DriverVersion, vendor_driver_version};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use crate::gfx::{DeviceInfo, switches};

/// The debug layer's errors [`log_message`] took so far.
static ERRORS: AtomicUsize = AtomicUsize::new(0);

/// How many errors the debug layer reported on every device so far: the
/// GPU tests want none.
#[must_use]
pub fn debug_errors() -> usize {
    ERRORS.load(Ordering::Relaxed)
}

/// Logs one message of the debug layer.
pub(super) fn log_message(error: bool, id: i32, text: &str) {
    if error {
        ERRORS.fetch_add(1, Ordering::Relaxed);
        crate::warn!("directx: {text} ({id})");
    } else {
        crate::info!("directx: {text} ({id})");
    }
}

/// The adapters to try, best first: the one the GPU switch names, then
/// Windows' order (the user's choice for the program, then performance).
/// Software ones only where that is all there is or the switch names one:
/// another API draws on the GPU then.
fn candidates(factory: &Factory) -> Vec<Adapter> {
    let mut adapters = factory.adapters();
    for (i, adapter) in adapters.iter().enumerate() {
        crate::info!("directx: GPU {i}: {}", adapter.info().describe());
    }
    let named = switches::get().gpu.and_then(|setting| {
        let names: Vec<String> = adapters.iter().map(|a| a.info().name.clone()).collect();
        let at = switches::named_gpu(&names, &setting);
        if at.is_none() {
            crate::warn!("directx: GPU {setting} matches none, choosing one");
        }
        at
    });
    let named = named.map(|at| adapters.remove(at));
    if adapters.iter().chain(&named).any(|a| !a.info().software) {
        adapters.retain(|a| !a.info().software);
    }
    named.into_iter().chain(adapters).collect()
}

/// The device `make` makes on the first adapter that has `api`.
pub(super) fn first<D>(
    api: &str,
    factory: &Factory,
    make: impl Fn(&Adapter) -> Result<D, String>,
) -> anyhow::Result<(D, Adapter)> {
    if switches::get().dx_floor {
        crate::info!("directx: feature level 11_0 alone (the floor switch)");
    }
    let mut failed = Vec::new();
    for adapter in candidates(factory) {
        match make(&adapter) {
            Ok(device) => return Ok((device, adapter)),
            Err(e) => {
                let name = &adapter.info().name;
                crate::warn!("directx: {name} unusable: {e}");
                failed.push(format!("{name}: {e}"));
            }
        }
    }
    anyhow::bail!("no usable {api} GPU found ({})", failed.join("; "))
}

/// What the F3 overlay shows of the device of `api` on `adapter`, logged as
/// well.
pub(super) fn describe(api: &str, adapter: &Adapter, plan: &Plan, runtime: Runtime) -> DeviceInfo {
    let facts = adapter.info();
    let gpu = facts.gpu();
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
    let model = plan
        .shader_model
        .map_or_else(String::new, |m| format!(", shader model {m}"));
    let layer = match runtime {
        Runtime::Microsoft | Runtime::Warp => String::new(),
        layer => format!(", through {layer}"),
    };
    let info = DeviceInfo {
        name: facts.name.clone(),
        type_suffix,
        vendor: gpu
            .vendor
            .name()
            .map_or_else(|| format!("0x{:04X}", facts.vendor_id), str::to_owned),
        backend: format!("{api} ({}{model}{layer})", plan.level.name()),
        driver: windows
            .and_then(|v| vendor_driver_version(gpu.vendor, v))
            .or(windows)
            .map_or_else(String::new, |v| v.to_string()),
        driver_detail: windows.map_or_else(String::new, |v| v.to_string()),
        gpu,
    };
    crate::info!(
        "directx: {} on {}{} ({}, driver {})",
        info.backend,
        info.name,
        info.type_suffix,
        info.vendor,
        info.driver
    );
    crate::info!("directx: {plan}");
    info
}

/// `window`'s Win32 handle.
pub(super) fn hwnd(window: &winit::window::Window) -> anyhow::Result<isize> {
    match window.window_handle()?.as_raw() {
        RawWindowHandle::Win32(handle) => Ok(handle.hwnd.get()),
        _ => anyhow::bail!("Direct3D draws into Win32 windows only"),
    }
}
