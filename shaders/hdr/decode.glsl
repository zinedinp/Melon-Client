#ifndef MELON_HDR_DECODE_GLSL
#define MELON_HDR_DECODE_GLSL

// The scene image's sRGB-encoded colour to linear light, IEC 61966-2-1.
vec3 srgb_decode(vec3 v) {
    vec3 low = v / 12.92;
    vec3 high = pow((v + 0.055) / 1.055, vec3(2.4));
    return mix(low, high, greaterThan(v, vec3(0.04045)));
}

// And back, for the SDR outputs.
vec3 srgb_encode(vec3 l) {
    vec3 low = l * 12.92;
    vec3 high = 1.055 * pow(l, vec3(1.0 / 2.4)) - 0.055;
    return mix(low, high, greaterThan(l, vec3(0.0031308)));
}

#endif
