#version 450

// Vanilla `core/sky_occluder.fsh`: the fog's colour over the sky, its
// alpha a smoothstep over the angle the pixel looks above the horizon.
// Vanilla's `smoothstep` runs from the start angle down to the end angle
// (edges reversed, which GLSL leaves undefined); written out here as the
// drivers compute it, as `melon_world::sky::occluder_alpha` does.

#include "sky_occluder.glsl"

layout(location = 0) in vec3 direction;

layout(location = 0) out vec4 out_color;

void main() {
    vec3 world_direction = normalize(direction);
    float angle = degrees(asin(clamp(world_direction.y, -1.0, 1.0)));
    float t = clamp((angle - pc.angles.x) / (pc.angles.y - pc.angles.x), 0.0, 1.0);
    out_color = vec4(pc.color.rgb, t * t * (3.0 - 2.0 * t));
}
