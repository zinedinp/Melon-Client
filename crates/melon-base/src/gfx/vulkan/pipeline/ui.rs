//! 2D pass: alpha-blended textured quads in GUI pixel coords.

use ash::vk;
use majestix_core::desc::{Blend, Factor, Format};
use majestix_vk::{DescriptorSet, InPass, PipelineLayout, Spirv};

use super::{Formats, PUSH_STAGES, Pass, PipelineDesc, added};
use crate::gfx::quad::{BlendMode, Program, Vertex};
use crate::gfx::texture;
use crate::gfx::vulkan::gui_uniforms;
use miraculix::cast::Cast;

const VERT: Spirv = crate::built_shader!("ui.vert");
const FRAG: Spirv = crate::built_shader!("ui.frag");
const GLINT_FRAG: Spirv = crate::built_shader!("ui_glint.frag");

/// Every blend mode, in [`BlendMode`] order.
pub const BLENDS: [BlendMode; 4] = [
    BlendMode::Alpha,
    BlendMode::Invert,
    BlendMode::Additive,
    BlendMode::Vignette,
];

/// A vertex and a fragment shader.
#[derive(Clone, Copy)]
pub struct Shaders<'a> {
    pub vert: &'a Spirv<'static>,
    pub frag: &'a Spirv<'static>,
    /// The vertex attribute locations the vertex shader reads; `None` for Melon's own shaders.
    pub inputs: Option<&'a [u32]>,
}

/// Melon's own UI shaders.
pub const BUILT_IN: Shaders<'static> = Shaders {
    vert: &VERT,
    frag: &FRAG,
    inputs: None,
};

/// Item icons with the enchantment glint, alpha-blended.
pub const GLINT: Shaders<'static> = Shaders {
    vert: &VERT,
    frag: &GLINT_FRAG,
    inputs: None,
};

/// The UI's pipelines.
pub struct UiPipelines {
    pub built_in: [Pass; 4],
    pub pack: [Option<[Pass; 4]>; 3],
    /// Item icons with the enchantment glint (`Program::Glint`).
    pub glint: Pass,
}

impl UiPipelines {
    #[must_use]
    pub fn pass(&self, program: Program, blend: BlendMode) -> &Pass {
        if program == Program::Glint {
            return &self.glint;
        }
        let passes = self.pack[program.index()]
            .as_ref()
            .unwrap_or(&self.built_in);
        &passes[blend as usize]
    }

    #[must_use]
    pub fn layout(&self) -> PipelineLayout {
        self.built_in[0].layout
    }

    /// Retires the pack's pipelines: frames in flight still draw with them.
    pub fn clear_pack(&mut self, device: &majestix_vk::Device) {
        for passes in self.pack.iter_mut().filter_map(Option::take) {
            for pass in &passes {
                pass.retire(device);
            }
        }
    }
}

/// `shaders` once per blend mode, for every target of `formats`.
///
/// # Errors
///
/// Out of memory, or shaders the driver refuses.
pub fn create_all(
    device: &majestix_vk::Device,
    formats: Formats,
    shaders: Shaders,
) -> anyhow::Result<[Pass; 4]> {
    let mut built = Vec::with_capacity(BLENDS.len());
    for blend in BLENDS {
        match create(device, formats, blend, shaders) {
            Ok(pass) => built.push(pass),
            Err(e) => {
                for pass in &built {
                    pass.retire(device);
                }
                return Err(e);
            }
        }
    }
    Ok(built
        .try_into()
        .unwrap_or_else(|_| unreachable!("one pass per blend mode")))
}

/// `vec2 viewport_size` (GUI coordinate system of the vertices).
pub const PUSH_CONSTANT_SIZE: u32 = 8;

/// Same vertex format, shaders and layout for every [`BlendMode`]; only the blend differs.
///
/// # Errors
///
/// Out of memory, or shaders the driver refuses.
pub fn create(
    device: &majestix_vk::Device,
    formats: Formats,
    blend: BlendMode,
    shaders: Shaders,
) -> anyhow::Result<Pass> {
    use Factor as F;
    let blend = match blend {
        BlendMode::Alpha => Blend::ALPHA,
        BlendMode::Invert => added(
            (F::OneMinusDstColor, F::OneMinusSrcColor),
            (F::One, F::Zero),
        ),
        // Alpha kept: the HDR output's UI layer stays premultiplied, so
        // the scene shows through as it does under the SDR image's add.
        BlendMode::Additive => added((F::One, F::One), (F::Zero, F::One)),
        BlendMode::Vignette => added((F::Zero, F::OneMinusSrcColor), (F::Zero, F::One)),
    };
    let desc = PipelineDesc {
        push: PUSH_CONSTANT_SIZE,
        vertex_stride: (std::mem::size_of::<Vertex>()).wrapping_as::<u32>(),
        attributes: &[
            (Format::Rg32Sfloat, 0),
            (Format::Rg32Sfloat, 8),
            (Format::Rgba8Unorm, 16),
        ],
        used_locations: shaders.inputs,
        blend: Some(blend),
        ..PipelineDesc::new(
            shaders.vert,
            shaders.frag,
            &[&texture::LAYOUT, &gui_uniforms::LAYOUT],
        )
    };
    Pass::new(device, formats, &desc)
}

/// What UI quads are drawn with, and into what size.
pub struct Target<'a> {
    pub pipelines: &'a UiPipelines,
    /// The GUI uniform blocks' set of the frame being recorded.
    pub gui_set: DescriptorSet,
    /// The frame's vertices and the indices.
    pub vertices: crate::gfx::vulkan::ui_vertices::Bound,
    /// The size of what is drawn into, in pixels.
    pub extent: vk::Extent2D,
}

/// Records `calls` into the open pass, in GUI coordinates spanning
/// `ui_size`; `set_of` gives a texture's set.
pub fn record(
    pass: &mut InPass<'_, '_>,
    target: &Target,
    ui_size: (f32, f32),
    calls: &[crate::gfx::quad::DrawCall],
    full_scissor: vk::Rect2D,
    set_of: impl Fn(crate::gfx::TextureId) -> DescriptorSet,
) {
    if calls.is_empty() {
        return;
    }
    let ui = target.pipelines;
    let push = [ui_size.0, ui_size.1];
    let bind = |in_pass: &mut InPass<'_, '_>, p: &Pass| {
        in_pass.bind_pipeline(p.pipeline);
        in_pass.push_constants(
            p.layout,
            PUSH_STAGES,
            0,
            super::push_constant_bytes(&push, PUSH_CONSTANT_SIZE),
        );
    };
    let mut applied = (Program::Sprite, BlendMode::Alpha);
    bind(pass, ui.pass(applied.0, applied.1));
    let bound = target.vertices;
    pass.bind_vertex_buffers(0, &[(bound.vertices, bound.offset)]);
    pass.bind_index_buffer(bound.indices, 0, vk::IndexType::UINT32);
    let graphics = vk::PipelineBindPoint::GRAPHICS;
    pass.bind_descriptor_sets(graphics, ui.layout(), 1, &[target.gui_set], &[]);

    let scale_x = target.extent.width.nearest_as::<f32>() / ui_size.0;
    let scale_y = target.extent.height.nearest_as::<f32>() / ui_size.1;
    let mut applied_scissor = full_scissor;
    pass.set_scissor(0, &[full_scissor]);
    for call in calls {
        let wanted = match call.scissor {
            Some(rect) => scissor_pixels(rect, (scale_x, scale_y), target.extent),
            None => full_scissor,
        };
        if wanted != applied_scissor {
            pass.set_scissor(0, &[wanted]);
            applied_scissor = wanted;
        }
        let wanted_pipeline = (call.program, call.blend);
        if wanted_pipeline != applied {
            let (from, to) = (
                ui.pass(applied.0, applied.1),
                ui.pass(call.program, call.blend),
            );
            if from.pipeline != to.pipeline {
                bind(pass, to);
            }
            applied = wanted_pipeline;
        }
        pass.bind_descriptor_sets(graphics, ui.layout(), 0, &[set_of(call.texture)], &[]);
        pass.draw_indexed(call.count, 1, call.first, 0, 0);
    }
}

/// A GUI scissor `[x, y, w, h]` in pixels, cut to `extent`: Vulkan allows no negative offset.
fn scissor_pixels([x, y, w, h]: [f32; 4], scale: (f32, f32), extent: vk::Extent2D) -> vk::Rect2D {
    let span = |start: f32, len: f32, scale: f32, max: u32| {
        let from = (start * scale).round().saturating_as::<i64>();
        let to = from + (len * scale).round().max(0.0).saturating_as::<i64>();
        let (from, to) = (from.clamp(0, max.into()), to.clamp(0, max.into()));
        (from.wrapping_as::<i32>(), (to - from).wrapping_as::<u32>())
    };
    let (x, width) = span(x, w, scale.0, extent.width);
    let (y, height) = span(y, h, scale.1, extent.height);
    vk::Rect2D {
        offset: vk::Offset2D { x, y },
        extent: vk::Extent2D { width, height },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scissors_off_the_edge_keep_their_pixels_on_screen() {
        let extent = vk::Extent2D {
            width: 800,
            height: 600,
        };
        let rect = |x, y, width, height| vk::Rect2D {
            offset: vk::Offset2D { x, y },
            extent: vk::Extent2D { width, height },
        };
        assert_eq!(
            scissor_pixels([10.0, 20.0, 30.0, 40.0], (2.0, 2.0), extent),
            rect(20, 40, 60, 80)
        );
        assert_eq!(
            scissor_pixels([-10.0, -5.0, 30.0, 40.0], (2.0, 2.0), extent),
            rect(0, 0, 40, 70)
        );
        assert_eq!(
            scissor_pixels([390.0, 290.0, 30.0, 40.0], (2.0, 2.0), extent),
            rect(780, 580, 20, 20)
        );
        assert_eq!(
            scissor_pixels([-50.0, 0.0, 20.0, -3.0], (2.0, 2.0), extent),
            rect(0, 0, 0, 0)
        );
    }
}
