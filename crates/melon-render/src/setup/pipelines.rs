//! Every pipeline built at start.

use crate::pipeline::Formats;
use crate::pipeline::world::{Geometry, Mode};
use crate::shaders::Code;
use crate::{Pipelines, pipeline};
use melon_base::gfx::ui::UiShaders;

/// Every built-in pipeline, for `scene`'s targets; the outline for
/// `outline`'s; Melon's shaders from `code`.
pub(super) fn create<B: UiShaders>(
    device: &B::Device,
    (scene, outline): (Formats, Formats),
    multi_draw: bool,
    code: Code<B>,
) -> anyhow::Result<Pipelines<B>> {
    let in_pass = |formats, mode, geometry| {
        pipeline::world::create::<B>(device, formats, (mode, geometry), code)
    };
    let world = |mode| in_pass(scene, mode, Geometry::Vertices);
    let lines = |mode| in_pass(scene, mode, Geometry::Lines);
    let terrain = |mode| {
        in_pass(
            scene,
            mode,
            Geometry::Quads {
                indirect: multi_draw,
            },
        )
    };
    Ok(Pipelines {
        ui: melon_base::gfx::ui::UiPipelines::new(device, scene)?,
        sky: pipeline::sky::create::<B>(device, scene, code)?,
        compose: pipeline::compose::create::<B>(device, scene, code)?,
        solid: world(Mode::Solid)?,
        world: world(Mode::Opaque)?,
        translucent: world(Mode::Translucent)?,
        translucent_terrain: world(Mode::TranslucentTerrain)?,
        translucent_terrain_indirect: if multi_draw {
            Some(in_pass(
                scene,
                Mode::TranslucentTerrain,
                Geometry::IndirectVertices,
            )?)
        } else {
            None
        },
        translucent_compact: if multi_draw && crate::memory::compact::wanted() {
            Some(in_pass(
                scene,
                Mode::TranslucentTerrain,
                Geometry::Compact,
            )?)
        } else {
            None
        },
        lightning: world(Mode::Lightning)?,
        energy_swirl: world(Mode::EnergySwirl)?,
        scrolled: world(Mode::Scrolled)?,
        text: world(Mode::Text)?,
        entity_translucent: world(Mode::EntityTranslucent)?,
        clouds: world(Mode::Clouds)?,
        weather: world(Mode::Weather)?,
        celestial: world(Mode::Celestial)?,
        sky_disc: world(Mode::SkyDisc)?,
        sky_glow: world(Mode::SkyGlow)?,
        crumbling: world(Mode::Crumbling)?,
        water_mask: world(Mode::WaterMask)?,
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
    })
}
