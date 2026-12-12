#version 450

// Vanilla `core/sky_occluder.vsh`: a full-screen triangle whose pixels
// know the direction they look in. The sky's projection is undone at two
// depths and the points subtracted, which leaves the direction alone
// (vanilla does it so the view bobbing's translation drops out). Its depth
// is pinned by the viewport, as the sky's is (`record_sky`).

#include "sky_occluder.glsl"

layout(location = 0) out vec3 direction;

vec3 unproject(vec4 clip) {
    vec4 point = pc.inverse_view_proj * clip;
    return point.xyz / point.w;
}

void main() {
    vec2 position = vec2((gl_VertexIndex << 1) & 2, gl_VertexIndex & 2) * 2.0 - 1.0;
    gl_Position = vec4(position, 0.0, 1.0);
    // Reversed depth: 0 is the far plane, 1 the near one.
    direction = unproject(vec4(position, 0.0, 1.0)) - unproject(vec4(position, 1.0, 1.0));
}
