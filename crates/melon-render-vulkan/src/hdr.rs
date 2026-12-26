//! Vulkan's part of the HDR output ([`melon_render::hdr::screen`]): the
//! swapchain's present config, `VK_EXT_hdr_metadata`, `FreeSync` 2, and
//! HDR10+ through a DXGI swapchain.

use ash::vk;
use keinbonus::hdr::formats::Hdr10;
use majestix_core::desc::Format;
use majestix_vk::{PresentConfig, Presenter, Vulkan};
use melon_render::hdr::output::{ActiveOutput, HdrExtensions, Output, SurfaceInfo};
use melon_render::hdr::screen::Screen;
use melon_render::output::{Pacing, PresentMode};
use numerobis::vulkan::color_space::ColorSpace;
use numerobis::vulkan::swapchain::Pacing as Shown;

/// The way to the window on Vulkan.
pub type HdrOutput = melon_render::hdr::screen::HdrOutput<Vulkan, VulkanScreen>;

/// majestix-vk's presenter as the HDR output's.
pub struct VulkanScreen;

/// The surface behind `presenter`; `color_spaces`: the instance lists HDR's;
/// `hdr_scene`: the scene is drawn in 16-bit float.
pub(crate) fn surface(presenter: &Presenter, color_spaces: bool, hdr_scene: bool) -> SurfaceInfo {
    SurfaceInfo {
        extensions: Some(HdrExtensions {
            color_spaces,
            hdr_metadata: presenter.hdr_metadata_supported(),
        }),
        offered: Vec::new(),
        local_dimming: presenter.local_dimming_supported(),
        hdr_scene,
    }
}

impl Screen<Vulkan> for VulkanScreen {
    /// UNORM unless an HDR output is wished for, as vanilla's GL
    /// framebuffer stores colour (an `_SRGB` format would encode it a second
    /// time), copyable for the blur and screenshots where the surface allows.
    fn configure(
        &self,
        presenter: &mut Presenter,
        pacing: Pacing,
        wishes: &[Output],
        dynamic: bool,
    ) {
        presenter.set_config(PresentConfig {
            pacing: if pacing.vsync {
                Shown::Vsync
            } else {
                Shown::Uncapped
            },
            requested: pacing.requested,
            outputs: wishes.to_vec(),
            usage: vk::ImageUsageFlags::TRANSFER_SRC,
            local_dimming: true,
            dynamic_hdr: dynamic,
            max_queued: None,
        });
    }

    fn current(&self, presenter: &Presenter) -> Option<ActiveOutput> {
        let (_, format, output, _) = presenter.current()?;
        Some(ActiveOutput {
            format: majestix_vk::format::to_desc(format)?,
            output,
            dynamic_hdr: presenter.dynamic_hdr(),
        })
    }

    fn present_mode(&self, presenter: &Presenter) -> Option<PresentMode> {
        presenter.current().map(|(_, _, _, mode)| mode)
    }

    /// Where the surface offers copies out of its images.
    fn copyable(&self, presenter: &Presenter) -> bool {
        presenter.capabilities().is_ok_and(|c| {
            vk::ImageUsageFlags::from_raw(c.supported_usage_flags)
                .contains(vk::ImageUsageFlags::TRANSFER_SRC)
        })
    }

    fn offered(&self, presenter: &Presenter) -> Vec<(Option<Format>, Option<ColorSpace>)> {
        let formats = presenter.surface_formats().unwrap_or_default();
        formats
            .iter()
            .map(|f| {
                (
                    majestix_vk::format::to_desc(f.format),
                    ColorSpace::from_raw(f.color_space.as_raw().cast_unsigned()),
                )
            })
            .collect()
    }

    fn set_hdr_metadata(&mut self, presenter: &mut Presenter, metadata: Option<Hdr10>) {
        presenter.set_hdr_metadata(metadata);
    }

    /// Only through DXGI.
    fn set_hdr10_plus(&mut self, presenter: &mut Presenter, payload: &[u8]) -> bool {
        presenter.set_hdr10_plus(payload)
    }

    fn dynamic_hdr_error<'a>(&'a self, presenter: &'a Presenter) -> Option<&'a str> {
        presenter.dynamic_hdr_error()
    }
}
