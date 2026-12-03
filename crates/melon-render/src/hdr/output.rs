//! The swapchain's output for the HDR screen: what the instance and device
//! can do, what the surface offers (read at start and on a re-query, not per
//! frame), and what the swapchain uses now.

use ash::vk;
use numerobis::vulkan::color_space::ColorSpace;
pub use numerobis::vulkan::swapchain::{Output, Precision};

use crate::Renderer;
use miraculix::cast::Cast;

/// The Vulkan side of HDR.
#[derive(Debug, Clone, Default)]
pub struct SurfaceInfo {
    /// `VK_EXT_swapchain_colorspace` is on.
    pub color_spaces: bool,
    /// `VK_EXT_hdr_metadata` is on.
    pub hdr_metadata: bool,
    /// The surface's formats, each with its colour space.
    pub offered: Vec<(vk::Format, Option<ColorSpace>)>,
    /// AMD `FreeSync` 2 is on, and whether the display dims locally.
    pub local_dimming: Option<bool>,
    /// The scene is drawn in 16-bit float (full HDR, chosen at start).
    pub hdr_scene: bool,
}

impl SurfaceInfo {
    /// The colour spaces offered, each once, in the surface's order.
    #[must_use]
    pub fn color_spaces_offered(&self) -> Vec<ColorSpace> {
        let mut spaces = Vec::new();
        for &(_, space) in &self.offered {
            if let Some(space) = space
                && !spaces.contains(&space)
            {
                spaces.push(space);
            }
        }
        spaces
    }
}

/// The swapchain's format and colour space now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActiveOutput {
    pub format: vk::Format,
    pub output: Output,
    /// Presented through DXGI, HDR10+ reaching the display.
    pub dynamic_hdr: bool,
}

impl ActiveOutput {
    /// The format's Vulkan name.
    #[must_use]
    pub fn format_name(self) -> String {
        format!("{:?}", self.format)
    }

    /// Bits per colour of the format: 8, 10 or 16.
    #[must_use]
    pub fn bits(self) -> u32 {
        match self.format {
            vk::Format::A2B10G10R10_UNORM_PACK32 | vk::Format::A2R10G10B10_UNORM_PACK32 => 10,
            vk::Format::R16G16B16A16_SFLOAT => 16,
            _ => 8,
        }
    }

    /// The colour space's numerobis name.
    #[must_use]
    pub fn color_space_name(self) -> &'static str {
        self.output.color_space().name()
    }
}

impl<P: crate::OnVulkan> Renderer<P> {
    /// What the surface and device offered when last asked.
    #[must_use]
    pub fn surface_info(&self) -> &SurfaceInfo {
        &self.hdr.surface_info
    }

    /// The swapchain's format and output now.
    #[must_use]
    pub fn current_output(&self) -> Option<ActiveOutput> {
        let presenter = self.presenter.as_ref()?;
        let (_, format, output, _) = presenter.current()?;
        Some(ActiveOutput {
            format,
            output,
            dynamic_hdr: presenter.dynamic_hdr(),
        })
    }

    /// Why HDR10+ doesn't go through DXGI though asked to.
    #[must_use]
    pub fn dynamic_hdr_error(&self) -> Option<&str> {
        self.presenter.as_ref()?.dynamic_hdr_error()
    }

    /// The calibration screen's test pattern in place of the scene, or none.
    pub fn set_hdr_pattern(&mut self, pattern: Option<HdrPattern>) {
        self.hdr.output.pattern = pattern;
    }

    /// Asks the surface again and makes a new swapchain: the HDR screen's
    /// re-query, after the OS or compositor changed.
    pub fn requery_surface(&mut self) {
        self.hdr.surface_info.offered = self.surface_formats();
        if let Some(presenter) = &mut self.presenter {
            presenter.invalidate();
        }
    }

    /// The surface's formats and colour spaces.
    pub(crate) fn surface_formats(&self) -> Vec<(vk::Format, Option<ColorSpace>)> {
        let formats = self
            .presenter
            .as_ref()
            .and_then(|p| p.surface_formats().ok())
            .unwrap_or_default();
        formats
            .iter()
            .map(|f| {
                (
                    f.format,
                    ColorSpace::from_raw(f.color_space.as_raw().cast_unsigned()),
                )
            })
            .collect()
    }
}

/// What the HDR output is asked to do (Melon Settings' HDR group, with the
/// display's own values where they are "Auto").
#[derive(Debug, Clone, PartialEq)]
pub struct OutputSettings {
    /// The outputs to ask the presenter for, best first; SDR when none is offered.
    pub wishes: Vec<Output>,
    /// Where SDR white sits in HDR, cd/m².
    pub paper_white: f64,
    /// The display's peak, cd/m² (HLG's OOTF, `FreeSync` 2's range, the metadata).
    pub peak: f64,
    /// The UI's light against the paper white.
    pub ui_brightness: f64,
    /// Light HDR's highlight expansion: Method C's curve on luminance in
    /// cd/m² of its 100 cd/m² SDR, its linear part unchanged (`k1` 1).
    pub expansion: Option<keinbonus::hdr::itm::MethodC>,
    /// Full HDR's way to the display; `None` in light HDR.
    pub tone: Option<ToneCurve>,
    /// sRGB stretched to the display's primaries instead of kept exact.
    pub expanded: bool,
    /// The display's primaries, when it says them.
    pub display_primaries: Option<keinbonus::primaries::Chromaticities>,
    /// Static HDR metadata for the swapchain, `None` to send none.
    pub metadata: Option<keinbonus::hdr::formats::Hdr10>,
}

impl Default for OutputSettings {
    /// Vanilla's SDR.
    fn default() -> Self {
        Self {
            wishes: vec![Output::Sdr(numerobis::vulkan::swapchain::Encoding::Unorm)],
            paper_white: 203.0,
            peak: 1000.0,
            ui_brightness: 1.0,
            expansion: None,
            tone: None,
            expanded: false,
            display_primaries: None,
            metadata: None,
        }
    }
}

/// How full HDR's scene meets the display.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ToneCurve {
    /// BT.2390's roll-off from `source_peak` to the display's peak, cd/m².
    Bt2390 { source_peak: f64 },
    /// Nothing above this, cd/m².
    Clip(f64),
    /// HDR10+'s basic tone curve from each frame's light (`hdr_stats`),
    /// to the display's peak; BT.2390 until the first frames are counted.
    Hdr10Plus,
    /// HDR10+'s metadata to the display, which maps each frame itself:
    /// the scene clipped at `source_peak` cd/m². Melon applies the curve
    /// instead where the metadata can't go (no DXGI swapchain).
    Hdr10PlusDisplay { source_peak: f64 },
}

/// A test pattern in place of the scene (the HDR calibration screen).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HdrPattern {
    /// The signal's top around a square at the peak setting: the square
    /// is gone once the display clips there.
    Peak,
    /// A white field at the paper white above an SDR grey wedge.
    PaperWhite,
}

/// How far above the paper white full HDR's scene reaches: BT.2390's
/// source peak.
pub const SCENE_HEADROOM: f64 = 10.0;

impl OutputSettings {
    /// The SDR image of a full HDR frame, for a screenshot: clipped at the
    /// paper white as SDR clips at white, the UI as it is.
    fn sdr(&self) -> Self {
        Self {
            tone: Some(ToneCurve::Clip(self.paper_white)),
            expansion: None,
            ui_brightness: 1.0,
            expanded: false,
            ..self.clone()
        }
    }
}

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
                let anchor = |k: usize| {
                    curve
                        .bezier_curve_anchors
                        .get(k)
                        .map_or(1.0, |&a| f32::from(a) / 1023.0)
                };
                [
                    anchor(0),
                    anchor(1),
                    anchor(2),
                    anchor(3),
                    f32::from(curve.knee_point.0) / 4095.0,
                    f32::from(curve.knee_point.1) / 4095.0,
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

/// An HDR screenshot's image while its frame runs.
#[cfg(feature = "hdr")]
pub(crate) struct HdrShot {
    pub(crate) image: majestix_vk::Image,
    pub(crate) view: majestix_vk::ImageView,
    target: majestix_vk::Target,
    /// cd/m², for 1.0 in the file.
    pub(crate) paper_white: f64,
    /// The display the frame was made for.
    pub(crate) mastering: keinbonus::hdr::formats::MasteringDisplay,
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
    fn device(&self) -> &majestix_vk::Device {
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
        let vertex = device.create_shader(&crate::pipeline::blur::VERT_SPV)?;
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
            image,
            view,
            target,
            paper_white: settings.paper_white,
            mastering,
        }))
    }

    /// Gives up an HDR screenshot's image once its frame is done.
    #[cfg(feature = "hdr")]
    pub(crate) fn retire_shot(&self, shot: HdrShot) {
        drop(shot.target);
        self.device().retire(shot.view);
        self.device().retire(shot.image);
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
