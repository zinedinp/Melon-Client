#version 450

// Vanilla `core/terrain.fsh` / `core/entity.fsh`: atlas sample, cutout,
// then fog. Combined image sampler at set 0 (the world pipelines' texture
// set). The lightmap is in the vertex colour already, taken per vertex as
// vanilla does (`lightmap.glsl`); meshes lit by `pc.ambient` get it here.
// `TERRAIN` (the solid, cutout and, with `TRANSLUCENT_TERRAIN`, the
// translucent terrain) knows no `pc.ambient` light and reads no
// `frag_light`, which `terrain.vert` leaves out; its fog is vanilla 26.4
// `terrain.fsh`'s (`terrain_fog`).

#include "fog.glsl"
#include "world_push.glsl"
#ifdef GLINT
#include "glint.glsl"
layout(set = 1, binding = 0) uniform sampler2D glint_sampler;
#endif

layout(location = 0) in vec2 frag_uv;
layout(location = 1) in vec4 frag_color;
#ifndef TERRAIN
// Negative for meshes lit by `pc.ambient` (see world.vert).
layout(location = 2) in vec2 frag_light;
#endif
layout(location = 3) in vec2 frag_fog;

#ifdef OIT
// Vanilla 26.4's order-independent transparency (`Options.improvedTransparency`):
// one of its stages (`-DOIT_DEPTH_BOUNDS`, `-DOIT_TRANSMITTANCE`,
// `-DOIT_ACCUMULATE`) turns the colour into its own outputs (`oit.glsl`).
#define OIT_STAGE_OUTPUTS
#include "oit.glsl"
vec4 out_color;
#else
layout(location = 0) out vec4 out_color;
#endif

layout(set = 0, binding = 0) uniform sampler2D atlas_sampler;

#ifdef TERRAIN
// What the terrain reads of the frame's own targets (set 5,
// `pass::inputs`), each only where `g.screen.z` says it was drawn this
// frame: the sky (vanilla `SkySampler`, Improved Fog), the clouds and
// their depth (`CloudsSampler`, `CloudsDepthSampler`, `CLOUDS_IN_FOG`) and
// the boat's water mask (`WaterMaskSampler`, `CHECK_WATER_MASK`).
layout(set = 5, binding = 0) uniform sampler2D sky_sampler;
layout(set = 5, binding = 1) uniform sampler2D clouds_sampler;
layout(set = 5, binding = 2) uniform sampler2D clouds_depth_sampler;
layout(set = 5, binding = 3) uniform sampler2D water_mask_sampler;

// `g.screen.z`'s bits (`pass::inputs::Inputs`).
const uint SKY_IN_FOG = 1u;
const uint CLOUDS_IN_FOG = 2u;
const uint WATER_MASK_DRAWN = 4u;

// Vanilla `terrain.fsh`'s `ENVIRONMENTAL_BACKGROUND_BLEND_START`.
const float ENVIRONMENTAL_BACKGROUND_BLEND_START = 0.9;

// Vanilla `sampleBackgroundColor`: the sky behind the fragment (the fog's
// colour where none was drawn), with the clouds that lie behind it.
vec3 background_color(uint inputs) {
    ivec2 pixel = ivec2(gl_FragCoord.xy);
    vec3 background = (inputs & SKY_IN_FOG) != 0u
        ? texelFetch(sky_sampler, pixel, 0).rgb
        : g.fog_color.rgb;
    if ((inputs & CLOUDS_IN_FOG) != 0u) {
        vec4 clouds = texelFetch(clouds_sampler, pixel, 0);
        float clouds_depth = texelFetch(clouds_depth_sampler, pixel, 0).r;
        // Reversed depth: the clouds are behind where theirs is smaller.
        float behind = step(clouds_depth, gl_FragCoord.z);
        vec3 unblended = clouds.rgb / (clouds.a > 0.0 ? clouds.a : 1.0);
        background = mix(background, unblended, clouds.a * behind);
    }
    return background;
}

// Vanilla 26.4 `terrain.fsh`'s `calculateFinalColor`: the render distance's
// fog and the environmental fog's last tenth fade into the sky behind the
// terrain where Improved Fog drew one, else into the fog's colour, as
// `apply_fog` does. Melon shows sections at once: `chunkVisibility` is 1.
vec4 terrain_fog(vec4 color) {
    float environmental = linear_fog_value(frag_fog.x, g.fog_env.x, g.fog_env.y);
    float render_distance = linear_fog_value(frag_fog.y, g.fog_env.z, g.fog_env.w);
    float value = max(environmental, render_distance) * g.fog_color.a;
    float background_value = max(
        smoothstep(ENVIRONMENTAL_BACKGROUND_BLEND_START, 1.0, environmental),
        render_distance);
    uint inputs = uint(g.screen.z);
    vec3 target = g.fog_color.rgb;
    if ((inputs & (SKY_IN_FOG | CLOUDS_IN_FOG)) != 0u && background_value > 0.0) {
        target = mix(g.fog_color.rgb, background_color(inputs), background_value);
    }
    return vec4(mix(color.rgb, target, value), color.a);
}
#endif

// The fragment's colour into `out_color`, unless it is dropped.
void shade() {
#ifdef GLINT
    // Overlay pass: the item atlas at set 0 masks holes (`ALPHA_CUTOUT`
    // 0.1, as `item.fsh` / `entity.fsh` do), then `core/glint.fsh` samples
    // the scrolling glint at set 1. Blended `BlendFunction.GLINT`.
    vec4 item = texture(atlas_sampler, frag_uv);
    if (item.a * frag_color.a < 0.1) {
        discard;
    }
    vec4 glint_tex = texture(glint_sampler, glint_uv(frag_uv, pc.view.w, g.glint.x)) * frag_color;
    if (glint_tex.a < 0.1) {
        discard;
    }
    float fog = 0.0;
    if (frag_fog.x >= 0.0) {
        fog = max(
            linear_fog_value(frag_fog.x, g.fog_env.x, g.fog_env.y),
            linear_fog_value(frag_fog.y, g.fog_env.z, g.fog_env.w));
    }
    float fade = (1.0 - fog * g.fog_color.a) * g.glint.y;
    out_color = vec4(glint_tex.rgb * fade, glint_tex.a);
    return;
#endif
#ifdef OUTLINE
    // Vanilla `core/rendertype_outline`: the outline colour wherever the
    // texture isn't clear, as the entity outline target holds it.
    if (texture(atlas_sampler, frag_uv).a == 0.0) {
        discard;
    }
    out_color = vec4(pc.ambient.rgb, 1.0);
    return;
#endif
#ifdef WATER_MASK
    // Vanilla 26.4 `core/rendertype_water_mask`: the patch's depth into
    // the mask's own target (R32F, cleared to -1, blended `MAX`: the
    // nearest), no texture. The boat patch's UVs sit on clear texels of
    // the hull, so a cutout discard would leave holes.
    out_color = vec4(gl_FragCoord.z);
    return;
#endif
#ifdef WEATHER
    // Rain and snow: the lightmap is in the vertex colour already, one
    // value for the whole column.
    vec4 drop = texture(atlas_sampler, frag_uv) * frag_color;
    // Nearly all of rain.png and snow.png is clear (97 and 99 %): a
    // fragment that would add nothing skips the blend and the write.
    if (drop.a < 0.004) {
        discard;
    }
    out_color = apply_fog(drop, frag_fog);
    return;
#endif
#ifdef WORLD_BORDER
    // Vanilla `core/world_border.fsh`: the texture slid by `TextureMat`
    // (`pc.params.xy`, the sampler repeats) times `ColorModulator` (the
    // status colour, `pc.ambient`'s alpha in `frag_color.a`). No fog; the
    // blend adds it on (`BlendFunction.OVERLAY`).
    vec4 field = texture(atlas_sampler, frag_uv + pc.params.xy);
    if (field.a == 0.0) {
        discard;
    }
    out_color = field * vec4(frag_color.rgb * pc.ambient.rgb, frag_color.a);
    return;
#endif
#ifdef SCROLL
    // `APPLY_TEXTURE_MATRIX` with an `OffsetTextureTransform` (energy swirl,
    // breeze wind). The offset rides in `pc.params.xy`: these meshes are
    // sentinel-lit and read no lightmap. Wrapped by hand, the sampler clamps;
    // the unwrapped UV's derivatives keep `fract`'s jump from picking the
    // smallest mip (a seam line once the texture is filtered).
    vec4 slid = textureGrad(
        atlas_sampler, fract(frag_uv + pc.params.xy), dFdx(frag_uv), dFdy(frag_uv));
    if (slid.a < 0.1) {
        discard;
    }
    slid *= frag_color;
    out_color = apply_fog(vec4(slid.rgb * pc.ambient.rgb, slid.a), frag_fog);
    return;
#endif
#ifdef CRUMBLING
    // Vanilla `core/rendertype_crumbling.fsh`: the texture times the vertex
    // colour, its clear parts dropped; the blend multiplies it in.
    vec4 crack = texture(atlas_sampler, frag_uv) * frag_color;
    if (crack.a < 0.1) {
        discard;
    }
    out_color = crack;
    return;
#endif
#ifdef CLOUDS
    // Vanilla `core/clouds.fsh`: the face's shaded colour times the clouds'
    // colour of the moment (`CloudColor`, here `pc.ambient`; world.vert has
    // multiplied its alpha in already), with no texture or lightmap, and
    // the fog only fades it out by the clouds' end instead of mixing in its
    // colour.
    out_color = vec4(
        frag_color.rgb * pc.ambient.rgb,
        frag_color.a * (1.0 - linear_fog_value(frag_fog.x, 0.0, g.fog_sky.y)));
    return;
#endif
    vec4 tex = texture(atlas_sampler, frag_uv);
#ifndef SOLID
    // Vanilla's `ALPHA_CUTOUT`: 0.1 for entities and items, 0.5 for cutout
    // terrain (`-DALPHA_CUTOUT=0.5`, `RenderPipelines.CUTOUT_TERRAIN`).
    // Built without it for the solid layer (`-DSOLID`), whose textures have
    // no holes: a shader that can discard makes many GPUs test depth only
    // after shading.
#ifndef ALPHA_CUTOUT
#define ALPHA_CUTOUT 0.1
#endif
    if (tex.a < ALPHA_CUTOUT) {
        discard;
    }
#endif
    // The opaque pipeline doesn't blend, so alpha only counts in the
    // translucent one. Celestial and blob shadows write vertex alpha too.
#ifdef TERRAIN
#ifdef TRANSLUCENT_TERRAIN
    // Vanilla `CHECK_WATER_MASK`: no water inside a boat. Reversed depth:
    // what lies at or behind the patch's nearest fragment is dropped.
    if ((uint(g.screen.z) & WATER_MASK_DRAWN) != 0u
        && gl_FragCoord.z <= texelFetch(water_mask_sampler, ivec2(gl_FragCoord.xy), 0).r) {
        discard;
    }
#endif
    out_color = terrain_fog(tex * frag_color);
#else
    vec3 lighting = frag_light.x < 0.0 ? pc.ambient.rgb : vec3(1.0);
    vec3 albedo = tex.rgb * frag_color.rgb;
    // Vanilla `core/entity.fsh`'s overlay, before the light: a hurt
    // entity mixed toward red, a flashing creeper toward white. Only
    // entities (sentinel-lit) read it; terrain keeps other data there.
    if (frag_light.x < 0.0 && pc.offset.w != 0.0) {
        vec3 overlay = pc.offset.w > 0.0 ? vec3(1.0, 0.0, 0.0) : vec3(1.0);
        albedo = mix(albedo, overlay, abs(pc.offset.w));
    }
    out_color = apply_fog(vec4(albedo * lighting, tex.a * frag_color.a), frag_fog);
#endif
#ifdef HDR_GAIN
    // Full HDR: the light group's gain (`g.light_gain`, 1 in SDR).
    out_color.rgb *= HDR_GAIN;
#endif
}

void main() {
    shade();
#ifdef OIT
    oit_write(out_color, g.depth.xy);
#endif
}
