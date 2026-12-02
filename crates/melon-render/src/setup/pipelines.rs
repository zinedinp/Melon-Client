//! Every pipeline built at start.

use crate::pipeline::Formats;
use crate::pipeline::world::{Geometry, Mode};
use crate::{Pipelines, pipeline};

/// Every built-in pipeline, for `scene`'s targets; the outline for `outline`'s.
pub(super) fn create(
    device: &majestix_vk::Device,
    scene: Formats,
    outline: Formats,
    multi_draw: bool,
) -> anyhow::Result<Pipelines> {
    let in_pass =
        |formats, mode, geometry| pipeline::world::create(device, formats, mode, geometry);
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
        layout: melon_base::gfx::vulkan::texture::create_set_layout(device)?,
        ui: pipeline::ui::UiPipelines {
            built_in: pipeline::ui::create_all(device, scene, pipeline::ui::BUILT_IN)?,
            pack: [None, None, None],
            glint: pipeline::ui::create(
                device,
                scene,
                melon_base::gfx::quad::BlendMode::Alpha,
                pipeline::ui::GLINT,
            )?,
        },
        sky: pipeline::sky::create(device, scene)?,
        compose: pipeline::compose::create(device, scene)?,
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
