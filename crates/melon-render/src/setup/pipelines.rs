//! Every pipeline built at start.

use crate::pipeline::Formats;
use crate::pipeline::blit::Blit;
use crate::pipeline::world::{Geometry, Mode};
use crate::shaders::Code;
use crate::{Pipelines, pipeline};
use melon_base::gfx::ui::UiShaders;

/// Every built-in pipeline, for `scene`'s targets; the outline for
/// `outline`'s; Melon's shaders from `code`; the compact translucent
/// quads' where the device draws them (`compact`: multi-draws and storage
/// buffers in vertex shaders).
pub(super) fn create<B: UiShaders>(
    device: &B::Device,
    (scene, outline): (Formats, Formats),
    compact: bool,
    code: Code<B>,
) -> anyhow::Result<Pipelines<B>> {
    let mut pipelines = create_vanilla::<B>(device, (scene, outline), compact, code)?;
    if pipeline::oit::supported::<B>(device) {
        pipelines.oit = match oit_pipelines::<B>(device, scene, &pipelines, code) {
            Ok(oit) => Some(oit),
            Err(e) => {
                melon_base::warn!("renderer: no Improved Transparency: {e:#}");
                None
            }
        };
    } else {
        melon_base::info!("renderer: the device can't blend RGBA32F, no Improved Transparency");
    }
    Ok(pipelines)
}

/// Improved Transparency's pipelines, for the blended ones of `vanilla`
/// in the layers it draws.
fn oit_pipelines<B: UiShaders>(
    device: &B::Device,
    scene: Formats,
    vanilla: &Pipelines<B>,
    code: Code<B>,
) -> anyhow::Result<pipeline::oit::OitPipelines<B>> {
    let mut blended = vec![
        (
            vanilla.translucent_terrain,
            Mode::TranslucentTerrain,
            Geometry::Vertices,
        ),
        (vanilla.translucent, Mode::Translucent, Geometry::Vertices),
        (vanilla.particles[1], Mode::Translucent, Geometry::Particles),
        (vanilla.weather, Mode::Weather, Geometry::Vertices),
    ];
    if let Some(indirect) = vanilla.translucent_terrain_indirect {
        blended.push((
            indirect,
            Mode::TranslucentTerrain,
            Geometry::IndirectVertices,
        ));
    }
    if let Some(compact) = vanilla.translucent_compact {
        blended.push((compact, Mode::TranslucentTerrain, Geometry::Compact));
    }
    pipeline::oit::create::<B>(device, scene, &blended, code)
}

/// Every pipeline but Improved Transparency's.
fn create_vanilla<B: UiShaders>(
    device: &B::Device,
    (scene, outline): (Formats, Formats),
    compact: bool,
    code: Code<B>,
) -> anyhow::Result<Pipelines<B>> {
    let in_pass = |formats, mode, geometry| {
        pipeline::world::create::<B>(device, formats, (mode, geometry), code)
    };
    let world = |mode| in_pass(scene, mode, Geometry::Vertices);
    let lines = |mode| in_pass(scene, mode, Geometry::Lines);
    // The terrain's draws are gathered on every device (`cull::indirect`):
    // their shaders find each draw's offset by its first instance.
    let terrain = |mode| in_pass(scene, mode, Geometry::Quads { indirect: true });
    Ok(Pipelines {
        ui: melon_base::gfx::ui::UiPipelines::new(device, scene)?,
        sky: pipeline::sky::create::<B>(device, scene, code)?,
        occluder: pipeline::sky::create_occluder::<B>(device, scene, code)?,
        blit_sky: pipeline::blit::create::<B>(device, scene, Blit::Sky, code)?,
        blit_clouds: pipeline::blit::create::<B>(device, scene, Blit::Clouds, code)?,
        compose: pipeline::compose::create::<B>(device, scene, code)?,
        solid: world(Mode::Solid)?,
        world: world(Mode::Opaque)?,
        translucent: world(Mode::Translucent)?,
        translucent_terrain: world(Mode::TranslucentTerrain)?,
        translucent_terrain_indirect: Some(in_pass(
            scene,
            Mode::TranslucentTerrain,
            Geometry::IndirectVertices,
        )?),
        translucent_compact: if compact && crate::memory::compact::wanted() {
            Some(in_pass(scene, Mode::TranslucentTerrain, Geometry::Compact)?)
        } else {
            None
        },
        lightning: world(Mode::Lightning)?,
        energy_swirl: world(Mode::EnergySwirl)?,
        scrolled: world(Mode::Scrolled)?,
        world_border: world(Mode::WorldBorder)?,
        text: world(Mode::Text)?,
        entity_translucent: world(Mode::EntityTranslucent)?,
        clouds: world(Mode::Clouds)?,
        weather: world(Mode::Weather)?,
        celestial: world(Mode::Celestial)?,
        sky_disc: world(Mode::SkyDisc)?,
        sky_glow: world(Mode::SkyGlow)?,
        crumbling: world(Mode::Crumbling)?,
        water_mask: water_mask::<B>(device, code)?,
        outline: in_pass(outline, Mode::Outline, Geometry::Vertices)?,
        glint: world(Mode::Glint)?,
        lines: [
            lines(Mode::Lines)?,
            lines(Mode::LinesDepthBias)?,
            lines(Mode::LinesTranslucent)?,
            lines(Mode::LinesNoDepthWrite)?,
        ],
        terrain: [terrain(Mode::Solid)?, terrain(Mode::Opaque)?],
        particles: [
            in_pass(scene, Mode::Opaque, Geometry::Particles)?,
            in_pass(scene, Mode::Translucent, Geometry::Particles)?,
        ],
        oit: None,
    })
}

/// The water mask's pipeline, into its own R32F target (vanilla
/// `RenderPassLayouts.WATER_MASK`), where the device draws, blends and
/// samples that format; else none, and the translucent terrain shows in
/// boats.
fn water_mask<B: UiShaders>(
    device: &B::Device,
    code: Code<B>,
) -> anyhow::Result<Option<B::Pipeline>> {
    use majestix_core::backend::Device as _;
    use majestix_core::desc::TextureUsage;
    let format = crate::pass::inputs::WATER_MASK_FORMAT;
    if !device.supports(format, TextureUsage::COLOR_TARGET | TextureUsage::SAMPLED)
        || !device.can_blend(format)
    {
        melon_base::info!("renderer: {format:?} not blendable, no water mask in boats");
        return Ok(None);
    }
    let formats = Formats {
        color: format,
        depth: None,
    };
    pipeline::world::create::<B>(device, formats, (Mode::WaterMask, Geometry::Vertices), code)
        .map(Some)
}
