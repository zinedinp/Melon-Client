#ifndef MELON_HDR_EXPAND_GLSL
#define MELON_HDR_EXPAND_GLSL

#include "params.glsl"

// Light HDR's highlight expansion: BT.2446-1 Method C's inverse tone curve
// on luminance, chromaticity kept (keinbonus `hdr::itm`). Linear BT.709 in
// and out, 1.0 the paper white; below the inflection unchanged.
vec3 expand(vec3 rgb) {
    float y = dot(rgb, vec3(0.2126, 0.7152, 0.0722));
    float y_sdr = y * 100.0;
    if (y_sdr < p.itm1.x) {
        return rgb;
    }
    float hdr = p.itm1.y * (exp((y_sdr - p.itm0.w) / p.itm0.y) + p.itm0.z) * p.itm1.z;
    return rgb * (hdr / y);
}

#endif
