#ifndef MELON_HDR_COMPOSE_GLSL
#define MELON_HDR_COMPOSE_GLSL

#include "decode.glsl"
#include "params.glsl"

// The UI layer (premultiplied, sRGB-encoded as the scene image) over the
// scene's light, blended in encoded values as the SDR image blends them,
// the UI at its brightness (`p.light.w`, encoded). Linear light out.
vec3 compose(vec3 scene, vec4 ui) {
    vec3 encoded = srgb_encode(scene) * (1.0 - ui.a) + ui.rgb * p.light.w;
    return srgb_decode(encoded);
}

#endif
