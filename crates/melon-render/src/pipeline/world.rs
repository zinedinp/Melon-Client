//! 3D pass: terrain, fluids, entities and the sky bodies, depth-tested.

use super::{Attribute, Formats, added};
use crate::memory::compact;
use crate::pipeline::oit::OitStage;
use crate::shaders::{Code, Shader};
use majestix_core::backend::Backend;
use majestix_core::desc::{
    Blend, BlendComponent, BlendOp, ColorMask, Compare, Cull, DepthTest, Factor, Format,
    LayoutEntry,
};
use melon_base::gfx::pipeline::PipelineDesc;
use melon_world::mesh::WorldVertex as Vertex;
use melon_world::mesh::{LineSegment, TerrainQuad};
use melon_world::particle::mesh::ParticleQuad;
use miraculix::cast::Cast;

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
    /// A shader pack's `currentRenderedItemId` of the draw, coded as
    /// [`ITEM_STAGE_SHIFT`] says (0: no item).
    pub pack_item: i32,
    /// A model drawn from the block atlas (an item entity, a held block):
    /// its `atlasSize` is the atlas's, as Iris gives it.
    pub from_atlas: bool,
}

/// Added to the `renderStage` pushed in `view.w` for a draw from the block
/// atlas whatever its stage (the prelude takes it off again).
pub(crate) const ATLAS_STAGE_FLAG: i32 = 64;

/// Where the item a draw draws goes in the pushed `renderStage`: its
/// `currentRenderedItemId` plus 2 from this bit (0: none).
pub(crate) const ITEM_STAGE_SHIFT: u32 = 7;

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
            pack_item: 0,
            from_atlas: false,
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
    /// `RenderPipelines.worldBorder`: slid, added on (`BlendFunction.OVERLAY`),
    /// no cull, depth tested and written, no fog.
    WorldBorder,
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

/// Set 3 after the texture's, the quad table's and the multi-draws':
/// the frame's globals.
const GLOBALS: &[LayoutEntry] = &crate::memory::globals::LAYOUT;

/// Set 5, after the quad table's or the compact meshes': the frame's
/// own targets the terrain's fog and the water mask read
/// (`pass::inputs`).
const INPUTS: &[LayoutEntry] = &crate::pass::inputs::LAYOUT;

/// Whether `frag` is vanilla's terrain's, which reads [`INPUTS`].
pub(crate) const fn reads_inputs(frag: Shader) -> bool {
    matches!(
        frag,
        Shader::WorldSolidFrag
            | Shader::WorldCutoutTerrainFrag
            | Shader::WorldTranslucentTerrainFrag
    )
}

/// `BlendFunction.TRANSLUCENT`: src α, dst 1-α.
const TRANSLUCENT: Blend = Blend::ALPHA;

/// Tested (reversed: nearer is greater), and written when `write`.
pub(crate) const fn tested(write: bool) -> DepthTest {
    DepthTest {
        compare: Compare::GreaterOrEqual,
        write,
    }
}

/// The sky's: tested, not written. It is drawn after the opaque terrain at
/// the cleared depth (`record_sky`'s viewport), so it lands only where
/// nothing covers it, as if drawn first and covered.
const SKY_DEPTH: DepthTest = tested(false);

/// A mode's culling, depth test and blending, as vanilla draws it
/// (reversed depth: nearer is greater).
pub(crate) fn mode_parts(mode: Mode) -> (Cull, Option<DepthTest>, Option<Blend>, ColorMask) {
    (
        mode_cull(mode),
        mode_depth(mode),
        mode_blend(mode),
        // A shader pack's water mask writes depth alone (vanilla 26.3's,
        // as the packs know it); vanilla 26.4's has its own target
        // ([`water_mask_parts`]).
        if mode == Mode::WaterMask {
            ColorMask::NONE
        } else {
            ColorMask::ALL
        },
    )
}

fn mode_cull(mode: Mode) -> Cull {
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
        | Mode::Glint => Cull::Back,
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
        | Mode::Outline
        | Mode::WorldBorder => Cull::None,
    }
}

fn mode_depth(mode: Mode) -> Option<DepthTest> {
    match mode {
        Mode::Translucent | Mode::Weather | Mode::Crumbling | Mode::LinesNoDepthWrite => {
            Some(tested(false))
        }
        Mode::Celestial | Mode::SkyDisc | Mode::SkyGlow => Some(SKY_DEPTH),
        Mode::Outline => None,
        Mode::Glint => Some(DepthTest {
            compare: Compare::Equal,
            write: false,
        }),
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
        | Mode::WaterMask
        | Mode::WorldBorder => Some(tested(true)),
    }
}

fn mode_blend(mode: Mode) -> Option<Blend> {
    use Factor as F;
    match mode {
        Mode::Solid
        | Mode::Opaque
        | Mode::Lines
        | Mode::LinesDepthBias
        | Mode::SkyDisc
        | Mode::Outline
        | Mode::WaterMask => None,
        Mode::Translucent
        | Mode::Weather
        | Mode::LinesTranslucent
        | Mode::LinesNoDepthWrite
        | Mode::Clouds
        | Mode::TranslucentTerrain
        | Mode::Text
        | Mode::EntityTranslucent
        | Mode::Scrolled
        | Mode::SkyGlow => Some(TRANSLUCENT),
        Mode::Lightning => Some(added((F::SrcAlpha, F::One), (F::SrcAlpha, F::One))),
        Mode::EnergySwirl => Some(added((F::One, F::One), (F::One, F::One))),
        Mode::Celestial | Mode::WorldBorder => {
            Some(added((F::SrcAlpha, F::One), (F::One, F::Zero)))
        }
        Mode::Crumbling => Some(added((F::DstColor, F::SrcColor), (F::One, F::Zero))),
        Mode::Glint => Some(added((F::SrcColor, F::One), (F::Zero, F::One))),
    }
}

/// Vanilla 26.4's water mask (`RenderPipelines.WATER_MASK`): the patch's
/// depth as colour into the mask's own target, no depth attachment
/// (`RenderPassLayouts.WATER_MASK`), blended `BlendEquation.MAX`: the
/// nearest (reversed: the greatest) kept.
fn water_mask_parts() -> (Cull, Option<DepthTest>, Option<Blend>, ColorMask) {
    let max = BlendComponent {
        src: Factor::One,
        dst: Factor::One,
        op: BlendOp::Max,
    };
    let blend = Blend {
        color: max,
        alpha: max,
    };
    (Cull::Back, None, Some(blend), ColorMask::ALL)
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

/// A [`Vertex`]'s attributes.
fn vertex_attributes() -> [Attribute; 4] {
    [
        (Format::Rgb32Sfloat, 0),
        (
            Format::Rg32Sfloat,
            (std::mem::offset_of!(Vertex, uv)).wrapping_as::<u32>(),
        ),
        (
            Format::Rgba8Unorm,
            (std::mem::offset_of!(Vertex, color)).wrapping_as::<u32>(),
        ),
        (
            Format::Rg8Uint,
            (std::mem::offset_of!(Vertex, light)).wrapping_as::<u32>(),
        ),
    ]
}

/// `world::weather::pieces`: two vertices of data per instance.
fn weather_pieces(vertex: &[Attribute; 4]) -> [Attribute; 5] {
    let second = (std::mem::size_of::<Vertex>()).wrapping_as::<u32>();
    [
        (Format::Rgb32Sfloat, 0),
        (Format::Rg32Sfloat, vertex[1].1),
        (Format::Rgba8Unorm, vertex[2].1),
        (Format::Rgb32Sfloat, second),
        (Format::Rg32Sfloat, second + vertex[1].1),
    ]
}

/// A [`ParticleQuad`]'s attributes.
fn particle_quads() -> [Attribute; 6] {
    let axes = (std::mem::offset_of!(ParticleQuad, axes)).wrapping_as::<u32>();
    [
        (Format::Rgb32Sfloat, 0),
        // `right` and `up`'s x, then `up`'s y and z.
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
}

/// A [`LineSegment`]'s attributes.
fn line_segments() -> [Attribute; 5] {
    [
        (Format::Rgb32Sfloat, 0),
        (
            Format::Rgba8Unorm,
            (std::mem::offset_of!(LineSegment, color)).wrapping_as::<u32>(),
        ),
        (
            Format::Rgb32Sfloat,
            (std::mem::offset_of!(LineSegment, b)).wrapping_as::<u32>(),
        ),
        (
            Format::R16Uint,
            (std::mem::offset_of!(LineSegment, width)).wrapping_as::<u32>(),
        ),
        (
            Format::R8Uint,
            (std::mem::offset_of!(LineSegment, point)).wrapping_as::<u32>(),
        ),
    ]
}

/// The vertex shader for `mode` drawing `geometry`, and the vertex stride.
fn vertex_shader(mode: Mode, geometry: Geometry) -> (Shader, usize) {
    match geometry {
        Geometry::Vertices => (
            if mode == Mode::SkyDisc {
                Shader::SkyDiscVert
            } else if mode == Mode::Weather {
                Shader::WeatherVert
            } else {
                Shader::WorldVert
            },
            std::mem::size_of::<Vertex>(),
        ),
        Geometry::IndirectVertices => (Shader::WorldIndirectVert, std::mem::size_of::<Vertex>()),
        Geometry::Quads { indirect } => (
            if indirect {
                Shader::TerrainIndirectVert
            } else {
                Shader::TerrainVert
            },
            std::mem::size_of::<TerrainQuad>(),
        ),
        Geometry::Particles => (Shader::ParticleVert, 0),
        Geometry::Lines => (Shader::LinesVert, 0),
        Geometry::Compact => (Shader::TranslucentVert, 0),
    }
}

/// The fragment shader for `mode` drawing `geometry`.
fn fragment_shader(mode: Mode, geometry: Geometry) -> Shader {
    match mode {
        Mode::Solid => Shader::WorldSolidFrag,
        Mode::Opaque if matches!(geometry, Geometry::Quads { .. }) => {
            Shader::WorldCutoutTerrainFrag
        }
        Mode::TranslucentTerrain => Shader::WorldTranslucentTerrainFrag,
        Mode::Clouds => Shader::WorldCloudsFrag,
        Mode::Weather => Shader::WorldWeatherFrag,
        Mode::SkyDisc => Shader::SkyDiscFrag,
        Mode::Celestial => Shader::WorldCelestialFrag,
        Mode::Lightning => Shader::WorldLightningFrag,
        Mode::SkyGlow => Shader::WorldSkyGlowFrag,
        Mode::Crumbling => Shader::WorldCrumblingFrag,
        Mode::Outline => Shader::WorldOutlineFrag,
        Mode::WaterMask => Shader::WorldWaterMaskFrag,
        Mode::Glint => Shader::WorldGlintFrag,
        Mode::EnergySwirl | Mode::Scrolled => Shader::WorldScrollFrag,
        Mode::WorldBorder => Shader::WorldBorderFrag,
        _ => Shader::WorldFrag,
    }
}

/// The world pipeline, for every target of `formats`, its shaders from
/// `code`.
///
/// # Errors
///
/// Out of memory, or shaders the driver refuses.
pub(crate) fn create<B: Backend>(
    device: &B::Device,
    formats: Formats,
    (mode, geometry): (Mode, Geometry),
    code: Code<B>,
) -> anyhow::Result<B::Pipeline> {
    build::<B>(device, formats, (mode, geometry), code, None)
}

/// The world pipeline drawing `mode` and `geometry` in Improved
/// Transparency's `stage` (`pass::oit`), over a depth buffer of
/// `depth_format`.
///
/// # Errors
///
/// Out of memory, shaders the driver refuses, or a draw `stage` has no
/// shader for.
pub(crate) fn create_stage<B: Backend>(
    device: &B::Device,
    depth_format: Format,
    (mode, geometry): (Mode, Geometry),
    stage: OitStage,
    code: Code<B>,
) -> anyhow::Result<B::Pipeline> {
    let formats = Formats {
        color: stage.format(),
        depth: Some(depth_format),
        samples: 1,
    };
    build::<B>(device, formats, (mode, geometry), code, Some(stage))
}

/// `sets` with Improved Transparency's targets at set 6 after them (or
/// their layouts, `table`'s and the inputs', unbound).
fn oit_sets<'a>(sets: &[&'a [LayoutEntry]], table: &'a [LayoutEntry]) -> Vec<&'a [LayoutEntry]> {
    let mut all = sets.to_vec();
    if all.len() < 5 {
        all.push(table);
    }
    if all.len() < 6 {
        all.push(INPUTS);
    }
    all.push(&crate::pipeline::oit::LAYOUT);
    all
}

/// [`create`], or [`create_stage`] with `oit`.
fn build<B: Backend>(
    device: &B::Device,
    formats: Formats,
    (mode, geometry): (Mode, Geometry),
    code: Code<B>,
    oit: Option<OitStage>,
) -> anyhow::Result<B::Pipeline> {
    let (cull, mut depth, mut blend, mask) = if mode == Mode::WaterMask {
        water_mask_parts()
    } else {
        mode_parts(mode)
    };
    if let Some(stage) = oit {
        // Every stage tests the scene's depth and leaves it.
        depth = Some(tested(false));
        blend = Some(stage.blend());
    }
    let vertex = vertex_attributes();
    let weather = weather_pieces(&vertex);
    let particles = particle_quads();
    let lines = line_segments();
    let (vert, vertex_stride) = vertex_shader(mode, geometry);
    let vert = code(device, vert);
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
    let texture: &[LayoutEntry] = &melon_base::gfx::texture::LAYOUT;
    // Sets 1 and 2: the quad table and the multi-draws' offsets, in every
    // world pipeline so the sets bound stay compatible.
    let pull = crate::memory::quad_table::Pull::of::<B>(device);
    let (table, draws) = (pull.layout(), pull.draws_layout());
    let mut frag = fragment_shader(mode, geometry);
    let inputs = reads_inputs(frag);
    if let Some(stage) = oit {
        frag = crate::pipeline::oit::fragment(frag, stage)
            .ok_or_else(|| anyhow::anyhow!("no {stage:?} shader for {mode:?}"))?;
    }
    let sets: &[&[LayoutEntry]] = match (mode, geometry) {
        // The glint's texture in the table's place.
        (Mode::Glint, Geometry::Vertices) => &[texture, texture, draws, GLOBALS],
        // Set 4 unread: the quad table's layout stands in.
        (_, Geometry::Vertices | Geometry::IndirectVertices) if inputs => {
            &[texture, table, draws, GLOBALS, table, INPUTS]
        }
        (
            _,
            Geometry::Vertices | Geometry::IndirectVertices | Geometry::Particles | Geometry::Lines,
        ) => &[texture, table, draws, GLOBALS],
        (_, Geometry::Quads { .. }) if inputs => &[texture, table, draws, GLOBALS, table, INPUTS],
        (_, Geometry::Quads { .. }) => &[texture, table, draws, GLOBALS, table],
        (_, Geometry::Compact) if inputs => &[
            texture,
            &compact::TABLES_LAYOUT,
            draws,
            GLOBALS,
            &compact::MESHES_LAYOUT,
            INPUTS,
        ],
        (_, Geometry::Compact) => &[
            texture,
            &compact::TABLES_LAYOUT,
            draws,
            GLOBALS,
            &compact::MESHES_LAYOUT,
        ],
    };
    let with_oit = oit.map(|_| oit_sets(sets, table));
    let sets = with_oit.as_deref().unwrap_or(sets);
    let frag = code(device, frag);
    let desc = PipelineDesc::<B> {
        push: PUSH_CONSTANT_SIZE,
        vertex_stride: vertex_stride.wrapping_as::<u32>(),
        attributes,
        instance,
        // `weather.vert` leaves the template's colour unread.
        used_locations: (mode == Mode::Weather).then_some(&[0, 1, 3][..]),
        cull,
        depth,
        depth_bias: mode_bias(mode),
        blend,
        mask,
        targets: oit.map_or(1, OitStage::targets),
        ..PipelineDesc::new(vert, frag, sets)
    };
    desc.create(device, formats)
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
