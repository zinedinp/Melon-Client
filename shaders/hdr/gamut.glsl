#ifndef MELON_HDR_GAMUT_GLSL
#define MELON_HDR_GAMUT_GLSL

#include "params.glsl"

// Linear BT.709 to the signal's primaries (keinbonus `primaries::gamut`:
// exact, or expanded to the display's).
vec3 to_signal(vec3 rgb) {
    return vec3(dot(p.gamut[0].xyz, rgb), dot(p.gamut[1].xyz, rgb), dot(p.gamut[2].xyz, rgb));
}

#endif
