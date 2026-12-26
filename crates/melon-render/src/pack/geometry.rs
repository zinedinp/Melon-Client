//! A pack's gbuffers programs as pipelines for Melon's draws: which
//! gbuffers name draws what (`slot`), and each program's pipeline per
//! draw category and kind of vertex data, in Melon's world layout with the
//! pack's sets after it (`prelude.rs`).
//!
//! The state is vanilla's per category (`pipeline::world::mode_parts`),
//! the depth test turned around: the pack's depth is GL's, nearer is
//! smaller, cleared to 1.

use std::collections::HashMap;

use majestix_core::backend::{Backend, Device as _, Graphics, Shader};
use majestix_core::desc::{
    Blend, BlendComponent, BlendOp, ColorMask, ColorTarget, Compare, Constant, Cull, DepthBias,
    DepthTest, Factor, Format, FrontFace, LayoutEntry, Rate, VertexAttribute, VertexBinding,
};
use melon_shaderpack::ir::Program;

use super::ShaderCode;
use super::format::Numeric;
use super::gbuffers::PhasePass;
use super::prelude::DrawKind;
use crate::RenderLayer;
use crate::pipeline::world::{Mode, PUSH_CONSTANT_SIZE, mode_bias, mode_parts};
use melon_shaderpack::ir::{AlphaTest, Switch};
use miraculix::cast::Cast;

/// The alpha test's reference where a category cuts out (vanilla's 0.1).
const CUTOUT: f32 = 0.1;

/// The gbuffers name drawing `mode` in `layer` (of block entities with
/// `block`); `None`: not drawn while a pack runs (the glint, the water
/// mask and the outline; the hand's lines come over the pack's image).
pub(crate) fn gbuffers(layer: RenderLayer, mode: Mode, block: bool) -> Option<&'static str> {
    // `gbuffers_line` (else `gbuffers_basic`): the block outline
    // and the debug gizmos; after the translucent terrain the outline of a
    // translucent block, into the later buffers.
    if is_line(mode) {
        return match layer {
            RenderLayer::Hand => None,
            RenderLayer::Translucent => Some("gbuffers_line_translucent"),
            _ => Some("gbuffers_line"),
        };
    }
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
        // Iris draws the world border through `gbuffers_textured`.
        (RenderLayer::Border, Mode::WorldBorder) => "gbuffers_textured",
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
        // The block breaking overlay (`ModelBakery.DESTROY_TYPES`).
        (RenderLayer::Crumbling, Mode::Crumbling) => "gbuffers_damagedblock",
        _ => return None,
    })
}

/// Whether `mode` draws [`DrawKind::Lines`].
pub(crate) const fn is_line(mode: Mode) -> bool {
    matches!(
        mode,
        Mode::Lines | Mode::LinesDepthBias | Mode::LinesTranslucent | Mode::LinesNoDepthWrite
    )
}

/// The format's `renderStage` for a draw of `mode` in `layer` (of block
/// entities with `block`), by its documented value
/// (`melon_shaderpack::macros::RENDER_STAGES`); the sky's parts are set
/// apart ([`sky_stage`]).
pub(crate) fn render_stage(layer: RenderLayer, mode: Mode, block: bool) -> i32 {
    match (layer, mode) {
        // `OUTLINE`, as Iris's lines.
        (_, mode) if is_line(mode) => 14,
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
        (RenderLayer::Border, _) => 22,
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
        assert_eq!(set.color.src, Factor::SrcAlpha);
        assert_eq!(set.alpha.src, Factor::OneMinusDstAlpha);
        assert_eq!(set.alpha.dst, Factor::One);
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
        assert_eq!(
            stage(RenderLayer::Crumbling, Mode::Crumbling, false),
            "DESTROY"
        );
    }

    /// The block breaking overlay through `gbuffers_damagedblock`, before
    /// the deferred passes; it casts no shadow.
    #[test]
    fn crumbling_takes_gbuffers_damagedblock() {
        let crumbling = RenderLayer::Crumbling;
        assert_eq!(
            gbuffers(crumbling, Mode::Crumbling, false),
            Some("gbuffers_damagedblock")
        );
        assert!(!melon_shaderpack::optifine::programs::translucent(
            "gbuffers_damagedblock"
        ));
        assert_eq!(shadow(crumbling, Mode::Crumbling, false), None);
        assert!(SLOTS.contains(&(crumbling, Mode::Crumbling, DrawKind::Models, false)));
    }

    /// Lines (the block outline, the gizmos) through `gbuffers_line` as
    /// `OUTLINE`, before the deferred passes, a translucent block's outline
    /// after them; the hand's come over the pack's image, and none casts a
    /// shadow.
    #[test]
    fn lines_take_gbuffers_line() {
        use melon_shaderpack::macros::RENDER_STAGES;
        let entities = RenderLayer::Entities;
        for mode in [Mode::Lines, Mode::LinesTranslucent, Mode::LinesNoDepthWrite] {
            assert_eq!(gbuffers(entities, mode, false), Some("gbuffers_line"));
            assert_eq!(shadow(entities, mode, false), None);
            assert!(SLOTS.contains(&(entities, mode, DrawKind::Lines, false)));
        }
        assert_eq!(gbuffers(RenderLayer::Hand, Mode::Lines, false), None);
        let stage = render_stage(entities, Mode::LinesDepthBias, false);
        assert_eq!(RENDER_STAGES[stage.wrapping_as::<usize>()], "OUTLINE");
        assert!(!melon_shaderpack::optifine::programs::translucent(
            "gbuffers_line"
        ));
        let after = gbuffers(RenderLayer::Translucent, Mode::LinesTranslucent, false);
        assert_eq!(after, Some("gbuffers_line_translucent"));
        assert!(after.is_some_and(melon_shaderpack::optifine::programs::translucent));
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
pub(crate) const SLOTS: [(RenderLayer, Mode, DrawKind, bool); 39] = {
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
        (L::Crumbling, M::Crumbling, K::Models, false),
        // Every style of line, with the entities (`record_models`).
        (L::Entities, M::Lines, K::Lines, false),
        (L::Entities, M::LinesDepthBias, K::Lines, false),
        (L::Entities, M::LinesTranslucent, K::Lines, false),
        (L::Entities, M::LinesNoDepthWrite, K::Lines, false),
        // `TranslucentAfterTerrain`, with the translucent terrain.
        (L::Translucent, M::LinesTranslucent, K::Lines, false),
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

/// The alpha test a category's pipeline sets.
fn alpha_reference(mode: Mode) -> AlphaTest {
    match mode {
        Mode::Opaque
        | Mode::Text
        | Mode::EntityTranslucent
        | Mode::Translucent
        | Mode::Scrolled => AlphaTest::greater(CUTOUT),
        _ => AlphaTest::OFF,
    }
}

/// Vanilla's reversed depth test as the pack's: nearer is smaller.
fn forward(op: Compare) -> Compare {
    match op {
        Compare::GreaterOrEqual => Compare::LessOrEqual,
        Compare::Greater => Compare::Less,
        Compare::LessOrEqual => Compare::GreaterOrEqual,
        Compare::Less => Compare::Greater,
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
    pub format: Format,
}

/// What a geometry pipeline is built from.
pub(crate) struct Build<'a, B: Backend> {
    pub device: &'a B::Device,
    /// The pass it draws in; the program writes its targets' attachments.
    pub phase: &'a PhasePass,
    /// The program's samplers' set layout.
    pub samplers: &'a [LayoutEntry],
    pub program: &'a Program,
    /// Makes the stages.
    pub code: ShaderCode<B>,
    /// shaders.properties, for `blend.*`, `alphaTest.*` and `rain.depth`.
    pub pack: &'a melon_shaderpack::ir::CompiledPack,
}

/// A GL blend factor's name as majestix's.
fn blend_factor(name: &str) -> Option<Factor> {
    use Factor as F;
    Some(match name {
        "ZERO" => F::Zero,
        "ONE" => F::One,
        "SRC_COLOR" => F::SrcColor,
        "ONE_MINUS_SRC_COLOR" => F::OneMinusSrcColor,
        "DST_COLOR" => F::DstColor,
        "ONE_MINUS_DST_COLOR" => F::OneMinusDstColor,
        "SRC_ALPHA" => F::SrcAlpha,
        "ONE_MINUS_SRC_ALPHA" => F::OneMinusSrcAlpha,
        "DST_ALPHA" => F::DstAlpha,
        "ONE_MINUS_DST_ALPHA" => F::OneMinusDstAlpha,
        "SRC_ALPHA_SATURATE" => F::SrcAlphaSaturate,
        _ => return None,
    })
}

/// A `blend.*` value.
#[derive(Clone, Copy)]
pub(crate) enum PackBlend {
    Off,
    /// The four factors (colour source and destination, alpha source and
    /// destination), added.
    Factors(Blend),
}

/// A `blend.*` value; `None`: not one.
pub(crate) fn parse_blend(text: &str) -> Option<PackBlend> {
    let words: Vec<&str> = text.split_whitespace().collect();
    match words.as_slice() {
        ["off"] => Some(PackBlend::Off),
        [src, dst, src_alpha, dst_alpha] => Some(PackBlend::Factors(Blend {
            color: BlendComponent {
                src: blend_factor(src)?,
                dst: blend_factor(dst)?,
                op: BlendOp::Add,
            },
            alpha: BlendComponent {
                src: blend_factor(src_alpha)?,
                dst: blend_factor(dst_alpha)?,
                op: BlendOp::Add,
            },
        })),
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

/// A vertex input: its bindings and attributes.
type Input = (Vec<VertexBinding>, Vec<VertexAttribute>);

/// A `ParticleQuad` an instance at binding 1, as the vanilla particles
/// take it: the attributes of `read`.
fn particle_input(read: &[u32]) -> Input {
    use melon_world::particle::mesh::ParticleQuad;
    let axes = (std::mem::offset_of!(ParticleQuad, axes)).wrapping_as::<u32>();
    let mut attributes: Vec<VertexAttribute> = [
        (Format::Rgb32Sfloat, 0),
        (Format::Rgba16Sfloat, axes),
        (Format::Rg16Sfloat, axes + 8),
        (
            Format::Rgba16Unorm,
            (std::mem::offset_of!(ParticleQuad, uv)).wrapping_as::<u32>(),
        ),
        (
            Format::Rgba8Unorm,
            (std::mem::offset_of!(ParticleQuad, color)).wrapping_as::<u32>(),
        ),
        (
            Format::Rg8Uint,
            (std::mem::offset_of!(ParticleQuad, light)).wrapping_as::<u32>(),
        ),
    ]
    .into_iter()
    .zip(0u32..)
    .map(|((format, offset), location)| VertexAttribute {
        location,
        binding: 1,
        format,
        offset,
    })
    .collect();
    attributes.retain(|a| read.contains(&a.location));
    if attributes.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let binding = VertexBinding {
        binding: 1,
        stride: (std::mem::size_of::<ParticleQuad>()).wrapping_as::<u32>(),
        rate: Rate::Instance,
    };
    (vec![binding], attributes)
}

/// A `LineSegment` an instance at binding 1, as `lines.vert` takes it: the
/// attributes of `read`.
fn line_input(read: &[u32]) -> Input {
    use melon_world::mesh::LineSegment;
    let offset = |at: usize| at.wrapping_as::<u32>();
    let mut attributes: Vec<VertexAttribute> = [
        (Format::Rgb32Sfloat, 0),
        (
            Format::Rgba8Unorm,
            offset(std::mem::offset_of!(LineSegment, color)),
        ),
        (
            Format::Rgb32Sfloat,
            offset(std::mem::offset_of!(LineSegment, b)),
        ),
        (
            Format::R16Uint,
            offset(std::mem::offset_of!(LineSegment, width)),
        ),
        (
            Format::R8Uint,
            offset(std::mem::offset_of!(LineSegment, point)),
        ),
    ]
    .into_iter()
    .zip(0u32..)
    .map(|((format, offset), location)| VertexAttribute {
        location,
        binding: 1,
        format,
        offset,
    })
    .collect();
    attributes.retain(|a| read.contains(&a.location));
    if attributes.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let binding = VertexBinding {
        binding: 1,
        stride: (std::mem::size_of::<LineSegment>()).wrapping_as::<u32>(),
        rate: Rate::Instance,
    };
    (vec![binding], attributes)
}

/// Rain and snow as `weather.vert` takes them: the template's
/// `WorldVertex`es at binding 0 (streak, texel, corner), a piece of two
/// `WorldVertex`es an instance at binding 1 (place, size, light and fade;
/// top, offsets, repeat), and the piece's light levels; the attributes
/// of `read`.
fn weather_input(read: &[u32]) -> Input {
    use melon_world::mesh::WorldVertex;
    let size = (std::mem::size_of::<WorldVertex>()).wrapping_as::<u32>();
    let uv = (std::mem::offset_of!(WorldVertex, uv)).wrapping_as::<u32>();
    let color = (std::mem::offset_of!(WorldVertex, color)).wrapping_as::<u32>();
    let light = (std::mem::offset_of!(WorldVertex, light)).wrapping_as::<u32>();
    let attribute = |location, binding, format, offset| VertexAttribute {
        location,
        binding,
        format,
        offset,
    };
    let mut attributes = vec![
        attribute(0, 0, Format::Rgb32Sfloat, 0),
        attribute(1, 0, Format::Rg32Sfloat, uv),
        attribute(3, 0, Format::Rg8Uint, light),
        attribute(4, 1, Format::Rgb32Sfloat, 0),
        attribute(5, 1, Format::Rg32Sfloat, uv),
        attribute(6, 1, Format::Rgba8Unorm, color),
        attribute(7, 1, Format::Rgb32Sfloat, size),
        attribute(8, 1, Format::Rg32Sfloat, size + uv),
        attribute(9, 1, Format::Rg8Uint, light),
    ];
    attributes.retain(|a| read.contains(&a.location));
    let bindings = [(0, size, Rate::Vertex), (1, 2 * size, Rate::Instance)]
        .into_iter()
        .filter(|&(binding, _, _)| attributes.iter().any(|a| a.binding == binding))
        .map(|(binding, stride, rate)| VertexBinding {
            binding,
            stride,
            rate,
        })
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
fn vertex_input(kind: DrawKind, read: &[u32]) -> Input {
    use melon_world::mesh::WorldVertex;
    if kind == DrawKind::Particles {
        return particle_input(read);
    }
    if kind == DrawKind::Weather {
        return weather_input(read);
    }
    if kind == DrawKind::Lines {
        return line_input(read);
    }
    if !kind.vertex_input() {
        return (Vec::new(), Vec::new());
    }
    let binding = VertexBinding {
        binding: 0,
        stride: (std::mem::size_of::<WorldVertex>()).wrapping_as::<u32>(),
        rate: Rate::Vertex,
    };
    let attribute = |location, format, offset: usize| VertexAttribute {
        location,
        binding: 0,
        format,
        offset: offset.wrapping_as::<u32>(),
    };
    let mut attributes = vec![
        attribute(0, Format::Rgb32Sfloat, 0),
        attribute(1, Format::Rg32Sfloat, std::mem::offset_of!(WorldVertex, uv)),
        attribute(
            2,
            Format::Rgba8Unorm,
            std::mem::offset_of!(WorldVertex, color),
        ),
        attribute(3, Format::Rg8Uint, std::mem::offset_of!(WorldVertex, light)),
        attribute(4, Format::R8Uint, std::mem::offset_of!(WorldVertex, face)),
        attribute(
            5,
            Format::R8Uint,
            std::mem::offset_of!(WorldVertex, block_id),
        ),
    ];
    attributes.retain(|a| read.contains(&a.location));
    if attributes.is_empty() {
        return (Vec::new(), Vec::new());
    }
    (vec![binding], attributes)
}

/// Each attachment's state: the category's blend (`blend`, writing
/// `mask`), unless the program leaves the attachment alone, its texels
/// don't blend or the pack sets its own.
fn blends<B: Backend>(
    build: &Build<'_, B>,
    (blend, mask): (Option<Blend>, ColorMask),
    shadow: bool,
) -> Vec<ColorTarget> {
    let program = build.program;
    let targets = &program.targets;
    build
        .phase
        .attachments
        .iter()
        .map(|a| {
            let target = |blend, mask| ColorTarget {
                format: a.format,
                blend,
                mask,
            };
            if !targets.contains(&a.buffer) {
                return target(None, ColorMask::NONE);
            }
            let off = target(None, mask);
            if a.numeric.integer() || !a.blends {
                return off;
            }
            let prefix = if shadow { "shadowcolor" } else { "colortex" };
            match pack_blend(build.pack, &program.name, (prefix, a.buffer)) {
                Some(PackBlend::Factors(set)) => target(Some(set), ColorMask::ALL),
                Some(PackBlend::Off) => off,
                // The shadow pass writes, as the format's default has it.
                None if shadow => off,
                None => target(blend, mask),
            }
        })
        .collect()
}

/// The SPIR-V of a geometry pipeline's stages, and their constants.
pub(crate) struct Stages<'a> {
    pub vertex: &'a [u32],
    pub fragment: &'a [u32],
    pub vertex_constants: &'static [(u32, Constant)],
    pub fragment_constants: [(u32, Constant); 3],
}

/// `key`'s stages of `program`; `None` when it has none for its draws.
pub(crate) fn stages<'a>(
    pack: &melon_shaderpack::ir::CompiledPack,
    program: &'a Program,
    key: Key,
) -> Option<Stages<'a>> {
    let shadow = key.phase == super::gbuffers::SHADOW;
    let late = key.phase == super::gbuffers::TRANSLUCENT;
    // `alphaTest.<program>` over the category's.
    let alpha = pack
        .alpha_test(&program.name)
        .unwrap_or_else(|| alpha_reference(key.mode));
    Some(Stages {
        vertex: program.vertex_for(key.kind.name())?,
        fragment: if late && !program.fragment_translucent.is_empty() {
            &program.fragment_translucent
        } else {
            &program.fragment
        },
        // The prelude's `_m_shadow`: the shadow camera's matrices.
        vertex_constants: if shadow {
            &[(1, Constant::Uint(1))]
        } else {
            &[]
        },
        // The fragment prelude's `_m_shadow` too: its matrices.
        fragment_constants: [
            (0, Constant::Float(alpha.reference)),
            (1, Constant::Uint(u32::from(shadow))),
            (2, Constant::Uint(alpha.func)),
        ],
    })
}

/// The pipeline of `key` (`key.program` is `build.program`).
pub(crate) fn pipeline<B: Backend>(build: &Build<'_, B>, key: Key) -> anyhow::Result<B::Pipeline> {
    let program = build.program;
    let stages = stages(build.pack, program, key)
        .ok_or_else(|| anyhow::anyhow!("{}: no {} stage", program.name, key.kind.name()))?;
    let shadow = key.phase == super::gbuffers::SHADOW;
    let vert = (build.code)(stages.vertex)
        .map_err(|e| anyhow::anyhow!("{}: vertex: {e:#}", program.name))?;
    let frag = (build.code)(stages.fragment)
        .map_err(|e| anyhow::anyhow!("{}: fragment: {e:#}", program.name))?;
    let (cull, depth, blend, mask) = mode_parts(key.mode);
    // `rain.depth=true`: rain and snow write depth.
    let rain_depth = key.mode == Mode::Weather && build.pack.switches().on(Switch::RainDepth);
    let depth = depth.map(|d| DepthTest {
        write: d.write || rain_depth,
        compare: forward(d.compare),
    });
    let colors = blends(build, (blend, mask), shadow);
    let (bindings, attributes) = vertex_input(key.kind, &input_locations(stages.vertex));
    let sets = world_sets(key.kind, build.samplers);
    let made = build.device.create_graphics_pipeline(&Graphics {
        sets: &sets,
        push: PUSH_CONSTANT_SIZE,
        vertex_bindings: &bindings,
        vertex_attributes: &attributes,
        // Both sides cast a shadow.
        cull: if shadow { Cull::None } else { cull },
        // The pack's projection keeps GL's y: what Melon's draws wind
        // counter-clockwise on screen, the pack's wind clockwise.
        front_face: FrontFace::Clockwise,
        depth,
        depth_bias: mode_bias(key.mode).map(|(constant, slope)| DepthBias {
            constant: -constant,
            slope: -slope,
            clamp: 0.0,
        }),
        colors: &colors,
        depth_format: Some(build.phase.depth),
        ..Graphics::new(
            Shader::new(&*vert).with_constants(stages.vertex_constants),
            Some(Shader::new(&*frag).with_constants(&stages.fragment_constants)),
        )
    })?;
    Ok(made)
}

/// The sets a geometry pipeline's layout has: Melon's world sets 0 to 4
/// (compact quads: their own sets 1 and 4), then the program's
/// `samplers` and the pack's uniforms; defined as Melon's are, so Melon's
/// sets bind with them.
pub(crate) fn world_sets(kind: DrawKind, samplers: &[LayoutEntry]) -> [&[LayoutEntry]; 7] {
    let (one, four): (&[LayoutEntry], &[LayoutEntry]) = if kind == DrawKind::Compact {
        (
            &crate::memory::compact::TABLES_LAYOUT,
            &crate::memory::compact::MESHES_LAYOUT,
        )
    } else {
        (
            &crate::memory::quad_table::LAYOUT,
            &crate::memory::quad_table::LAYOUT,
        )
    };
    [
        &melon_base::gfx::texture::LAYOUT,
        one,
        &crate::cull::indirect::LAYOUT,
        &crate::memory::globals::LAYOUT,
        four,
        samplers,
        &super::uniforms::LAYOUT,
    ]
}
