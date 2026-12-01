//! Where meshes go, read once for the run: majestix-vk's [`UploadPath`],
//! decided from numerobis's scan (a GPU that shares system RAM, a card's
//! BAR) and the memory types. Meshes are written straight into GPU memory
//! unless only a staging copy reaches it; the budget is majestix-vk's.

use majestix_vk::MemoryUse;
use numerobis::pci::bar::{self, ResizableBar, UploadPath};
use numerobis::vulkan::memory::bytes;
use numerobis::vulkan::{DeviceInfo, DriverId};

/// Starts numerobis's PCI scan on its own thread, so it runs beside the
/// instance creation; numerobis keeps the result for the process.
pub fn warm_up() {
    let started = std::thread::Builder::new()
        .name("pci scan".into())
        .spawn(bar::warm_up);
    if let Err(e) = started {
        crate::warn!("pci: scan not started early: {e}");
    }
}

/// Where the renderer places its meshes.
pub struct Residency {
    direct: bool,
}

impl Residency {
    /// From `device`'s upload path; logs it, the `SoC` and the PCI side.
    /// `MELON_NO_DIRECT_UPLOAD` keeps every upload on the staging path.
    #[must_use]
    pub fn new(device: &majestix_vk::Device, gpu: numerobis::pci::Gpu) -> Self {
        let path = device.upload_path();
        crate::info!("gpu: uploads {path}");
        let info = device.plan().device_info();
        if let Some(soc) = info.and_then(DeviceInfo::soc) {
            crate::info!("gpu: {soc}");
        }
        if info.and_then(|i| i.driver_id) == Some(DriverId::MESA_TURNIP) {
            if super::loader::turnip_untiled() {
                crate::info!(
                    "gpu: turnip renders untiled (TU_DEBUG=sysmem; TU_DEBUG= leaves it to turnip)"
                );
            } else {
                crate::info!("gpu: turnip's tiling as TU_DEBUG and TU_AUTOTUNE_ALGO set it");
            }
        }
        log_bar(path, gpu);
        let off = std::env::var_os("MELON_NO_DIRECT_UPLOAD").is_some();
        Self {
            direct: !off && path != UploadPath::Staging,
        }
    }

    /// Without a probe (headless checks): `direct` as given.
    #[must_use]
    pub fn fixed(direct: bool) -> Self {
        Self { direct }
    }

    /// Whether meshes are written straight into GPU memory: shared system
    /// RAM, or VRAM the CPU maps whole.
    #[must_use]
    pub fn direct(&self) -> bool {
        self.direct
    }

    /// Where mesh blocks go: memory the CPU maps when [`Self::direct`].
    #[must_use]
    pub fn mesh_memory(&self) -> MemoryUse {
        if self.direct {
            MemoryUse::DeviceMapped
        } else {
            MemoryUse::Device
        }
    }
}

/// Logs the GPU as the OS reports it, and what to turn on in the firmware
/// when a card's VRAM goes through staging.
fn log_bar(path: UploadPath, gpu: numerobis::pci::Gpu) {
    let Some(card) = bar::find(gpu.vendor.id(), gpu.device, None) else {
        return;
    };
    crate::info!("pci: {card}");
    if path != UploadPath::Staging {
        return;
    }
    match card.resizable_bar() {
        ResizableBar::Inactive { max } => crate::warn!(
            "pci: the CPU maps {} of the VRAM, the card can map {}: turn on \
             \"Above 4G Decoding\" and \"Resizable BAR\" in the firmware for \
             meshes written straight into VRAM",
            card.cpu_visible().map_or_else(|| "little".into(), bytes),
            bytes(max)
        ),
        ResizableBar::Active => crate::info!(
            "pci: resizable BAR is on, but the driver lets the CPU map less \
             of the VRAM; meshes go through staging"
        ),
        ResizableBar::NotCapable
        | ResizableBar::Unknown
        | ResizableBar::Hidden
        | ResizableBar::Integrated => {}
    }
}
