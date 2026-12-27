#ifndef MELON_GLOBALS_GLSL
#define MELON_GLOBALS_GLSL

// Frame-wide world constants (set 3). Vanilla keeps the same values in the
// `Fog` uniform block and the lightmap texture (`include/globals.glsl` is
// only camera/time there). Explicit set+binding: Vulkan GLSL, not shaderc auto-bind.
layout(std140, set = 3, binding = 0) uniform Globals {
    // rgb: the fog's colour, which the frame is cleared to; a: 0 without fog.
    vec4 fog_color;
    // The environmental fog's start and end, then the render distance fog's.
    vec4 fog_env;
    // x: where the sky has faded into the fog. y: the clouds'. z: aspect.
    vec4 fog_sky;
    // `CardinalLighting` relative to the default: down, up, north, south,
    // then west and east. 1 in every dimension but the nether.
    vec4 cardinal_a;
    vec4 cardinal_b;
    // xyz: the world's up direction in view space.
    vec4 view_up;
    // x: `Util.getMillis() * glintSpeed * 8`, y: `GlintAlpha`.
    vec4 glint;
    // xy: the size of the frame in pixels (vanilla `ScreenSize`); z: which
    // of the frame's own targets the terrain reads (`world.frag`); w: how
    // many more of the frame's pixels a side there are than shown ones (0
    // unless the scene is supersampled).
    vec4 screen;
    // Full HDR's light groups, factors on the encoded colour: the sky, the
    // sun, moon and stars, lightning and glowing parts, particles. 1 in SDR.
    vec4 light_gain;
    // xy: the world projection's [2][2] and [3][2] (vanilla `ProjMat`),
    // which turn a fragment's depth back into its distance (`oit.glsl`).
    vec4 depth;
    // The lightmap texture: RGBA8 at block level + 16 * sky level, four to
    // an element (see `lightmap.glsl`).
    uvec4 lightmap[64];
    // Full HDR's block light: a half-float factor per lightmap entry, eight
    // to an element. 1 in SDR.
    uvec4 block_gain[32];
} g;

#endif
