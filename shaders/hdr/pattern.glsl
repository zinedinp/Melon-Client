#ifndef MELON_HDR_PATTERN_GLSL
#define MELON_HDR_PATTERN_GLSL

#include "decode.glsl"
#include "params.glsl"

// The HDR calibration screen's test patterns in place of the scene (the
// tone stage 4), linear BT.709 with 1.0 the paper white. The peak's
// (`p.itm0.x` 1): the signal's top, 10 000 cd/m², around a square at the
// peak setting (`p.light.y`), which vanishes once the display clips there.
// The paper white's (2): a white field above a wedge of eleven SDR greys.
vec3 pattern(ivec2 at, ivec2 size) {
    vec2 pixel = vec2(at) + 0.5;
    float side = 0.36 * float(min(size.x, size.y));
    vec2 centre = vec2(size) * vec2(0.5, 0.42);
    vec2 d = abs(pixel - centre);
    float box = max(d.x, d.y);
    if (p.itm0.x < 1.5) {
        if (box < side / 6.0) {
            return vec3(p.light.y / p.light.x);
        }
        return box < side / 2.0 ? vec3(10000.0 / p.light.x) : vec3(0.0);
    }
    if (box < side / 2.0) {
        return vec3(1.0);
    }
    float top = centre.y + side * 0.65;
    float left = centre.x - side * 1.5;
    if (pixel.y >= top && pixel.y < top + side * 0.25 && pixel.x >= left && pixel.x < left + side * 3.0) {
        float step = min(floor((pixel.x - left) / (side * 3.0) * 11.0), 10.0);
        return srgb_decode(vec3(step / 10.0));
    }
    return vec3(0.0);
}

#endif
