#version 450

// The frame's own targets laid into the scene, pixel for pixel (set 0,
// `pass::inputs`):
// - `SKY`: vanilla `RenderPipelines.BLIT_SKY` (`core/blit_screen.fsh`), the
//   sky drawn into its own target for Improved Fog, after the opaque
//   terrain where the depth is still clear.
// - `CLOUDS`: vanilla `core/blit_clouds.fsh`, the clouds drawn into their
//   own target (premultiplied by the blend), at their own depth. With
//   `OIT` and a stage's define (`OIT_DEPTH_BOUNDS`, `OIT_TRANSMITTANCE`,
//   `OIT_ACCUMULATE`) into Improved Transparency's targets instead, as one
//   translucent fragment at that depth (`RenderPipelines.blitClouds(stage)`);
//   the stages' set is set 1, the depth's terms (`oit_linear_depth`) are
//   pushed.

layout(set = 0, binding = 0) uniform sampler2D sky_sampler;
layout(set = 0, binding = 1) uniform sampler2D clouds_sampler;
layout(set = 0, binding = 2) uniform sampler2D clouds_depth_sampler;

#ifdef OIT
#define OIT_SET 1
#define OIT_STAGE_OUTPUTS
#include "oit.glsl"

layout(push_constant) uniform PushConstants {
    vec2 depth_terms;
} pc;
#else
layout(location = 0) out vec4 out_color;
#endif

void main() {
    ivec2 pixel = ivec2(gl_FragCoord.xy);
#ifdef CLOUDS
    vec4 color = texelFetch(clouds_sampler, pixel, 0);
    if (color.a <= 0.0) {
        discard;
    }
    color.rgb /= color.a;
    float depth = texelFetch(clouds_depth_sampler, pixel, 0).r;
    gl_FragDepth = depth;
#ifdef OIT
    oit_write_at(color, depth, pc.depth_terms);
#else
    out_color = color;
#endif
#else
    out_color = texelFetch(sky_sampler, pixel, 0);
#endif
}
