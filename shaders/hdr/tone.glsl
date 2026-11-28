#ifndef MELON_HDR_TONE_GLSL
#define MELON_HDR_TONE_GLSL

#include "params.glsl"
#include "pq.glsl"
#include "expand.glsl"

// BT.2390's EETF to the display's peak, per component in PQ (keinbonus
// `hdr::Eetf`): `p.itm0` black, range, knee start and peak, `p.itm1.x` the
// target's black, all in the source's normalised PQ.
vec3 bt2390(vec3 rgb) {
    if (p.itm0.w >= 1.0 || p.itm0.y <= 0.0) {
        return rgb;
    }
    vec3 e1 = clamp((pq_encode(rgb * (p.light.x / 10000.0)) - p.itm0.x) / p.itm0.y, 0.0, 1.0);
    float ks = p.itm0.z;
    vec3 t = (e1 - ks) / (1.0 - ks);
    vec3 t2 = t * t;
    vec3 t3 = t2 * t;
    vec3 knee = (2.0 * t3 - 3.0 * t2 + 1.0) * ks + (t3 - 2.0 * t2 + t) * (1.0 - ks)
        + (-2.0 * t3 + 3.0 * t2) * p.itm0.w;
    vec3 e2 = mix(e1, knee, greaterThanEqual(e1, vec3(ks)));
    vec3 e3 = e2 + p.itm1.x * pow(1.0 - e2, vec3(4.0));
    return pq_decode(e3 * p.itm0.y + p.itm0.x) * (10000.0 / p.light.x);
}

// HDR10+'s basic tone curve on max(R, G, B), hue kept (keinbonus
// `Hdr10Plus::tone_curve`): the scene's peak `p.itm1.z` cd/m² to the
// display's, linear to the knee `p.itm1.xy`, then a degree 5 Bezier through
// the anchors `p.itm0`.
vec3 hdr10plus(vec3 rgb) {
    float m = max(rgb.r, max(rgb.g, rgb.b)) * p.light.x;
    if (m <= 0.0) {
        return rgb;
    }
    float x = clamp(m / p.itm1.z, 0.0, 1.0);
    float kx = p.itm1.x;
    float ky = p.itm1.y;
    float y;
    if (x <= kx) {
        y = kx > 0.0 ? ky * x / kx : 0.0;
    } else {
        float t = (x - kx) / (1.0 - kx);
        float s = 1.0 - t;
        float bezier = 5.0 * s * s * s * s * t * p.itm0.x
            + 10.0 * s * s * s * t * t * p.itm0.y
            + 10.0 * s * s * t * t * t * p.itm0.z
            + 5.0 * s * t * t * t * t * p.itm0.w
            + t * t * t * t * t;
        y = ky + (1.0 - ky) * bezier;
    }
    return rgb * (y * p.light.y / m);
}

// The scene's light toward the display, by `p.itm1.w`: light HDR's
// expansion (0), full HDR's BT.2390 roll-off (1), a clip at `p.itm1.y`
// cd/m² (2), or HDR10+'s curve (3). Linear BT.709 in and out, 1.0 the paper
// white.
vec3 tone(vec3 rgb) {
    if (p.itm1.w < 0.5) {
        return expand(rgb);
    }
    if (p.itm1.w < 1.5) {
        return bt2390(rgb);
    }
    if (p.itm1.w < 2.5) {
        return min(rgb, vec3(p.itm1.y / p.light.x));
    }
    return hdr10plus(rgb);
}

#endif
