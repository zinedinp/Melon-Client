#ifndef MELON_UNPACK_GLSL
#define MELON_UNPACK_GLSL

// GLSL's unpacking builtins, which GL 3.3 lacks (GL 4.2 or
// `ARB_shading_language_packing`): on the GL floor (`MELON_GL_FLOOR`) the
// same values by bit arithmetic, elsewhere the builtins themselves.

#ifdef MELON_GL_FLOOR
vec4 melon_unpack_unorm4x8(uint v) {
    return vec4(uvec4(v, v >> 8, v >> 16, v >> 24) & 255u) / 255.0;
}

vec2 melon_unpack_unorm2x16(uint v) {
    return vec2(uvec2(v, v >> 16) & 0xFFFFu) / 65535.0;
}

// One IEEE half to float, subnormals, infinities and NaNs included.
float melon_half(uint h) {
    uint sign = (h & 0x8000u) << 16;
    uint e = (h >> 10) & 31u;
    uint m = h & 1023u;
    if (e == 0u) {
        float f = float(m) * (1.0 / 16777216.0);
        return sign != 0u ? -f : f;
    }
    uint exponent = e == 31u ? 255u : e + 112u;
    return uintBitsToFloat(sign | (exponent << 23) | (m << 13));
}

vec2 melon_unpack_half2x16(uint v) {
    return vec2(melon_half(v & 0xFFFFu), melon_half(v >> 16));
}
#else
#define melon_unpack_unorm4x8 unpackUnorm4x8
#define melon_unpack_unorm2x16 unpackUnorm2x16
#define melon_unpack_half2x16 unpackHalf2x16
#endif

#endif
