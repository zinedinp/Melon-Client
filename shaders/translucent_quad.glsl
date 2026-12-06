#ifndef MELON_TRANSLUCENT_QUAD_GLSL
#define MELON_TRANSLUCENT_QUAD_GLSL

// A compact translucent quad (`world::translucent_quad::TranslucentQuad`,
// 8 words) to one of its four vertices, the very vertex the vertex path
// meshes: `TranslucentQuad::vertices` is this, operation for operation.
// `precise` keeps every sum and product its own rounding, as the CPU's (no
// fused multiply-add). The includer declares `struct Corner` (a
// `QuadCorner`), `table`, `table_uv`, `tables` (set 1 of `translucent.vert`)
// and `float translucent_cardinal(uint face)`.

// The vertex as the vertex path stores it: position, UV, RGBA bytes,
// light coordinates (level * 16).
struct TranslucentVertex {
    vec3 pos;
    vec2 uv;
    uvec4 color;
    uvec2 light;
};

// `fluid::OFFSET` (0.001) and `geometry::UV_INSET` (1/512). The literal
// 0.001 is the same f32 (0x3A83126F); `uintBitsToFloat` is no constant
// to the glslang of the `shaderc` crate that compiles shader packs.
const float FLUID_OFFSET = 0.001;
const float UV_INSET = 1.0 / 512.0;

// `geometry::atlas_uv`.
vec2 atlas_uv(vec4 rect, float u, float v) {
    precise float cu = clamp(u, UV_INSET, 1.0 - UV_INSET);
    precise float cv = clamp(v, UV_INSET, 1.0 - UV_INSET);
    precise vec2 uv = vec2(rect.x + (rect.z - rect.x) * cu, rect.y + (rect.w - rect.y) * cv);
    return uv;
}

// `BlockModels::corner_vertices` of a block face.
TranslucentVertex block_vertex(uint words[8], uint k) {
    uint index = words[0] & 0x1FFFFFu;
    Corner c = table.corners[index * 4u + k];
    uint at = words[1];
    vec3 offset = vec3(uintBitsToFloat(words[5]), uintBitsToFloat(words[6]), uintBitsToFloat(words[7]));
    precise vec3 base = vec3(float(at & 15u), float((at >> 8) & 15u), float((at >> 4) & 15u)) + offset;
    precise vec3 pos = base + vec3(c.x, c.y, c.z);

    uint light = ((k < 2u ? words[2] : words[3]) >> (12u * (k & 1u))) & 0xFFFu;
    uint ao_field = (words[0] >> 24) | ((words[2] >> 24) << 8) | ((words[3] >> 24) << 16);
    uint gray = ((ao_field >> (6u * k)) & 63u) * 255u / 60u;
    float scale = translucent_cardinal(min(c.face, 5u));
    uvec4 rgba = uvec4(c.color, c.color >> 8, c.color >> 16, c.color >> 24) & 255u;
    uvec3 tint = uvec3(words[4], words[4] >> 8, words[4] >> 16) & 255u;
    uvec3 shaded = rgba.rgb * gray / 255u * tint / 255u;
    precise vec3 scaled = vec3(shaded) * scale;
    uvec3 rgb = uvec3(min(scaled, vec3(255.0)));

    TranslucentVertex v;
    v.pos = pos;
    v.uv = table_uv.uvs[index * 4u + k];
    v.color = uvec4(rgb, rgba.a);
    v.light = uvec2(light & 63u, (light >> 6) & 63u) * 4u;
    return v;
}

// `TranslucentQuad::fluid_vertices`: `FluidRenderer`'s face of a water block.
TranslucentVertex fluid_vertex(uint words[8], uint k) {
    uint header = words[4];
    float x = float(header & 15u);
    float z = float((header >> 4) & 15u);
    float y = float((header >> 8) & 15u);
    uint side = (header >> 12) & 7u;
    bool flipped = ((header >> 15) & 1u) != 0u;
    vec4 rect = tables.sprites[(header >> 16) & 3u];
    float bottom = ((header >> 18) & 1u) != 0u ? FLUID_OFFSET : 0.0;
    bool flowing = ((header >> 19) & 1u) != 0u;
    vec4 h = uintBitsToFloat(uvec4(words[0], words[1], words[2], words[3]));
    float s = uintBitsToFloat(words[6]);
    float c = uintBitsToFloat(words[7]);
    // A back is wound 0, 3, 2, 1.
    uint corner = flipped ? (4u - k) & 3u : k;

    precise vec3 pos;
    vec2 uv;
    if (side == 0u) {
        // Up: north-west, south-west, south-east, north-east.
        precise float hx = corner >= 2u ? x + 1.0 : x;
        precise float hz = corner == 1u || corner == 2u ? z + 1.0 : z;
        pos = vec3(hx, y + h[corner], hz);
        if (flowing) {
            precise float nc = -c;
            precise vec2 t;
            if (corner == 0u) {
                t = vec2(0.5 + (nc - s), 0.5 + (nc + s));
            } else if (corner == 1u) {
                t = vec2(0.5 + (nc + s), 0.5 + (c + s));
            } else if (corner == 2u) {
                t = vec2(0.5 + (c + s), 0.5 + (c - s));
            } else {
                t = vec2(0.5 + (c - s), 0.5 + (nc - s));
            }
            uv = atlas_uv(rect, t.x, t.y);
        } else {
            uv = atlas_uv(rect, corner >= 2u ? 1.0 : 0.0, corner == 1u || corner == 2u ? 1.0 : 0.0);
        }
    } else if (side == 1u) {
        // Down.
        precise float dx = corner == 1u || corner == 2u ? x + 1.0 : x;
        precise float dz = corner >= 2u ? z + 1.0 : z;
        pos = vec3(dx, y + bottom, dz);
        uv = atlas_uv(rect, corner == 1u || corner == 2u ? 1.0 : 0.0, corner >= 2u ? 1.0 : 0.0);
    } else {
        precise float x0, z0, x1, z1;
        if (side == 2u) {
            x0 = x;
            z0 = z + FLUID_OFFSET;
            x1 = x + 1.0;
            z1 = z + FLUID_OFFSET;
        } else if (side == 3u) {
            x0 = x + 1.0;
            z0 = (z + 1.0) - FLUID_OFFSET;
            x1 = x;
            z1 = (z + 1.0) - FLUID_OFFSET;
        } else if (side == 4u) {
            x0 = x + FLUID_OFFSET;
            z0 = z + 1.0;
            x1 = x + FLUID_OFFSET;
            z1 = z;
        } else {
            x0 = (x + 1.0) - FLUID_OFFSET;
            z0 = z;
            x1 = (x + 1.0) - FLUID_OFFSET;
            z1 = z + 1.0;
        }
        bool second = corner == 1u || corner == 2u;
        bool upper = corner < 2u;
        float hk = corner == 0u ? h.x : h.y;
        pos = vec3(second ? x1 : x0, upper ? y + hk : y + bottom, second ? z1 : z0);
        precise float tv = upper ? (1.0 - hk) * 0.5 : 0.5;
        uv = atlas_uv(rect, second ? 0.5 : 0.0, tv);
    }

    TranslucentVertex v;
    v.pos = pos;
    v.uv = uv;
    v.color = uvec4(words[5] & 255u, (words[5] >> 8) & 255u, (words[5] >> 16) & 255u, 255u);
    v.light = uvec2((header >> 20) & 15u, (header >> 24) & 15u) << 4;
    return v;
}

// `translucent_quad::BLOCK_BASE`: word 4's top byte of a block face is it
// or above (plus the block's id for a shader pack), a water face's below.
const uint BLOCK_BASE = 16u;

// Vertex `k` of the quad: a block face unless word 4's top byte says water.
TranslucentVertex translucent_vertex(uint words[8], uint k) {
    if ((words[4] >> 24) >= BLOCK_BASE) {
        return block_vertex(words, k);
    }
    return fluid_vertex(words, k);
}

#endif
