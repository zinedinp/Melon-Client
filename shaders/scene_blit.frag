#version 450

// The frame's own targets laid into the scene, pixel for pixel (set 0,
// `pass::inputs`):
// - `SKY`: vanilla `RenderPipelines.BLIT_SKY` (`core/blit_screen.fsh`), the
//   sky drawn into its own target for Improved Fog, after the opaque
//   terrain where the depth is still clear.
// - `CLOUDS`: vanilla `core/blit_clouds.fsh`, the clouds drawn into their
//   own target (premultiplied by the blend), at their own depth.

layout(set = 0, binding = 0) uniform sampler2D sky_sampler;
layout(set = 0, binding = 1) uniform sampler2D clouds_sampler;
layout(set = 0, binding = 2) uniform sampler2D clouds_depth_sampler;

layout(location = 0) out vec4 out_color;

void main() {
    ivec2 pixel = ivec2(gl_FragCoord.xy);
#ifdef CLOUDS
    vec4 color = texelFetch(clouds_sampler, pixel, 0);
    if (color.a <= 0.0) {
        discard;
    }
    out_color = vec4(color.rgb / color.a, color.a);
    gl_FragDepth = texelFetch(clouds_depth_sampler, pixel, 0).r;
#else
    out_color = texelFetch(sky_sampler, pixel, 0);
#endif
}
