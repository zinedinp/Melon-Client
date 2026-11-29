#version 460

// The translucent terrain from compact quads (`translucent_quad.glsl`):
// 32 bytes a quad and a `u16` of sorted order, where `world.vert` reads
// four 28-byte vertices and six indices. Drawn through the shared quad
// index buffer (0 1 2 0 2 3 per quad), `gl_VertexIndex` is place * 4 +
// corner: the place in the section's far-to-near order, whose entry names
// the quad. Its outputs are `world.vert`'s for the same vertex, so
// `world.frag` blends what the vertex path blends.

#include "fog.glsl"
#include "lightmap.glsl"
#include "world_push.glsl"
#include "world_fog.glsl"

// A `QuadCorner` of the quad table.
struct Corner {
    float x, y, z;
    uint uv;
    uint color;
    uint face;
};

layout(std430, set = 1, binding = 0) readonly buffer QuadTable {
    Corner corners[];
} table;

// Each table corner's exact UV (`QuadCorner` keeps it as unorm16).
layout(std430, set = 1, binding = 1) readonly buffer QuadUvs {
    vec2 uvs[];
} table_uv;

// The water sprites (still, flow, overlay) and `c / 255` for every byte,
// rounded as the vertex path's `R8G8B8A8_UNORM` input converts it.
layout(std430, set = 1, binding = 2) readonly buffer Tables {
    vec4 sprites[3];
    float unorm[256];
} tables;

// Per draw (its `firstInstance`): the section's origin relative to the
// camera, then its first quad and its order's first entry.
layout(std430, set = 2, binding = 0) readonly buffer DrawData {
    vec4 data[];
} draws;

layout(std430, set = 4, binding = 0) readonly buffer Quads {
    uint words[];
} quads;

// `u16`s two to a word, the first low.
layout(std430, set = 4, binding = 1) readonly buffer Order {
    uint words[];
} order;

float translucent_cardinal(uint face) {
    return face < 4u ? g.cardinal_a[face] : g.cardinal_b[face - 4u];
}

#include "translucent_quad.glsl"

layout(location = 0) out vec2 frag_uv;
layout(location = 1) out vec4 frag_color;
layout(location = 2) out vec2 frag_light;
layout(location = 3) out vec2 frag_fog;

invariant gl_Position;

void main() {
    uint place = uint(gl_VertexIndex) >> 2;
    uint k = uint(gl_VertexIndex) & 3u;
    vec4 origin = draws.data[2 * gl_InstanceIndex];
    uvec4 bases = floatBitsToUint(draws.data[2 * gl_InstanceIndex + 1]);
    uint entry = bases.y + place;
    uint pair = order.words[entry >> 1];
    uint q = bases.x + ((entry & 1u) != 0u ? pair >> 16 : pair & 0xFFFFu);
    uint words[8];
    for (uint i = 0u; i < 8u; i++) {
        words[i] = quads.words[q * 8u + i];
    }
    TranslucentVertex v = translucent_vertex(words, k);

    // `world.vert` from here.
    vec3 relative = v.pos + origin.xyz;
    gl_Position = pc.view_proj * vec4(relative, 1.0);
    frag_uv = v.uv;
    bool lit = v.light.x <= 240u;
    frag_light = lit ? vec2(0.0) : vec2(-1.0);
    vec3 light = lit ? sample_lightmap(vec2(v.light) / 16.0) : vec3(1.0);
    vec4 color = vec4(tables.unorm[v.color.r], tables.unorm[v.color.g],
        tables.unorm[v.color.b], tables.unorm[v.color.a]);
    frag_color = vec4(color.rgb * light, color.a * pc.ambient.a);
    if (pc.view.z == 1.0) {
        frag_fog = fog_distances(relative);
    } else if (pc.view.z == 2.0) {
        frag_fog = model_fog_distances(gl_Position);
    } else {
        frag_fog = vec2(-1.0);
    }
}
