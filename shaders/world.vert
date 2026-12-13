#version 450

// Terrain and entity meshes: MVP, atlas UV, a per-vertex colour (the
// face's directional shade times its tint), and packed block/sky light.
// Vulkan GLSL: explicit locations, push-constant offsets, set 3 globals.
// Vanilla counterpart: `core/terrain.vsh` / `core/entity.vsh` (OpenGL 330).

#include "fog.glsl"
#include "lightmap.glsl"
#include "world_push.glsl"
#include "world_fog.glsl"

layout(location = 0) in vec3 in_pos;
layout(location = 1) in vec2 in_uv;
layout(location = 2) in vec4 in_color;
layout(location = 3) in uvec2 in_light;

layout(location = 0) out vec2 frag_uv;
layout(location = 1) out vec4 frag_color;
// Negative for meshes lit by `pc.ambient`; 0 for those whose colour has the
// lightmap in it.
layout(location = 2) out vec2 frag_light;
// Spherical and cylindrical distance from the camera, for the fog; negative
// for meshes the fog doesn't touch.
layout(location = 3) out vec2 frag_fog;

// The same depth in every pipeline: the glint's `EQUAL` test meets its mesh.
invariant gl_Position;

#if defined(INDIRECT) && defined(MELON_GL_FLOOR)
// Gathered draws on the GL floor (`cull::indirect`): the offsets through a
// buffer texture (`RGBA32F`), no storage buffer in a vertex shader.
layout(set = 2, binding = 0) uniform samplerBuffer draw_offsets;

vec3 draw_offset() {
    return texelFetch(draw_offsets, gl_InstanceIndex).xyz;
}
#elif defined(INDIRECT)
// Gathered draws (the translucent terrain): each draw's origin relative to
// the camera, found by its `firstInstance` (one instance each).
layout(std430, set = 2, binding = 0) readonly buffer DrawOffsets {
    vec4 offsets[];
} draws;

vec3 draw_offset() {
    return draws.offsets[gl_InstanceIndex].xyz;
}
#else
vec3 draw_offset() {
    return pc.offset.xyz;
}
#endif

void main() {
    vec3 relative = in_pos + draw_offset();
    gl_Position = pc.view_proj * vec4(relative, 1.0);
    frag_uv = in_uv;
    // Light coordinates are level * 16 (vanilla `UV2`), the lightmap taken
    // into the colour here; above 240 is the sentinel for meshes lit by
    // `pc.ambient`, which `world.frag` multiplies in.
    bool lit = in_light.x <= 240u;
    frag_light = lit ? vec2(0.0) : vec2(-1.0);
    vec3 light = lit ? sample_lightmap(vec2(in_light) / 16.0) : vec3(1.0);
    frag_color = vec4(in_color.rgb * light, in_color.a * pc.ambient.a);
    if (pc.view.z == 1.0) {
        frag_fog = fog_distances(relative);
    } else if (pc.view.z == 2.0) {
        frag_fog = model_fog_distances(gl_Position);
    } else {
        frag_fog = vec2(-1.0);
    }
}
