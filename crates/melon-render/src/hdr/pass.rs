//! The HDR output pass: the frame drawn into a scene image of the
//! renderer's own and the UI into a layer of its own, then both coded into
//! the swapchain's colour space.

use super::output::{HdrPattern, Output, OutputSettings, SCENE_HEADROOM, ToneCurve};
use crate::shaders::{Code, Shader};
use majestix_core::backend::{
    self, Backend, Barrier, Commands as _, Device as _, Graphics, InPass as _, Recording as _,
    Resource, View,
};
use majestix_core::desc::{
    Access, BindingKind, Blend, BlendComponent, BlendOp, ColorTarget, Extent, Factor, Format,
    LayoutEntry, Load, PassDesc, Rect, SamplerDesc, Store, TextureDesc, TextureUsage, Viewport,
};
use miraculix::cast::Cast;

/// The scene image and the UI layer, each with its sampler.
const LAYOUT: [LayoutEntry; 2] = [
    LayoutEntry {
        binding: 0,
        kind: BindingKind::SampledTexture,
    },
    LayoutEntry {
        binding: 1,
        kind: BindingKind::SampledTexture,
    },
];

/// The shader that codes for `output`.
fn encoder(output: Output) -> Shader {
    match output {
        Output::Hdr10(_) => Shader::OutputPqFrag,
        Output::Hlg(_) => Shader::OutputHlgFrag,
        Output::ScRgb => Shader::OutputScrgbFrag,
        Output::Bt2020Linear => Shader::OutputLinearFrag,
        Output::DisplayNative => Shader::OutputGamma22Frag,
        // The sRGB curve: Display P3, or an SDR format other than the scene's.
        _ => Shader::OutputSrgbFrag,
    }
}

/// `hdr/params.glsl`'s push constants: the gamut rows, the PQ and HLG
/// constants, paper white, peak, HLG's system gamma, the UI's brightness and
/// the expansion's curve.
fn params(
    output: Output,
    settings: &OutputSettings,
    dynamic: Option<&keinbonus::hdr::formats::Hdr10Plus>,
    pattern: Option<HdrPattern>,
) -> [f32; 32] {
    let rows = gamut_rows(output, settings);
    let [m1, m2, c1, c2, c3] = keinbonus::hdr::shader::PQ;
    let [a, b, c] = keinbonus::hdr::shader::HLG;
    let gamma = keinbonus::hdr::hlg_system_gamma(settings.peak).nearest_as::<f32>();
    // On the encoded values the UI blends in.
    let ui = settings
        .ui_brightness
        .max(0.0)
        .powf(1.0 / 2.2)
        .nearest_as::<f32>();
    let itm = tone_curve(settings, dynamic, pattern);
    let mut out = [0.0f32; 32];
    for (i, row) in rows.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(row);
    }
    out[24..32].copy_from_slice(&itm);
    out[12..24].copy_from_slice(&[
        m1,
        m2,
        c1,
        c2,
        c3,
        a,
        b,
        c,
        settings.paper_white.nearest_as::<f32>(),
        settings.peak.nearest_as::<f32>(),
        gamma,
        ui,
    ]);
    out
}

/// The rows taking BT.709 to `output`'s primaries, through the display's.
fn gamut_rows(output: Output, settings: &OutputSettings) -> [[f32; 4]; 3] {
    use keinbonus::cicp::ColourPrimaries as P;
    use keinbonus::primaries::gamut::{self, GamutMode};
    let primaries = |p: P| p.primaries().ok();
    let display = settings
        .display_primaries
        .and_then(|c| keinbonus::primaries::Primaries::new(c).ok());
    let signal = match output {
        Output::Hdr10(_) | Output::Hlg(_) | Output::Bt2020Linear => primaries(P::Bt2020),
        Output::DisplayP3(_) => primaries(P::Smpte432),
        // FreeSync 2 is the display's own primaries.
        Output::DisplayNative => display.or_else(|| primaries(P::Bt709)),
        _ => primaries(P::Bt709),
    };
    match (primaries(P::Bt709), signal) {
        (Some(source), Some(signal)) => {
            let display = display.unwrap_or(source);
            let mode = if settings.expanded {
                GamutMode::Expanded
            } else {
                GamutMode::Exact
            };
            keinbonus::hdr::shader::rows(&gamut::source_to_signal(&source, &display, &signal, mode))
        }
        _ => keinbonus::hdr::shader::rows(&keinbonus::math::IDENTITY),
    }
}

/// The tone curve's or the expansion's eight parameters, its kind last.
fn tone_curve(
    settings: &OutputSettings,
    dynamic: Option<&keinbonus::hdr::formats::Hdr10Plus>,
    pattern: Option<HdrPattern>,
) -> [f32; 8] {
    let eetf = |source_peak: f64| {
        let eetf = keinbonus::hdr::Eetf::new(0.0, source_peak, 0.0, settings.peak);
        let [black, range, ks, max, min] = keinbonus::hdr::shader::eetf(&eetf);
        [black, range, ks, max, min, 0.0, 0.0, 1.0]
    };
    match (settings.tone, &settings.expansion) {
        _ if pattern.is_some() => {
            let mode = if pattern == Some(HdrPattern::Peak) {
                1.0
            } else {
                2.0
            };
            [mode, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 4.0]
        }
        // The display maps: the whole scene goes, up to the metadata's peak.
        (Some(ToneCurve::Hdr10PlusDisplay { source_peak }), _) if dynamic.is_none() => [
            0.0,
            0.0,
            0.0,
            0.0,
            0.0,
            source_peak.nearest_as::<f32>(),
            0.0,
            2.0,
        ],
        (Some(ToneCurve::Hdr10Plus | ToneCurve::Hdr10PlusDisplay { .. }), _) => match dynamic {
            Some(curve) => {
                // Without a tone curve the metadata maps linearly: no
                // anchors, the knee at the origin.
                let bezier = curve.tone_mapping.as_ref();
                let anchor = |k: usize| {
                    bezier
                        .and_then(|b| b.bezier_curve_anchors.get(k))
                        .map_or(1.0, |&a| f32::from(a) / 1023.0)
                };
                let (knee_x, knee_y) = bezier.map_or((0, 0), |b| b.knee_point);
                [
                    anchor(0),
                    anchor(1),
                    anchor(2),
                    anchor(3),
                    f32::from(knee_x) / 4095.0,
                    f32::from(knee_y) / 4095.0,
                    curve.scene_peak().max(1.0).nearest_as::<f32>(),
                    3.0,
                ]
            }
            None => eetf(settings.paper_white * SCENE_HEADROOM),
        },
        (Some(ToneCurve::Bt2390 { source_peak }), _) => eetf(source_peak),
        (Some(ToneCurve::Clip(nits)), _) => {
            [0.0, 0.0, 0.0, 0.0, 0.0, nits.nearest_as::<f32>(), 0.0, 2.0]
        }
        (None, Some(c)) => {
            let [k1, k2, k3, k4, sdr, hdr] = keinbonus::hdr::shader::method_c(c);
            [k1, k2, k3, k4, sdr, hdr, k1 / 100.0, 0.0]
        }
        // Without expansion every light is below the inflection.
        (None, None) => [1.0, 1.0, 0.0, 0.0, f32::MAX, f32::MAX, 0.01, 0.0],
    }
}

/// Bytes of [`params`].
const PARAMS_SIZE: u32 = 128;

/// The Bezier anchors of the HDR10+ curve the pass evaluates (`hdr/tone.glsl`).
pub const ANCHORS: usize = 4;

/// The format of a full HDR frame's screenshot.
pub const SDR_FORMAT: Format = Format::Bgra8Unorm;

/// An HDR screenshot's format: scRGB.
#[cfg(feature = "hdr")]
const SHOT_FORMAT: Format = Format::Rgba16Sfloat;

/// An HDR screenshot's image while its frame runs; retired as it drops.
#[cfg(feature = "hdr")]
pub struct HdrShot<B: Backend> {
    device: B::Device,
    image: B::Texture,
    /// Taken as it drops.
    target: Option<B::Target>,
    /// cd/m², for 1.0 in the file.
    paper_white: f64,
    /// The display the frame was made for.
    mastering: keinbonus::hdr::formats::MasteringDisplay,
}

#[cfg(feature = "hdr")]
impl<B: Backend> Drop for HdrShot<B> {
    fn drop(&mut self) {
        if let Some(target) = self.target.take() {
            self.device.retire_target(target);
        }
        self.device.retire_texture(self.image);
    }
}

#[cfg(feature = "hdr")]
impl<B: Backend> crate::output::Shot<B> for HdrShot<B> {
    fn texture(&self) -> Option<B::Texture> {
        Some(self.image)
    }

    fn capture(self, scrgb: Vec<u8>, extent: Extent) -> crate::HdrCapture {
        crate::HdrCapture {
            width: extent.width,
            height: extent.height,
            scrgb,
            paper_white: self.paper_white,
            mastering: self.mastering,
        }
    }
}

/// The UI layer over the scene image, premultiplied.
const PREMULTIPLIED: Blend = {
    let over = BlendComponent {
        src: Factor::One,
        dst: Factor::OneMinusSrcAlpha,
        op: BlendOp::Add,
    };
    Blend {
        color: over,
        alpha: over,
    }
};

/// Every pixel is coded.
const CODED: PassDesc<'static> = PassDesc {
    colors: &[(Load::DontCare, Store::Keep)],
    depth: None,
};

/// The UI goes over what is there.
const MERGED: PassDesc<'static> = PassDesc {
    colors: &[(Load::Keep, Store::Keep)],
    depth: None,
};

/// The HDR output pass: the frame drawn into a scene image of the renderer's
/// own (in the format the pipelines were built for) and the UI into a layer
/// of its own, then both coded into the swapchain's colour space. Only while
/// the swapchain isn't that format's SDR.
pub struct OutputPass<B: Backend> {
    /// Given up in [`destroy`](Self::destroy), before the device goes.
    device: Option<B::Device>,
    code: Code<B>,
    sampler: B::Sampler,
    built: Option<Built<B>>,
    /// The UI layer laid over the scene image for a screenshot, by the
    /// scene image's format.
    merge: Option<(Format, B::Pipeline)>,
    /// A full HDR frame's SDR image for a screenshot.
    sdr: Option<Built<B>>,
    /// The HDR10+ curve of the frames counted last, for the pass to apply
    /// (`None` while the display gets it as metadata).
    pub dynamic: Option<keinbonus::hdr::formats::Hdr10Plus>,
    /// The calibration screen's test pattern.
    pub pattern: Option<HdrPattern>,
    /// An HDR screenshot's coding into scRGB.
    #[cfg(feature = "hdr")]
    shot: Option<Built<B>>,
    targets: Option<Targets<B>>,
    pub settings: OutputSettings,
}

/// The pipeline for one swapchain format and output.
struct Built<B: Backend> {
    format: Format,
    output: Output,
    pipeline: B::Pipeline,
}

/// What is sized with the swapchain.
struct Targets<B: Backend> {
    /// What the frame draws into.
    scene: B::Texture,
    /// What the UI draws into, premultiplied, in the scene image's format.
    ui: B::Texture,
    set: B::BindSet,
    /// The scene image as the merge's target.
    merge: B::Target,
    /// A full HDR frame's SDR image (8-bit), for a screenshot.
    sdr: Option<(B::Texture, B::Target)>,
    /// The swapchain's images in its own format, one target each.
    present: Vec<(B::Texture, B::Target)>,
}

impl<B: Backend> OutputPass<B> {
    /// The pass on `device`, its shaders from `code`.
    ///
    /// # Errors
    ///
    /// Out of memory.
    pub fn new(device: &B::Device, code: Code<B>) -> anyhow::Result<Self> {
        Ok(Self {
            sampler: device.create_sampler(&SamplerDesc::default())?,
            device: Some(device.clone()),
            code,
            built: None,
            merge: None,
            sdr: None,
            dynamic: None,
            pattern: None,
            #[cfg(feature = "hdr")]
            shot: None,
            targets: None,
            settings: OutputSettings::default(),
        })
    }

    fn device(&self) -> &B::Device {
        self.device
            .as_ref()
            .expect("output pass used after destroy")
    }

    /// The scene image and the UI layer.
    pub fn layers(&self) -> Option<(B::Texture, B::Texture)> {
        self.targets.as_ref().map(|t| (t.scene, t.ui))
    }

    /// Full HDR's SDR image.
    pub fn sdr_image(&self) -> Option<B::Texture> {
        Some(self.targets.as_ref()?.sdr.as_ref()?.0)
    }

    /// The pipeline for output `output` in `format`, kept while they stay.
    ///
    /// # Errors
    ///
    /// Out of memory, or a shader the driver refuses.
    pub fn ensure_pipeline(&mut self, format: Format, output: Output) -> anyhow::Result<()> {
        if self
            .built
            .as_ref()
            .is_none_or(|b| (b.format, b.output) != (format, output))
        {
            if let Some(old) = self.built.take() {
                self.device().retire_pipeline(old.pipeline);
            }
            self.built = Some(self.make_built(format, output)?);
        }
        Ok(())
    }

    /// The pipeline coding into `format` as `output`.
    fn make_built(&self, format: Format, output: Output) -> anyhow::Result<Built<B>> {
        Ok(Built {
            format,
            output,
            pipeline: self.pipeline(encoder(output), ColorTarget::new(format), PARAMS_SIZE)?,
        })
    }

    /// A full-screen draw with `fragment` into `color`.
    fn pipeline(
        &self,
        fragment: Shader,
        color: ColorTarget,
        push: u32,
    ) -> anyhow::Result<B::Pipeline> {
        let device = self.device();
        let shader = |s| backend::Shader::new((self.code)(device, s));
        Ok(device.create_graphics_pipeline(&Graphics {
            sets: &[&LAYOUT],
            push,
            colors: &[color],
            ..Graphics::new(shader(Shader::BlurVert), Some(shader(fragment)))
        })?)
    }

    /// The merge's pipeline for a scene image of `format`.
    fn ensure_merge(&mut self, format: Format) -> anyhow::Result<()> {
        if self.merge.as_ref().is_some_and(|m| m.0 == format) {
            return Ok(());
        }
        if let Some((_, old)) = self.merge.take() {
            self.device().retire_pipeline(old);
        }
        let color = ColorTarget {
            blend: Some(PREMULTIPLIED),
            ..ColorTarget::new(format)
        };
        self.merge = Some((format, self.pipeline(Shader::OutputMergeFrag, color, 0)?));
        Ok(())
    }

    /// A scene image and a UI layer of `scene_format` and `extent`, and a
    /// target on each of `images`; nothing before
    /// [`ensure_pipeline`](Self::ensure_pipeline).
    ///
    /// # Errors
    ///
    /// Out of memory, or a shader the driver refuses.
    pub fn make_targets(
        &mut self,
        scene_format: Format,
        extent: Extent,
        images: &[B::Texture],
    ) -> anyhow::Result<()> {
        self.release_targets();
        if self.built.is_none() {
            return Ok(());
        }
        self.ensure_merge(scene_format)?;
        // A scene beyond 8 bits has its screenshots coded into SDR.
        let eight_bit = matches!(scene_format, Format::Bgra8Unorm | Format::Rgba8Unorm);
        if !eight_bit && self.sdr.is_none() {
            let sdr = Output::Sdr(numerobis::present::Encoding::Unorm);
            self.sdr = Some(self.make_built(SDR_FORMAT, sdr)?);
        }
        let device = self.device();
        let image = |format, usage| {
            device.create_texture(&TextureDesc::d2(
                format,
                extent.width,
                extent.height,
                TextureUsage::COLOR_TARGET | TextureUsage::COPY_SRC | usage,
            ))
        };
        let layer = TextureUsage::SAMPLED | TextureUsage::COPY_DST;
        let (scene, ui) = (image(scene_format, layer)?, image(scene_format, layer)?);
        let target = |image, desc: &PassDesc<'_>| -> anyhow::Result<B::Target> {
            let target = device.create_target(&[View::whole(image)], None)?;
            device.prepare_pass(&target, desc)?;
            Ok(target)
        };
        let sampled = |binding, texture| {
            (
                binding,
                Resource::Sampled {
                    texture,
                    sampler: self.sampler,
                },
            )
        };
        let set = device.create_bind_set(&LAYOUT, &[sampled(0, scene), sampled(1, ui)])?;
        let sdr = if eight_bit {
            None
        } else {
            let image = image(SDR_FORMAT, TextureUsage::NONE)?;
            Some((image, target(image, &CODED)?))
        };
        let present = images
            .iter()
            .map(|&image| Ok((image, target(image, &CODED)?)))
            .collect::<anyhow::Result<Vec<_>>>()?;
        self.targets = Some(Targets {
            scene,
            ui,
            set,
            merge: target(scene, &MERGED)?,
            sdr,
            present,
        });
        Ok(())
    }

    /// Retires the sized resources.
    pub fn release_targets(&mut self) {
        let Some(t) = self.targets.take() else {
            return;
        };
        let device = self.device();
        for (_, target) in t.present {
            device.retire_target(target);
        }
        device.retire_target(t.merge);
        if let Some((image, target)) = t.sdr {
            device.retire_target(target);
            device.retire_texture(image);
        }
        device.retire_bind_set(t.set);
        device.retire_texture(t.ui);
        device.retire_texture(t.scene);
    }

    /// Gives up everything; nothing is recorded with it any more.
    pub fn destroy(&mut self) {
        if self.device.is_none() {
            return;
        }
        self.release_targets();
        #[cfg(feature = "hdr")]
        let shot = self.shot.take();
        #[cfg(not(feature = "hdr"))]
        let shot: Option<Built<B>> = None;
        let built = [self.built.take(), self.sdr.take(), shot];
        let merge = self.merge.take().map(|(_, pipeline)| pipeline);
        let device = self.device();
        for pipeline in built.into_iter().flatten().map(|b| b.pipeline).chain(merge) {
            device.retire_pipeline(pipeline);
        }
        device.retire_sampler(self.sampler);
        self.device = None;
    }

    /// Codes the scene image and the UI layer (both colour targets) into
    /// target image `index`, which is left for `last`. Both are left
    /// sampled.
    pub fn record(&self, rec: &mut B::Recording<'_>, index: usize, last: Access) {
        let (Some(built), Some(targets)) = (&self.built, &self.targets) else {
            return;
        };
        let Some((image, target)) = targets.present.get(index) else {
            return;
        };
        let read = |image| Barrier::texture(image, Access::COLOR_WRITE, Access::SAMPLED_READ);
        rec.barrier(&[read(targets.scene), read(targets.ui)]);
        let params = params(
            built.output,
            &self.settings,
            self.dynamic.as_ref(),
            self.pattern,
        );
        code::<B>(rec, built, (*image, target), &targets.set, (&params, last));
    }

    /// Codes the sampled scene image and UI layer into SDR for a
    /// screenshot, left a colour target; `false` without one.
    pub fn record_sdr(&self, rec: &mut B::Recording<'_>) -> bool {
        let (Some(built), Some(targets)) = (&self.sdr, &self.targets) else {
            return false;
        };
        let Some((image, target)) = &targets.sdr else {
            return false;
        };
        let params = params(built.output, &self.settings.sdr(), None, None);
        let last = Access::COLOR_WRITE;
        code::<B>(rec, built, (*image, target), &targets.set, (&params, last));
        true
    }

    /// The frame as the display gets it (tone mapping, UI and its
    /// brightness), coded as scRGB (linear BT.709, 1.0 at 80 cd/m²) into a
    /// 16-bit float image of its own for an HDR screenshot, left a colour
    /// target; `None` for an SDR output. The scene image and UI
    /// layer are sampled (after [`record`](Self::record)).
    ///
    /// # Errors
    ///
    /// Out of memory, or a shader the driver refuses.
    #[cfg(feature = "hdr")]
    pub fn record_hdr_shot(
        &mut self,
        rec: &mut B::Recording<'_>,
    ) -> anyhow::Result<Option<HdrShot<B>>> {
        use majestix_core::backend::Texture as _;
        let Some(built) = &self.built else {
            return Ok(None);
        };
        if matches!(built.output, Output::Sdr(_)) || self.targets.is_none() {
            return Ok(None);
        }
        if self.shot.is_none() {
            self.shot = Some(self.make_built(SHOT_FORMAT, Output::ScRgb)?);
        }
        let (Some(shot), Some(targets)) = (&self.shot, &self.targets) else {
            return Ok(None);
        };
        let device = self.device();
        let extent = targets.scene.extent();
        let image = device.create_texture(&TextureDesc::d2(
            SHOT_FORMAT,
            extent.width,
            extent.height,
            TextureUsage::COLOR_TARGET | TextureUsage::COPY_SRC,
        ))?;
        let settings = &self.settings;
        let mastering = settings.metadata.map_or_else(
            || keinbonus::hdr::formats::MasteringDisplay {
                primaries: settings
                    .display_primaries
                    .or_else(|| {
                        keinbonus::cicp::ColourPrimaries::Bt2020
                            .chromaticities()
                            .ok()
                    })
                    .unwrap_or_default(),
                max_luminance: settings.peak,
                min_luminance: 0.0,
            },
            |m| m.mastering,
        );
        // Retires the image should the rest fail.
        let mut taken = HdrShot {
            device: device.clone(),
            image,
            target: None,
            paper_white: settings.paper_white,
            mastering,
        };
        let target = taken
            .target
            .insert(device.create_target(&[View::whole(image)], None)?);
        device.prepare_pass(target, &CODED)?;
        let params = params(Output::ScRgb, settings, self.dynamic.as_ref(), None);
        let last = Access::COLOR_WRITE;
        code::<B>(rec, shot, (image, target), &targets.set, (&params, last));
        Ok(Some(taken))
    }

    /// Lays the UI layer over the scene image (both sampled, after
    /// [`record`](Self::record)), which is left a colour target:
    /// the SDR image a screenshot takes.
    pub fn record_merge(&self, rec: &mut B::Recording<'_>) {
        use majestix_core::backend::Texture as _;
        let (Some((_, pipeline)), Some(targets)) = (self.merge, &self.targets) else {
            return;
        };
        rec.barrier(&[Barrier::texture(
            targets.scene,
            Access::SAMPLED_READ,
            Access::COLOR_WRITE,
        )]);
        let mut pass = rec.begin_pass(&targets.merge, &MERGED);
        cover::<B>(&mut pass, targets.scene.extent());
        pass.bind_pipeline(pipeline);
        pass.bind_set(0, &targets.set, &[]);
        pass.draw(3, 1, 0, 0);
        let _ = pass.end();
    }
}

/// The whole of `extent` drawn into.
fn cover<B: Backend>(pass: &mut B::InPass<'_, '_>, extent: Extent) {
    pass.set_viewport(&Viewport::whole(extent.width, extent.height));
    pass.set_scissor(&Rect {
        x: 0,
        y: 0,
        width: extent.width,
        height: extent.height,
    });
}

/// One full-screen draw of `built` into `image` through `target`, left for
/// `last`.
fn code<B: Backend>(
    rec: &mut B::Recording<'_>,
    built: &Built<B>,
    (image, target): (B::Texture, &B::Target),
    set: &B::BindSet,
    (params, last): (&[f32; 32], Access),
) {
    use majestix_core::backend::Texture as _;
    let drawn = Access::COLOR_WRITE;
    rec.barrier(&[Barrier::discard(image, drawn, drawn)]);
    let mut pass = rec.begin_pass(target, &CODED);
    cover::<B>(&mut pass, image.extent());
    pass.bind_pipeline(built.pipeline);
    pass.bind_set(0, set, &[]);
    pass.push(0, params);
    pass.draw(3, 1, 0, 0);
    let _ = pass.end();
    if last != drawn {
        rec.barrier(&[Barrier::texture(image, drawn, last)]);
    }
}
