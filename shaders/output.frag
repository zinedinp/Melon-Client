#version 450

// The HDR output pass: the frame's sRGB-encoded scene image and UI layer
// into the swapchain's colour space, in stages of their own (`hdr/`):
// decode, tone (light HDR's expansion or full HDR's roll-off), compose,
// gamut, encode. One variant per encoding (`ENCODE_*`). The calibration
// screen's test patterns (`hdr/pattern.glsl`) take the scene's place.

#include "hdr/decode.glsl"
#include "hdr/tone.glsl"
#include "hdr/compose.glsl"
#include "hdr/gamut.glsl"
#include "hdr/encode.glsl"
#include "hdr/pattern.glsl"

layout(set = 0, binding = 0) uniform sampler2D scene;
layout(set = 0, binding = 1) uniform sampler2D ui;

layout(location = 0) out vec4 out_color;

void main() {
    ivec2 at = ivec2(gl_FragCoord.xy);
    vec3 world = p.itm1.w > 3.5 ? pattern(at, textureSize(scene, 0))
                                : tone(srgb_decode(texelFetch(scene, at, 0).rgb));
    vec3 light = compose(world, texelFetch(ui, at, 0));
    out_color = vec4(encode(to_signal(light)), 1.0);
}
