//! 3D pass: terrain, fluids, entities and the sky bodies, depth-tested.

use ash::vk;

use super::{Pass, PipelineDesc};
use majestix_vk::{DescriptorSetLayout, Spirv};
use melon_world::mesh::WorldVertex as Vertex;
use melon_world::mesh::{LineSegment, TerrainQuad};
use melon_world::particle::mesh::ParticleQuad;
use miraculix::cast::Cast;

const VERT_SPV: Spirv = melon_base::built_shader!("world.vert");
const INDIRECT_VERT_SPV: Spirv = melon_base::built_shader!("world_indirect.vert");
const WEATHER_VERT_SPV: Spirv = melon_base::built_shader!("weather.vert");
const LINES_VERT_SPV: Spirv = melon_base::built_shader!("lines.vert");
const PARTICLE_VERT_SPV: Spirv = melon_base::built_shader!("particle.vert");
const TERRAIN_VERT_SPV: Spirv = melon_base::built_shader!("terrain.vert");
const TRANSLUCENT_VERT_SPV: Spirv = melon_base::built_shader!("translucent.vert");
const TERRAIN_INDIRECT_VERT_SPV: Spirv = melon_base::built_shader!("terrain_indirect.vert");
const FRAG_SPV: Spirv = melon_base::built_shader!("world.frag");
const SCROLL_FRAG_SPV: Spirv = melon_base::built_shader!("world_scroll.frag");
const SKY_DISC_VERT_SPV: Spirv = melon_base::built_shader!("skydisc.vert");
const SKY_DISC_FRAG_SPV: Spirv = melon_base::built_shader!("skydisc.frag");
const CELESTIAL_FRAG_SPV: Spirv = melon_base::built_shader!("world_celestial.frag");
const LIGHTNING_FRAG_SPV: Spirv = melon_base::built_shader!("world_lightning.frag");
const SKY_GLOW_FRAG_SPV: Spirv = melon_base::built_shader!("world_sky_glow.frag");
/// `world.frag` without `discard`.
const SOLID_FRAG_SPV: Spirv = melon_base::built_shader!("world_solid.frag");
const CUTOUT_TERRAIN_FRAG_SPV: Spirv = melon_base::built_shader!("world_cutout_terrain.frag");
const CRUMBLING_FRAG_SPV: Spirv = melon_base::built_shader!("world_crumbling.frag");
const WEATHER_FRAG_SPV: Spirv = melon_base::built_shader!("world_weather.frag");
const CLOUDS_FRAG_SPV: Spirv = melon_base::built_shader!("world_clouds.frag");
const OUTLINE_FRAG_SPV: Spirv = melon_base::built_shader!("world_outline.frag");
const WATER_MASK_FRAG_SPV: Spirv = melon_base::built_shader!("world_water_mask.frag");
const GLINT_FRAG_SPV: Spirv = melon_base::built_shader!("world_glint.frag");

/// `mat4 view_proj`, `vec4 ambient`, `vec4 params` (sky light RGB, gamma), and the rest of the
/// push block.
pub(crate) const PUSH_CONSTANT_SIZE: u32 = VIEW_AT + 16;
/// Where the per-draw mesh offset starts.
pub(crate) const OFFSET_AT: u32 = 96;
/// Where how the fog finds a model's distance is.
pub(crate) const VIEW_AT: u32 = 112;
/// The size of the offset and of the view constants: a `vec4` each.
pub(crate) const OFFSET_SIZE: u32 = 16;

/// How `world.vert` finds a vertex's distance from the camera, for the fog.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FogInput {
    /// Not at all: the vertex is not fogged (sky bodies).
    None,
    /// Its position plus the push constants' offset is relative to the camera's block.
    Chunk,
    /// From where `view_proj` puts it: a model.
    Model([f32; 2]),
}

impl FogInput {
    /// The `vec4 view` constants.
    pub fn bytes(self) -> [f32; 4] {
        match self {
            Self::None => [0.0; 4],
            Self::Chunk => [0.0, 0.0, 1.0, 0.0],
            Self::Model([x, y]) => [x, y, 2.0, 0.0],
        }
    }
}
/// The fragment shaders read the ambient light, the overlay and the scroll.
pub(crate) const PUSH_STAGES: vk::ShaderStageFlags = vk::ShaderStageFlags::from_raw(
    vk::ShaderStageFlags::VERTEX.as_raw() | vk::ShaderStageFlags::FRAGMENT.as_raw(),
);

/// How one world/celestial draw is lit and fogged.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DrawLight {
    /// Multiplied onto sentinel-lit vertices (entities, celestials, ...).
    pub ambient: [f32; 4],
    /// How the fog finds the draw's distance from the camera.
    pub fog: FogInput,
    /// Vanilla's entity overlay (`OverlayTexture`) on sentinel-lit vertices.
    pub overlay: f32,
    /// `TextureTransform` scale for the glint overlay pass; 0 skips it.
    pub glint_scale: f32,
    /// `OffsetTextureTransform`, sent in the lightmap's place (unread there).
    pub scroll: Option<[f32; 2]>,
    /// A shader pack's `entityId` and `blockEntityId` of the draw (-1:
    /// none), pushed in `view.yz` while a pack draws.
    pub pack_ids: [f32; 2],
}

impl DrawLight {
    /// Only a tint: for meshes without vertex light (celestials, shadows).
    pub const fn tint(ambient: [f32; 4]) -> Self {
        Self {
            ambient,
            fog: FogInput::None,
            overlay: 0.0,
            glint_scale: 0.0,
            scroll: None,
            pack_ids: [-1.0; 2],
        }
    }

    /// The same, with a shader pack's ids for the draw.
    pub(crate) fn identified(mut self, [entity, block_entity]: [i32; 2]) -> Self {
        self.pack_ids = [entity.nearest_as::<f32>(), block_entity.nearest_as::<f32>()];
        self
    }

    /// The same with a shader pack's `UV2` for the sentinel-lit vertices
    /// in the ambient colour's place: block and sky levels over 15, which
    /// the pack's prelude reads as 240ths.
    pub(crate) fn leveled(mut self, [block, sky]: [u8; 2]) -> Self {
        self.ambient[0] = f32::from(block.min(15)) / 15.0;
        self.ambient[1] = f32::from(sky.min(15)) / 15.0;
        self.ambient[2] = 0.0;
        self
    }

    /// The same, fogged as `fog` says.
    pub const fn fogged(mut self, fog: FogInput) -> Self {
        self.fog = fog;
        self
    }

    /// The same, with an entity overlay (see [`Self::overlay`]).
    pub const fn overlaid(mut self, overlay: f32) -> Self {
        self.overlay = overlay;
        self
    }

    /// The same, its texture slid by `scroll`.
    pub const fn scrolled(mut self, scroll: Option<[f32; 2]>) -> Self {
        self.scroll = scroll;
        self
    }

    /// The same, with a glint overlay of this scale (see [`Self::glint_scale`]).
    pub(crate) const fn glinted(mut self, scale: f32) -> Self {
        self.glint_scale = scale;
        self
    }
}

/// Push constants as the renderer remembers the last ones sent, 16-byte
/// aligned: unaligned (after an `Option`'s tag), each draw's compare read
/// what the last draw's store had not finished writing, and stalled on it.
#[repr(C, align(16))]
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct PushBlock<const N: usize = 24>(pub [f32; N]);

/// Bytes for one world/celestial draw.
pub(crate) fn push_bytes(view_proj: &glam::Mat4, light: &DrawLight) -> [f32; 24] {
    let mut data = [0.0; 24];
    data[..16].copy_from_slice(&view_proj.to_cols_array());
    data[16..20].copy_from_slice(&light.ambient);
    if let Some([u, v]) = light.scroll {
        data[20] = u;
        data[21] = v;
    }
    data
}

/// Which world-shaped pipeline to build.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Mode {
    /// Fully opaque terrain (vanilla's `SOLID` chunk layer).
    Solid,
    /// Terrain with holes (leaves, plants; vanilla `CUTOUT`) and entities.
    Opaque,
    /// Blob shadows and see-through items.
    Translucent,
    /// Text displays (`RenderPipelines.TEXT_POLYGON_OFFSET`): blended,
    /// depth-tested and depth written, clear texels dropped.
    Text,
    /// See-through models (`ENTITY_TRANSLUCENT`, `ITEM_TRANSLUCENT`):
    /// [`Self::Text`] without its depth bias.
    EntityTranslucent,
    /// Water, glass and ice (vanilla `TRANSLUCENT_TERRAIN`).
    TranslucentTerrain,
    /// Fancy clouds (`RenderPipelines.CLOUDS`).
    Clouds,
    /// Rain and snow (`RenderPipelines.WEATHER`).
    Weather,
    /// Sun, moon and stars: no depth, vanilla `BlendFunction.OVERLAY`.
    Celestial,
    /// The sky's flat colour (`RenderPipelines.SKY`).
    SkyDisc,
    /// What lies over the sky and under the sun.
    SkyGlow,
    /// The cracks on a block being broken (`RenderPipelines.CRUMBLING`).
    Crumbling,
    /// The boat's water patch (`RenderPipelines.WATER_MASK`).
    WaterMask,
    /// A glowing entity's flat outline colour, into the entity outline target.
    Outline,
    /// Enchantment glint overlay (`RenderPipelines.GLINT`).
    Glint,
    /// Lines and points of a fixed width in pixels (`RenderPipelines.LINES`):
    /// depth written, not blended.
    Lines,
    /// `RenderPipelines.LINES_DEPTH_BIAS`: [`Self::Lines`], nearer by a
    /// depth bias.
    LinesDepthBias,
    /// `RenderPipelines.LINES_TRANSLUCENT`: blended, depth written.
    LinesTranslucent,
    /// `RenderPipelines.LINES_TRANSLUCENT_NO_DEPTH_WRITE`.
    LinesNoDepthWrite,
    /// `RenderPipelines.LIGHTNING`: added on (`BlendFunction.LIGHTNING`),
    /// the default depth test and write.
    Lightning,
    /// `RenderPipelines.ENERGY_SWIRL`.
    EnergySwirl,
    /// `RenderPipelines.BREEZE_WIND`.
    Scrolled,
}

/// What a pipeline draws.
#[derive(Clone, Copy)]
pub(crate) enum Geometry {
    /// [`Vertex`] quads through the shared index buffer.
    Vertices,
    /// The same as multi-draws, each draw's offset read per instance (set 2).
    IndirectVertices,
    /// [`TerrainQuad`]s, read from the mesh buffer (set 4) by the terrain shader.
    Quads { indirect: bool },
    /// [`ParticleQuad`]s, one per instance of the shared index buffer's first quad.
    Particles,
    /// [`LineSegment`]s the same way, through `lines.vert`.
    Lines,
    /// Compact translucent quads (`translucent.vert`), as multi-draws.
    Compact,
}

/// The descriptor sets after the texture's that every world pipeline binds.
#[derive(Clone, Copy)]
pub(crate) struct Layouts {
    /// Set 1: the quad table.
    pub table: DescriptorSetLayout,
    /// Set 2: the multi-draws' offsets.
    pub draws: DescriptorSetLayout,
    /// Set 3: the frame's globals.
    pub globals: DescriptorSetLayout,
    /// The compact quads' sets 1 and 4 ([`crate::memory::compact::create_layouts`]).
    pub compact: (DescriptorSetLayout, DescriptorSetLayout),
}

impl Layouts {
    fn sets(&self) -> [DescriptorSetLayout; 3] {
        [self.table, self.draws, self.globals]
    }
}

/// `BlendFunction.TRANSLUCENT`: src α, dst 1-α.
fn translucent_blend() -> vk::PipelineColorBlendAttachmentState {
    added(
        (
            vk::BlendFactor::SRC_ALPHA,
            vk::BlendFactor::ONE_MINUS_SRC_ALPHA,
        ),
        (vk::BlendFactor::ONE, vk::BlendFactor::ONE_MINUS_SRC_ALPHA),
    )
}

/// Colour and alpha each `src * s + dst * d`, by their `(s, d)` factors.
fn added(
    (src_color, dst_color): (vk::BlendFactor, vk::BlendFactor),
    (src_alpha, dst_alpha): (vk::BlendFactor, vk::BlendFactor),
) -> vk::PipelineColorBlendAttachmentState {
    vk::PipelineColorBlendAttachmentState::default()
        .color_write_mask(vk::ColorComponentFlags::RGBA)
        .blend_enable(true)
        .src_color_blend_factor(src_color)
        .dst_color_blend_factor(dst_color)
        .color_blend_op(vk::BlendOp::ADD)
        .src_alpha_blend_factor(src_alpha)
        .dst_alpha_blend_factor(dst_alpha)
        .alpha_blend_op(vk::BlendOp::ADD)
}

/// Written as it is.
fn opaque_blend() -> vk::PipelineColorBlendAttachmentState {
    vk::PipelineColorBlendAttachmentState::default()
        .color_write_mask(vk::ColorComponentFlags::RGBA)
        .blend_enable(false)
}

/// Tested (reversed: nearer is greater), and written when `write`.
fn tested(write: bool) -> vk::PipelineDepthStencilStateCreateInfo<'static> {
    vk::PipelineDepthStencilStateCreateInfo::default()
        .depth_test_enable(true)
        .depth_write_enable(write)
        .depth_compare_op(vk::CompareOp::GREATER_OR_EQUAL)
}

/// The sky's: tested, not written. It is drawn after the opaque terrain at
/// the cleared depth (`record_sky`'s viewport), so it lands only where
/// nothing covers it, as if drawn first and covered.
fn sky_depth() -> vk::PipelineDepthStencilStateCreateInfo<'static> {
    tested(false)
}

/// A mode's culling, depth test and blending, as vanilla draws it
/// (reversed depth: nearer is greater).
pub(crate) fn mode_parts(
    mode: Mode,
) -> (
    vk::CullModeFlags,
    vk::PipelineDepthStencilStateCreateInfo<'static>,
    vk::PipelineColorBlendAttachmentState,
) {
    (mode_cull(mode), mode_depth(mode), mode_blend(mode))
}

fn mode_cull(mode: Mode) -> vk::CullModeFlags {
    match mode {
        Mode::Solid
        | Mode::Opaque
        | Mode::Translucent
        | Mode::Clouds
        | Mode::TranslucentTerrain
        | Mode::Text
        | Mode::EntityTranslucent
        | Mode::Lightning
        | Mode::WaterMask
        | Mode::Crumbling
        | Mode::Glint => vk::CullModeFlags::BACK,
        // Vanilla's `LINES_SNIPPET` among them: no cull.
        Mode::Weather
        | Mode::Lines
        | Mode::LinesDepthBias
        | Mode::LinesTranslucent
        | Mode::LinesNoDepthWrite
        | Mode::EnergySwirl
        | Mode::Scrolled
        | Mode::Celestial
        | Mode::SkyDisc
        | Mode::SkyGlow
        | Mode::Outline => vk::CullModeFlags::NONE,
    }
}

fn mode_depth(mode: Mode) -> vk::PipelineDepthStencilStateCreateInfo<'static> {
    match mode {
        Mode::Translucent | Mode::Weather | Mode::Crumbling | Mode::LinesNoDepthWrite => {
            tested(false)
        }
        Mode::Celestial | Mode::SkyDisc | Mode::SkyGlow => sky_depth(),
        Mode::Outline => super::depth_disabled(),
        Mode::Glint => vk::PipelineDepthStencilStateCreateInfo::default()
            .depth_test_enable(true)
            .depth_write_enable(false)
            .depth_compare_op(vk::CompareOp::EQUAL),
        Mode::Solid
        | Mode::Opaque
        | Mode::Lines
        | Mode::LinesDepthBias
        | Mode::LinesTranslucent
        | Mode::Clouds
        | Mode::TranslucentTerrain
        | Mode::Text
        | Mode::EntityTranslucent
        | Mode::Lightning
        | Mode::EnergySwirl
        | Mode::Scrolled
        | Mode::WaterMask => tested(true),
    }
}

fn mode_blend(mode: Mode) -> vk::PipelineColorBlendAttachmentState {
    use vk::BlendFactor as F;
    match mode {
        Mode::Solid
        | Mode::Opaque
        | Mode::Lines
        | Mode::LinesDepthBias
        | Mode::SkyDisc
        | Mode::Outline => opaque_blend(),
        Mode::Translucent
        | Mode::Weather
        | Mode::LinesTranslucent
        | Mode::LinesNoDepthWrite
        | Mode::Clouds
        | Mode::TranslucentTerrain
        | Mode::Text
        | Mode::EntityTranslucent
        | Mode::Scrolled
        | Mode::SkyGlow => translucent_blend(),
        Mode::Lightning => added((F::SRC_ALPHA, F::ONE), (F::SRC_ALPHA, F::ONE)),
        Mode::EnergySwirl => added((F::ONE, F::ONE), (F::ONE, F::ONE)),
        Mode::Celestial => added((F::SRC_ALPHA, F::ONE), (F::ONE, F::ZERO)),
        Mode::Crumbling => added((F::DST_COLOR, F::SRC_COLOR), (F::ONE, F::ZERO)),
        Mode::Glint => added((F::SRC_COLOR, F::ONE), (F::ZERO, F::ONE)),
        Mode::WaterMask => vk::PipelineColorBlendAttachmentState::default()
            .color_write_mask(vk::ColorComponentFlags::empty())
            .blend_enable(false),
    }
}

/// A mode's depth bias, constant and by slope, as vanilla draws it.
pub(crate) fn mode_bias(mode: Mode) -> Option<(f32, f32)> {
    match mode {
        Mode::Crumbling => Some((40.0, 3.0)),
        // Vanilla's `DepthStencilState(GREATER_THAN_OR_EQUAL, true, 1, 1)`.
        Mode::LinesDepthBias => Some((1.0, 1.0)),
        // Only text is offset; entities, cutout terrain and the glint
        // over them have none, as vanilla (`DepthStencilState.DEFAULT`).
        // A slope bias pulled faces seen edge-on (a box's inner sides
        // under armor or leaves) through the faces they meet.
        Mode::Text => Some((16.0, 2.0)),
        _ => None,
    }
}

/// An attribute's format and its offset in the vertex or instance.
type Attribute = (vk::Format, u32);

/// A [`Vertex`]'s attributes.
fn vertex_attributes() -> [Attribute; 4] {
    [
        (vk::Format::R32G32B32_SFLOAT, 0),
        (
            vk::Format::R32G32_SFLOAT,
            (std::mem::offset_of!(Vertex, uv)).wrapping_as::<u32>(),
        ),
        (
            vk::Format::R8G8B8A8_UNORM,
            (std::mem::offset_of!(Vertex, color)).wrapping_as::<u32>(),
        ),
        (
            vk::Format::R8G8_UINT,
            (std::mem::offset_of!(Vertex, light)).wrapping_as::<u32>(),
        ),
    ]
}

/// `world::weather::pieces`: two vertices of data per instance.
fn weather_pieces(vertex: &[Attribute; 4]) -> [Attribute; 5] {
    let second = (std::mem::size_of::<Vertex>()).wrapping_as::<u32>();
    [
        (vk::Format::R32G32B32_SFLOAT, 0),
        (vk::Format::R32G32_SFLOAT, vertex[1].1),
        (vk::Format::R8G8B8A8_UNORM, vertex[2].1),
        (vk::Format::R32G32B32_SFLOAT, second),
        (vk::Format::R32G32_SFLOAT, second + vertex[1].1),
    ]
}

/// A [`ParticleQuad`]'s attributes.
fn particle_quads() -> [Attribute; 6] {
    let axes = (std::mem::offset_of!(ParticleQuad, axes)).wrapping_as::<u32>();
    [
        (vk::Format::R32G32B32_SFLOAT, 0),
        // `right` and `up`'s x, then `up`'s y and z.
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
}

/// A [`LineSegment`]'s attributes.
fn line_segments() -> [Attribute; 5] {
    [
        (vk::Format::R32G32B32_SFLOAT, 0),
        (
            vk::Format::R8G8B8A8_UNORM,
            (std::mem::offset_of!(LineSegment, color)).wrapping_as::<u32>(),
        ),
        (
            vk::Format::R32G32B32_SFLOAT,
            (std::mem::offset_of!(LineSegment, b)).wrapping_as::<u32>(),
        ),
        (
            vk::Format::R16_UINT,
            (std::mem::offset_of!(LineSegment, width)).wrapping_as::<u32>(),
        ),
        (
            vk::Format::R8_UINT,
            (std::mem::offset_of!(LineSegment, point)).wrapping_as::<u32>(),
        ),
    ]
}

/// The vertex shader for `mode` drawing `geometry`, and the vertex stride.
fn vertex_shader(mode: Mode, geometry: Geometry) -> (Spirv<'static>, usize) {
    match geometry {
        Geometry::Vertices => (
            if mode == Mode::SkyDisc {
                SKY_DISC_VERT_SPV
            } else if mode == Mode::Weather {
                WEATHER_VERT_SPV
            } else {
                VERT_SPV
            },
            std::mem::size_of::<Vertex>(),
        ),
        Geometry::IndirectVertices => (INDIRECT_VERT_SPV, std::mem::size_of::<Vertex>()),
        Geometry::Quads { indirect } => (
            if indirect {
                TERRAIN_INDIRECT_VERT_SPV
            } else {
                TERRAIN_VERT_SPV
            },
            std::mem::size_of::<TerrainQuad>(),
        ),
        Geometry::Particles => (PARTICLE_VERT_SPV, 0),
        Geometry::Lines => (LINES_VERT_SPV, 0),
        Geometry::Compact => (TRANSLUCENT_VERT_SPV, 0),
    }
}

/// The fragment shader for `mode` drawing `geometry`.
fn fragment_shader(mode: Mode, geometry: Geometry) -> Spirv<'static> {
    match mode {
        Mode::Solid => SOLID_FRAG_SPV,
        Mode::Opaque if matches!(geometry, Geometry::Quads { .. }) => CUTOUT_TERRAIN_FRAG_SPV,
        Mode::Clouds => CLOUDS_FRAG_SPV,
        Mode::Weather => WEATHER_FRAG_SPV,
        Mode::SkyDisc => SKY_DISC_FRAG_SPV,
        Mode::Celestial => CELESTIAL_FRAG_SPV,
        Mode::Lightning => LIGHTNING_FRAG_SPV,
        Mode::SkyGlow => SKY_GLOW_FRAG_SPV,
        Mode::Crumbling => CRUMBLING_FRAG_SPV,
        Mode::Outline => OUTLINE_FRAG_SPV,
        Mode::WaterMask => WATER_MASK_FRAG_SPV,
        Mode::Glint => GLINT_FRAG_SPV,
        Mode::EnergySwirl | Mode::Scrolled => SCROLL_FRAG_SPV,
        _ => FRAG_SPV,
    }
}

/// The world pipeline, for `pass` and the passes compatible with it.
///
/// # Errors
///
/// Out of memory, or shaders the driver refuses.
pub(crate) fn create(
    device: &majestix_vk::Device,
    pass: &majestix_vk::Pass,
    descriptor_set_layout: DescriptorSetLayout,
    layouts: &Layouts,
    mode: Mode,
    geometry: Geometry,
) -> anyhow::Result<Pass> {
    let (cull, depth, blend) = mode_parts(mode);
    let vertex = vertex_attributes();
    let weather = weather_pieces(&vertex);
    let particles = particle_quads();
    let lines = line_segments();
    let (vert, vertex_stride) = vertex_shader(mode, geometry);
    let attributes: &[Attribute] = match geometry {
        Geometry::Vertices if mode == Mode::SkyDisc => &vertex[..1],
        Geometry::Vertices | Geometry::IndirectVertices => &vertex,
        Geometry::Quads { .. } | Geometry::Particles | Geometry::Lines | Geometry::Compact => &[],
    };
    let instance = match geometry {
        Geometry::Vertices if mode == Mode::Weather => Some((
            2 * (std::mem::size_of::<Vertex>()).wrapping_as::<u32>(),
            &weather[..],
        )),
        Geometry::Particles => Some((
            (std::mem::size_of::<ParticleQuad>()).wrapping_as::<u32>(),
            &particles[..],
        )),
        Geometry::Lines => Some((
            (std::mem::size_of::<LineSegment>()).wrapping_as::<u32>(),
            &lines[..],
        )),
        Geometry::Vertices
        | Geometry::IndirectVertices
        | Geometry::Quads { .. }
        | Geometry::Compact => None,
    };
    let quad_sets = [layouts.table, layouts.draws, layouts.globals, layouts.table];
    let glint_sets = [descriptor_set_layout, layouts.draws, layouts.globals];
    let compact_sets = [
        layouts.compact.0,
        layouts.draws,
        layouts.globals,
        layouts.compact.1,
    ];
    let extra_sets: &[DescriptorSetLayout] = match (mode, geometry) {
        (Mode::Glint, Geometry::Vertices) => &glint_sets,
        (
            _,
            Geometry::Vertices | Geometry::IndirectVertices | Geometry::Particles | Geometry::Lines,
        ) => &layouts.sets(),
        (_, Geometry::Quads { .. }) => &quad_sets,
        (_, Geometry::Compact) => &compact_sets,
    };
    PipelineDesc {
        vert: &vert,
        frag: &fragment_shader(mode, geometry),
        push_constant_size: PUSH_CONSTANT_SIZE,
        push_stages: PUSH_STAGES,
        vertex_stride: vertex_stride.wrapping_as::<u32>(),
        attributes,
        instance,
        // `weather.vert` leaves the template's colour unread.
        used_locations: (mode == Mode::Weather).then_some(&[0, 1, 3][..]),
        cull,
        depth,
        blend,
        extra_sets,
        depth_bias: mode_bias(mode),
    }
    .build(device, pass, descriptor_set_layout)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pack's prelude reads `ambient.xy * 240` as `UV2`: levels × 16.
    #[test]
    fn levels_go_where_the_prelude_reads_uv2() {
        let light = DrawLight::tint([0.9, 0.8, 0.2, 0.5]).leveled([3, 15]);
        assert_eq!((light.ambient[0] * 240.0).round(), 48.0);
        assert_eq!((light.ambient[1] * 240.0).round(), 240.0);
        assert_eq!(light.ambient[3], 0.5, "the alpha stays");
    }
}
