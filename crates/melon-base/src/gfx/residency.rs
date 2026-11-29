//! What the CPU reaches of the GPU's memory, read once for the run:
//! numerobis's [`Memory`] from the probe and its PCI scan (the BAR
//! aperture, resizable BAR). Meshes are written straight into VRAM when the
//! CPU maps all of it; the budget (host memory first past it) is
//! majestix-vk's.

use majestix_vk::MemoryUse;
use numerobis::pci::bar::{self, ResizableBar};
use numerobis::vulkan::Memory;
use numerobis::vulkan::memory::bytes;

use super::features::Features;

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
    /// From what the probe read of `gpu`'s memory; logs the PCI side.
    /// `MELON_NO_DIRECT_UPLOAD` keeps every upload on the staging path.
    #[must_use]
    pub fn new(features: &Features, gpu: numerobis::pci::Gpu) -> Self {
        let memory = features.memory();
        log_bar(memory, gpu);
        let off = std::env::var_os("MELON_NO_DIRECT_UPLOAD").is_some();
        Self {
            direct: !off && memory.is_some_and(Memory::full_cpu_access),
        }
    }

    /// Without a probe (headless checks): `direct` as given.
    #[must_use]
    pub fn fixed(direct: bool) -> Self {
        Self { direct }
    }

    /// Whether the CPU maps all of VRAM (resizable BAR, a large BAR,
    /// unified memory), so meshes are written there directly.
    #[must_use]
    pub fn direct(&self) -> bool {
        self.direct
    }

    /// Where mesh blocks go: VRAM the CPU maps when [`Self::direct`].
    #[must_use]
    pub fn mesh_memory(&self) -> MemoryUse {
        if self.direct {
            MemoryUse::DeviceMapped
        } else {
            MemoryUse::Device
        }
    }
}

/// Logs the card's BAR as the OS reports it, and what to turn on in the
/// firmware when Vulkan lets the CPU map less than all of the VRAM.
fn log_bar(memory: Option<&Memory>, gpu: numerobis::pci::Gpu) {
    let Some(card) = bar::find(gpu.vendor.id(), gpu.device, None) else {
        return;
    };
    crate::info!("pci: {card}");
    if memory.is_none_or(Memory::full_cpu_access) {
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
