//! Improved Transparency's pipelines (vanilla 26.4's order-independent
//! transparency, `RenderPipelines`' `OIT_*` variants): each blended pipeline
//! of the layers it draws once per stage, and the full-screen passes
//! (`pass::oit`).

use majestix_core::backend::Backend;
use majestix_core::desc::{
    BindingKind, Blend, BlendComponent, BlendOp, ColorMask, Compare, DepthTest, Factor, Format,
    LayoutEntry,
};

use super::world::{Geometry, Mode};
use super::{Formats, added};
use crate::shaders::{Code, Shader};
use melon_base::gfx::pipeline::PipelineDesc;

/// A stage that draws the translucent geometry (vanilla `OitStage`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OitStage {
    /// The nearest and furthest translucent fragment per pixel, and the
    /// nearest fully opaque one (`DEPTH_BOUNDS`).
    DepthBounds,
    /// How much each depth bin lets through (`TRANSMITTANCE`).
    Transmittance,
    /// The colours, weighed by what lies in front of each (`ACCUMULATE`).
    Accumulate,
}

/// The depth bounds' format (vanilla `RenderPassLayouts.OIT`'s).
pub(crate) const DEPTH_BOUNDS_FORMAT: Format = Format::Rgba32Sfloat;
/// The transmittance bins' and the accumulated colour's.
pub(crate) const BINS_FORMAT: Format = Format::Rgba16Sfloat;
/// The transmittance targets, four bins each (`OIT_TRANSMITTANCE_TARGET_COUNT`).
pub(crate) const TRANSMITTANCE_TARGETS: usize = 2;

impl OitStage {
    #[cfg(test)]
    pub(crate) const ALL: [Self; 3] = [Self::DepthBounds, Self::Transmittance, Self::Accumulate];

    /// Its place in [`Self::ALL`].
    pub(crate) const fn index(self) -> usize {
        match self {
            Self::DepthBounds => 0,
            Self::Transmittance => 1,
            Self::Accumulate => 2,
        }
    }

    /// The format of what it draws into.
    pub(crate) const fn format(self) -> Format {
        match self {
            Self::DepthBounds => DEPTH_BOUNDS_FORMAT,
            Self::Transmittance | Self::Accumulate => BINS_FORMAT,
        }
    }

    /// How many targets it draws into.
    pub(crate) const fn targets(self) -> usize {
        match self {
            Self::Transmittance => TRANSMITTANCE_TARGETS,
            Self::DepthBounds | Self::Accumulate => 1,
        }
    }

    /// Its blending: the bounds kept by `MAX`, the rest added.
    pub(crate) const fn blend(self) -> Blend {
        match self {
            Self::DepthBounds => {
                let max = BlendComponent {
                    src: Factor::One,
                    dst: Factor::One,
                    op: BlendOp::Max,
                };
                Blend {
                    color: max,
                    alpha: max,
                }
            }
            Self::Transmittance | Self::Accumulate => {
                added((Factor::One, Factor::One), (Factor::One, Factor::One))
            }
        }
    }
}

/// The stages' set (set 6 of the stages' pipelines, set 0 of the
/// full-screen ones, `oit.glsl`): the depth bounds, the two transmittance
/// targets and the accumulated colour.
pub(crate) const LAYOUT: [LayoutEntry; 4] = [sampled(0), sampled(1), sampled(2), sampled(3)];

/// A sampled texture at `binding`.
const fn sampled(binding: u32) -> LayoutEntry {
    LayoutEntry {
        binding,
        kind: BindingKind::SampledTexture,
    }
}

/// `frag`'s shader in `stage`, for those the stages draw with.
pub(crate) const fn fragment(frag: Shader, stage: OitStage) -> Option<Shader> {
    use OitStage as S;
    Some(match (frag, stage) {
        (Shader::WorldTranslucentTerrainFrag, S::DepthBounds) => {
            Shader::WorldTranslucentTerrainOitBoundsFrag
        }
        (Shader::WorldTranslucentTerrainFrag, S::Transmittance) => {
            Shader::WorldTranslucentTerrainOitTransmittanceFrag
        }
        (Shader::WorldTranslucentTerrainFrag, S::Accumulate) => {
            Shader::WorldTranslucentTerrainOitAccumulateFrag
        }
        (Shader::WorldFrag, S::DepthBounds) => Shader::WorldOitBoundsFrag,
        (Shader::WorldFrag, S::Transmittance) => Shader::WorldOitTransmittanceFrag,
        (Shader::WorldFrag, S::Accumulate) => Shader::WorldOitAccumulateFrag,
        (Shader::WorldWeatherFrag, S::DepthBounds) => Shader::WorldWeatherOitBoundsFrag,
        (Shader::WorldWeatherFrag, S::Transmittance) => Shader::WorldWeatherOitTransmittanceFrag,
        (Shader::WorldWeatherFrag, S::Accumulate) => Shader::WorldWeatherOitAccumulateFrag,
        _ => return None,
    })
}

/// The clouds' blit in `stage` (vanilla `RenderPipelines.blitClouds(stage)`).
pub(crate) const fn clouds_fragment(stage: OitStage) -> Shader {
    match stage {
        OitStage::DepthBounds => Shader::BlitCloudsOitBoundsFrag,
        OitStage::Transmittance => Shader::BlitCloudsOitTransmittanceFrag,
        OitStage::Accumulate => Shader::BlitCloudsOitAccumulateFrag,
    }
}

/// The bytes the clouds' blit pushes: the depth's terms (`oit_linear_depth`).
pub(crate) const CLOUDS_PUSH: u32 = 8;

/// A blended pipeline the stages draw instead, and theirs.
pub(crate) struct Staged<B: Backend> {
    pub vanilla: B::Pipeline,
    /// By [`OitStage::index`].
    pub stages: [B::Pipeline; 3],
    /// They read the frame's own targets (set 5): the translucent terrain.
    pub reads_inputs: bool,
}

/// Improved Transparency's pipelines.
pub(crate) struct OitPipelines<B: Backend> {
    pub staged: Vec<Staged<B>>,
    /// The fully opaque fragments' depth into the scene's, first in the
    /// transmittance's pass (`OIT_DEPTH_BOUNDS_CULL`).
    pub cull: B::Pipeline,
    /// The colour laid over the scene (`OIT_COMPOSITE`).
    pub composite: B::Pipeline,
    /// The clouds' target in each stage, by [`OitStage::index`]: one
    /// translucent fragment at their depth per pixel (`blitClouds(stage)`),
    /// over the inputs' set (set 0) and the stages' (set 1).
    pub clouds: [B::Pipeline; 3],
}

impl<B: Backend> OitPipelines<B> {
    /// The stages of `vanilla`, if they draw it.
    pub(crate) fn of(&self, vanilla: B::Pipeline) -> Option<&Staged<B>> {
        self.staged.iter().find(|s| s.vanilla == vanilla)
    }

    /// Whether `pipeline` is a stage's that reads the frame's own targets.
    pub(crate) fn reads_inputs(&self, pipeline: B::Pipeline) -> bool {
        self.staged
            .iter()
            .any(|s| s.reads_inputs && s.stages.contains(&pipeline))
    }
}

/// The stages of each of `blended` (a pipeline and what it draws), and the
/// full-screen passes, for `scene`'s targets.
///
/// # Errors
///
/// Out of memory, or shaders the driver refuses.
pub(crate) fn create<B: Backend>(
    device: &B::Device,
    scene: Formats,
    blended: &[(B::Pipeline, Mode, Geometry)],
    code: Code<B>,
) -> anyhow::Result<OitPipelines<B>> {
    let depth_format = scene
        .depth
        .ok_or_else(|| anyhow::anyhow!("the scene has no depth buffer"))?;
    let mut staged = Vec::with_capacity(blended.len());
    for &(vanilla, mode, geometry) in blended {
        let stage = |stage| {
            super::world::create_stage::<B>(device, depth_format, (mode, geometry), stage, code)
        };
        staged.push(Staged {
            vanilla,
            stages: [
                stage(OitStage::DepthBounds)?,
                stage(OitStage::Transmittance)?,
                stage(OitStage::Accumulate)?,
            ],
            reads_inputs: mode == Mode::TranslucentTerrain,
        });
    }
    let bins = Formats {
        color: BINS_FORMAT,
        depth: Some(depth_format),
        samples: 1,
    };
    let full_screen = |frag, formats, (depth, blend), (mask, targets), push| {
        let (vert, frag) = (code(device, Shader::BlurVert), code(device, frag));
        PipelineDesc::<B> {
            depth,
            blend,
            mask,
            targets,
            push,
            ..PipelineDesc::new(vert, frag, &[&LAYOUT])
        }
        .create(device, formats)
    };
    let clouds = |stage: OitStage| {
        let (vert, frag) = (
            code(device, Shader::BlurVert),
            code(device, clouds_fragment(stage)),
        );
        PipelineDesc::<B> {
            // Tested against the scene's depth at the clouds', left as it is.
            depth: Some(super::world::tested(false)),
            blend: Some(stage.blend()),
            targets: stage.targets(),
            push: CLOUDS_PUSH,
            ..PipelineDesc::new(vert, frag, &[&crate::pass::inputs::LAYOUT, &LAYOUT])
        }
        .create(
            device,
            Formats {
                color: stage.format(),
                depth: Some(depth_format),
                samples: 1,
            },
        )
    };
    Ok(OitPipelines {
        staged,
        cull: full_screen(
            Shader::OitCullFrag,
            bins,
            (Some(super::world::tested(true)), None),
            (ColorMask::NONE, TRANSMITTANCE_TARGETS),
            0,
        )?,
        composite: create_composite::<B>(device, scene, code)?,
        clouds: [
            clouds(OitStage::DepthBounds)?,
            clouds(OitStage::Transmittance)?,
            clouds(OitStage::Accumulate)?,
        ],
    })
}

/// The pipeline that lays the stages' colour over the scene
/// (`OIT_COMPOSITE`), for `scene`'s targets.
pub(crate) fn create_composite<B: Backend>(
    device: &B::Device,
    scene: Formats,
    code: Code<B>,
) -> anyhow::Result<B::Pipeline> {
    let premultiplied = added(
        (Factor::One, Factor::OneMinusSrcAlpha),
        (Factor::One, Factor::OneMinusSrcAlpha),
    );
    let (vert, frag) = (
        code(device, Shader::BlurVert),
        code(device, Shader::OitCompositeFrag),
    );
    PipelineDesc::<B> {
        depth: Some(DepthTest {
            compare: Compare::Always,
            write: true,
        }),
        blend: Some(premultiplied),
        mask: ColorMask::ALL,
        targets: 1,
        push: 0,
        ..PipelineDesc::new(vert, frag, &[&LAYOUT])
    }
    .create(device, scene)
}

/// Whether `device` draws, blends and samples the stages' formats.
pub(crate) fn supported<B: Backend>(device: &B::Device) -> bool {
    use majestix_core::backend::Device as _;
    use majestix_core::desc::TextureUsage;
    [DEPTH_BOUNDS_FORMAT, BINS_FORMAT]
        .into_iter()
        .all(|format| {
            device.supports(format, TextureUsage::COLOR_TARGET | TextureUsage::SAMPLED)
                && device.can_blend(format)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each stage has a shader for every blended draw it takes, and none
    /// for the rest.
    #[test]
    fn the_stages_have_shaders_for_the_blended_draws() {
        for stage in OitStage::ALL {
            for frag in [
                Shader::WorldFrag,
                Shader::WorldTranslucentTerrainFrag,
                Shader::WorldWeatherFrag,
            ] {
                assert!(fragment(frag, stage).is_some(), "{frag:?} {stage:?}");
            }
            assert!(fragment(Shader::WorldCloudsFrag, stage).is_none());
            assert_ne!(clouds_fragment(stage), Shader::BlitCloudsFrag);
        }
        let indices: Vec<usize> = OitStage::ALL.iter().map(|s| s.index()).collect();
        assert_eq!(indices, [0, 1, 2]);
        assert_eq!(OitStage::Transmittance.targets(), 2);
    }
}
