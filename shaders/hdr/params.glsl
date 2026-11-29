#ifndef MELON_HDR_PARAMS_GLSL
#define MELON_HDR_PARAMS_GLSL

// The output pass's parameters, from keinbonus on the CPU
// (`melon-render/src/output.rs`, `params`): 128 bytes, the most every
// device takes.
layout(push_constant) uniform OutputParams {
    // Linear BT.709 to the signal's primaries, rows.
    vec4 gamut[3];
    // ST 2084: m1, m2, c1, c2.
    vec4 pq;
    // ST 2084's c3, then BT.2100 HLG's a, b, c.
    vec4 pq_hlg;
    // Paper white and peak in cd/m², HLG's system gamma, the UI's
    // brightness as a factor on its encoded values.
    vec4 light;
    // The tone stage (`itm1.w`). Light HDR (0): BT.2446 Method C's k1..k4,
    // then its SDR and HDR inflection points (cd/m² of its 100 cd/m² SDR)
    // and the HDR light per cd/m² against the paper white. Full HDR's
    // BT.2390 (1): PQ black, range, knee start, peak, then the target's
    // black. A clip (2): `itm1.y` cd/m². HDR10+ (3): four Bezier anchors,
    // then the knee (x, y) and the scene's peak in cd/m². A calibration
    // pattern instead of the scene (4): `itm0.x` which.
    vec4 itm0;
    vec4 itm1;
} p;

#endif
