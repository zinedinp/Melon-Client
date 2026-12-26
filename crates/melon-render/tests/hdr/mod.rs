//! The HDR output pass and the frame statistics on a platform's device,
//! held against keinbonus: `hdr_check` of melon-render-vulkan and
//! melon-render-dx12.

use majestix_core::backend::{
    Backend, Barrier, Device as _, Frame as _, Frames as _, Mapped as _, Recording as _, Slot,
};
use majestix_core::desc::{
    Access, BufferUsage, ClearValue, Extent, Format, Region, TextureDesc, TextureUsage,
};
use melon_render::hdr::output::{Output, OutputSettings, Precision, SCENE_HEADROOM, ToneCurve};
use melon_render::hdr::pass::{ANCHORS, OutputPass};
use melon_render::shaders::Code;
use miraculix::cast::Cast;
use numerobis::present::Encoding;

/// The output test's images are 4 × 4.
const EXTENT: Extent = Extent::new(4, 4);
const PIXELS: usize = 16;

/// Every output the device has a format for, coded as keinbonus does;
/// `frames` has one slot. Returns how many were checked.
pub(crate) fn the_output_pass_codes_as_keinbonus_does<B: Backend>(
    device: &B::Device,
    frames: &mut B::Frames,
    code: Code<B>,
) -> usize {
    // Half covered, as 8 bits store it.
    const HALF: f64 = 128.0 / 255.0;
    let [plain, expanded, rolled, clipped, dynamic, to_display] = output_settings();
    let mut curve = keinbonus::hdr::formats::Hdr10Plus::from_maxrgb(203.0 * 8.0, 300.0, &[]);
    curve.fit_basic_curve(1000.0, ANCHORS);
    let mut pass = OutputPass::<B>::new(device, code).expect("output pass");
    let (ten, float) = (Format::A2b10g10r10Unorm, Format::Rgba16Sfloat);
    let (sdr, hdr) = (Format::Bgra8Unorm, float);
    let hdr10 = Output::Hdr10(Precision::Bits10);
    let p3 = Output::DisplayP3(Encoding::Unorm);
    let native = Format::A2r10g10b10Unorm;
    let cases = [
        (hdr10, ten, &plain, 0.0, sdr),
        (hdr10, ten, &plain, HALF, sdr),
        (hdr10, ten, &expanded, 0.0, sdr),
        (Output::Hlg(Precision::Bits10), ten, &plain, 0.0, sdr),
        (Output::ScRgb, float, &plain, 0.0, sdr),
        (Output::ScRgb, float, &plain, HALF, sdr),
        (Output::ScRgb, float, &expanded, 0.0, sdr),
        (Output::Bt2020Linear, float, &plain, 0.0, sdr),
        (Output::DisplayNative, native, &plain, 0.0, sdr),
        (p3, Format::Rgba8Unorm, &plain, 0.0, sdr),
        (hdr10, ten, &rolled, 0.0, hdr),
        (hdr10, ten, &rolled, HALF, hdr),
        (hdr10, ten, &clipped, 0.0, hdr),
        (Output::ScRgb, float, &rolled, 0.0, hdr),
        (hdr10, ten, &dynamic, 0.0, hdr),
        (hdr10, ten, &to_display, 0.0, hdr),
    ];
    let mut checked = 0;
    for (output, format, settings, ui_cover, scene_format) in cases {
        if !device.supports(format, TARGET) {
            continue;
        }
        pass.settings = settings.clone();
        pass.dynamic = (settings.tone == Some(ToneCurve::Hdr10Plus)).then(|| curve.clone());
        let case = OutputCase {
            output,
            format,
            settings,
            ui_cover,
            scene_format,
        };
        check_case::<B>(device, frames, &mut pass, &case, &curve);
        checked += 1;
    }
    pass.destroy();
    device.wait_idle().expect("idle");
    checked
}

/// What the test's window images are made for.
const TARGET: TextureUsage = TextureUsage::COLOR_TARGET.with(TextureUsage::COPY_SRC);

/// The output test's settings: plain, expanded, rolled off, clipped, HDR10+,
/// and HDR10+ to the display.
fn output_settings() -> [OutputSettings; 6] {
    use keinbonus::hdr::itm::MethodC;
    let plain = OutputSettings {
        paper_white: 203.0,
        peak: 1000.0,
        ..OutputSettings::default()
    };
    // Strong expansion: SDR white to the peak, from 70 % SDR.
    let expanded = OutputSettings {
        expansion: MethodC::derive(1.0, 100.0 * 0.7f64.powf(2.4), 1000.0 * 100.0 / 203.0, 100.0),
        ..plain.clone()
    };
    assert!(
        expanded.expansion.is_some(),
        "Method C for 203 to 1000 cd/m²"
    );
    let rolled = OutputSettings {
        tone: Some(ToneCurve::Bt2390 {
            source_peak: 203.0 * SCENE_HEADROOM,
        }),
        ..plain.clone()
    };
    let clipped = OutputSettings {
        tone: Some(ToneCurve::Clip(1000.0)),
        ..plain.clone()
    };
    // HDR10+ for a scene up to eight times the paper white.
    let dynamic = OutputSettings {
        tone: Some(ToneCurve::Hdr10Plus),
        ..plain.clone()
    };
    // HDR10+ to the display: the scene clipped at its peak, the curve
    // the display's to apply.
    let to_display = OutputSettings {
        tone: Some(ToneCurve::Hdr10PlusDisplay {
            source_peak: 203.0 * SCENE_HEADROOM,
        }),
        ..plain.clone()
    };
    [plain, expanded, rolled, clipped, dynamic, to_display]
}

/// What keinbonus says the first channel of grey `enc` becomes in `output`
/// under `settings` (`curve` for HDR10+), under a white UI layer covering `ui`.
fn expected_code(
    curve: &keinbonus::hdr::formats::Hdr10Plus,
    output: Output,
    settings: &OutputSettings,
    enc: f64,
    ui: f64,
) -> f64 {
    use keinbonus::transfer::Curve;
    // The sRGB curve, beyond 1 as the shader extends it.
    let mut lin = if enc > 0.040_45 {
        ((enc + 0.055) / 1.055).powf(2.4)
    } else {
        enc / 12.92
    };
    if let Some(c) = &settings.expansion
        && lin * 100.0 >= c.sdr_inflection
    {
        lin = c.inverse_tone_map(lin * 100.0) * c.k1 / 100.0;
    }
    lin = match settings.tone {
        Some(ToneCurve::Bt2390 { source_peak }) => {
            let eetf = keinbonus::hdr::Eetf::new(0.0, source_peak, 0.0, settings.peak);
            eetf.apply_nits([lin * settings.paper_white; 3])[0] / settings.paper_white
        }
        Some(ToneCurve::Clip(nits) | ToneCurve::Hdr10PlusDisplay { source_peak: nits }) => {
            lin.min(nits / settings.paper_white)
        }
        // Grey: max(R, G, B) is the light itself.
        Some(ToneCurve::Hdr10Plus) => {
            let x = (lin * settings.paper_white / curve.scene_peak()).min(1.0);
            // No tone curve in the metadata: linear.
            curve.tone_curve(x).unwrap_or(x) * settings.peak / settings.paper_white
        }
        None => lin,
    };
    if ui > 0.0 {
        lin = Curve::Srgb.decode(Curve::Srgb.encode(lin) * (1.0 - ui) + ui);
    }
    let nits = lin * settings.paper_white;
    match output {
        Output::Hdr10(_) => Curve::Pq.encode(nits / 10_000.0),
        Output::Hlg(_) => {
            let scene = keinbonus::hdr::hlg_inverse_ootf(
                [nits; 3],
                settings.peak,
                [0.2627, 0.6780, 0.0593],
            );
            Curve::Hlg.encode(scene[0])
        }
        Output::ScRgb | Output::Bt2020Linear => nits / 80.0,
        Output::DisplayNative => (nits / settings.peak).clamp(0.0, 1.0).powf(1.0 / 2.2),
        _ => Curve::Srgb.encode(lin),
    }
}

/// One case of the output test: the output, its swapchain format, the
/// settings, how much of the UI layer covers, and the scene's format.
struct OutputCase<'a> {
    output: Output,
    format: Format,
    settings: &'a OutputSettings,
    ui_cover: f64,
    scene_format: Format,
}

impl OutputCase<'_> {
    /// Full HDR: the scene in 16-bit float.
    fn full_hdr(&self) -> bool {
        self.scene_format == Format::Rgba16Sfloat
    }
}

/// `case`'s target made, every grey level coded and checked, the target gone.
fn check_case<B: Backend>(
    device: &B::Device,
    frames: &mut B::Frames,
    pass: &mut OutputPass<B>,
    case: &OutputCase<'_>,
    curve: &keinbonus::hdr::formats::Hdr10Plus,
) {
    let target = device
        .create_texture(&TextureDesc::d2(
            case.format,
            EXTENT.width,
            EXTENT.height,
            TARGET,
        ))
        .expect("target");
    pass.ensure_pipeline(case.format, case.output)
        .expect("pipeline");
    pass.make_targets(case.scene_format, EXTENT, &[target])
        .expect("targets");
    assert_eq!(
        pass.sdr_image().is_some(),
        case.full_hdr(),
        "an SDR image for full HDR"
    );
    for v in [0u8, 1, 10, 64, 128, 200, 255] {
        check_level::<B>(device, frames, pass, (case, target), (v, curve));
    }
    pass.release_targets();
    device.retire_texture(target);
}

/// The frames' one slot.
const SLOT: Slot = Slot { index: 0, count: 1 };

/// Copies `texture`, left for `before`, into a buffer of its own.
fn copied<B: Backend>(
    device: &B::Device,
    rec: &mut B::Recording<'_>,
    (texture, before): (B::Texture, Access),
    texel: usize,
) -> B::Mapped<u8> {
    let into = device
        .create_readback_for::<u8>(SLOT, PIXELS * texel, BufferUsage::COPY_DST)
        .expect("readback");
    if before != Access::COPY_READ {
        rec.barrier(&[Barrier::texture(texture, before, Access::COPY_READ)]);
    }
    let whole = Region::whole(EXTENT);
    rec.copy_texture_to_buffer(texture, whole, into.buffer(), into.offset(SLOT));
    let host = Barrier::buffer(into.buffer(), Access::COPY_WRITE, Access::HOST_READ);
    rec.barrier(&[host]);
    into
}

/// `texture` in `color`, left a colour target as the frame leaves it.
fn clear<B: Backend>(rec: &mut B::Recording<'_>, texture: B::Texture, color: [f32; 4]) {
    let write = Access::COPY_WRITE;
    rec.barrier(&[Barrier::discard(texture, Access::SAMPLED_READ, write)]);
    rec.clear_texture(texture, ClearValue::Color(color));
    rec.barrier(&[Barrier::texture(texture, write, Access::COLOR_WRITE)]);
}

/// Grey `v` through the output pass: the frame, the screenshots, all read
/// back and checked against keinbonus.
fn check_level<B: Backend>(
    device: &B::Device,
    frames: &mut B::Frames,
    pass: &mut OutputPass<B>,
    (case, target): (&OutputCase<'_>, B::Texture),
    (v, curve): (u8, &keinbonus::hdr::formats::Hdr10Plus),
) {
    // As the scene image stores it; full HDR's goes beyond 1, to three
    // times SDR white encoded.
    let enc = if case.full_hdr() {
        keinbonus::half::to_f64(keinbonus::half::from_f64(f64::from(v) / 255.0 * 3.0))
    } else {
        f64::from(v) / 255.0
    };
    let grey = enc.nearest_as::<f32>();
    let (scene, ui) = pass.layers().expect("made");
    let frame = frames.begin().expect("frame");
    let mut rec = frame.record().expect("record");
    clear::<B>(&mut rec, scene, [grey, grey, grey, 1.0]);
    // White, premultiplied.
    clear::<B>(&mut rec, ui, [case.ui_cover.nearest_as::<f32>(); 4]);
    pass.record(&mut rec, 0, Access::COPY_READ);
    let texel = if case.format == Format::Rgba16Sfloat {
        8
    } else {
        4
    };
    let mut coded = copied::<B>(device, &mut rec, (target, Access::COPY_READ), texel);
    // An HDR screenshot: what the display gets, as scRGB.
    #[cfg(feature = "hdr")]
    let mut hdr_shot = pass
        .record_hdr_shot(&mut rec)
        .expect("HDR shot")
        .map(|taken| {
            use melon_render::output::Shot as _;
            let image = taken.texture().expect("its image");
            let copy = copied::<B>(device, &mut rec, (image, Access::COLOR_WRITE), 8);
            (copy, taken)
        });
    // A screenshot: the UI layer laid over the scene image.
    let sdr_image = pass.sdr_image();
    let mut merged = (case.ui_cover > 0.0 || sdr_image.is_some()).then(|| {
        let image = if let Some(image) = sdr_image {
            assert!(pass.record_sdr(&mut rec), "full HDR's SDR image");
            image
        } else {
            pass.record_merge(&mut rec);
            scene
        };
        copied::<B>(device, &mut rec, (image, Access::COLOR_WRITE), 4)
    });
    let recorded = rec.finish().expect("finish");
    frame.submit(recorded).expect("submit");
    // The one slot's next frame: the copies are done.
    let done = frames.begin().expect("frame");
    let (output, settings, ui_cover) = (case.output, case.settings, case.ui_cover);
    #[cfg(feature = "hdr")]
    if let Some((copy, _)) = &mut hdr_shot {
        let bytes = copy.read(&done);
        let got = keinbonus::half::to_f64(u16::from_le_bytes([bytes[0], bytes[1]]));
        let want = expected_code(curve, Output::ScRgb, settings, enc, ui_cover);
        assert!(
            (got - want).abs() <= (want.abs() * 2e-3).max(1e-4) * 1.01,
            "{output:?}'s HDR shot of grey {enc}: GPU {got}, keinbonus {want}"
        );
    }
    if let Some(merged) = &mut merged {
        let blue = merged.read(&done)[0];
        // The SDR image's blend: the scene, clipped at white,
        // under white at `ui_cover`.
        let want = (255.0 * (enc.min(1.0) * (1.0 - ui_cover) + ui_cover)).round();
        assert!(
            (f64::from(blue) - want).abs() <= 1.0,
            "screenshot of grey {enc}: GPU {blue}, SDR {want}"
        );
    }
    let (got, step) = read_code(&coded.read(&done), case.format);
    let want = expected_code(curve, output, settings, enc, ui_cover);
    assert!(
        (got - want).abs() <= step * 1.01,
        "{output:?} grey {enc} (UI {ui_cover}, expanded {}, tone {:?}): GPU {got}, keinbonus {want}",
        settings.expansion.is_some(),
        settings.tone
    );
}

/// The first channel of the first texel of `bytes` in `format`, and the
/// step its code has there.
fn read_code(bytes: &[u8], format: Format) -> (f64, f64) {
    match format {
        Format::A2b10g10r10Unorm | Format::A2r10g10b10Unorm => {
            let word = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
            (f64::from(word & 0x3FF) / 1023.0, 1.0 / 1023.0)
        }
        Format::Rgba16Sfloat => {
            let half = u16::from_le_bytes([bytes[0], bytes[1]]);
            let value = keinbonus::half::to_f64(half);
            (value, (value.abs() * 2e-3).max(1e-4))
        }
        _ => (f64::from(bytes[0]) / 255.0, 1.0 / 255.0),
    }
}

/// Full HDR's frame statistics: a 16-bit float scene image of one light,
/// counted on the GPU, read back in the slot's next frame as the HDR10+
/// curve's scene peak. `frames` has one slot.
#[cfg(feature = "hdr")]
pub(crate) fn the_frame_statistics_count_the_scene_image<B: Backend>(
    device: &B::Device,
    frames: &mut B::Frames,
    code: Code<B>,
) {
    // Encoded 2: (2.055 / 1.055)^2.4 times a 203 cd/m² paper white.
    let paper_white = 203.0;
    let nits = ((2.0f64 + 0.055) / 1.055).powf(2.4) * paper_white;
    let mut stats =
        melon_render::hdr::stats::HdrStats::<B>::new(device, frames, code).expect("statistics");
    let usage = TextureUsage::SAMPLED | TextureUsage::COLOR_TARGET | TextureUsage::COPY_DST;
    let scene = device
        .create_texture(&TextureDesc::d2(Format::Rgba16Sfloat, 16, 16, usage))
        .expect("scene");
    stats.bind(scene).expect("set");
    let mut curve = None;
    for (n, counts) in [true, true, false].into_iter().enumerate() {
        let frame = frames.begin().expect("frame");
        let read = stats.read(&frame, 1000.0);
        assert_eq!(read.is_some(), n > 0, "the frame before counted");
        curve = read.or(curve);
        let mut rec = frame.record().expect("record");
        if counts {
            clear::<B>(&mut rec, scene, [2.0, 1.0, 0.5, 1.0]);
            let sampled = Access::SAMPLED_READ;
            rec.barrier(&[Barrier::texture(scene, Access::COLOR_WRITE, sampled)]);
            stats.record(&mut rec, &frame, scene, paper_white.nearest_as::<f32>());
        }
        let recorded = rec.finish().expect("finish");
        frame.submit(recorded).expect("submit");
    }
    stats.destroy();
    device.retire_texture(scene);
    device.wait_idle().expect("idle");
    let curve = curve.expect("counted");
    // Within the PQ step holding it (1/128 of PQ, under 8 % of the light there).
    let peak = curve.scene_peak();
    assert!(
        peak >= nits * 0.99 && peak <= nits * 1.1,
        "peak {peak}, light {nits}"
    );
    assert!(
        curve
            .tone_mapping
            .as_ref()
            .is_some_and(|b| !b.bezier_curve_anchors.is_empty()),
        "above 1000 cd/m²: rolled off"
    );
}
