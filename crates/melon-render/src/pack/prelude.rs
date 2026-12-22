//! What feeds a pack's gbuffers programs Melon's vertex data: per kind of
//! draw, a vertex prelude reading what Melon's own world shaders read
//! (the same sets and push constants, `world_push.glsl`) and filling the
//! fixed-function globals the translated code reads (`gl_Vertex`,
//! `gl_Color`, `gl_MultiTexCoord*`, `gl_Normal`, the matrices).
//!
//! The pipelines keep Melon's world layout, sets 0 to 4 and the push
//! constants, so every draw path binds and pushes as for vanilla; the
//! pack's samplers are set 5, its uniform block and Melon's frame block
//! for it set 6.
//!
//! The modelview comes from the draw's pushed `projection * view *
//! model` with Melon's projection undone ([`FrameBlock`]); the pack's own
//! GL projection follows. Light coordinates are vanilla's `UV2` (block
//! and sky light × 16), turned into texture coordinates by
//! `gl_TextureMatrix[1]` as `OptiFine`'s lightmap matrix does.

use glam::Mat4;
use melon_shaderpack::load::Geometry;

/// The draw's texture: Melon's texture set.
pub(crate) const TEXTURE_SET: u32 = 0;
/// The pack's samplers and its uniform block (binding 0) with Melon's
/// frame block (binding 1).
pub(crate) const SAMPLER_SET: u32 = 5;
pub(crate) const UNIFORM_SET: u32 = 6;

/// `MC_HAND_DEPTH`: the hand's depth, scaled toward the middle.
pub(crate) const HAND_DEPTH: f32 = 0.125;

/// The kinds of draw, each a vertex variant of every geometry program.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum DrawKind {
    /// `TerrainQuad`s read from set 4, the offset pushed.
    Terrain,
    /// The same as multi-draws: the offset per draw (set 2).
    TerrainMulti,
    /// Block quads of `WorldVertex`es (lava, sorted translucent terrain):
    /// their face gives the normal.
    Blocks,
    BlocksMulti,
    /// Models (entities, the sky, clouds): normals from their quad's
    /// corners, read from set 4 at the pushed base.
    Models,
    /// The first-person hand: its own projection, its depth scaled.
    Hand,
    /// Compact translucent quads (`translucent.vert`): water and the
    /// translucent blocks as multi-draws.
    Compact,
    /// Particles (`particle.vert`): a `ParticleQuad` per instance, its
    /// corners made here.
    Particles,
    /// Rain and snow (`weather.vert`): the template's drop streaks, a
    /// column's piece per instance.
    Weather,
    /// Lines and points (`lines.vert`): a `LineSegment` per instance,
    /// widened on screen after the pack's own vertex stage.
    Lines,
}

impl DrawKind {
    pub(crate) const ALL: [Self; 10] = [
        Self::Terrain,
        Self::TerrainMulti,
        Self::Blocks,
        Self::BlocksMulti,
        Self::Models,
        Self::Hand,
        Self::Compact,
        Self::Particles,
        Self::Weather,
        Self::Lines,
    ];

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Terrain => "terrain",
            Self::TerrainMulti => "terrain_multi",
            Self::Blocks => "blocks",
            Self::BlocksMulti => "blocks_multi",
            Self::Models => "models",
            Self::Hand => "hand",
            Self::Compact => "compact",
            Self::Particles => "particles",
            Self::Weather => "weather",
            Self::Lines => "lines",
        }
    }

    /// Whether its vertices come as `WorldVertex` attributes.
    pub(crate) fn vertex_input(self) -> bool {
        !matches!(
            self,
            Self::Terrain
                | Self::TerrainMulti
                | Self::Compact
                | Self::Particles
                | Self::Weather
                | Self::Lines
        )
    }
}

/// Melon's frame block for the pack (set 6, binding 1), std140.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct FrameBlock {
    /// Melon's world projection undone, and the pack's.
    pub inverse_projection: [f32; 16],
    pub projection: [f32; 16],
    /// The hand's.
    pub hand_inverse_projection: [f32; 16],
    pub hand_projection: [f32; 16],
    /// The shadow pass's (`shadowProjection`).
    pub shadow_projection: [f32; 16],
    pub fog_color: [f32; 4],
    /// Density, start, end, `1 / (end - start)`.
    pub fog: [f32; 4],
    /// By the meshes' dense block id: the pack's (`mc_Entity.x`); -1 at 0.
    pub block_ids: [i32; 256],
    /// x: `oldLighting=false`, vanilla's directional shade taken back out
    /// of the blocks' colours (1) or kept (0); y: `separateAo=true`, the
    /// terrain's ambient occlusion in its colour's alpha (1).
    pub options: [i32; 4],
}

/// Its size, after the pack's block in the same ring.
pub(crate) const FRAME_BLOCK_SIZE: usize = std::mem::size_of::<FrameBlock>();
const _: () = assert!(FRAME_BLOCK_SIZE == 5 * 64 + 32 + 4 * 256 + 16);

impl FrameBlock {
    pub(crate) fn new(
        (world, pack): (Mat4, Mat4),
        (hand_world, hand_pack): (Mat4, Mat4),
        fog_color: [f32; 4],
        fog: [f32; 4],
        shadow_projection: Mat4,
    ) -> Self {
        Self {
            inverse_projection: world.inverse().to_cols_array(),
            projection: pack.to_cols_array(),
            hand_inverse_projection: hand_world.inverse().to_cols_array(),
            hand_projection: hand_pack.to_cols_array(),
            shadow_projection: shadow_projection.to_cols_array(),
            fog_color,
            fog,
            block_ids: [-1; 256],
            options: [0; 4],
        }
    }

    pub(crate) fn bytes(&self) -> Vec<u8> {
        let floats = self
            .inverse_projection
            .iter()
            .chain(&self.projection)
            .chain(&self.hand_inverse_projection)
            .chain(&self.hand_projection)
            .chain(&self.shadow_projection)
            .chain(&self.fog_color)
            .chain(&self.fog);
        floats
            .flat_map(|f| f.to_le_bytes())
            .chain(
                self.block_ids
                    .iter()
                    .chain(&self.options)
                    .flat_map(|i| i.to_le_bytes()),
            )
            .collect()
    }
}

/// The push constants of `world_push.glsl` and the frame block.
const COMMON: &str = "\
layout(push_constant) uniform _m_Push {
    layout(offset = 0) mat4 view_proj;
    layout(offset = 64) vec4 ambient;
    layout(offset = 80) vec4 params;
    layout(offset = 96) vec4 offset;
    layout(offset = 112) vec4 view;
} _m_pc;
layout(set = 6, binding = 1, std140) uniform _m_FrameBlock {
    mat4 inverse_projection;
    mat4 projection;
    mat4 hand_inverse_projection;
    mat4 hand_projection;
    mat4 shadow_projection;
    vec4 fog_color;
    vec4 fog;
    ivec4 block_ids[64];
    ivec4 options;
} _m_frame;
// Vanilla's directional shade by `Direction` (down, up, north, south,
// west, east): with `oldLighting=false` taken back out of a block's
// colour, which has it baked in.
const float _m_SHADE[6] = float[6](0.5, 1.0, 0.8, 0.8, 0.6, 0.6);
vec3 _m_unshaded(vec3 color, uint face) {
    return _m_frame.options.x != 0 ? color / _m_SHADE[min(face, 5u)] : color;
}
void _m_fog() {
    _m_Fog = _m_FogParameters(_m_frame.fog_color, _m_frame.fog.x, _m_frame.fog.y, _m_frame.fog.z, _m_frame.fog.w);
}
// The draw's texture (`TEXTURE_SET`), beside the pack's name for it.
layout(set = 0, binding = 0) uniform sampler2D _m_t_draw;
// The draw's `entityId`, `blockEntityId` (pushed in `view.yz`),
// `renderStage` (`view.w`'s low 6 bits), `currentRenderedItemId` (above
// the 7th: 0 none, else the id plus 2), `entityColor` (the overlay in
// `offset.w`: hurt red above 0, white below) and `atlasSize`: the
// texture's size where it is an atlas (terrain, crumbling, particles,
// and a model drawn from the block atlas: bit 6 set), else 0.
void _m_draw() {
    _m_d_entityId = int(_m_pc.view.y);
    _m_d_blockEntityId = int(_m_pc.view.z);
    int pushed = int(_m_pc.view.w);
    _m_d_renderStage = pushed & 63;
    int item = pushed >> 7;
    _m_d_currentRenderedItemId = item == 0 ? 0 : item - 2;
    float overlay = _m_pc.offset.w;
    _m_d_entityColor = vec4(overlay > 0.0 ? vec3(1.0, 0.0, 0.0) : vec3(1.0), abs(overlay));
    int stage = _m_d_renderStage;
    bool atlas = (pushed & 64) != 0 || stage == 8 || stage == 9 || stage == 10 || stage == 13 || stage == 17 || stage == 18 || stage == 19;
    _m_d_atlasSize = atlas ? textureSize(_m_t_draw, 0) : ivec2(0);
}
";

/// What every vertex kind does with a draw's model-view and light.
const VERTEX_COMMON: &str = "\
// OptiFine's lightmap matrix: `UV2` (light × 16) to the lightmap's texels.
const mat4 _m_LIGHTMAP_MATRIX = mat4(
    1.0 / 256.0, 0.0, 0.0, 0.0,
    0.0, 1.0 / 256.0, 0.0, 0.0,
    0.0, 0.0, 1.0 / 256.0, 0.0,
    1.0 / 32.0, 1.0 / 32.0, 1.0 / 32.0, 1.0);
// `Direction`'s normals: down, up, north, south, west, east.
const vec3 _m_FACE_NORMAL[6] = vec3[6](vec3(0.0, -1.0, 0.0), vec3(0.0, 1.0, 0.0),
    vec3(0.0, 0.0, -1.0), vec3(0.0, 0.0, 1.0), vec3(-1.0, 0.0, 0.0), vec3(1.0, 0.0, 0.0));
mat4 _m_translate(vec3 by) {
    return mat4(1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, by, 1.0);
}
// Set in the shadow pass's pipelines: the pushed matrix is the shadow
// model-view itself, `shadowProjection` follows.
layout(constant_id = 1) const bool _m_shadow = false;
void _m_state(mat4 model_view, vec2 light) {
    _m_draw();
#ifdef _M_HAND
    _m_ModelViewMatrix = _m_frame.hand_inverse_projection * model_view;
    _m_ProjectionMatrix = _m_frame.hand_projection;
#else
    if (_m_shadow) {
        _m_ModelViewMatrix = model_view;
        _m_ProjectionMatrix = _m_frame.shadow_projection;
    } else {
        _m_ModelViewMatrix = _m_frame.inverse_projection * model_view;
        _m_ProjectionMatrix = _m_frame.projection;
    }
#endif
    _m_TextureMatrix[1] = _m_LIGHTMAP_MATRIX;
    _m_TextureMatrix[2] = _m_LIGHTMAP_MATRIX;
    _m_MultiTexCoord1 = vec4(light, 0.0, 1.0);
    _m_MultiTexCoord2 = _m_MultiTexCoord1;
    _m_fog();
}
// The tangent along the texture's u in the plane of p0 p1 p2, and its
// handedness against `normal`.
vec4 _m_tangent(vec3 p0, vec3 p1, vec3 p2, vec2 t0, vec2 t1, vec2 t2, vec3 normal) {
    vec3 e1 = p1 - p0;
    vec3 e2 = p2 - p0;
    vec2 d1 = t1 - t0;
    vec2 d2 = t2 - t0;
    float det = d1.x * d2.y - d2.x * d1.y;
    if (abs(det) < 1e-12) {
        return vec4(1.0, 0.0, 0.0, 1.0);
    }
    vec3 t = (e1 * d2.y - e2 * d1.y) / det;
    vec3 b = (e2 * d1.x - e1 * d2.x) / det;
    if (dot(t, t) < 1e-20) {
        return vec4(1.0, 0.0, 0.0, 1.0);
    }
    t = normalize(t);
    return vec4(t, dot(cross(normal, t), b) < 0.0 ? -1.0 : 1.0);
}
// `mc_Entity` of a mesh's dense block id (0: none, -1).
void _m_block(uint id) {
    id = min(id, 255u);
    _m_a_mc_Entity = vec4(float(_m_frame.block_ids[id >> 2][id & 3u]), -1.0, 0.0, 0.0);
}
#if defined(_M_HAND)
void _m_finish() {
    gl_Position.z *= _M_HAND_DEPTH;
}
#elif !defined(_M_LINES)
void _m_finish() {}
#endif
";

/// `TerrainQuad`s, as `terrain.vert` reads them.
const TERRAIN: &str = "\
layout(std430, set = 4, binding = 0) readonly buffer _m_Quads {
    uint words[];
} _m_quads;
struct _m_Corner {
    float x, y, z;
    uint uv;
    uint color;
    uint face;
};
layout(std430, set = 1, binding = 0) readonly buffer _m_QuadTable {
    _m_Corner corners[];
} _m_table;
#ifdef _M_MULTI
layout(std430, set = 2, binding = 0) readonly buffer _m_DrawOffsets {
    vec4 offsets[];
} _m_draws;
vec3 _m_draw_offset() {
    return _m_draws.offsets[gl_InstanceIndex].xyz;
}
#else
vec3 _m_draw_offset() {
    return _m_pc.offset.xyz;
}
#endif
const vec2 _m_OFFSET_LIMIT[4] = vec2[](vec2(0.25, 0.0), vec2(0.25, 0.2), vec2(0.125, 0.0), vec2(0.25, 0.1));
vec3 _m_corner_pos(uint index, uint corner) {
    _m_Corner c = _m_table.corners[index * 4u + corner];
    return vec3(c.x, c.y, c.z);
}
vec2 _m_corner_uv(uint index, uint corner) {
    return unpackUnorm2x16(_m_table.corners[index * 4u + corner].uv);
}
void _m_init() {
    uint q = uint(gl_VertexIndex) >> 2;
    uint vertex = uint(gl_VertexIndex) & 3u;
    uint word = q * 5u;
    uvec4 quad = uvec4(_m_quads.words[word], _m_quads.words[word + 1u],
        _m_quads.words[word + 2u], _m_quads.words[word + 3u]);
    vec4 tint = unpackUnorm4x8(_m_quads.words[word + 4u]);
    _m_block(_m_quads.words[word + 4u] >> 24);
    uint index = quad.x & 0x1FFFFFu;
    _m_Corner corner = _m_table.corners[index * 4u + vertex];
    uint at = quad.y;
    vec3 block = vec3(float(at & 15u), float((at >> 8) & 0xFFFu), float((at >> 4) & 15u));
    vec3 jitter = vec3(0.0);
    uint kind = (quad.x >> 21) & 7u;
    if (kind != 0u) {
        vec2 limit = _m_OFFSET_LIMIT[kind - 1u];
        vec3 n = vec3(float((at >> 20) & 15u), float((at >> 24) & 15u), float(at >> 28)) / 15.0;
        vec2 xz = clamp((n.xz - 0.5) * 0.5, -limit.x, limit.x);
        jitter = vec3(xz.x, (n.y - 1.0) * limit.y, xz.y);
    }
    vec3 pos = vec3(corner.x, corner.y, corner.z) + block + jitter;
    _m_Vertex = vec4(pos, 1.0);
    uint light = (vertex < 2u ? quad.z : quad.w) >> (12u * (vertex & 1u));
    vec2 levels = vec2(float(light & 63u), float((light >> 6) & 63u)) / 4.0;
    _m_state(_m_pc.view_proj * _m_translate(_m_draw_offset()), levels * 16.0);
    uint ao_field = (quad.x >> 24) | ((quad.z >> 24) << 8) | ((quad.w >> 24) << 16);
    float ao = float((((ao_field >> (6u * vertex)) & 63u) * 255u) / 60u) / 255.0;
    vec4 color = unpackUnorm4x8(corner.color);
    vec3 rgb = _m_unshaded(color.rgb, corner.face) * tint.rgb;
    // `separateAo=true`: the ambient occlusion in alpha, not in the colour.
    _m_Color = _m_frame.options.y != 0 ? vec4(rgb, ao) : vec4(rgb * ao, color.a);
    vec2 uv = unpackUnorm2x16(corner.uv);
    _m_MultiTexCoord0 = vec4(uv, 0.0, 1.0);
    _m_Normal = _m_FACE_NORMAL[min(corner.face, 5u)];
    vec2 mid = (_m_corner_uv(index, 0u) + _m_corner_uv(index, 1u)
        + _m_corner_uv(index, 2u) + _m_corner_uv(index, 3u)) * 0.25;
    _m_a_mc_midTexCoord = vec4(mid, 0.0, 1.0);
    _m_a_at_tangent = _m_tangent(_m_corner_pos(index, 0u), _m_corner_pos(index, 1u),
        _m_corner_pos(index, 2u), _m_corner_uv(index, 0u), _m_corner_uv(index, 1u),
        _m_corner_uv(index, 2u), _m_Normal);
    _m_a_at_midBlock = vec4((block + 0.5 - pos) * 64.0, 0.0);
}
";

/// `WorldVertex` attributes, as `world.vert` reads them.
const VERTICES: &str = "\
layout(location = 0) in vec3 _m_in_pos;
layout(location = 1) in vec2 _m_in_uv;
layout(location = 2) in vec4 _m_in_color;
layout(location = 3) in uvec2 _m_in_light;
layout(location = 4) in uint _m_in_face;
layout(location = 5) in uint _m_in_block;
#ifdef _M_MULTI
layout(std430, set = 2, binding = 0) readonly buffer _m_DrawOffsets {
    vec4 offsets[];
} _m_draws;
vec3 _m_draw_offset() {
    return _m_draws.offsets[gl_InstanceIndex].xyz;
}
#else
vec3 _m_draw_offset() {
    return _m_pc.offset.xyz;
}
#endif
#ifdef _M_MODELS
// The mesh's vertices, seven words each (`WorldVertex`), from the pushed
// base: a quad's corners give its normal.
layout(std430, set = 4, binding = 0) readonly buffer _m_Vertices {
    uint words[];
} _m_vertices;
vec3 _m_pulled(uint v) {
    uint w = v * 7u;
    return vec3(uintBitsToFloat(_m_vertices.words[w]), uintBitsToFloat(_m_vertices.words[w + 1u]),
        uintBitsToFloat(_m_vertices.words[w + 2u]));
}
vec2 _m_pulled_uv(uint v) {
    uint w = v * 7u;
    return vec2(uintBitsToFloat(_m_vertices.words[w + 3u]), uintBitsToFloat(_m_vertices.words[w + 4u]));
}
#endif
void _m_init() {
    _m_Vertex = vec4(_m_in_pos, 1.0);
    // Above 240: lit by the draw, whose light levels are pushed in `ambient`.
    bool lit = _m_in_light.x <= 240u;
    vec2 light = lit ? vec2(_m_in_light) : _m_pc.ambient.xy * 240.0;
    _m_state(_m_pc.view_proj * _m_translate(_m_draw_offset()), light);
    _m_Color = vec4(_m_in_color.rgb, _m_in_color.a * _m_pc.ambient.a);
    _m_MultiTexCoord0 = vec4(_m_in_uv, 0.0, 1.0);
#ifdef _M_MODELS
    // A block entity's vertices carry their block's id (`blockEntityId`).
    if (_m_in_block != 0u) {
        uint id = min(_m_in_block, 255u);
        _m_d_blockEntityId = _m_frame.block_ids[id >> 2][id & 3u];
    }
    uint base = uint(_m_pc.view.x);
    uint first = base + ((uint(gl_VertexIndex) - base) & ~3u);
    vec3 p0 = _m_pulled(first);
    vec3 p1 = _m_pulled(first + 1u);
    vec3 p2 = _m_pulled(first + 2u);
    vec3 n = cross(p1 - p0, p2 - p0);
    _m_Normal = dot(n, n) > 1e-20 ? normalize(n) : vec3(0.0, 1.0, 0.0);
    vec2 t0 = _m_pulled_uv(first);
    vec2 t1 = _m_pulled_uv(first + 1u);
    vec2 t2 = _m_pulled_uv(first + 2u);
    vec2 t3 = _m_pulled_uv(first + 3u);
    _m_a_mc_midTexCoord = vec4((t0 + t1 + t2 + t3) * 0.25, 0.0, 1.0);
    _m_a_at_tangent = _m_tangent(p0, p1, p2, t0, t1, t2, _m_Normal);
    // A model's baked shade (`geometry::shaded_face`): 0x80 and 127ths.
    if (_m_in_face >= 0x80u && _m_frame.options.x != 0) {
        _m_Color.rgb /= max(float(_m_in_face & 0x7Fu) / 127.0, 1.0 / 127.0);
    }
#else
    // A block quad: its face's normal; no corners to read.
    _m_Normal = _m_FACE_NORMAL[min(_m_in_face, 5u)];
    _m_Color.rgb = _m_unshaded(_m_Color.rgb, _m_in_face);
    _m_block(_m_in_block);
    _m_a_mc_midTexCoord = vec4(_m_in_uv, 0.0, 1.0);
#endif
}
";

/// Compact translucent quads, as `translucent.vert` reads them; the quad
/// decoding is `translucent_quad.glsl`'s, its names prefixed.
const COMPACT: &str = "\
struct _m_Corner {
    float x, y, z;
    uint uv;
    uint color;
    uint face;
};
layout(std430, set = 1, binding = 0) readonly buffer _m_QuadTable {
    _m_Corner corners[];
} _m_table;
layout(std430, set = 1, binding = 1) readonly buffer _m_QuadUvs {
    vec2 uvs[];
} _m_table_uv;
layout(std430, set = 1, binding = 2) readonly buffer _m_Tables {
    vec4 sprites[3];
    float unorm[256];
} _m_tables;
layout(std430, set = 2, binding = 0) readonly buffer _m_DrawData {
    vec4 data[];
} _m_draws;
layout(std430, set = 4, binding = 0) readonly buffer _m_CompactQuads {
    uint words[];
} _m_compact;
layout(std430, set = 4, binding = 1) readonly buffer _m_Order {
    uint words[];
} _m_order;
// The dimension's cardinal light stays out: packs light faces themselves.
float _m_translucent_cardinal(uint face) {
    return 1.0;
}
";

/// `translucent.vert`'s main, for the pack.
const COMPACT_INIT: &str = "\
// A water face's side (up, down, north, south, west, east).
const vec3 _m_SIDE_NORMAL[6] = vec3[6](vec3(0.0, 1.0, 0.0), vec3(0.0, -1.0, 0.0),
    vec3(0.0, 0.0, -1.0), vec3(0.0, 0.0, 1.0), vec3(-1.0, 0.0, 0.0), vec3(1.0, 0.0, 0.0));
void _m_init() {
    uint place = uint(gl_VertexIndex) >> 2;
    uint k = uint(gl_VertexIndex) & 3u;
    vec4 origin = _m_draws.data[2 * gl_InstanceIndex];
    uvec4 bases = floatBitsToUint(_m_draws.data[2 * gl_InstanceIndex + 1]);
    uint entry = bases.y + place;
    uint pair = _m_order.words[entry >> 1];
    uint q = bases.x + ((entry & 1u) != 0u ? pair >> 16 : pair & 0xFFFFu);
    uint words[8];
    for (uint i = 0u; i < 8u; i++) {
        words[i] = _m_compact.words[q * 8u + i];
    }
    _m_TranslucentVertex v = _m_translucent_vertex(words, k);
    _m_Vertex = vec4(v.pos, 1.0);
    _m_state(_m_pc.view_proj * _m_translate(origin.xyz), vec2(v.light));
    _m_Color = vec4(v.color) / 255.0;
    _m_MultiTexCoord0 = vec4(v.uv, 0.0, 1.0);
    if ((words[4] >> 24) >= _m_BLOCK_BASE) {
        uint index = words[0] & 0x1FFFFFu;
        uint face = _m_table.corners[index * 4u].face;
        _m_Normal = _m_FACE_NORMAL[min(face, 5u)];
        _m_Color.rgb = _m_unshaded(_m_Color.rgb, face);
        _m_block((words[4] >> 24) - _m_BLOCK_BASE);
    } else {
        _m_block(words[5] >> 24);
        uint side = min((words[4] >> 12) & 7u, 5u);
        bool flipped = ((words[4] >> 15) & 1u) != 0u;
        _m_Normal = _m_SIDE_NORMAL[side] * (flipped ? -1.0 : 1.0);
        // The side as a `Direction`: up and down the other way round.
        _m_Color.rgb = _m_unshaded(_m_Color.rgb, side < 2u ? 1u - side : side);
    }
    _m_a_mc_midTexCoord = vec4(v.uv, 0.0, 1.0);
}
";

/// `ParticleQuad`s, one an instance, as `particle.vert` reads them. The
/// quad faces the camera: its normal is `right x up` (GL's particles
/// have none; the default would face +z whatever the view).
const PARTICLES: &str = "\
layout(location = 0) in vec3 _m_in_center;
layout(location = 1) in vec4 _m_in_axes;
layout(location = 2) in vec2 _m_in_axes2;
layout(location = 3) in vec4 _m_in_uv;
layout(location = 4) in vec4 _m_in_color;
layout(location = 5) in uvec2 _m_in_light;
// Counter-clockwise as the camera sees it.
const vec2 _m_CORNERS[4] = vec2[](vec2(-1.0, -1.0), vec2(1.0, -1.0), vec2(1.0, 1.0), vec2(-1.0, 1.0));
void _m_init() {
    vec2 corner = _m_CORNERS[gl_VertexIndex & 3];
    vec3 right = _m_in_axes.xyz;
    vec3 up = vec3(_m_in_axes.w, _m_in_axes2);
    _m_Vertex = vec4(_m_in_center + right * corner.x + up * corner.y, 1.0);
    // Above 240: lit by nothing, at full brightness.
    bool lit = _m_in_light.x <= 240u;
    _m_state(_m_pc.view_proj * _m_translate(_m_pc.offset.xyz), lit ? vec2(_m_in_light) : vec2(240.0));
    _m_Color = vec4(_m_in_color.rgb, _m_in_color.a * _m_pc.ambient.a);
    vec2 uv = vec2(corner.x < 0.0 ? _m_in_uv.z : _m_in_uv.x, corner.y < 0.0 ? _m_in_uv.w : _m_in_uv.y);
    _m_MultiTexCoord0 = vec4(uv, 0.0, 1.0);
    vec3 n = cross(right, up);
    _m_Normal = dot(n, n) > 1e-20 ? normalize(n) : vec3(0.0, 0.0, 1.0);
    _m_a_mc_midTexCoord = vec4((_m_in_uv.xy + _m_in_uv.zw) * 0.5, 0.0, 1.0);
    _m_a_at_tangent = dot(right, right) > 1e-20 ? vec4(normalize(right), 1.0) : vec4(1.0, 0.0, 0.0, 1.0);
}
";

/// Rain and snow, as `weather.vert` places a streak of the template on its
/// column's piece; a piece with nothing of the streak collapses to a
/// point. White, the piece's fade in alpha, its light levels as `UV2`.
const WEATHER: &str = "\
layout(location = 0) in vec3 _m_in_streak;
layout(location = 1) in vec2 _m_in_texel;
layout(location = 3) in uvec2 _m_in_corner;
layout(location = 4) in vec3 _m_in_place;
layout(location = 5) in vec2 _m_in_place2;
layout(location = 6) in vec4 _m_in_color;
layout(location = 7) in vec3 _m_in_span;
layout(location = 8) in vec2 _m_in_repeat;
layout(location = 9) in uvec2 _m_in_light;
void _m_init() {
    float width = _m_in_texel.x;
    float s_lo = fract(_m_in_streak.x * width - _m_in_span.y);
    float s_hi = s_lo + width;
    vec2 s = _m_in_corner.y == 0u ? vec2(s_lo, min(s_hi, 1.0)) : vec2(0.0, s_hi - 1.0);
    float bottom = _m_in_place2.y;
    float top = _m_in_span.x;
    float v_top = _m_in_span.z;
    float v_bottom = v_top + (top - bottom) * 0.25;
    vec2 v = vec2(max(_m_in_repeat.x + _m_in_streak.y, v_top),
        min(_m_in_repeat.x + _m_in_streak.z, v_bottom));
    _m_state(_m_pc.view_proj * _m_translate(_m_pc.offset.xyz), vec2(_m_in_light));
    _m_Normal = vec3(0.0, 1.0, 0.0);
    if (s.y <= s.x || v.y <= v.x) {
        // Nothing of the streak on this piece: every corner at one point.
        _m_Vertex = vec4(0.0, 0.0, 0.0, 1.0);
        _m_Color = vec4(0.0);
        return;
    }
    uint corner = _m_in_corner.x;
    float at_s = (corner == 1u || corner == 2u) ? s.y : s.x;
    float at_v = corner >= 2u ? v.y : v.x;
    vec2 half_size = vec2(_m_in_place.z, _m_in_place2.x);
    vec2 xz = _m_in_place.xy - half_size + at_s * 2.0 * half_size;
    _m_Vertex = vec4(xz.x, top - (at_v - v_top) * 4.0, xz.y, 1.0);
    _m_Color = vec4(1.0, 1.0, 1.0, _m_in_color.a * _m_pc.ambient.a);
    vec2 uv = vec2(_m_in_span.y + at_s, at_v);
    _m_MultiTexCoord0 = vec4(uv, 0.0, 1.0);
    _m_a_mc_midTexCoord = vec4(uv, 0.0, 1.0);
}
";

/// `LineSegment`s, as `lines.vert` reads them (Iris's `gbuffers_line`):
/// the pack sees the segment's end as the vertex and its direction as the
/// normal (vanilla's line `Normal`); `_m_finish` then moves the corner
/// sideways on screen by half the width, from the pack's own position.
const LINES: &str = "\
layout(location = 0) in vec3 _m_in_a;
layout(location = 1) in vec4 _m_in_color;
layout(location = 2) in vec3 _m_in_b;
layout(location = 3) in uint _m_in_width;
layout(location = 4) in uint _m_in_point;
// Melon's globals (set 3) up to `screen`: the frame's size in pixels.
layout(std140, set = 3, binding = 0) uniform _m_Globals {
    vec4 before[7];
    vec4 screen;
} _m_globals_block;
// Vanilla's `VIEW_SHRINK`, toward the eye pushed in `offset`.
const float _m_VIEW_SHRINK = 1.0 - (1.0 / 256.0);
const vec2 _m_CORNERS[4] = vec2[](vec2(-1.0, -1.0), vec2(1.0, -1.0), vec2(1.0, 1.0), vec2(-1.0, 1.0));
void _m_init() {
    uint corner = uint(gl_VertexIndex) & 3u;
    vec3 eye = _m_pc.offset.xyz;
    vec3 pos = corner < 2u ? _m_in_a : _m_in_b;
    _m_Vertex = vec4(eye + (pos - eye) * _m_VIEW_SHRINK, 1.0);
    _m_state(_m_pc.view_proj, vec2(240.0));
    _m_Color = vec4(_m_in_color.rgb, _m_in_color.a * _m_pc.ambient.a);
    _m_MultiTexCoord0 = vec4(0.5, 0.5, 0.0, 1.0);
    vec3 along = _m_in_b - _m_in_a;
    _m_Normal = _m_in_point == 0u && dot(along, along) > 1e-20 ? normalize(along) : vec3(0.0, 0.0, 1.0);
    _m_a_mc_midTexCoord = vec4(0.5, 0.5, 0.0, 1.0);
}
void _m_finish() {
    uint corner = uint(gl_VertexIndex) & 3u;
    mat4 mvp = _m_ProjectionMatrix * _m_ModelViewMatrix;
    vec4 clip = mvp * _m_Vertex;
    vec2 half_width = vec2(float(_m_in_width) / 16.0) / _m_globals_block.screen.xy;
    vec2 offset;
    if (_m_in_point != 0u) {
        offset = _m_CORNERS[corner] * half_width;
    } else {
        vec4 along = mvp * vec4(normalize(_m_in_b - _m_in_a), 0.0);
        vec2 screen = (along.xy * clip.w - clip.xy * along.w) * _m_globals_block.screen.xy;
        vec2 dir = dot(screen, screen) > 1.0e-20 ? normalize(screen) : vec2(1.0, 0.0);
        float side = corner == 0u || corner == 3u ? 1.0 : -1.0;
        offset = vec2(-dir.y, dir.x) * half_width * side;
    }
    gl_Position.xy += offset * gl_Position.w;
}
";

/// The names `translucent_quad.glsl` declares or expects, which get `_m_`.
const COMPACT_NAMES: [&str; 13] = [
    "BLOCK_BASE",
    "Corner",
    "table",
    "table_uv",
    "tables",
    "TranslucentVertex",
    "FLUID_OFFSET",
    "UV_INSET",
    "atlas_uv",
    "block_vertex",
    "fluid_vertex",
    "translucent_vertex",
    "translucent_cardinal",
];

/// `text` with every whole identifier of `names` prefixed `_m_`.
fn prefixed(text: &str, names: &[&str]) -> String {
    let mut out = String::with_capacity(text.len() + 256);
    let mut word = String::new();
    let flush = |word: &mut String, out: &mut String| {
        if names.contains(&word.as_str()) {
            out.push_str("_m_");
        }
        out.push_str(word);
        word.clear();
    };
    for c in text.chars() {
        if c.is_ascii_alphanumeric() || c == '_' {
            word.push(c);
        } else {
            flush(&mut word, &mut out);
            out.push(c);
        }
    }
    flush(&mut word, &mut out);
    out
}

/// The fragment stage: the fog, the draw's ids and the 1.17+ matrices
/// (Iris's `modelViewMatrix` in every stage): the pushed model-view
/// without a multi-draw's section offset, the hand's (stages 16 and 23)
/// or the shadow camera's projection.
const FRAGMENT: &str = "\
layout(constant_id = 1) const bool _m_shadow = false;
void _m_init() {
    _m_fog();
    _m_draw();
    // A line's `offset` is the eye, not a translation (`LINES`).
    vec3 by = _m_d_renderStage == 14 ? vec3(0.0) : _m_pc.offset.xyz;
    mat4 model_view = _m_pc.view_proj * mat4(1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, by, 1.0);
    if (_m_shadow) {
        _m_ModelViewMatrix = model_view;
        _m_ProjectionMatrix = _m_frame.shadow_projection;
    } else if (_m_d_renderStage == 16 || _m_d_renderStage == 23) {
        _m_ModelViewMatrix = _m_frame.hand_inverse_projection * model_view;
        _m_ProjectionMatrix = _m_frame.hand_projection;
    } else {
        _m_ModelViewMatrix = _m_frame.inverse_projection * model_view;
        _m_ProjectionMatrix = _m_frame.projection;
    }
    _m_TextureMatrix[1] = mat4(
        1.0 / 256.0, 0.0, 0.0, 0.0,
        0.0, 1.0 / 256.0, 0.0, 0.0,
        0.0, 0.0, 1.0 / 256.0, 0.0,
        1.0 / 32.0, 1.0 / 32.0, 1.0 / 32.0, 1.0);
    _m_TextureMatrix[2] = _m_TextureMatrix[1];
}
";

/// Each kind's vertex prelude, for [`Geometry`].
fn vertex_prelude(kind: DrawKind) -> String {
    let defines = match kind {
        DrawKind::Terrain
        | DrawKind::Blocks
        | DrawKind::Compact
        | DrawKind::Particles
        | DrawKind::Weather => "",
        DrawKind::Lines => "#define _M_LINES\n",
        DrawKind::TerrainMulti | DrawKind::BlocksMulti => "#define _M_MULTI\n",
        DrawKind::Models => "#define _M_MODELS\n",
        DrawKind::Hand => "#define _M_MODELS\n#define _M_HAND\n",
    };
    let defines = format!("{defines}#define _M_HAND_DEPTH {HAND_DEPTH:?}\n");
    let body = match kind {
        DrawKind::Compact => {
            let quad = prefixed(
                include_str!("../../../../shaders/translucent_quad.glsl"),
                &COMPACT_NAMES,
            );
            format!("{COMPACT}{quad}\n{COMPACT_INIT}")
        }
        DrawKind::Particles => PARTICLES.to_owned(),
        DrawKind::Weather => WEATHER.to_owned(),
        DrawKind::Lines => LINES.to_owned(),
        _ if kind.vertex_input() => VERTICES.to_owned(),
        _ => TERRAIN.to_owned(),
    };
    format!("{defines}{COMMON}{VERTEX_COMMON}{body}")
}

/// The preludes and sets a pack is compiled with, for this renderer.
pub fn geometry() -> Geometry<'static> {
    use std::sync::OnceLock;
    static PRELUDES: OnceLock<(Vec<(&'static str, &'static str)>, &'static str)> = OnceLock::new();
    let (kinds, fragment) = PRELUDES.get_or_init(|| {
        let kinds = DrawKind::ALL
            .iter()
            .map(|&k| {
                let prelude: &'static str = Box::leak(vertex_prelude(k).into_boxed_str());
                (k.name(), prelude)
            })
            .collect();
        let fragment: &'static str = Box::leak(format!("{COMMON}{FRAGMENT}").into_boxed_str());
        (kinds, fragment)
    });
    Geometry {
        kinds,
        fragment,
        texture: (TEXTURE_SET, 0),
        sampler_set: SAMPLER_SET,
        uniform_set: UNIFORM_SET,
        features: &[],
    }
}

/// The Iris features a device of `features` gives packs: `CUSTOM_IMAGES`
/// (images written in any stage, in the formats packs name, read and
/// written without one) and `COMPUTE_SHADERS`.
#[must_use]
pub(crate) fn iris_features(features: majestix_core::backend::Features) -> &'static [&'static str] {
    use majestix_core::backend::Features as F;
    let images = F::STORAGE_TEXTURE
        | F::STORES_IN_VERTEX
        | F::STORES_IN_FRAGMENT
        | F::STORAGE_TEXTURE_EXTENDED_FORMATS
        | F::STORAGE_TEXTURE_WRITE_WITHOUT_FORMAT
        | F::STORAGE_TEXTURE_READ_WITHOUT_FORMAT;
    match (features.contains(images), features.contains(F::COMPUTE)) {
        (true, true) => &["CUSTOM_IMAGES", "COMPUTE_SHADERS"],
        (true, false) => &["CUSTOM_IMAGES"],
        (false, true) => &["COMPUTE_SHADERS"],
        (false, false) => &[],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The frame block's bytes are its std140 layout: the matrices, the
    /// fog, the block ids (an `ivec4` per four), the options.
    #[test]
    fn the_frame_block_lays_out_as_declared() {
        let mut block = FrameBlock::new(
            (Mat4::IDENTITY, Mat4::IDENTITY),
            (Mat4::IDENTITY, Mat4::IDENTITY),
            [0.0; 4],
            [0.0; 4],
            Mat4::IDENTITY,
        );
        block.block_ids[1] = 10008;
        block.options[0] = 1;
        let bytes = block.bytes();
        assert_eq!(bytes.len(), FRAME_BLOCK_SIZE);
        let int = |at: usize| i32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        let ids = 5 * 64 + 32;
        assert_eq!((int(ids), int(ids + 4)), (-1, 10008));
        assert_eq!(int(ids + 4 * 256), 1, "the options after the ids");
    }

    #[test]
    fn names_are_prefixed_whole() {
        assert_eq!(
            prefixed(
                "table.corners[i]; tables.unorm; table_uv; stable",
                &["table", "tables"]
            ),
            "_m_table.corners[i]; _m_tables.unorm; table_uv; stable"
        );
    }

    /// A gbuffers program as old packs write it compiles for every kind.
    #[test]
    fn every_kind_compiles_a_classic_program() {
        let vertex = "#version 120\nattribute vec4 mc_Entity;\nattribute vec4 at_tangent;\nattribute vec2 mc_midTexCoord;\nuniform int entityId;\nvarying vec2 uv;\nvarying vec2 light;\nvarying vec4 color;\nvarying vec3 normal;\nvoid main() {\n    gl_Position = ftransform();\n    uv = (gl_TextureMatrix[0] * gl_MultiTexCoord0).xy;\n    light = (gl_TextureMatrix[1] * gl_MultiTexCoord1).xy;\n    color = gl_Color * (mc_Entity.x > 0.0 || entityId > 0 ? 1.0 : 1.0);\n    normal = normalize(gl_NormalMatrix * gl_Normal) + at_tangent.xyz * 0.0 + vec3(mc_midTexCoord, 0.0) * 0.0;\n}\n";
        let fragment = "#version 120\nuniform sampler2D texture;\nuniform sampler2D lightmap;\nuniform int blockEntityId;\nuniform vec4 entityColor;\nvarying vec2 uv;\nvarying vec2 light;\nvarying vec4 color;\nvarying vec3 normal;\n/* DRAWBUFFERS:02 */\nvoid main() {\n    gl_FragData[0] = mix(texture2D(texture, uv) * texture2D(lightmap, light) * color, entityColor, float(blockEntityId > 0));\n    gl_FragData[1] = vec4(normal * 0.5 + 0.5, 1.0);\n}\n";
        let dir = std::env::temp_dir().join(format!("melon-prelude-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("shaders")).unwrap();
        for name in ["gbuffers_terrain", "gbuffers_entities"] {
            std::fs::write(dir.join(format!("shaders/{name}.vsh")), vertex).unwrap();
            std::fs::write(dir.join(format!("shaders/{name}.fsh")), fragment).unwrap();
        }
        let mut pack = melon_shaderpack::pack::ShaderPack::open(&dir).unwrap();
        let progress = melon_shaderpack::load::Progress::default();
        let compiled = melon_shaderpack::load::compile(
            &mut pack,
            &std::collections::HashMap::default(),
            &geometry(),
            &progress,
        )
        .unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(compiled.opaque_targets, [0, 2]);
        assert_eq!(
            compiled.translucent_targets,
            [0, 2],
            "gbuffers_water falls back to gbuffers_terrain"
        );
        let terrain = compiled
            .programs
            .iter()
            .find(|p| p.name == "gbuffers_terrain")
            .unwrap();
        assert_ne!(terrain.fragment_translucent, [] as [u32; 0]);
        for program in &compiled.programs {
            for kind in DrawKind::ALL {
                assert!(
                    program
                        .vertex_for(kind.name())
                        .is_some_and(|w| !w.is_empty()),
                    "{} for {}",
                    program.name,
                    kind.name()
                );
            }
            assert!(
                program.samplers.iter().all(|(_, n, _)| n != "_m_u_texture"),
                "the draw's texture is the draw's set"
            );
        }
    }
}
