//! A pack's gbuffers programs as pipelines for Melon's draws: which
//! gbuffers name draws what (`slot`), and each program's pipeline per
//! draw category and kind of vertex data, in Melon's world layout with the
//! pack's sets after it (`prelude.rs`).
//!
//! The state is vanilla's per category (`pipeline::world::mode_parts`),
//! the depth test turned around: the pack's depth is GL's, nearer is
//! smaller, cleared to 1.

use std::collections::HashMap;

use ash::vk;
use majestix_vk::{
    DepthBias, DepthTest, DescriptorSetLayout, Device, Graphics, Pipeline, PipelineCache,
    PipelineLayout, Shader, Spirv,
};
use melon_shaderpack::ir::Program;

use super::format::Numeric;
use super::prelude::DrawKind;
use crate::RenderLayer;
use crate::pipeline::world::{Mode, PUSH_CONSTANT_SIZE, PUSH_STAGES, mode_bias, mode_parts};
use melon_shaderpack::ir::Switch;
use miraculix::cast::Cast;

/// The first word of SPIR-V.
const MAGIC: u32 = 0x0723_0203;
/// The alpha test's reference where a category cuts out (vanilla's 0.1).
const CUTOUT: f32 = 0.1;

/// The gbuffers name drawing `mode` in `layer` (of block entities with
/// `block`); `None`: not drawn while a pack runs (particles, lines, weather, the glint and the overlays come
/// later).
pub(crate) fn gbuffers(layer: RenderLayer, mode: Mode, block: bool) -> Option<&'static str> {
    if block && layer == RenderLayer::Entities {
        return Some(match mode {
            Mode::Opaque | Mode::Text | Mode::Scrolled | Mode::EnergySwirl => "gbuffers_block",
            Mode::Translucent | Mode::EntityTranslucent => "gbuffers_block_translucent",
            _ => return None,
        });
    }
    Some(match (layer, mode) {
        (RenderLayer::Terrain, Mode::Solid) => "gbuffers_terrain_solid",
        (RenderLayer::Terrain, Mode::Opaque) => "gbuffers_terrain_cutout",
        (RenderLayer::Translucent, Mode::TranslucentTerrain) => "gbuffers_water",
        (RenderLayer::Sky, Mode::SkyDisc | Mode::SkyGlow) => "gbuffers_skybasic",
        (RenderLayer::Sky, Mode::Celestial) => "gbuffers_skytextured",
        (RenderLayer::Atmosphere, Mode::Clouds) => "gbuffers_clouds",
        (RenderLayer::Atmosphere, Mode::Weather) => "gbuffers_weather",
        (RenderLayer::Entities, Mode::Lightning) => "gbuffers_lightning",
        (RenderLayer::Entities, Mode::EntityTranslucent | Mode::Translucent) => {
            "gbuffers_entities_translucent"
        }
        (RenderLayer::Entities, Mode::Opaque | Mode::Text | Mode::Scrolled | Mode::EnergySwirl) => {
            "gbuffers_entities"
        }
        (RenderLayer::Hand, Mode::EntityTranslucent | Mode::Translucent) => "gbuffers_hand_water",
        (RenderLayer::Hand, Mode::Opaque | Mode::Text | Mode::Scrolled | Mode::EnergySwirl) => {
            "gbuffers_hand"
        }
        (RenderLayer::Particles, Mode::Opaque) => "gbuffers_particles",
        (RenderLayer::Particles, Mode::Translucent) => "gbuffers_particles_translucent",
        _ => return None,
    })
}

/// The format's `renderStage` for a draw of `mode` in `layer` (of block
/// entities with `block`), by its documented value
/// (`melon_shaderpack::macros::RENDER_STAGES`); the sky's parts are set
/// apart ([`sky_stage`]).
pub(crate) fn render_stage(layer: RenderLayer, mode: Mode, block: bool) -> i32 {
    match (layer, mode) {
        (RenderLayer::Terrain, Mode::Solid) => 8,
        (RenderLayer::Terrain, _) => 10,
        (RenderLayer::Translucent, _) => 17,
        (RenderLayer::Entities, _) if block => 12,
        (RenderLayer::Entities, _) => 11,
        (RenderLayer::Crumbling, _) => 13,
        (RenderLayer::Hand, Mode::Translucent | Mode::EntityTranslucent) => 23,
        (RenderLayer::Hand, _) => 16,
        (RenderLayer::Particles, _) => 19,
        (RenderLayer::Atmosphere, Mode::Weather) => 21,
        (RenderLayer::Atmosphere, _) => 20,
        (RenderLayer::Sky, _) => 1,
        _ => 0,
    }
}

/// `renderStage` of a part of the sky.
pub(crate) fn sky_stage(part: crate::SkyPart) -> i32 {
    use crate::SkyPart;
    match part {
        SkyPart::Sky => 1,
        SkyPart::Sunset => 2,
        SkyPart::Custom => 3,
        SkyPart::Sun => 4,
        SkyPart::Moon => 5,
        SkyPart::Stars => 6,
        SkyPart::Void => 7,
    }
}

/// The shadow program drawing `mode` in `layer` (of block entities with
/// `block`) into the shadow map; `None`: it casts no shadow.
pub(crate) fn shadow(layer: RenderLayer, mode: Mode, block: bool) -> Option<&'static str> {
    let entity = matches!(
        mode,
        Mode::Opaque
            | Mode::Text
            | Mode::Scrolled
            | Mode::EnergySwirl
            | Mode::Translucent
            | Mode::EntityTranslucent
    );
    Some(match (layer, mode) {
        (RenderLayer::Entities, _) if block && entity => "shadow_block",
        (RenderLayer::Entities, _) if entity => "shadow_entities",
        (RenderLayer::Terrain, Mode::Solid) => "shadow_solid",
        (RenderLayer::Terrain, Mode::Opaque) => "shadow_cutout",
        (RenderLayer::Translucent, Mode::TranslucentTerrain) => "shadow_water",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `blend.*` values: four factors or `off`.
    #[test]
    fn blend_lines() {
        let Some(PackBlend::Factors(set)) =
            parse_blend("SRC_ALPHA ONE_MINUS_SRC_ALPHA ONE_MINUS_DST_ALPHA ONE")
        else {
            panic!("four factors");
        };
        assert_eq!(set.src_color_blend_factor, vk::BlendFactor::SRC_ALPHA);
        assert_eq!(
            set.src_alpha_blend_factor,
            vk::BlendFactor::ONE_MINUS_DST_ALPHA
        );
        assert_eq!(set.dst_alpha_blend_factor, vk::BlendFactor::ONE);
        assert!(matches!(parse_blend("off"), Some(PackBlend::Off)));
        assert!(parse_blend("ONE ONE").is_none());
        assert!(parse_blend("ONE ONE ONE MAYBE").is_none());
    }

    /// The world casts shadows through the shadow programs; the sky, the
    /// hand and particles don't.
    #[test]
    fn shadows_by_layer() {
        assert_eq!(
            shadow(RenderLayer::Terrain, Mode::Opaque, false),
            Some("shadow_cutout")
        );
        assert_eq!(
            shadow(RenderLayer::Entities, Mode::Opaque, true),
            Some("shadow_block")
        );
        assert_eq!(
            shadow(RenderLayer::Entities, Mode::EntityTranslucent, false),
            Some("shadow_entities")
        );
        assert_eq!(shadow(RenderLayer::Sky, Mode::SkyDisc, false), None);
        assert_eq!(shadow(RenderLayer::Hand, Mode::Opaque, false), None);
        assert_eq!(shadow(RenderLayer::Entities, Mode::Lightning, false), None);
    }

    /// `renderStage` by the documented values: the sun 4, stars 6,
    /// cutout terrain 10, block entities 12, rain 21.
    #[test]
    fn render_stages_by_draw() {
        use melon_shaderpack::macros::RENDER_STAGES;
        let named = |stage: i32| RENDER_STAGES[stage.wrapping_as::<usize>()];
        assert_eq!(named(sky_stage(crate::SkyPart::Sun)), "SUN");
        assert_eq!(named(sky_stage(crate::SkyPart::Stars)), "STARS");
        assert_eq!(named(sky_stage(crate::SkyPart::Void)), "VOID");
        let stage = |layer, mode, block| named(render_stage(layer, mode, block));
        assert_eq!(
            stage(RenderLayer::Terrain, Mode::Opaque, false),
            "TERRAIN_CUTOUT"
        );
        assert_eq!(
            stage(RenderLayer::Entities, Mode::Opaque, true),
            "BLOCK_ENTITIES"
        );
        assert_eq!(
            stage(RenderLayer::Atmosphere, Mode::Weather, false),
            "RAIN_SNOW"
        );
        assert_eq!(
            stage(RenderLayer::Translucent, Mode::TranslucentTerrain, false),
            "TERRAIN_TRANSLUCENT"
        );
    }

    /// Block entities draw through `gbuffers_block` (its translucent one
    /// after the deferred passes); other entities as before.
    #[test]
    fn block_entities_take_gbuffers_block() {
        let entities = RenderLayer::Entities;
        assert_eq!(
            gbuffers(entities, Mode::Opaque, true),
            Some("gbuffers_block")
        );
        assert_eq!(
            gbuffers(entities, Mode::EntityTranslucent, true),
            Some("gbuffers_block_translucent")
        );
        assert_eq!(
            gbuffers(entities, Mode::Opaque, false),
            Some("gbuffers_entities")
        );
        assert!(SLOTS.contains(&(entities, Mode::Opaque, DrawKind::Models, true)));
    }
}

/// Every draw Melon makes in a pack's world: its layer, category and kind.
pub(crate) const SLOTS: [(RenderLayer, Mode, DrawKind, bool); 33] = {
    use DrawKind as K;
    use Mode as M;
    use RenderLayer as L;
    [
        (L::Terrain, M::Solid, K::Terrain, false),
        (L::Terrain, M::Solid, K::TerrainMulti, false),
        (L::Terrain, M::Solid, K::Blocks, false),
        (L::Terrain, M::Opaque, K::Terrain, false),
        (L::Terrain, M::Opaque, K::TerrainMulti, false),
        (L::Terrain, M::Opaque, K::Blocks, false),
        (L::Translucent, M::TranslucentTerrain, K::Blocks, false),
        (L::Translucent, M::TranslucentTerrain, K::BlocksMulti, false),
        (L::Translucent, M::TranslucentTerrain, K::Compact, false),
        (L::Sky, M::SkyDisc, K::Models, false),
        (L::Sky, M::SkyGlow, K::Models, false),
        (L::Sky, M::Celestial, K::Models, false),
        (L::Atmosphere, M::Clouds, K::Models, false),
        (L::Atmosphere, M::Weather, K::Weather, false),
        (L::Entities, M::Opaque, K::Models, false),
        (L::Entities, M::Text, K::Models, false),
        (L::Entities, M::Scrolled, K::Models, false),
        (L::Entities, M::EnergySwirl, K::Models, false),
        (L::Entities, M::Lightning, K::Models, false),
        (L::Entities, M::EntityTranslucent, K::Models, false),
        (L::Entities, M::Translucent, K::Models, false),
        (L::Hand, M::Opaque, K::Hand, false),
        (L::Hand, M::Text, K::Hand, false),
        (L::Hand, M::Scrolled, K::Hand, false),
        (L::Hand, M::EnergySwirl, K::Hand, false),
        (L::Hand, M::EntityTranslucent, K::Hand, false),
        (L::Hand, M::Translucent, K::Hand, false),
        (L::Particles, M::Opaque, K::Particles, false),
        (L::Particles, M::Translucent, K::Particles, false),
        (L::Entities, M::Opaque, K::Models, true),
        (L::Entities, M::Text, K::Models, true),
        (L::Entities, M::Translucent, K::Models, true),
        (L::Entities, M::EntityTranslucent, K::Models, true),
    ]
};

/// A geometry pipeline's key: its program, kind, category, and the pass
/// it draws in ([`super::gbuffers::OPAQUE`], `TRANSLUCENT`, `SHADOW`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Key {
    pub program: usize,
    pub kind: DrawKind,
    pub mode: Mode,
    pub phase: usize,
}

/// The alpha test a category's pipeline sets (`-1`: none).
fn alpha_reference(mode: Mode) -> f32 {
    match mode {
        Mode::Opaque
        | Mode::Text
        | Mode::EntityTranslucent
        | Mode::Translucent
        | Mode::Scrolled => CUTOUT,
        _ => -1.0,
    }
}

/// Vanilla's reversed depth test as the pack's: nearer is smaller.
fn forward(op: vk::CompareOp) -> vk::CompareOp {
    match op {
        vk::CompareOp::GREATER_OR_EQUAL => vk::CompareOp::LESS_OR_EQUAL,
        vk::CompareOp::GREATER => vk::CompareOp::LESS,
        vk::CompareOp::LESS_OR_EQUAL => vk::CompareOp::GREATER_OR_EQUAL,
        vk::CompareOp::LESS => vk::CompareOp::GREATER,
        other => other,
    }
}

/// One attachment of a gbuffers pass: its format's texels, and whether it
/// blends.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Attachment {
    pub buffer: u32,
    pub numeric: Numeric,
    pub blends: bool,
}

/// What a geometry pipeline is built from.
pub(crate) struct Build<'a> {
    pub device: &'a Device,
    pub pass: &'a majestix_vk::Pass,
    pub layout: PipelineLayout,
    pub program: &'a Program,
    /// The pass's attachments; the program writes its targets'.
    pub attachments: &'a [Attachment],
    pub cache: Option<PipelineCache>,
    /// shaders.properties, for `blend.*`, `alphaTest.*` and `rain.depth`.
    pub pack: &'a melon_shaderpack::ir::CompiledPack,
}

/// A GL blend factor's name as Vulkan's.
fn blend_factor(name: &str) -> Option<vk::BlendFactor> {
    use vk::BlendFactor as F;
    Some(match name {
        "ZERO" => F::ZERO,
        "ONE" => F::ONE,
        "SRC_COLOR" => F::SRC_COLOR,
        "ONE_MINUS_SRC_COLOR" => F::ONE_MINUS_SRC_COLOR,
        "DST_COLOR" => F::DST_COLOR,
        "ONE_MINUS_DST_COLOR" => F::ONE_MINUS_DST_COLOR,
        "SRC_ALPHA" => F::SRC_ALPHA,
        "ONE_MINUS_SRC_ALPHA" => F::ONE_MINUS_SRC_ALPHA,
        "DST_ALPHA" => F::DST_ALPHA,
        "ONE_MINUS_DST_ALPHA" => F::ONE_MINUS_DST_ALPHA,
        "SRC_ALPHA_SATURATE" => F::SRC_ALPHA_SATURATE,
        _ => return None,
    })
}

/// A `blend.*` value.
#[derive(Clone, Copy)]
pub(crate) enum PackBlend {
    Off,
    /// The four factors (colour source and destination, alpha source and
    /// destination), added.
    Factors(vk::PipelineColorBlendAttachmentState),
}

/// A `blend.*` value; `None`: not one.
pub(crate) fn parse_blend(text: &str) -> Option<PackBlend> {
    let words: Vec<&str> = text.split_whitespace().collect();
    match words.as_slice() {
        ["off"] => Some(PackBlend::Off),
        [src, dst, src_alpha, dst_alpha] => {
            Some(PackBlend::Factors(vk::PipelineColorBlendAttachmentState {
                blend_enable: vk::TRUE,
                src_color_blend_factor: blend_factor(src)?,
                dst_color_blend_factor: blend_factor(dst)?,
                color_blend_op: vk::BlendOp::ADD,
                src_alpha_blend_factor: blend_factor(src_alpha)?,
                dst_alpha_blend_factor: blend_factor(dst_alpha)?,
                alpha_blend_op: vk::BlendOp::ADD,
                color_write_mask: vk::ColorComponentFlags::RGBA,
            }))
        }
        _ => None,
    }
}

/// The blend the pack sets for `program` writing `buffer` (named
/// `prefix<buffer>`): `blend.<program>.<buffer>=`, else `blend.<program>=`;
/// `None` where it sets none.
fn pack_blend(
    pack: &melon_shaderpack::ir::CompiledPack,
    program: &str,
    (prefix, buffer): (&str, u32),
) -> Option<PackBlend> {
    [
        format!("blend.{program}.{prefix}{buffer}"),
        format!("blend.{program}"),
    ]
    .iter()
    .find_map(|key| parse_blend(pack.property(key)?))
}

/// A `ParticleQuad` an instance at binding 1, as the vanilla particles
/// take it: the attributes of `read`.
fn particle_input(
    read: &[u32],
) -> (
    Vec<vk::VertexInputBindingDescription>,
    Vec<vk::VertexInputAttributeDescription>,
) {
    use melon_world::particle::mesh::ParticleQuad;
    let axes = (std::mem::offset_of!(ParticleQuad, axes)).wrapping_as::<u32>();
    let mut attributes: Vec<vk::VertexInputAttributeDescription> = [
        (vk::Format::R32G32B32_SFLOAT, 0),
        (vk::Format::R16G16B16A16_SFLOAT, axes),
        (vk::Format::R16G16_SFLOAT, axes + 8),
        (
            vk::Format::R16G16B16A16_UNORM,
            (std::mem::offset_of!(ParticleQuad, uv)).wrapping_as::<u32>(),
        ),
        (
            vk::Format::R8G8B8A8_UNORM,
            (std::mem::offset_of!(ParticleQuad, color)).wrapping_as::<u32>(),
        ),
        (
            vk::Format::R8G8_UINT,
            (std::mem::offset_of!(ParticleQuad, light)).wrapping_as::<u32>(),
        ),
    ]
    .into_iter()
    .zip(0u32..)
    .map(
        |((format, offset), location)| vk::VertexInputAttributeDescription {
            location,
            binding: 1,
            format,
            offset,
        },
    )
    .collect();
    attributes.retain(|a| read.contains(&a.location));
    if attributes.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let binding = vk::VertexInputBindingDescription {
        binding: 1,
        stride: (std::mem::size_of::<ParticleQuad>()).wrapping_as::<u32>(),
        input_rate: vk::VertexInputRate::INSTANCE,
    };
    (vec![binding], attributes)
}

/// Rain and snow as `weather.vert` takes them: the template's
/// `WorldVertex`es at binding 0 (streak, texel, corner), a piece of two
/// `WorldVertex`es an instance at binding 1 (place, size, light and fade;
/// top, offsets, repeat), and the piece's light levels; the attributes
/// of `read`.
fn weather_input(
    read: &[u32],
) -> (
    Vec<vk::VertexInputBindingDescription>,
    Vec<vk::VertexInputAttributeDescription>,
) {
    use melon_world::mesh::WorldVertex;
    let size = (std::mem::size_of::<WorldVertex>()).wrapping_as::<u32>();
    let uv = (std::mem::offset_of!(WorldVertex, uv)).wrapping_as::<u32>();
    let color = (std::mem::offset_of!(WorldVertex, color)).wrapping_as::<u32>();
    let light = (std::mem::offset_of!(WorldVertex, light)).wrapping_as::<u32>();
    let attribute = |location, binding, format, offset| vk::VertexInputAttributeDescription {
        location,
        binding,
        format,
        offset,
    };
    let mut attributes = vec![
        attribute(0, 0, vk::Format::R32G32B32_SFLOAT, 0),
        attribute(1, 0, vk::Format::R32G32_SFLOAT, uv),
        attribute(3, 0, vk::Format::R8G8_UINT, light),
        attribute(4, 1, vk::Format::R32G32B32_SFLOAT, 0),
        attribute(5, 1, vk::Format::R32G32_SFLOAT, uv),
        attribute(6, 1, vk::Format::R8G8B8A8_UNORM, color),
        attribute(7, 1, vk::Format::R32G32B32_SFLOAT, size),
        attribute(8, 1, vk::Format::R32G32_SFLOAT, size + uv),
        attribute(9, 1, vk::Format::R8G8_UINT, light),
    ];
    attributes.retain(|a| read.contains(&a.location));
    let bindings = [
        (0, size, vk::VertexInputRate::VERTEX),
        (1, 2 * size, vk::VertexInputRate::INSTANCE),
    ]
    .into_iter()
    .filter(|&(binding, _, _)| attributes.iter().any(|a| a.binding == binding))
    .map(
        |(binding, stride, input_rate)| vk::VertexInputBindingDescription {
            binding,
            stride,
            input_rate,
        },
    )
    .collect();
    (bindings, attributes)
}

/// The locations a vertex stage's SPIR-V reads inputs at: its `Input`
/// variables' `Location` decorations (what the compiler left of the
/// prelude's attributes).
fn input_locations(words: &[u32]) -> Vec<u32> {
    const DECORATE: u32 = 71;
    const VARIABLE: u32 = 59;
    const LOCATION: u32 = 30;
    const INPUT: u32 = 1;
    let mut locations = HashMap::new();
    let mut inputs = Vec::new();
    let mut at = 5;
    while at < words.len() {
        let count = (words[at] >> 16) as usize;
        let op = words[at] & 0xFFFF;
        if count == 0 || at + count > words.len() {
            break;
        }
        match op {
            DECORATE if count >= 4 && words[at + 2] == LOCATION => {
                locations.insert(words[at + 1], words[at + 3]);
            }
            VARIABLE if count >= 4 && words[at + 3] == INPUT => inputs.push(words[at + 2]),
            _ => {}
        }
        at += count;
    }
    let mut out: Vec<u32> = inputs
        .iter()
        .filter_map(|id| locations.get(id).copied())
        .collect();
    out.sort_unstable();
    out
}

/// The `WorldVertex` attributes `kind` has for a vertex stage reading
/// `read` of them.
fn vertex_input(
    kind: DrawKind,
    read: &[u32],
) -> (
    Vec<vk::VertexInputBindingDescription>,
    Vec<vk::VertexInputAttributeDescription>,
) {
    use melon_world::mesh::WorldVertex;
    if kind == DrawKind::Particles {
        return particle_input(read);
    }
    if kind == DrawKind::Weather {
        return weather_input(read);
    }
    if !kind.vertex_input() {
        return (Vec::new(), Vec::new());
    }
    let binding = vk::VertexInputBindingDescription {
        binding: 0,
        stride: (std::mem::size_of::<WorldVertex>()).wrapping_as::<u32>(),
        input_rate: vk::VertexInputRate::VERTEX,
    };
    let attribute = |location, format, offset: usize| vk::VertexInputAttributeDescription {
        location,
        binding: 0,
        format,
        offset: offset.wrapping_as::<u32>(),
    };
    let mut attributes = vec![
        attribute(0, vk::Format::R32G32B32_SFLOAT, 0),
        attribute(
            1,
            vk::Format::R32G32_SFLOAT,
            std::mem::offset_of!(WorldVertex, uv),
        ),
        attribute(
            2,
            vk::Format::R8G8B8A8_UNORM,
            std::mem::offset_of!(WorldVertex, color),
        ),
        attribute(
            3,
            vk::Format::R8G8_UINT,
            std::mem::offset_of!(WorldVertex, light),
        ),
    ];
    attributes.push(attribute(
        4,
        vk::Format::R8_UINT,
        std::mem::offset_of!(WorldVertex, face),
    ));
    attributes.push(attribute(
        5,
        vk::Format::R8_UINT,
        std::mem::offset_of!(WorldVertex, block_id),
    ));
    attributes.retain(|a| read.contains(&a.location));
    if attributes.is_empty() {
        return (Vec::new(), Vec::new());
    }
    (vec![binding], attributes)
}

/// The pipeline of `key` (`key.program` is `build.program`).
pub(crate) fn pipeline(build: &Build<'_>, key: Key) -> anyhow::Result<Pipeline> {
    let program = build.program;
    let vertex = program
        .vertex_for(key.kind.name())
        .ok_or_else(|| anyhow::anyhow!("{}: no {} stage", program.name, key.kind.name()))?;
    let shadow = key.phase == super::gbuffers::SHADOW;
    let late = key.phase == super::gbuffers::TRANSLUCENT;
    let fragment = if late && !program.fragment_translucent.is_empty() {
        &program.fragment_translucent
    } else {
        &program.fragment
    };
    for (stage, words) in [("vertex", vertex), ("fragment", &fragment[..])] {
        anyhow::ensure!(
            words.first() == Some(&MAGIC),
            "{}: no {stage} SPIR-V",
            program.name
        );
    }
    let (cull, depth, blend) = mode_parts(key.mode);
    // `rain.depth=true`: rain and snow write depth.
    let rain_depth = key.mode == Mode::Weather && build.pack.switches().on(Switch::RainDepth);
    let depth = (depth.depth_test_enable != 0).then(|| DepthTest {
        write: depth.depth_write_enable != 0 || rain_depth,
        compare: forward(depth.depth_compare_op),
    });
    let targets = &program.targets;
    let blends: Vec<vk::PipelineColorBlendAttachmentState> = build
        .attachments
        .iter()
        .map(|a| {
            if !targets.contains(&a.buffer) {
                return vk::PipelineColorBlendAttachmentState::default()
                    .color_write_mask(vk::ColorComponentFlags::empty());
            }
            let off = vk::PipelineColorBlendAttachmentState {
                blend_enable: vk::FALSE,
                ..blend
            };
            if a.numeric.integer() || !a.blends {
                return off;
            }
            let prefix = if shadow { "shadowcolor" } else { "colortex" };
            match pack_blend(build.pack, &program.name, (prefix, a.buffer)) {
                Some(PackBlend::Factors(set)) => set,
                Some(PackBlend::Off) => off,
                // The shadow pass writes, as the format's default has it.
                None if shadow => off,
                None => blend,
            }
        })
        .collect();
    let (bindings, attributes) = vertex_input(key.kind, &input_locations(vertex));
    // SAFETY: shaderc's output for Vulkan 1.0 (`melon_shaderpack::compile`),
    // or the cache's copy of it, checked against its hash when read.
    let (vert, frag) = unsafe {
        (
            Spirv::from_vec(vertex.to_vec()),
            Spirv::from_vec(fragment.clone()),
        )
    };
    let device = build.device;
    let vert = device.create_shader(&vert)?;
    let frag = match device.create_shader(&frag) {
        Ok(frag) => frag,
        Err(e) => {
            device.retire(vert);
            return Err(e.into());
        }
    };
    // `alphaTest.<program>` over the category's.
    let alpha = build
        .pack
        .alpha_test(&program.name)
        .unwrap_or_else(|| alpha_reference(key.mode));
    let constants = [(0, alpha.to_bits())];
    // The prelude's `_m_shadow`: the shadow camera's matrices.
    let vertex_constants: &[(u32, u32)] = if shadow { &[(1, 1)] } else { &[] };
    let mut desc = Graphics::new(
        build.layout,
        Shader::main(vert).with_constants(vertex_constants),
        Some(Shader::main(frag).with_constants(&constants)),
    );
    desc.bindings = &bindings;
    desc.attributes = &attributes;
    // Both sides cast a shadow.
    desc.cull = if shadow {
        vk::CullModeFlags::NONE
    } else {
        cull
    };
    // The pack's projection keeps GL's y: what Melon's draws wind
    // counter-clockwise on screen, the pack's wind clockwise.
    desc.front = vk::FrontFace::CLOCKWISE;
    desc.depth = depth;
    desc.depth_bias = mode_bias(key.mode).map(|(constant, slope)| DepthBias {
        constant: -constant,
        clamp: 0.0,
        slope: -slope,
    });
    desc.blend = &blends;
    desc.cache = build.cache;
    let pipeline = device.create_graphics_pipeline(build.pass, &desc);
    device.retire(vert);
    device.retire(frag);
    Ok(pipeline?)
}

/// The sets a geometry pipeline's layout has: Melon's world sets 0 to 4
/// (compact quads: their own sets 1 and 4), then the program's samplers
/// and the pack's uniforms.
pub(crate) struct WorldLayouts {
    pub texture: DescriptorSetLayout,
    pub table: DescriptorSetLayout,
    pub draws: DescriptorSetLayout,
    pub globals: DescriptorSetLayout,
    pub compact: (DescriptorSetLayout, DescriptorSetLayout),
}

impl WorldLayouts {
    /// Layouts defined as Melon's are, so Melon's sets bind with them.
    pub(crate) fn new(device: &Device) -> anyhow::Result<Self> {
        let mut made: Vec<DescriptorSetLayout> = Vec::new();
        let result = (|| -> anyhow::Result<Self> {
            let mut keep = |l: DescriptorSetLayout| {
                made.push(l);
                l
            };
            let texture = keep(melon_base::gfx::vulkan::texture::create_set_layout(device)?);
            let table = keep(crate::memory::quad_table::create_layout(device)?);
            let draws = keep(crate::cull::indirect::create_layout(device)?);
            let globals = keep(crate::memory::globals::create_layout(device)?);
            let (one, four) = crate::memory::compact::create_layouts(device)?;
            keep(one);
            keep(four);
            Ok(Self {
                texture,
                table,
                draws,
                globals,
                compact: (one, four),
            })
        })();
        if result.is_err() {
            for layout in made {
                device.retire(layout);
            }
        }
        result
    }

    /// A pipeline layout for `kind` with the program's `samplers` and the
    /// pack's `uniforms`.
    pub(crate) fn pipeline_layout(
        &self,
        device: &Device,
        kind: DrawKind,
        (samplers, uniforms): (DescriptorSetLayout, DescriptorSetLayout),
    ) -> anyhow::Result<PipelineLayout> {
        let (one, four) = if kind == DrawKind::Compact {
            self.compact
        } else {
            (self.table, self.table)
        };
        let sets = [
            self.texture,
            one,
            self.draws,
            self.globals,
            four,
            samplers,
            uniforms,
        ];
        Ok(device.create_pipeline_layout(
            &sets,
            &[vk::PushConstantRange {
                stage_flags: PUSH_STAGES,
                offset: 0,
                size: PUSH_CONSTANT_SIZE,
            }],
        )?)
    }

    pub(crate) fn retire(self, device: &Device) {
        for layout in [
            self.texture,
            self.table,
            self.draws,
            self.globals,
            self.compact.0,
            self.compact.1,
        ] {
            device.retire(layout);
        }
    }
}
