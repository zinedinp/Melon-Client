//! Direct3D's part of the HDR output ([`melon_render::hdr::screen`]): the
//! swap chain's outputs and colour spaces, HDR10's and HDR10+'s metadata
//! through DXGI.

use keinbonus::hdr::formats::Hdr10;
use majestix_core::backend::{Pacing as Shown, Presenter as _};
use majestix_core::desc::Format;
use melon_render::hdr::output::{ActiveOutput, Output, SurfaceInfo};
use melon_render::hdr::screen::Screen;
use melon_render::output::{Pacing, PresentMode};
use numerobis::present::{Encoding, Precision};
use numerobis::vulkan::color_space::ColorSpace;

use crate::{Device, Direct3D, HDR10_PLUS_BYTES, Presenter};

/// The way to the window on Direct3D `D`.
pub type HdrOutput<D> = melon_render::hdr::screen::HdrOutput<<D as Direct3D>::B, DxScreen<D>>;

/// The presenter of `D` as the HDR output's.
pub struct DxScreen<D: Direct3D> {
    device: Device<D>,
    /// Whether HDR10+'s metadata last reached the display.
    dynamic: bool,
    /// Why it didn't.
    error: Option<String>,
}

impl<D: Direct3D> DxScreen<D>
where
    Device<D>: Clone,
{
    #[must_use]
    pub fn new(device: &Device<D>) -> Self {
        Self {
            device: device.clone(),
            dynamic: false,
            error: None,
        }
    }
}

/// A window of Direct3D's; `hdr_scene`: the scene is drawn in 16-bit float.
#[must_use]
pub fn surface(hdr_scene: bool) -> SurfaceInfo {
    SurfaceInfo {
        hdr_scene,
        ..SurfaceInfo::default()
    }
}

impl<D: Direct3D> Screen<D::B> for DxScreen<D> {
    /// Vsync waits for vertical blank, without it frames tear where the
    /// display allows; a mode asked for by name goes first. HDR10+ needs
    /// HDR10 in 10 bits.
    fn configure(
        &self,
        presenter: &mut Presenter<D>,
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
        D::set_present_mode(presenter, pacing.requested);
        let hdr10 = dynamic.then_some(Output::Hdr10(Precision::Bits10));
        // DXGI has no colour space for some outputs: SDR stays.
        let sdr = Output::Sdr(Encoding::Unorm);
        let outputs: Vec<Output> = hdr10
            .into_iter()
            .chain(wishes.iter().copied())
            .chain([sdr])
            .collect();
        if let Err(e) = D::set_outputs(presenter, &outputs) {
            melon_base::warn!("renderer: outputs not set: {e}");
        }
    }

    fn current(&self, presenter: &Presenter<D>) -> Option<ActiveOutput> {
        Some(ActiveOutput {
            output: D::output(presenter)?,
            format: D::format(presenter)?,
            dynamic_hdr: self.dynamic,
        })
    }

    fn present_mode(&self, presenter: &Presenter<D>) -> Option<PresentMode> {
        D::present_mode(presenter)
    }

    /// HDR where Windows shows the monitor in HDR; elsewhere it would map
    /// HDR down.
    fn offered(&self, presenter: &Presenter<D>) -> Vec<(Option<Format>, Option<ColorSpace>)> {
        let hdr = D::display_hdr(presenter) == Some(true);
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

    fn set_hdr_metadata(&mut self, presenter: &mut Presenter<D>, metadata: Option<Hdr10>) {
        if let Err(e) = D::set_hdr10(presenter, metadata.as_ref()) {
            melon_base::warn!("renderer: HDR metadata not set: {e}");
        }
    }

    fn set_hdr10_plus(&mut self, presenter: &mut Presenter<D>, payload: &[u8]) -> bool {
        let mut data = [0; HDR10_PLUS_BYTES];
        let sent = match (data.get_mut(..payload.len()), D::output(presenter)) {
            (Some(at), Some(Output::Hdr10(_))) => {
                at.copy_from_slice(payload);
                D::set_hdr10_plus(presenter, &data)
            }
            (None, _) => Err("metadata too long".to_owned()),
            _ => Err("the display takes no HDR10".to_owned()),
        };
        self.dynamic = sent.is_ok();
        self.error = sent.err();
        self.dynamic
    }

    fn dynamic_hdr_error<'a>(&'a self, _: &'a Presenter<D>) -> Option<&'a str> {
        self.error.as_deref()
    }

    /// Logs what the debug layer said of the last frame.
    fn begin_frame(&self) {
        D::log_messages(&self.device);
    }
}
