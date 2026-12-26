//! The 2D base on Direct3D: an adapter through DXGI, the device on it, and
//! the UI shaders as Direct3D takes them (from the Vulkan SPIR-V,
//! `build.rs`). Feature level `11_0` is the floor of both versions; the
//! faster paths a newer driver has are majestix's to take.
//!
//! - `adapter`: which GPU, what F3 shows of it, the debug layer's messages.
//! - [`dx12`], [`dx11`] (features `directx12`, `directx11`): each version's
//!   device, swap chain and shaders.

mod adapter;
#[cfg(feature = "directx11")]
pub mod dx11;
#[cfg(feature = "directx12")]
pub mod dx12;

pub use adapter::debug_errors;

use majestix_core::desc::Format;
use numerobis::directx::FeatureLevel;

use super::DeviceInfo;
use super::renderer2d::Ui2d;
use super::ui::UiShaders;

/// The 2D renderer and what it draws with on one version of Direct3D.
pub(crate) struct DirectX2d<B: UiShaders> {
    ui: Ui2d<B>,
    info: DeviceInfo,
    /// The feature level, e.g. `12_2`.
    version: String,
}

impl<B: UiShaders> DirectX2d<B> {
    /// On a device of feature level `level` that presents to `window` in
    /// `format`.
    fn of(
        window: &winit::window::Window,
        (device, frames, presenter): (B::Device, B::Frames, B::Presenter),
        format: Option<Format>,
        info: DeviceInfo,
        level: FeatureLevel,
    ) -> anyhow::Result<Self> {
        let format = format
            .ok_or_else(|| anyhow::anyhow!("a swap chain format majestix-core doesn't name"))?;
        let size = (window.inner_size().width, window.inner_size().height);
        Ok(Self {
            ui: Ui2d::new(device, frames, presenter, format, size)?,
            info,
            version: level.name().to_owned(),
        })
    }

    pub(crate) fn info(&self) -> &DeviceInfo {
        &self.info
    }

    pub(crate) fn version(&self) -> String {
        self.version.clone()
    }

    pub(crate) fn ui(&self) -> &Ui2d<B> {
        &self.ui
    }

    pub(crate) fn ui_mut(&mut self) -> &mut Ui2d<B> {
        &mut self.ui
    }

    pub(crate) fn resize(&mut self, width: u32, height: u32) {
        self.ui.resize(width, height);
    }
}
