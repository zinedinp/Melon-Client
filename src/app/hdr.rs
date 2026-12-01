//! The HDR settings with the display's own values for "Auto", as the
//! renderer's output pass takes them.

use keinbonus::cicp::ColourPrimaries;
use keinbonus::hdr::formats::{ContentLight, Hdr10, MasteringDisplay};
use keinbonus::hdr::itm::MethodC;
use melon_gui::screens::options::hdr::HdrStatus;
use melon_render::hdr::output::{OutputSettings, Precision, SCENE_HEADROOM, ToneCurve};
use melon_settings::options::{Expansion, Gamut, HdrOutput, HdrSettings, OutputDepth, ToneMapping};
use miraculix::cast::Cast;
use numerobis::vulkan::swapchain::{Encoding, Output};

const REFERENCE_WHITE: f64 = melon_settings::options::REFERENCE_WHITE as f64;
const DEFAULT_PEAK: f64 = melon_settings::options::DEFAULT_PEAK as f64;

/// What the renderer is to output for `hdr` on the display `status` describes.
pub(super) fn output_settings(hdr: &HdrSettings, status: &HdrStatus) -> OutputSettings {
    let sdr = Output::Sdr(Encoding::Unorm);
    let display = &status.display;
    let precision = match hdr.depth {
        OutputDepth::Float16 => Precision::Float16,
        OutputDepth::Auto | OutputDepth::Bits10 => Precision::Bits10,
    };
    let (hdr10, hlg) = (Output::Hdr10(precision), Output::Hlg(precision));
    let wishes = match hdr.output {
        HdrOutput::Sdr => vec![sdr],
        HdrOutput::Auto if display.hdr_on() == Some(true) => vec![hdr10, Output::ScRgb, sdr],
        HdrOutput::Auto => vec![sdr],
        HdrOutput::DisplayP3 => vec![Output::DisplayP3(Encoding::Unorm), sdr],
        HdrOutput::Hdr10 => vec![hdr10, sdr],
        HdrOutput::ScRgb => vec![Output::ScRgb, sdr],
        HdrOutput::Hlg => vec![hlg, sdr],
        HdrOutput::Bt2020Linear => vec![Output::Bt2020Linear, sdr],
        HdrOutput::FreeSync2 => vec![Output::DisplayNative, sdr],
    };
    let paper_white = if hdr.paper_white > 0 {
        f64::from(hdr.paper_white)
    } else {
        display.sdr_white().unwrap_or(REFERENCE_WHITE)
    };
    let peak = if hdr.peak > 0 {
        f64::from(hdr.peak)
    } else {
        display.peak().unwrap_or(DEFAULT_PEAK)
    };
    let display_primaries = display
        .output
        .map(|o| o.mastering.primaries)
        .or_else(|| display.edid.as_ref().map(|e| e.chromaticities))
        .filter(|c| c.red.x > 0.0 && c.green.y > 0.0 && c.blue.x > 0.0);
    // Full HDR (its scene settled at start) tone-maps; light HDR may expand.
    let scene_peak = paper_white * SCENE_HEADROOM;
    let (tone, expansion, mastering, brightest) = if status.surface.hdr_scene {
        match hdr.tone_map {
            // HDR10+'s curve from each frame's light, to the peak.
            ToneMapping::Hdr10Plus => (Some(ToneCurve::Hdr10Plus), None, peak, peak),
            // The whole scene, the display mapping it by each frame's curve.
            ToneMapping::Hdr10PlusDisplay => (
                Some(ToneCurve::Hdr10PlusDisplay {
                    source_peak: scene_peak,
                }),
                None,
                scene_peak,
                scene_peak,
            ),
            ToneMapping::Bt2390 => (
                Some(ToneCurve::Bt2390 {
                    source_peak: scene_peak,
                }),
                None,
                peak,
                peak,
            ),
            // The display is told its own peak and has nothing left to do.
            ToneMapping::Hgig => (Some(ToneCurve::Clip(peak)), None, peak, peak),
            // The display maps the whole scene itself.
            ToneMapping::Clip => (
                Some(ToneCurve::Clip(scene_peak)),
                None,
                scene_peak,
                scene_peak,
            ),
        }
    } else {
        let (expansion, brightest) = expansion(hdr.expansion, paper_white, peak)
            .map_or((None, paper_white), |(c, top)| (Some(c), top));
        (None, expansion, peak, brightest.min(peak))
    };
    let content = brightest
        .round()
        .clamp(0.0, f64::from(u16::MAX))
        .saturating_as::<u16>();
    // Static HDR10 metadata only for PQ and the linear outputs (which
    // Windows sends as PQ): an SDR or HLG signal with it can make a display
    // show it wrongly, and FreeSync 2 is the display's own range already.
    let metadata_wanted = hdr.metadata
        && matches!(
            wishes.first(),
            Some(Output::Hdr10(_) | Output::ScRgb | Output::Bt2020Linear)
        );
    let metadata = metadata_wanted.then(|| Hdr10 {
        mastering: MasteringDisplay {
            primaries: display_primaries
                .or_else(|| ColourPrimaries::Bt2020.chromaticities().ok())
                .unwrap_or_default(),
            max_luminance: mastering,
            min_luminance: display.output.map_or(0.0, |o| o.mastering.min_luminance),
        },
        content: ContentLight {
            max_cll: content,
            max_fall: content,
        },
    });
    OutputSettings {
        wishes,
        paper_white,
        peak,
        ui_brightness: f64::from(hdr.ui_brightness) / 100.0,
        expansion,
        tone,
        expanded: hdr.gamut == Gamut::Expanded,
        display_primaries,
        metadata,
    }
}

/// Light HDR's highlight expansion (BT.2446 Method C, its linear part
/// unchanged), and the light SDR white becomes: light to the middle of
/// paper white and peak (geometric) from 80 % SDR, strong to the peak from
/// 70 %. `None` when it is off or the peak leaves no room above the paper
/// white.
fn expansion(strength: Expansion, paper_white: f64, peak: f64) -> Option<(MethodC, f64)> {
    let (top, inflection) = match strength {
        Expansion::Off => return None,
        Expansion::Light => ((paper_white * peak).sqrt(), 0.8),
        Expansion::Strong => (peak, 0.7),
    };
    if top < paper_white * 1.05 {
        return None;
    }
    // Method C's SDR is a 100 cd/m² BT.1886 display.
    let sdr_inflection = 100.0 * f64::powf(inflection, 2.4);
    MethodC::derive(1.0, sdr_inflection, top * 100.0 / paper_white, 100.0).map(|c| (c, top))
}
