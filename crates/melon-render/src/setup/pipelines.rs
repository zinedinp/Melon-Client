//! The render passes and every pipeline built at start.

use ash::vk;
use majestix_vk::{Attachment, Pass};

use crate::pipeline::world::{Geometry, Layouts, Mode};
use crate::{PassStart, Pipelines, pipeline};

/// The main pass in each way a frame starts it: one colour and one depth
/// attachment, compatible with each other, so a pipeline built for one
/// draws in all. They make no layout moves; [`melon_base::gfx::pass`]'s
/// barriers bring the images in and out.
pub(crate) struct RenderPasses {
    /// [`PassStart::Clear`]: the usual one, and what pipelines are built in.
    pub clear: Pass,
    /// [`PassStart::Overwrite`]: the pass that follows the menu blur.
    pub overwrite: Pass,
    /// [`PassStart::SceneSplit`]: the scene's pass when a post chain follows.
    pub split: Pass,
    /// [`PassStart::Resume`]: what comes after the chain.
    pub resume: Pass,
    /// [`PassStart::ResumeKeep`]: the terrain's occlusion culling phase 2 on.
    pub resume_keep: Pass,
}

impl RenderPasses {
    /// The pass for `start`.
    pub fn get(&self, start: PassStart) -> &Pass {
        match start {
            PassStart::Clear | PassStart::Picture => &self.clear,
            PassStart::Overwrite => &self.overwrite,
            PassStart::SceneSplit => &self.split,
            PassStart::Resume => &self.resume,
            PassStart::ResumeKeep => &self.resume_keep,
        }
    }
}

/// The attachments of the pass for `start`: colour stored, depth kept for
/// what reads it after (a post chain, the culling) only where it is.
pub(crate) fn attachments(
    start: PassStart,
    color: vk::Format,
    depth: vk::Format,
) -> (Attachment, Attachment) {
    let load = match start {
        PassStart::Clear | PassStart::SceneSplit | PassStart::Picture => {
            vk::AttachmentLoadOp::CLEAR
        }
        PassStart::Overwrite => vk::AttachmentLoadOp::DONT_CARE,
        PassStart::Resume | PassStart::ResumeKeep => vk::AttachmentLoadOp::LOAD,
    };
    let keep = matches!(start, PassStart::SceneSplit | PassStart::ResumeKeep);
    let attachment = |format, store| Attachment {
        format,
        samples: vk::SampleCountFlags::TYPE_1,
        load,
        store,
    };
    (
        attachment(color, vk::AttachmentStoreOp::STORE),
        attachment(
            depth,
            if keep {
                vk::AttachmentStoreOp::STORE
            } else {
                vk::AttachmentStoreOp::DONT_CARE
            },
        ),
    )
}

/// The passes for `color` and `depth`.
pub(crate) fn create_render_passes(
    layer: &majestix_vk::Device,
    color: vk::Format,
    depth: vk::Format,
) -> anyhow::Result<RenderPasses> {
    let pass = |start| {
        let (color, depth) = attachments(start, color, depth);
        Pass::new(layer, &[color], Some(depth))
    };
    Ok(RenderPasses {
        clear: pass(PassStart::Clear)?,
        overwrite: pass(PassStart::Overwrite)?,
        split: pass(PassStart::SceneSplit)?,
        resume: pass(PassStart::Resume)?,
        resume_keep: pass(PassStart::ResumeKeep)?,
    })
}

/// The descriptor set layouts the pipelines are built against.
pub(super) struct SetLayouts {
    /// Set 0: one texture.
    pub texture: majestix_vk::DescriptorSetLayout,
    pub gui: majestix_vk::DescriptorSetLayout,
    pub world: Layouts,
}

/// The set layouts; the globals' comes from [`GlobalBuffers`](crate::memory::globals::GlobalBuffers),
/// the GUI's from [`GuiUniforms`](crate::gui_uniforms::GuiUniforms).
pub(super) fn create_set_layouts(
    layer: &majestix_vk::Device,
    globals: majestix_vk::DescriptorSetLayout,
    gui: majestix_vk::DescriptorSetLayout,
) -> anyhow::Result<SetLayouts> {
    Ok(SetLayouts {
        texture: melon_base::gfx::texture::create_set_layout(layer)?,
        gui,
        world: Layouts {
            table: crate::memory::quad_table::create_layout(layer)?,
            draws: crate::cull::indirect::create_layout(layer)?,
            globals,
            compact: crate::memory::compact::create_layouts(layer)?,
        },
    })
}

/// Every built-in pipeline, for `render_pass`; the outline for `outline_pass`.
pub(super) fn create(
    device: &majestix_vk::Device,
    render_pass: &Pass,
    outline_pass: &Pass,
    layouts: &SetLayouts,
    multi_draw: bool,
) -> anyhow::Result<Pipelines> {
    let texture = layouts.texture;
    let in_pass = |pass, mode, geometry| {
        pipeline::world::create(device, pass, texture, &layouts.world, mode, geometry)
    };
    let world = |mode| in_pass(render_pass, mode, Geometry::Vertices);
    let lines = |mode| in_pass(render_pass, mode, Geometry::Lines);
    let terrain = |mode| {
        in_pass(
            render_pass,
            mode,
            Geometry::Quads {
                indirect: multi_draw,
            },
        )
    };
    Ok(Pipelines {
        layout: layouts.texture,
        ui: pipeline::ui::UiPipelines {
            // SAFETY: the build script's UI shaders, which read these sets.
            built_in: unsafe {
                pipeline::ui::create_all(
                    device,
                    render_pass,
                    texture,
                    layouts.gui,
                    pipeline::ui::BUILT_IN,
                )
            }?,
            pack: [None, None, None],
            // SAFETY: as above.
            glint: unsafe {
                pipeline::ui::create(
                    device,
                    render_pass,
                    texture,
                    layouts.gui,
                    melon_base::gfx::quad::BlendMode::Alpha,
                    pipeline::ui::GLINT,
                )
            }?,
        },
        sky: pipeline::sky::create(device, render_pass, texture)?,
        solid: world(Mode::Solid)?,
        world: world(Mode::Opaque)?,
        translucent: world(Mode::Translucent)?,
        translucent_terrain: world(Mode::TranslucentTerrain)?,
        translucent_terrain_indirect: if multi_draw {
            Some(in_pass(
                render_pass,
                Mode::TranslucentTerrain,
                Geometry::IndirectVertices,
            )?)
        } else {
            None
        },
        translucent_compact: if multi_draw && crate::memory::compact::wanted() {
            Some(in_pass(
                render_pass,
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
        outline: in_pass(outline_pass, Mode::Outline, Geometry::Vertices)?,
        glint: world(Mode::Glint)?,
        lines: [
            lines(Mode::Lines)?,
            lines(Mode::LinesDepthBias)?,
            lines(Mode::LinesTranslucent)?,
            lines(Mode::LinesNoDepthWrite)?,
        ],
        terrain: [terrain(Mode::Solid)?, terrain(Mode::Opaque)?],
        particles: [
            in_pass(render_pass, Mode::Opaque, Geometry::Particles)?,
            in_pass(render_pass, Mode::Translucent, Geometry::Particles)?,
        ],
    })
}
