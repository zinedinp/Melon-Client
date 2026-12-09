//! The HDR output pass: the frame drawn into a scene image of the
//! renderer's own and the UI into a layer of its own, then both coded into
//! the swapchain's colour space.

use ash::vk;
use melon_render::hdr::output::{HdrPattern, Output, OutputSettings, SCENE_HEADROOM, ToneCurve};
use miraculix::cast::Cast;

/// The full-screen triangle every pass of the output draws.
const VERT_SPV: majestix_vk::Spirv = melon_base::built_shader!("blur.vert");

/// How the output pass codes the swapchain's pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Encoding {
    Pq,
    Hlg,
    ScRgb,
    /// The sRGB curve: Display P3, or an SDR format other than the scene's.
    Srgb,
    /// Linear BT.2020, 1.0 at 80 cd/m².
    Linear,
    /// `FreeSync` 2: gamma 2.2, 1.0 the display's peak.
    Gamma22,
}

impl Encoding {
    pub(crate) fn of(output: Output) -> Self {
        match output {
            Output::Hdr10(_) => Self::Pq,
            Output::Hlg(_) => Self::Hlg,
            Output::ScRgb => Self::ScRgb,
            Output::Bt2020Linear => Self::Linear,
            Output::DisplayNative => Self::Gamma22,
            _ => Self::Srgb,
        }
    }

    fn spirv(self) -> majestix_vk::Spirv<'static> {
        match self {
            Self::Pq => melon_base::built_shader!("output_pq.frag"),
            Self::Hlg => melon_base::built_shader!("output_hlg.frag"),
            Self::ScRgb => melon_base::built_shader!("output_scrgb.frag"),
            Self::Srgb => melon_base::built_shader!("output_srgb.frag"),
            Self::Linear => melon_base::built_shader!("output_linear.frag"),
            Self::Gamma22 => melon_base::built_shader!("output_gamma22.frag"),
        }
    }
}

/// `hdr/params.glsl`'s push constants: the gamut rows, the PQ and HLG
/// constants, paper white, peak, HLG's system gamma, the UI's brightness and
/// the expansion's curve.
pub(crate) fn params(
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
#[cfg(any(feature = "hdr", test))]
pub(crate) const ANCHORS: usize = 4;

/// The format of a full HDR frame's screenshot.
pub(crate) const SDR_FORMAT: vk::Format = vk::Format::B8G8R8A8_UNORM;

/// An HDR screenshot's format: scRGB.
#[cfg(feature = "hdr")]
const SHOT_FORMAT: vk::Format = vk::Format::R16G16B16A16_SFLOAT;

/// An HDR screenshot's image while its frame runs; retired as it drops.
#[cfg(feature = "hdr")]
pub struct HdrShot {
    device: majestix_vk::Device,
    pub(crate) image: majestix_vk::Image,
    pub(crate) view: majestix_vk::ImageView,
    /// Taken first as it drops: it uses the view.
    target: Option<majestix_vk::Target>,
    /// cd/m², for 1.0 in the file.
    pub(crate) paper_white: f64,
    /// The display the frame was made for.
    pub(crate) mastering: keinbonus::hdr::formats::MasteringDisplay,
}

#[cfg(feature = "hdr")]
impl Drop for HdrShot {
    fn drop(&mut self) {
        drop(self.target.take());
        self.device.retire(self.view);
        self.device.retire(self.image);
    }
}

/// The UI layer over the scene image, premultiplied.
const PREMULTIPLIED: vk::PipelineColorBlendAttachmentState =
    vk::PipelineColorBlendAttachmentState {
        blend_enable: vk::TRUE,
        src_color_blend_factor: vk::BlendFactor::ONE,
        dst_color_blend_factor: vk::BlendFactor::ONE_MINUS_SRC_ALPHA,
        color_blend_op: vk::BlendOp::ADD,
        src_alpha_blend_factor: vk::BlendFactor::ONE,
        dst_alpha_blend_factor: vk::BlendFactor::ONE_MINUS_SRC_ALPHA,
        alpha_blend_op: vk::BlendOp::ADD,
        color_write_mask: vk::ColorComponentFlags::RGBA,
    };

/// The HDR output pass: the frame drawn into a scene image of the renderer's
/// own (in the format the pipelines were built for) and the UI into a layer
/// of its own, then both coded into the swapchain's colour space. Only while
/// the swapchain isn't that format's SDR.
pub(crate) struct OutputPass {
    /// Given up in [`destroy`](Self::destroy), before the device goes.
    device: Option<majestix_vk::Device>,
    set_layout: majestix_vk::DescriptorSetLayout,
    layout: majestix_vk::PipelineLayout,
    sampler: majestix_vk::Sampler,
    vertex: majestix_vk::ShaderModule,
    built: Option<Built>,
    /// The UI layer laid over the scene image for a screenshot.
    merge: Option<Merge>,
    /// A full HDR frame's SDR image for a screenshot.
    sdr: Option<Built>,
    /// The HDR10+ curve of the frames counted last, for the pass to apply
    /// (`None` while the display gets it as metadata).
    pub(crate) dynamic: Option<keinbonus::hdr::formats::Hdr10Plus>,
    /// The calibration screen's test pattern.
    pub(crate) pattern: Option<HdrPattern>,
    /// An HDR screenshot's coding into scRGB.
    #[cfg(feature = "hdr")]
    shot: Option<Built>,
    pub(crate) targets: Option<Targets>,
    pub(crate) settings: OutputSettings,
}

/// [`OutputPass::merge`]'s pass and pipeline, for the scene image's format.
struct Merge {
    format: vk::Format,
    pass: majestix_vk::Pass,
    pipeline: majestix_vk::Pipeline,
}

/// The pass and pipeline for one swapchain format and output.
struct Built {
    format: vk::Format,
    output: Output,
    pass: majestix_vk::Pass,
    pipeline: majestix_vk::Pipeline,
}

/// What is sized with the swapchain.
pub(crate) struct Targets {
    /// What the frame draws into.
    pub(crate) scene: majestix_vk::Image,
    pub(crate) scene_view: majestix_vk::ImageView,
    /// What the UI draws into, premultiplied, in the scene image's format.
    pub(crate) ui: majestix_vk::Image,
    pub(crate) ui_view: majestix_vk::ImageView,
    set: majestix_vk::DescriptorSet,
    /// The scene image as the merge's target.
    merge: majestix_vk::Target,
    /// A full HDR frame's SDR image (8-bit), for a screenshot.
    pub(crate) sdr: Option<(
        majestix_vk::Image,
        majestix_vk::ImageView,
        majestix_vk::Target,
    )>,
    /// The swapchain's images in its own format, one target each.
    present_views: Vec<majestix_vk::ImageView>,
    present: Vec<majestix_vk::Target>,
}

impl OutputPass {
    pub(crate) fn device(&self) -> &majestix_vk::Device {
        self.device
            .as_ref()
            .expect("output pass used after destroy")
    }

    pub(crate) fn new(device: &majestix_vk::Device) -> anyhow::Result<Self> {
        let texture = |binding| majestix_vk::Binding {
            binding,
            ty: vk::DescriptorType::COMBINED_IMAGE_SAMPLER,
            count: 1,
            stages: vk::ShaderStageFlags::FRAGMENT,
        };
        let set_layout = device.create_descriptor_set_layout(&[texture(0), texture(1)])?;
        let layout = device.create_pipeline_layout(
            &[set_layout],
            &[vk::PushConstantRange {
                stage_flags: vk::ShaderStageFlags::FRAGMENT,
                offset: 0,
                size: PARAMS_SIZE,
            }],
        )?;
        let sampler = device.create_sampler(
            &vk::SamplerCreateInfo::default()
                .mag_filter(vk::Filter::NEAREST)
                .min_filter(vk::Filter::NEAREST)
                .address_mode_u(vk::SamplerAddressMode::CLAMP_TO_EDGE)
                .address_mode_v(vk::SamplerAddressMode::CLAMP_TO_EDGE)
                .address_mode_w(vk::SamplerAddressMode::CLAMP_TO_EDGE),
        )?;
        let vertex = device.create_shader(&VERT_SPV)?;
        Ok(Self {
            device: Some(device.clone()),
            set_layout,
            layout,
            sampler,
            vertex,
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

    /// The scene image and the swapchain's targets for `presenter`'s
    /// swapchain, the pipeline for its format and output.
    pub(crate) fn build(
        &mut self,
        scene_format: vk::Format,
        presenter: &majestix_vk::Presenter,
        cache: Option<majestix_vk::PipelineCache>,
    ) -> anyhow::Result<()> {
        self.release_targets();
        let Some((extent, format, output, _)) = presenter.current() else {
            return Ok(());
        };
        self.ensure_pipeline(format, output, cache)?;
        self.make_targets(scene_format, extent, presenter.images())
    }

    /// The pass and pipeline for output `output` in `format`, kept while they stay.
    pub(crate) fn ensure_pipeline(
        &mut self,
        format: vk::Format,
        output: Output,
        cache: Option<majestix_vk::PipelineCache>,
    ) -> anyhow::Result<()> {
        if self
            .built
            .as_ref()
            .is_none_or(|b| (b.format, b.output) != (format, output))
        {
            if let Some(old) = self.built.take() {
                self.device().retire(old.pipeline);
            }
            self.built = Some(self.make_built(format, output, cache)?);
        }
        Ok(())
    }

    /// The pass and pipeline coding into `format` as `output`.
    fn make_built(
        &self,
        format: vk::Format,
        output: Output,
        cache: Option<majestix_vk::PipelineCache>,
    ) -> anyhow::Result<Built> {
        let pass = majestix_vk::Pass::new(
            self.device(),
            &[majestix_vk::Attachment::cleared(format)],
            None,
        )?;
        let fragment = self.device().create_shader(&Encoding::of(output).spirv())?;
        let mut desc = majestix_vk::Graphics::new(
            self.layout,
            majestix_vk::Shader::main(self.vertex),
            Some(majestix_vk::Shader::main(fragment)),
        );
        desc.blend = &[majestix_vk::render::pipeline::OPAQUE];
        desc.dynamic = &[vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR];
        desc.cache = cache;
        let pipeline = self.device().create_graphics_pipeline(&pass, &desc);
        self.device().retire(fragment);
        Ok(Built {
            format,
            output,
            pass,
            pipeline: pipeline?,
        })
    }

    /// The merge's pass and pipeline for a scene image of `format`.
    fn ensure_merge(
        &mut self,
        format: vk::Format,
        cache: Option<majestix_vk::PipelineCache>,
    ) -> anyhow::Result<()> {
        if self.merge.as_ref().is_some_and(|m| m.format == format) {
            return Ok(());
        }
        if let Some(old) = self.merge.take() {
            self.device().retire(old.pipeline);
        }
        let pass = majestix_vk::Pass::new(
            self.device(),
            &[majestix_vk::Attachment::loaded(format)],
            None,
        )?;
        let fragment = self
            .device()
            .create_shader(&melon_base::built_shader!("output_merge.frag"))?;
        let mut desc = majestix_vk::Graphics::new(
            self.layout,
            majestix_vk::Shader::main(self.vertex),
            Some(majestix_vk::Shader::main(fragment)),
        );
        desc.blend = &[PREMULTIPLIED];
        desc.dynamic = &[vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR];
        desc.cache = cache;
        let pipeline = self.device().create_graphics_pipeline(&pass, &desc);
        self.device().retire(fragment);
        self.merge = Some(Merge {
            format,
            pass,
            pipeline: pipeline?,
        });
        Ok(())
    }

    /// A scene image and a UI layer of `scene_format` and `extent`, and a
    /// target on each of `images`.
    pub(crate) fn make_targets(
        &mut self,
        scene_format: vk::Format,
        extent: vk::Extent2D,
        images: &[majestix_vk::Image],
    ) -> anyhow::Result<()> {
        self.release_targets();
        if self.built.is_none() {
            return Ok(());
        }
        self.ensure_merge(scene_format, None)?;
        // A scene beyond 8 bits has its screenshots coded into SDR.
        let eight_bit = matches!(
            scene_format,
            vk::Format::B8G8R8A8_UNORM | vk::Format::R8G8B8A8_UNORM
        );
        if !eight_bit && self.sdr.is_none() {
            self.sdr = Some(self.make_built(
                SDR_FORMAT,
                Output::Sdr(numerobis::vulkan::swapchain::Encoding::Unorm),
                None,
            )?);
        }
        let (Some(built), Some(merge)) = (&self.built, &self.merge) else {
            return Ok(());
        };
        let device = self.device();
        let image = || {
            device.create_image(&majestix_vk::ImageDesc::d2(
                scene_format,
                extent.width,
                extent.height,
                vk::ImageUsageFlags::COLOR_ATTACHMENT
                    | vk::ImageUsageFlags::SAMPLED
                    | vk::ImageUsageFlags::TRANSFER_SRC
                    | vk::ImageUsageFlags::TRANSFER_DST,
            ))
        };
        let scene = image()?;
        let scene_view = device.create_image_view(&majestix_vk::ViewDesc::d2(scene))?;
        let ui = image()?;
        let ui_view = device.create_image_view(&majestix_vk::ViewDesc::d2(ui))?;
        let set = device.create_descriptor_set(
            self.set_layout,
            &[
                majestix_vk::Write::new(
                    0,
                    majestix_vk::Descriptor::sampled(scene_view, self.sampler),
                ),
                majestix_vk::Write::new(1, majestix_vk::Descriptor::sampled(ui_view, self.sampler)),
            ],
        )?;
        let sdr = match (&self.sdr, eight_bit) {
            (Some(sdr), false) => {
                let image = device.create_image(&majestix_vk::ImageDesc::d2(
                    SDR_FORMAT,
                    extent.width,
                    extent.height,
                    vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::TRANSFER_SRC,
                ))?;
                let view = device.create_image_view(&majestix_vk::ViewDesc::d2(image))?;
                Some((
                    image,
                    view,
                    majestix_vk::Target::new(&sdr.pass, &[view], None)?,
                ))
            }
            _ => None,
        };
        let mut targets = Targets {
            scene,
            scene_view,
            ui,
            ui_view,
            set,
            merge: majestix_vk::Target::new(&merge.pass, &[scene_view], None)?,
            sdr,
            present_views: Vec::new(),
            present: Vec::new(),
        };
        for &image in images {
            let view = device.create_image_view(&majestix_vk::ViewDesc::d2(image))?;
            targets.present_views.push(view);
            targets
                .present
                .push(majestix_vk::Target::new(&built.pass, &[view], None)?);
        }
        self.targets = Some(targets);
        Ok(())
    }

    /// Gives up the sized resources; the device was waited idle.
    pub(crate) fn release_targets(&mut self) {
        if let Some(t) = self.targets.take() {
            drop(t.present);
            drop(t.merge);
            if let Some((image, view, target)) = t.sdr {
                drop(target);
                self.device().retire(view);
                self.device().retire(image);
            }
            for view in t.present_views {
                self.device().retire(view);
            }
            self.device().retire(t.set);
            self.device().retire(t.ui_view);
            self.device().retire(t.ui);
            self.device().retire(t.scene_view);
            self.device().retire(t.scene);
        }
    }

    pub(crate) fn destroy(&mut self) {
        self.release_targets();
        if let Some(built) = self.built.take() {
            self.device().retire(built.pipeline);
        }
        if let Some(merge) = self.merge.take() {
            self.device().retire(merge.pipeline);
        }
        if let Some(sdr) = self.sdr.take() {
            self.device().retire(sdr.pipeline);
        }
        #[cfg(feature = "hdr")]
        if let Some(shot) = self.shot.take() {
            self.device().retire(shot.pipeline);
        }
        self.device().retire(self.vertex);
        self.device().retire(self.layout);
        self.device().retire(self.set_layout);
        self.device().retire(self.sampler);
        self.device = None;
    }

    /// Codes the scene image and the UI layer (both resting as attachments)
    /// into target image `index`, which is left in `last` (`PRESENT_SRC_KHR`
    /// for presenting). Both are left sampled.
    pub(crate) fn record(
        &self,
        rec: &mut majestix_vk::Recording<'_>,
        (index, image): (usize, majestix_vk::Image),
        extent: vk::Extent2D,
        last: vk::ImageLayout,
    ) {
        use majestix_vk::{Barriers, ImageBarrier, Scope};
        let (Some(built), Some(targets)) = (&self.built, &self.targets) else {
            return;
        };
        let Some(target) = targets.present.get(index) else {
            return;
        };
        let read = |image| {
            ImageBarrier::whole(
                image,
                Scope::new(
                    vk::PipelineStageFlags2::ALL_COMMANDS,
                    vk::AccessFlags2::MEMORY_WRITE,
                ),
                Scope::new(
                    vk::PipelineStageFlags2::FRAGMENT_SHADER,
                    vk::AccessFlags2::SHADER_SAMPLED_READ,
                ),
                melon_base::gfx::vulkan::pass::ATTACHMENT,
                vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
            )
        };
        rec.barrier(&Barriers {
            images: &[read(targets.scene), read(targets.ui)],
            ..Barriers::default()
        });
        let params = params(
            built.output,
            &self.settings,
            self.dynamic.as_ref(),
            self.pattern,
        );
        self.code(
            rec,
            (built, target, image),
            targets.set,
            extent,
            (&params, last),
        );
    }

    /// Codes the sampled scene image and UI layer into SDR for a
    /// screenshot, left resting as an attachment; `false` without one.
    pub(crate) fn record_sdr(
        &self,
        rec: &mut majestix_vk::Recording<'_>,
        extent: vk::Extent2D,
    ) -> bool {
        let (Some(built), Some(targets)) = (&self.sdr, &self.targets) else {
            return false;
        };
        let Some((image, _, target)) = &targets.sdr else {
            return false;
        };
        let params = params(built.output, &self.settings.sdr(), None, None);
        self.code(
            rec,
            (built, target, *image),
            targets.set,
            extent,
            (&params, melon_base::gfx::vulkan::pass::ATTACHMENT),
        );
        true
    }

    /// The frame as the display gets it (tone mapping, UI and its
    /// brightness), coded as scRGB (linear BT.709, 1.0 at 80 cd/m²) into a
    /// 16-bit float image of its own for an HDR screenshot, left resting as
    /// an attachment; `None` for an SDR output. The scene image and UI
    /// layer are sampled (after [`record`](Self::record)).
    #[cfg(feature = "hdr")]
    pub(crate) fn record_hdr_shot(
        &mut self,
        rec: &mut majestix_vk::Recording<'_>,
        extent: vk::Extent2D,
    ) -> anyhow::Result<Option<HdrShot>> {
        let Some(built) = &self.built else {
            return Ok(None);
        };
        if matches!(built.output, Output::Sdr(_)) || self.targets.is_none() {
            return Ok(None);
        }
        if self.shot.is_none() {
            self.shot = Some(self.make_built(SHOT_FORMAT, Output::ScRgb, None)?);
        }
        let (Some(shot), Some(targets)) = (&self.shot, &self.targets) else {
            return Ok(None);
        };
        let image = self.device().create_image(&majestix_vk::ImageDesc::d2(
            SHOT_FORMAT,
            extent.width,
            extent.height,
            vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::TRANSFER_SRC,
        ))?;
        let view = self
            .device()
            .create_image_view(&majestix_vk::ViewDesc::d2(image))?;
        let target = majestix_vk::Target::new(&shot.pass, &[view], None)?;
        let params = params(Output::ScRgb, &self.settings, self.dynamic.as_ref(), None);
        self.code(
            rec,
            (shot, &target, image),
            targets.set,
            extent,
            (&params, melon_base::gfx::vulkan::pass::ATTACHMENT),
        );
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
        Ok(Some(HdrShot {
            device: self.device().clone(),
            image,
            view,
            target: Some(target),
            paper_white: settings.paper_white,
            mastering,
        }))
    }

    /// One full-screen draw of `built` into `image` through `target`,
    /// left in `last`.
    fn code(
        &self,
        rec: &mut majestix_vk::Recording<'_>,
        (built, target, image): (&Built, &majestix_vk::Target, majestix_vk::Image),
        set: majestix_vk::DescriptorSet,
        extent: vk::Extent2D,
        (params, last): (&[f32; 32], vk::ImageLayout),
    ) {
        use majestix_vk::{Barriers, ImageBarrier, Scope};
        let attachment = vk::ImageLayout::ATTACHMENT_OPTIMAL;
        let drawn = Scope::new(
            vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT,
            vk::AccessFlags2::COLOR_ATTACHMENT_WRITE,
        );
        rec.barrier(&Barriers {
            images: &[ImageBarrier::whole(
                image,
                Scope::new(drawn.stages, vk::AccessFlags2::NONE),
                drawn,
                vk::ImageLayout::UNDEFINED,
                attachment,
            )],
            ..Barriers::default()
        });
        let whole = vk::Rect2D {
            offset: vk::Offset2D::default(),
            extent,
        };
        {
            let mut pass = rec.begin_pass(target, &[vk::ClearValue::default()]);
            pass.set_viewport(
                0,
                &[vk::Viewport {
                    x: 0.0,
                    y: 0.0,
                    width: extent.width.nearest_as::<f32>(),
                    height: extent.height.nearest_as::<f32>(),
                    min_depth: 0.0,
                    max_depth: 1.0,
                }],
            );
            pass.set_scissor(0, &[whole]);
            pass.bind_pipeline(built.pipeline);
            pass.bind_descriptor_sets(vk::PipelineBindPoint::GRAPHICS, self.layout, 0, &[set], &[]);
            pass.push_constants(self.layout, vk::ShaderStageFlags::FRAGMENT, 0, params);
            pass.draw(3, 1, 0, 0);
        }
        rec.barrier(&Barriers {
            images: &[ImageBarrier::whole(
                image,
                drawn,
                Scope::NONE,
                attachment,
                last,
            )],
            ..Barriers::default()
        });
    }

    /// Lays the UI layer over the scene image (both sampled, after
    /// [`record`](Self::record)), which is left resting as an attachment:
    /// the SDR image a screenshot takes.
    pub(crate) fn record_merge(&self, rec: &mut majestix_vk::Recording<'_>, extent: vk::Extent2D) {
        use majestix_vk::{Barriers, ImageBarrier, Scope};
        let (Some(merge), Some(targets)) = (&self.merge, &self.targets) else {
            return;
        };
        let drawn = Scope::new(
            vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT,
            vk::AccessFlags2::COLOR_ATTACHMENT_READ | vk::AccessFlags2::COLOR_ATTACHMENT_WRITE,
        );
        rec.barrier(&Barriers {
            images: &[ImageBarrier::whole(
                targets.scene,
                Scope::new(
                    vk::PipelineStageFlags2::FRAGMENT_SHADER,
                    vk::AccessFlags2::SHADER_SAMPLED_READ,
                ),
                drawn,
                vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
                vk::ImageLayout::ATTACHMENT_OPTIMAL,
            )],
            ..Barriers::default()
        });
        {
            let mut pass = rec.begin_pass(&targets.merge, &[]);
            pass.set_viewport(
                0,
                &[vk::Viewport {
                    x: 0.0,
                    y: 0.0,
                    width: extent.width.nearest_as::<f32>(),
                    height: extent.height.nearest_as::<f32>(),
                    min_depth: 0.0,
                    max_depth: 1.0,
                }],
            );
            pass.set_scissor(
                0,
                &[vk::Rect2D {
                    offset: vk::Offset2D::default(),
                    extent,
                }],
            );
            pass.bind_pipeline(merge.pipeline);
            pass.bind_descriptor_sets(
                vk::PipelineBindPoint::GRAPHICS,
                self.layout,
                0,
                &[targets.set],
                &[],
            );
            pass.draw(3, 1, 0, 0);
        }
        rec.barrier(&Barriers {
            images: &[ImageBarrier::whole(
                targets.scene,
                drawn,
                Scope::new(
                    vk::PipelineStageFlags2::ALL_COMMANDS,
                    vk::AccessFlags2::MEMORY_READ,
                ),
                vk::ImageLayout::ATTACHMENT_OPTIMAL,
                melon_base::gfx::vulkan::pass::ATTACHMENT,
            )],
            ..Barriers::default()
        });
    }
}
