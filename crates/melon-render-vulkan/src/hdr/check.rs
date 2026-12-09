//! The output pass and the frame statistics on a validated device, held
//! against keinbonus.

use ash::vk;
use melon_base::gfx::vulkan::check::{
    Gpu, assert_clean, clear_images, host_read, messages, serial,
};
use miraculix::cast::Cast;

#[test]
fn the_output_pass_codes_as_keinbonus_does() {
    // Half covered, as 8 bits store it.
    const HALF: f64 = 128.0 / 255.0;
    use super::pass::OutputPass;
    use melon_render::hdr::output::ToneCurve;
    use numerobis::vulkan::swapchain::{Encoding, Output, Precision};

    let _serial = serial();
    messages().clear();
    let [plain, expanded, rolled, clipped, dynamic, to_display] = output_settings();
    let mut curve = keinbonus::hdr::formats::Hdr10Plus::from_maxrgb(203.0 * 8.0, 300.0, &[]);
    curve.fit_basic_curve(1000.0, super::pass::ANCHORS);
    let gpu = Gpu::new().expect("Vulkan instance with validation");
    let (layer, queue) = gpu.device().expect("majestix-vk device");
    let mut frames = majestix_vk::Frames::new(&layer, &queue, 1).expect("frames");
    let mut pass = OutputPass::new(&layer).expect("output pass");
    let (ten, float) = (
        vk::Format::A2B10G10R10_UNORM_PACK32,
        vk::Format::R16G16B16A16_SFLOAT,
    );
    let (sdr, hdr) = (vk::Format::B8G8R8A8_UNORM, float);
    let hdr10 = Output::Hdr10(Precision::Bits10);
    let cases = [
        (hdr10, ten, &plain, 0.0, sdr),
        (hdr10, ten, &plain, HALF, sdr),
        (hdr10, ten, &expanded, 0.0, sdr),
        (Output::Hlg(Precision::Bits10), ten, &plain, 0.0, sdr),
        (Output::ScRgb, float, &plain, 0.0, sdr),
        (Output::ScRgb, float, &plain, HALF, sdr),
        (Output::ScRgb, float, &expanded, 0.0, sdr),
        (Output::Bt2020Linear, float, &plain, 0.0, sdr),
        (
            Output::DisplayNative,
            vk::Format::A2R10G10B10_UNORM_PACK32,
            &plain,
            0.0,
            sdr,
        ),
        (
            Output::DisplayP3(Encoding::Unorm),
            vk::Format::R8G8B8A8_UNORM,
            &plain,
            0.0,
            sdr,
        ),
        (hdr10, ten, &rolled, 0.0, hdr),
        (hdr10, ten, &rolled, HALF, hdr),
        (hdr10, ten, &clipped, 0.0, hdr),
        (Output::ScRgb, float, &rolled, 0.0, hdr),
        (hdr10, ten, &dynamic, 0.0, hdr),
        (hdr10, ten, &to_display, 0.0, hdr),
    ];
    for (output, format, settings, ui_cover, scene_format) in cases {
        pass.settings = settings.clone();
        pass.dynamic = (settings.tone == Some(ToneCurve::Hdr10Plus)).then(|| curve.clone());
        let case = OutputCase {
            output,
            format,
            settings,
            ui_cover,
            scene_format,
        };
        check_output_case(&layer, (&mut frames, &queue), &mut pass, &case, &curve);
    }
    pass.destroy();
    layer.wait_idle().expect("idle");
    drop(frames);
    drop(queue);
    drop(layer);
    assert_clean();
}

/// The output test's settings: plain, expanded, rolled off, clipped, HDR10+,
/// and HDR10+ to the display.
fn output_settings() -> [melon_render::hdr::output::OutputSettings; 6] {
    use keinbonus::hdr::itm::MethodC;
    use melon_render::hdr::output::{OutputSettings, SCENE_HEADROOM, ToneCurve};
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
    output: numerobis::vulkan::swapchain::Output,
    settings: &melon_render::hdr::output::OutputSettings,
    enc: f64,
    ui: f64,
) -> f64 {
    use keinbonus::transfer::Curve;
    use melon_render::hdr::output::ToneCurve;
    use numerobis::vulkan::swapchain::Output;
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
    output: numerobis::vulkan::swapchain::Output,
    format: vk::Format,
    settings: &'a melon_render::hdr::output::OutputSettings,
    ui_cover: f64,
    scene_format: vk::Format,
}

impl OutputCase<'_> {
    /// Full HDR: the scene in 16-bit float.
    fn full_hdr(&self) -> bool {
        self.scene_format == vk::Format::R16G16B16A16_SFLOAT
    }
}

/// The output test's images: the swapchain's, the scene's, the UI layer's
/// and full HDR's SDR one.
struct OutputImages {
    target: majestix_vk::Image,
    scene: majestix_vk::Image,
    ui: majestix_vk::Image,
    sdr: Option<majestix_vk::Image>,
}

/// The output test's images are 4 × 4.
const OUTPUT_EXTENT: vk::Extent2D = vk::Extent2D {
    width: 4,
    height: 4,
};

/// `case`'s target made, every grey level coded and checked, the target gone.
fn check_output_case(
    layer: &majestix_vk::Device,
    (frames, queue): (&mut majestix_vk::Frames, &majestix_vk::Queue),
    pass: &mut super::pass::OutputPass,
    case: &OutputCase<'_>,
    curve: &keinbonus::hdr::formats::Hdr10Plus,
) {
    let extent = OUTPUT_EXTENT;
    let target = layer
        .create_image(&majestix_vk::ImageDesc::d2(
            case.format,
            extent.width,
            extent.height,
            vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::TRANSFER_SRC,
        ))
        .expect("target");
    pass.ensure_pipeline(case.format, case.output, None)
        .expect("pipeline");
    pass.make_targets(case.scene_format, extent, &[target])
        .expect("targets");
    let images = {
        let t = pass.targets.as_ref().expect("made");
        OutputImages {
            target,
            scene: t.scene,
            ui: t.ui,
            sdr: t.sdr.as_ref().map(|s| s.0),
        }
    };
    assert_eq!(
        images.sdr.is_some(),
        case.full_hdr(),
        "an SDR image for full HDR"
    );
    for v in [0u8, 1, 10, 64, 128, 200, 255] {
        check_output_level(layer, (frames, queue), pass, (case, &images), (v, curve));
    }
    pass.release_targets();
    layer.retire(target);
}

/// Grey `v` through the output pass: the frame, the screenshots, all read
/// back and checked against keinbonus.
fn check_output_level(
    layer: &majestix_vk::Device,
    (frames, queue): (&mut majestix_vk::Frames, &majestix_vk::Queue),
    pass: &mut super::pass::OutputPass,
    (case, images): (&OutputCase<'_>, &OutputImages),
    (v, curve): (u8, &keinbonus::hdr::formats::Hdr10Plus),
) {
    use majestix_vk::Scope;
    let extent = OUTPUT_EXTENT;
    let slot = frames.slots().next().expect("a slot");
    let readback = |len: u32| {
        majestix_vk::Mapped::<u8>::for_slot(
            layer,
            slot,
            len as usize,
            vk::BufferUsageFlags::TRANSFER_DST,
            majestix_vk::MemoryUse::Readback,
        )
        .expect("readback")
    };
    let texel = if case.format == vk::Format::R16G16B16A16_SFLOAT {
        8
    } else {
        4
    };
    let pixels = extent.width * extent.height;
    let copied = readback(pixels * texel);
    let frame = frames.begin().expect("frame");
    let mut rec = frame.record().expect("record");
    let enc = record_coded(&mut rec, pass, (case, images), v, (&copied, slot));
    // A screenshot: the UI layer laid over the scene image.
    let merged = (case.ui_cover > 0.0 || images.sdr.is_some()).then(|| readback(pixels * 4));
    // An HDR screenshot: what the display gets, as scRGB.
    #[cfg(feature = "hdr")]
    let hdr_shot = pass.record_hdr_shot(&mut rec, extent).expect("HDR shot");
    #[cfg(feature = "hdr")]
    let hdr_copy = hdr_shot.as_ref().map(|taken| {
        let copy = readback(pixels * 8);
        copy_attachment(&mut rec, taken.image, (&copy, slot));
        copy
    });
    if let Some(merged) = &merged {
        let merged_image = if let Some(image) = images.sdr {
            assert!(pass.record_sdr(&mut rec, extent), "full HDR's SDR image");
            image
        } else {
            pass.record_merge(&mut rec, extent);
            images.scene
        };
        copy_attachment(&mut rec, merged_image, (merged, slot));
    }
    host_read(
        &mut rec,
        Scope::new(
            vk::PipelineStageFlags2::COPY,
            vk::AccessFlags2::TRANSFER_WRITE,
        ),
    );
    let recorded = rec.finish().expect("finish");
    frame.submit(queue, [recorded], &[], &[]).expect("submit");
    // The one slot's next frame: the copies are done.
    let done = frames.begin().expect("frame");
    let (output, settings, ui_cover) = (case.output, case.settings, case.ui_cover);
    #[cfg(feature = "hdr")]
    if let (Some(taken), Some(copy)) = (hdr_shot, hdr_copy) {
        let bytes = copy.get(&done);
        let got = keinbonus::half::to_f64(u16::from_le_bytes([bytes[0], bytes[1]]));
        drop(taken);
        let want = expected_code(
            curve,
            numerobis::vulkan::swapchain::Output::ScRgb,
            settings,
            enc,
            ui_cover,
        );
        assert!(
            (got - want).abs() <= (want.abs() * 2e-3).max(1e-4) * 1.01,
            "{output:?}'s HDR shot of grey {enc}: GPU {got}, keinbonus {want}"
        );
    }
    if let Some(merged) = &merged {
        let blue = merged.get(&done)[0];
        // The SDR image's blend: the scene, clipped at white,
        // under white at `ui_cover`.
        let want = (255.0 * (enc.min(1.0) * (1.0 - ui_cover) + ui_cover)).round();
        assert!(
            (f64::from(blue) - want).abs() <= 1.0,
            "screenshot of grey {enc}: GPU {blue}, SDR {want}"
        );
    }
    let (got, step) = read_code(copied.get(&done), case.format);
    drop(done);
    let want = expected_code(curve, output, settings, enc, ui_cover);
    assert!(
        (got - want).abs() <= step * 1.01,
        "{output:?} grey {enc} (UI {ui_cover}, expanded {}, tone {:?}): GPU {got}, keinbonus {want}",
        settings.expansion.is_some(),
        settings.tone
    );
}

/// Grey `v` on the scene image under the case's UI layer, through the output
/// pass into the target and copied into `copied`; the grey as the scene stores it.
fn record_coded(
    rec: &mut majestix_vk::Recording<'_>,
    pass: &super::pass::OutputPass,
    (case, images): (&OutputCase<'_>, &OutputImages),
    v: u8,
    (copied, slot): (&majestix_vk::Mapped<u8>, majestix_vk::Slot),
) -> f64 {
    use majestix_vk::Scope;
    // As the scene image stores it; full HDR's goes beyond 1, to three
    // times SDR white encoded.
    let enc = if case.full_hdr() {
        keinbonus::half::to_f64(keinbonus::half::from_f64(f64::from(v) / 255.0 * 3.0))
    } else {
        f64::from(v) / 255.0
    };
    let grey = enc.nearest_as::<f32>();
    // White, premultiplied.
    let cover = case.ui_cover.nearest_as::<f32>();
    let sampled = Scope::new(
        vk::PipelineStageFlags2::FRAGMENT_SHADER,
        vk::AccessFlags2::SHADER_SAMPLED_READ,
    );
    clear_images(
        rec,
        &[
            (images.scene, [grey, grey, grey, 1.0]),
            (images.ui, [cover; 4]),
        ],
        (sampled, vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL),
    );
    pass.record(
        rec,
        (0, images.target),
        OUTPUT_EXTENT,
        vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
    );
    rec.barrier(&majestix_vk::Barriers {
        memory: &[majestix_vk::MemoryBarrier {
            src: Scope::new(
                vk::PipelineStageFlags2::ALL_COMMANDS,
                vk::AccessFlags2::MEMORY_WRITE,
            ),
            dst: Scope::new(
                vk::PipelineStageFlags2::COPY,
                vk::AccessFlags2::TRANSFER_READ,
            ),
        }],
        ..majestix_vk::Barriers::default()
    });
    rec.copy_image_to_buffer(
        images.target,
        vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
        copied.buffer(),
        &[output_region(copied, slot)],
    );
    enc
}

/// The whole of an output test image into `into`'s part of `slot`.
fn output_region(into: &majestix_vk::Mapped<u8>, slot: majestix_vk::Slot) -> vk::BufferImageCopy {
    vk::BufferImageCopy {
        buffer_offset: into.offset(slot),
        image_subresource: vk::ImageSubresourceLayers {
            aspect_mask: vk::ImageAspectFlags::COLOR,
            mip_level: 0,
            base_array_layer: 0,
            layer_count: 1,
        },
        image_extent: vk::Extent3D {
            width: OUTPUT_EXTENT.width,
            height: OUTPUT_EXTENT.height,
            depth: 1,
        },
        ..Default::default()
    }
}

/// An output test attachment, just drawn, copied into `into`'s part of `slot`.
fn copy_attachment(
    rec: &mut majestix_vk::Recording<'_>,
    image: majestix_vk::Image,
    (into, slot): (&majestix_vk::Mapped<u8>, majestix_vk::Slot),
) {
    use majestix_vk::{Barriers, ImageBarrier, Scope};
    rec.barrier(&Barriers {
        images: &[ImageBarrier::whole(
            image,
            Scope::new(
                vk::PipelineStageFlags2::ALL_COMMANDS,
                vk::AccessFlags2::MEMORY_WRITE,
            ),
            Scope::new(
                vk::PipelineStageFlags2::COPY,
                vk::AccessFlags2::TRANSFER_READ,
            ),
            vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
            vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
        )],
        ..Barriers::default()
    });
    rec.copy_image_to_buffer(
        image,
        vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
        into.buffer(),
        &[output_region(into, slot)],
    );
}

/// The first channel of the first texel of `bytes` in `format`, and the
/// step its code has there.
fn read_code(bytes: &[u8], format: vk::Format) -> (f64, f64) {
    match format {
        vk::Format::A2B10G10R10_UNORM_PACK32 | vk::Format::A2R10G10B10_UNORM_PACK32 => {
            let word = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
            (f64::from(word & 0x3FF) / 1023.0, 1.0 / 1023.0)
        }
        vk::Format::R16G16B16A16_SFLOAT => {
            let half = u16::from_le_bytes([bytes[0], bytes[1]]);
            let value = keinbonus::half::to_f64(half);
            (value, (value.abs() * 2e-3).max(1e-4))
        }
        _ => (f64::from(bytes[0]) / 255.0, 1.0 / 255.0),
    }
}

/// Full HDR's frame statistics: a 16-bit float scene image of one light,
/// counted on the GPU, read back in the slot's next frame as the HDR10+
/// curve's scene peak.
#[cfg(feature = "hdr")]
#[test]
fn the_frame_statistics_count_the_scene_image() {
    use super::stats::HdrStats;
    use majestix_vk::{ImageDesc, Scope, ViewDesc};

    let _serial = serial();
    messages().clear();
    // Encoded 2: (2.055 / 1.055)^2.4 times a 203 cd/m² paper white.
    let paper_white = 203.0;
    let nits = ((2.0f64 + 0.055) / 1.055).powf(2.4) * paper_white;
    let gpu = Gpu::new().expect("Vulkan instance with validation");
    let (layer, queue) = gpu.device().expect("majestix-vk device");
    let mut frames = majestix_vk::Frames::new(&layer, &queue, 1).expect("frames");
    let mut stats = HdrStats::new(&layer, &frames).expect("statistics");
    let extent = vk::Extent2D {
        width: 16,
        height: 16,
    };
    let scene = layer
        .create_image(&ImageDesc::d2(
            vk::Format::R16G16B16A16_SFLOAT,
            extent.width,
            extent.height,
            vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_DST,
        ))
        .expect("scene");
    let view = layer.create_image_view(&ViewDesc::d2(scene)).expect("view");
    stats.bind(view).expect("sets");
    let mut curve = None;
    for _ in 0..2 {
        let frame = frames.begin().expect("frame");
        curve = stats.read(&frame, 1000.0);
        let mut rec = frame.record().expect("record");
        clear_images(
            &mut rec,
            &[(scene, [2.0, 1.0, 0.5, 1.0])],
            (
                Scope::new(
                    vk::PipelineStageFlags2::COMPUTE_SHADER,
                    vk::AccessFlags2::SHADER_SAMPLED_READ,
                ),
                vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
            ),
        );
        stats.record(
            &mut rec,
            &frame,
            scene,
            extent,
            paper_white.nearest_as::<f32>(),
        );
        let recorded = rec.finish().expect("finish");
        frame.submit(&queue, [recorded], &[], &[]).expect("submit");
    }
    layer.wait_idle().expect("idle");
    let frame = frames.begin().expect("frame");
    let last = stats.read(&frame, 1000.0);
    drop(frame);
    layer.wait_idle().expect("idle");
    stats.destroy();
    layer.retire(view);
    layer.retire(scene);
    layer.wait_idle().expect("idle");
    drop(frames);
    drop(queue);
    drop(layer);
    let curve = last.or(curve).expect("counted");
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
    assert_clean();
}
