//! Direct3D's part of the HDR output ([`melon_render::hdr::screen`]): the
//! swap chain's outputs and colour spaces, HDR10's and HDR10+'s metadata
//! through DXGI.

use keinbonus::hdr::formats::Hdr10;
use majestix_core::backend::{Pacing as Shown, Presenter as _};
use majestix_core::desc::Format;
use majestix_dx12::numerobis::present::{Encoding, Precision};
use majestix_dx12::{Device, Direct3D12, Presenter};
use melon_base::gfx::directx::device;
use melon_render::hdr::output::{ActiveOutput, Output, SurfaceInfo};
use melon_render::hdr::screen::Screen;
use melon_render::output::{Pacing, PresentMode};
use numerobis::vulkan::color_space::ColorSpace;

/// The way to the window on Direct3D 12.
pub type HdrOutput = melon_render::hdr::screen::HdrOutput<Direct3D12, DxScreen>;

/// What HDR10+'s metadata takes at most (`DXGI_HDR_METADATA_HDR10PLUS`).
const HDR10_PLUS_BYTES: usize = 72;

/// majestix-dx12's presenter as the HDR output's.
pub struct DxScreen {
    device: Device,
    /// Whether HDR10+'s metadata last reached the display.
    dynamic: bool,
    /// Why it didn't.
    error: Option<String>,
}

impl DxScreen {
    pub(crate) fn new(device: &Device) -> Self {
        Self {
            device: device.clone(),
            dynamic: false,
            error: None,
        }
    }
}

/// A window of Direct3D's; `hdr_scene`: the scene is drawn in 16-bit float.
pub(crate) fn surface(hdr_scene: bool) -> SurfaceInfo {
    SurfaceInfo {
        hdr_scene,
        ..SurfaceInfo::default()
    }
}

impl Screen<Direct3D12> for DxScreen {
    /// Vsync waits for vertical blank, without it frames tear where the
    /// display allows; a mode asked for by name goes first. HDR10+ needs
    /// HDR10 in 10 bits.
    fn configure(
        &self,
        presenter: &mut Presenter,
        pacing: Pacing,
        wishes: &[Output],
        dynamic: bool,
    ) {
        let shown = if pacing.vsync {
            Shown::Vsync
        } else {
            Shown::Uncapped
        };
        if let Err(e) = presenter.set_pacing(shown) {
            melon_base::warn!("renderer: present pacing not set: {e}");
        }
        presenter.set_present_mode(pacing.requested);
        let hdr10 = dynamic.then_some(Output::Hdr10(Precision::Bits10));
        // DXGI has no colour space for some outputs: SDR stays.
        let sdr = Output::Sdr(Encoding::Unorm);
        let outputs: Vec<Output> = hdr10
            .into_iter()
            .chain(wishes.iter().copied())
            .chain([sdr])
            .collect();
        if let Err(e) = presenter.set_outputs(&outputs) {
            melon_base::warn!("renderer: outputs not set: {e}");
        }
    }

    fn current(&self, presenter: &Presenter) -> Option<ActiveOutput> {
        Some(ActiveOutput {
            output: presenter.output()?,
            format: presenter.format()?,
            dynamic_hdr: self.dynamic,
        })
    }

    fn present_mode(&self, presenter: &Presenter) -> Option<PresentMode> {
        presenter.present_mode()
    }

    /// HDR where Windows shows the monitor in HDR; elsewhere it would map
    /// HDR down.
    fn offered(&self, presenter: &Presenter) -> Vec<(Option<Format>, Option<ColorSpace>)> {
        let hdr = presenter.display_hdr() == Some(true);
        let offer = |format, output: Output| (Some(format), Some(output.color_space()));
        let sdr = offer(Format::Bgra8Unorm, Output::Sdr(Encoding::Unorm));
        let wide = [
            offer(Format::A2b10g10r10Unorm, Output::Hdr10(Precision::Bits10)),
            offer(Format::Rgba16Sfloat, Output::ScRgb),
        ];
        std::iter::once(sdr)
            .chain(wide.into_iter().filter(|_| hdr))
            .collect()
    }

    fn set_hdr_metadata(&mut self, presenter: &mut Presenter, metadata: Option<Hdr10>) {
        if let Err(e) = presenter.set_hdr10(metadata.as_ref()) {
            melon_base::warn!("renderer: HDR metadata not set: {e}");
        }
    }

    fn set_hdr10_plus(&mut self, presenter: &mut Presenter, payload: &[u8]) -> bool {
        let mut data = [0; HDR10_PLUS_BYTES];
        let sent = match (data.get_mut(..payload.len()), presenter.output()) {
            (Some(at), Some(Output::Hdr10(_))) => {
                at.copy_from_slice(payload);
                presenter.set_hdr10_plus(&data).map_err(|e| e.to_string())
            }
            (None, _) => Err("metadata too long".to_owned()),
            _ => Err("the display takes no HDR10".to_owned()),
        };
        self.dynamic = sent.is_ok();
        self.error = sent.err();
        self.dynamic
    }

    fn dynamic_hdr_error<'a>(&'a self, _: &'a Presenter) -> Option<&'a str> {
        self.error.as_deref()
    }

    /// Logs what the debug layer said of the last frame.
    fn begin_frame(&self) {
        device::log_messages(&self.device);
    }
}
