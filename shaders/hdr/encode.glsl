#ifndef MELON_HDR_ENCODE_GLSL
#define MELON_HDR_ENCODE_GLSL

#include "decode.glsl"
#include "params.glsl"
#include "pq.glsl"

// The signal in the swapchain's colour space, from linear light in its
// primaries with SDR white at 1.0 (`p.light.x` cd/m² once in HDR).

#if defined(ENCODE_PQ)
// SMPTE ST 2084, absolute: 1.0 is 10 000 cd/m².
vec3 encode(vec3 rgb) {
    return pq_encode(rgb * (p.light.x / 10000.0));
}
#elif defined(ENCODE_HLG)
// BT.2100 HLG: display light to scene light through the inverse OOTF of a
// `p.light.y` cd/m² display, then the OETF.
float hlg_oetf(float e) {
    return e <= 1.0 / 12.0 ? sqrt(3.0 * e) : p.pq_hlg.y * log(12.0 * e - p.pq_hlg.z) + p.pq_hlg.w;
}

vec3 encode(vec3 rgb) {
    vec3 fd = max(rgb * (p.light.x / p.light.y), vec3(0.0));
    float yd = dot(fd, vec3(0.2627, 0.6780, 0.0593));
    float gamma = p.light.z;
    vec3 scene = yd > 0.0 ? fd * pow(yd, (1.0 - gamma) / gamma) : vec3(0.0);
    return vec3(hlg_oetf(scene.r), hlg_oetf(scene.g), hlg_oetf(scene.b));
}
#elif defined(ENCODE_SCRGB) || defined(ENCODE_LINEAR)
// scRGB (linear BT.709) or linear BT.2020, both 1.0 at 80 cd/m².
vec3 encode(vec3 rgb) {
    return rgb * (p.light.x / 80.0);
}
#elif defined(ENCODE_GAMMA22)
// AMD FreeSync 2: the display's own range, 1.0 its peak, gamma 2.2.
vec3 encode(vec3 rgb) {
    return pow(clamp(rgb * (p.light.x / p.light.y), 0.0, 1.0), vec3(1.0 / 2.2));
}
#else
// Display P3 or sRGB with the sRGB curve, white at 1.0.
vec3 encode(vec3 rgb) {
    return srgb_encode(clamp(rgb, 0.0, 1.0));
}
#endif

#endif
