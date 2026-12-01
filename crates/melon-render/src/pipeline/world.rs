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
    vk::PipelineColorBlendAttachmentState::default()
        .color_write_mask(vk::ColorComponentFlags::RGBA)
        .blend_enable(true)
        .src_color_blend_factor(vk::BlendFactor::SRC_ALPHA)
        .dst_color_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
        .color_blend_op(vk::BlendOp::ADD)
        .src_alpha_blend_factor(vk::BlendFactor::ONE)
        .dst_alpha_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
        .alpha_blend_op(vk::BlendOp::ADD)
}

/// The sky's: tested, not written. It is drawn after the opaque terrain at
/// the cleared depth (`record_sky`'s viewport), so it lands only where
/// nothing covers it, as if drawn first and covered.
fn sky_depth<'a>() -> vk::PipelineDepthStencilStateCreateInfo<'a> {
    vk::PipelineDepthStencilStateCreateInfo::default()
        .depth_test_enable(true)
        .depth_write_enable(false)
        .depth_compare_op(vk::CompareOp::GREATER_OR_EQUAL)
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
    match mode {
        Mode::Solid | Mode::Opaque => (
            vk::CullModeFlags::BACK,
            vk::PipelineDepthStencilStateCreateInfo::default()
                .depth_test_enable(true)
                .depth_write_enable(true)
                .depth_compare_op(vk::CompareOp::GREATER_OR_EQUAL),
            vk::PipelineColorBlendAttachmentState::default()
                .color_write_mask(vk::ColorComponentFlags::RGBA)
                .blend_enable(false),
        ),
        Mode::Translucent => (
            vk::CullModeFlags::BACK,
            vk::PipelineDepthStencilStateCreateInfo::default()
                .depth_test_enable(true)
                .depth_write_enable(false)
                .depth_compare_op(vk::CompareOp::GREATER_OR_EQUAL),
            translucent_blend(),
        ),
        Mode::Weather => (
            vk::CullModeFlags::NONE,
            vk::PipelineDepthStencilStateCreateInfo::default()
                .depth_test_enable(true)
                .depth_write_enable(false)
                .depth_compare_op(vk::CompareOp::GREATER_OR_EQUAL),
            translucent_blend(),
        ),
        // Vanilla's `LINES_SNIPPET`: no cull, the default depth test.
        Mode::Lines | Mode::LinesDepthBias => (
            vk::CullModeFlags::NONE,
            vk::PipelineDepthStencilStateCreateInfo::default()
                .depth_test_enable(true)
                .depth_write_enable(true)
                .depth_compare_op(vk::CompareOp::GREATER_OR_EQUAL),
            vk::PipelineColorBlendAttachmentState::default()
                .color_write_mask(vk::ColorComponentFlags::RGBA)
                .blend_enable(false),
        ),
        Mode::LinesTranslucent | Mode::LinesNoDepthWrite => (
            vk::CullModeFlags::NONE,
            vk::PipelineDepthStencilStateCreateInfo::default()
                .depth_test_enable(true)
                .depth_write_enable(mode == Mode::LinesTranslucent)
                .depth_compare_op(vk::CompareOp::GREATER_OR_EQUAL),
            translucent_blend(),
        ),
        Mode::Clouds | Mode::TranslucentTerrain | Mode::Text | Mode::EntityTranslucent => (
            vk::CullModeFlags::BACK,
            vk::PipelineDepthStencilStateCreateInfo::default()
                .depth_test_enable(true)
                .depth_write_enable(true)
                .depth_compare_op(vk::CompareOp::GREATER_OR_EQUAL),
            translucent_blend(),
        ),
        Mode::Lightning => (
            vk::CullModeFlags::BACK,
            vk::PipelineDepthStencilStateCreateInfo::default()
                .depth_test_enable(true)
                .depth_write_enable(true)
                .depth_compare_op(vk::CompareOp::GREATER_OR_EQUAL),
            vk::PipelineColorBlendAttachmentState::default()
                .color_write_mask(vk::ColorComponentFlags::RGBA)
                .blend_enable(true)
                .src_color_blend_factor(vk::BlendFactor::SRC_ALPHA)
                .dst_color_blend_factor(vk::BlendFactor::ONE)
                .color_blend_op(vk::BlendOp::ADD)
                .src_alpha_blend_factor(vk::BlendFactor::SRC_ALPHA)
                .dst_alpha_blend_factor(vk::BlendFactor::ONE)
                .alpha_blend_op(vk::BlendOp::ADD),
        ),
        Mode::EnergySwirl => (
            vk::CullModeFlags::NONE,
            vk::PipelineDepthStencilStateCreateInfo::default()
                .depth_test_enable(true)
                .depth_write_enable(true)
                .depth_compare_op(vk::CompareOp::GREATER_OR_EQUAL),
            vk::PipelineColorBlendAttachmentState::default()
                .color_write_mask(vk::ColorComponentFlags::RGBA)
                .blend_enable(true)
                .src_color_blend_factor(vk::BlendFactor::ONE)
                .dst_color_blend_factor(vk::BlendFactor::ONE)
                .color_blend_op(vk::BlendOp::ADD)
                .src_alpha_blend_factor(vk::BlendFactor::ONE)
                .dst_alpha_blend_factor(vk::BlendFactor::ONE)
                .alpha_blend_op(vk::BlendOp::ADD),
        ),
        Mode::Scrolled => (
            vk::CullModeFlags::NONE,
            vk::PipelineDepthStencilStateCreateInfo::default()
                .depth_test_enable(true)
                .depth_write_enable(true)
                .depth_compare_op(vk::CompareOp::GREATER_OR_EQUAL),
            translucent_blend(),
        ),
        Mode::Celestial => (
            vk::CullModeFlags::NONE,
            sky_depth(),
            vk::PipelineColorBlendAttachmentState::default()
                .color_write_mask(vk::ColorComponentFlags::RGBA)
                .blend_enable(true)
                .src_color_blend_factor(vk::BlendFactor::SRC_ALPHA)
                .dst_color_blend_factor(vk::BlendFactor::ONE)
                .color_blend_op(vk::BlendOp::ADD)
                .src_alpha_blend_factor(vk::BlendFactor::ONE)
                .dst_alpha_blend_factor(vk::BlendFactor::ZERO)
                .alpha_blend_op(vk::BlendOp::ADD),
        ),
        Mode::SkyDisc => (
            vk::CullModeFlags::NONE,
            sky_depth(),
            vk::PipelineColorBlendAttachmentState::default()
                .color_write_mask(vk::ColorComponentFlags::RGBA)
                .blend_enable(false),
        ),
        Mode::SkyGlow => (vk::CullModeFlags::NONE, sky_depth(), translucent_blend()),
        Mode::Outline => (
            vk::CullModeFlags::NONE,
            super::depth_disabled(),
            vk::PipelineColorBlendAttachmentState::default()
                .color_write_mask(vk::ColorComponentFlags::RGBA)
                .blend_enable(false),
        ),
        Mode::WaterMask => (
            vk::CullModeFlags::BACK,
            vk::PipelineDepthStencilStateCreateInfo::default()
                .depth_test_enable(true)
                .depth_write_enable(true)
                .depth_compare_op(vk::CompareOp::GREATER_OR_EQUAL),
            vk::PipelineColorBlendAttachmentState::default()
                .color_write_mask(vk::ColorComponentFlags::empty())
                .blend_enable(false),
        ),
        Mode::Crumbling => (
            vk::CullModeFlags::BACK,
            vk::PipelineDepthStencilStateCreateInfo::default()
                .depth_test_enable(true)
                .depth_write_enable(false)
                .depth_compare_op(vk::CompareOp::GREATER_OR_EQUAL),
            vk::PipelineColorBlendAttachmentState::default()
                .color_write_mask(vk::ColorComponentFlags::RGBA)
                .blend_enable(true)
                .src_color_blend_factor(vk::BlendFactor::DST_COLOR)
                .dst_color_blend_factor(vk::BlendFactor::SRC_COLOR)
                .color_blend_op(vk::BlendOp::ADD)
                .src_alpha_blend_factor(vk::BlendFactor::ONE)
                .dst_alpha_blend_factor(vk::BlendFactor::ZERO)
                .alpha_blend_op(vk::BlendOp::ADD),
        ),
        Mode::Glint => (
            vk::CullModeFlags::BACK,
            vk::PipelineDepthStencilStateCreateInfo::default()
                .depth_test_enable(true)
                .depth_write_enable(false)
                .depth_compare_op(vk::CompareOp::EQUAL),
            vk::PipelineColorBlendAttachmentState::default()
                .color_write_mask(vk::ColorComponentFlags::RGBA)
                .blend_enable(true)
                .src_color_blend_factor(vk::BlendFactor::SRC_COLOR)
                .dst_color_blend_factor(vk::BlendFactor::ONE)
                .color_blend_op(vk::BlendOp::ADD)
                .src_alpha_blend_factor(vk::BlendFactor::ZERO)
                .dst_alpha_blend_factor(vk::BlendFactor::ONE)
                .alpha_blend_op(vk::BlendOp::ADD),
        ),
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
    let vertex_attributes = [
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
    ];
    // `world::weather::pieces`: two vertices of data per instance.
    let second = (std::mem::size_of::<Vertex>()).wrapping_as::<u32>();
    let weather_pieces = [
        (vk::Format::R32G32B32_SFLOAT, 0),
        (vk::Format::R32G32_SFLOAT, vertex_attributes[1].1),
        (vk::Format::R8G8B8A8_UNORM, vertex_attributes[2].1),
        (vk::Format::R32G32B32_SFLOAT, second),
        (vk::Format::R32G32_SFLOAT, second + vertex_attributes[1].1),
    ];
    let axes = (std::mem::offset_of!(ParticleQuad, axes)).wrapping_as::<u32>();
    let particle_quads = [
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
    ];
    let line_segments = [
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
    ];
    let (vert, vertex_stride, attributes): (_, _, &[_]) = match geometry {
        Geometry::Vertices => (
            if mode == Mode::SkyDisc {
                SKY_DISC_VERT_SPV
            } else if mode == Mode::Weather {
                WEATHER_VERT_SPV
            } else {
                VERT_SPV
            },
            std::mem::size_of::<Vertex>(),
            if mode == Mode::SkyDisc {
                &vertex_attributes[..1]
            } else {
                &vertex_attributes
            },
        ),
        Geometry::IndirectVertices => (
            INDIRECT_VERT_SPV,
            std::mem::size_of::<Vertex>(),
            &vertex_attributes,
        ),
        Geometry::Quads { indirect } => (
            if indirect {
                TERRAIN_INDIRECT_VERT_SPV
            } else {
                TERRAIN_VERT_SPV
            },
            std::mem::size_of::<TerrainQuad>(),
            &[],
        ),
        Geometry::Particles => (PARTICLE_VERT_SPV, 0, &[]),
        Geometry::Lines => (LINES_VERT_SPV, 0, &[]),
        Geometry::Compact => (TRANSLUCENT_VERT_SPV, 0, &[]),
    };
    let instance = match geometry {
        Geometry::Vertices if mode == Mode::Weather => Some((
            2 * (std::mem::size_of::<Vertex>()).wrapping_as::<u32>(),
            &weather_pieces[..],
        )),
        Geometry::Particles => Some((
            (std::mem::size_of::<ParticleQuad>()).wrapping_as::<u32>(),
            &particle_quads[..],
        )),
        Geometry::Lines => Some((
            (std::mem::size_of::<LineSegment>()).wrapping_as::<u32>(),
            &line_segments[..],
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
        frag: &match mode {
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
        },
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
