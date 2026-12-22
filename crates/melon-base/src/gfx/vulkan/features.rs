//! What Melon turns on of a device, and which path each feature takes.
//!
//! numerobis's waterfall picks per capability the newest route the device
//! allows (core version, then extension) and logs it; nothing here is
//! needed for Vulkan 1.0, every feature only enables a faster path beside
//! the 1.0 one. Paths that differ in more than an entry point live in their
//! own files (the terrain's in `renderer/record/scene/terrain.rs`).

use numerobis::vulkan::{Capability as Cap, Memory, Plan};

/// Everything the game renderer turns on when it can.
pub const GAME: &[Cap] = &[
    // Indirect terrain draws; `MELON_NO_MULTIDRAW` turns them off. The
    // shaders read the draw's `firstInstance` as `gl_InstanceIndex`, so no
    // `shaderDrawParameters`.
    Cap::MultiDrawIndirect,
    // Draw counts the GPU writes, for the terrain's occlusion culling.
    Cap::DrawIndirectCount,
    // How much each pass shades, for the benchmark.
    Cap::PipelineStatistics,
    // A shader pack's gbuffers leave the buffers a program doesn't
    // write alone: a blend state per attachment.
    Cap::IndependentBlend,
    // A read past a buffer's end gives zeros instead of a GPU page fault
    // that loses the device (Xid 13 on NVIDIA); `MELON_NO_ROBUST_BUFFERS`
    // turns it off.
    Cap::RobustBufferAccess,
    // When another program fills the VRAM, the driver moves allocations to
    // system memory instead of failing them (as DXVK and vkd3d ask too).
    Cap::PageableDeviceLocalMemory,
    // The VRAM's budget and use: the log's heartbeat, a warning past it.
    Cap::MemoryBudget,
    // A shader pack's images (Iris's `image.*`): written in its shadow
    // pass's vertex stage (Solas' light voxels) and its gbuffers, in the
    // formats it names or none.
    Cap::VertexPipelineStores,
    Cap::FragmentStores,
    Cap::StorageImageExtendedFormats,
    Cap::StorageImageWriteWithoutFormat,
    Cap::StorageImageReadWithoutFormat,
    Cap::FifoLatestReady,
    // The mastering display and content light levels of an HDR swapchain.
    #[cfg(feature = "hdr")]
    Cap::HdrMetadata,
    // AMD FreeSync 2: the display's native colour space and local dimming.
    #[cfg(feature = "hdr")]
    Cap::DisplayNativeHdr,
    // HDR10+ to the display: frames drawn into D3D12 textures, which a
    // DXGI swapchain presents (Windows; skipped elsewhere).
    #[cfg(feature = "hdr")]
    Cap::TimelineSemaphore,
    #[cfg(feature = "hdr")]
    Cap::ExternalMemoryWin32,
    #[cfg(feature = "hdr")]
    Cap::ExternalSemaphoreWin32,
];

/// `wanted` less what the switches turn off.
#[must_use]
pub fn wanted(wanted: &[Cap]) -> Vec<Cap> {
    use crate::gfx::switches::Off;
    let switches = crate::gfx::switches::get();
    wanted
        .iter()
        .copied()
        .filter(|op| match op {
            Cap::MultiDrawIndirect | Cap::DrawIndirectCount => !switches.is_off(Off::MultiDraw),
            Cap::RobustBufferAccess => !switches.is_off(Off::RobustBuffers),
            _ => true,
        })
        .collect()
}

/// What the GPU gives of what was asked: the waterfall's plan.
#[derive(Clone, Debug)]
pub struct Features {
    pub plan: Plan,
}

impl Features {
    /// `independentBlend`.
    #[must_use]
    pub fn independent_blend(&self) -> bool {
        self.plan.has(Cap::IndependentBlend)
    }

    /// `multiDrawIndirect` and `drawIndirectFirstInstance`.
    #[must_use]
    pub fn multi_draw(&self) -> bool {
        self.plan.has(Cap::MultiDrawIndirect)
    }

    /// `vkCmdDrawIndexedIndirectCount` (core 1.2 or the extension), with
    /// [`multi_draw`](Self::multi_draw) only.
    #[must_use]
    pub fn draw_count(&self) -> bool {
        self.multi_draw() && self.plan.has(Cap::DrawIndirectCount)
    }

    #[must_use]
    pub fn statistics(&self) -> bool {
        self.plan.has(Cap::PipelineStatistics)
    }

    /// The heaps and types, with the budget when the device offers
    /// `VK_EXT_memory_budget`.
    #[must_use]
    pub fn memory(&self) -> Option<&Memory> {
        self.plan.memory()
    }
}
