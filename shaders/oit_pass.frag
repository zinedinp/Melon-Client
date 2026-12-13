#version 450

// Vanilla 26.4's full-screen stages of its order-independent transparency,
// drawn with `blur.vert`, over the stages' targets at set 0 (`oit.glsl`):
// - `CULL`: `core/oit_depth_bounds_cull`'s depth: where a fully opaque
//   fragment lies in front of the scene's depth, its depth written, so the
//   stages after leave what is behind it. Drawn first in the transmittance
//   pass, no colour written; the culled bounds themselves are worked out
//   where they are read;
// - `COMPOSITE`: `core/oit_composite`, the accumulated colour over the
//   scene, blended premultiplied, at the nearest bound's depth.

#define OIT_SET 0
#include "oit.glsl"

#ifdef COMPOSITE
layout(location = 0) out vec4 out_color;
#endif

void main() {
#ifdef CULL
    // Vanilla writes depth 0 where there is none, which the test drops.
    float opaque_depth = oit_fetch(oit_depth_bounds).a;
    if (opaque_depth <= 0.0) {
        discard;
    }
    gl_FragDepth = opaque_depth;
#endif
#ifdef COMPOSITE
    vec4 b1 = oit_fetch(oit_bins1);
    // Nothing absorbs here: no translucent fragment, so no colour either
    // (vanilla's discard, with nothing added that only lights).
    if (b1.w == 0.0) {
        discard;
    }
    vec4 accumulated = oit_fetch(oit_accumulate);
    float transmittance = oit_sample_transmittance(100000.0, 1.0);
    float coverage = 1.0
        - (transmittance < OIT_FULLY_OPAQUE_TOTAL_TRANSMITTANCE ? 0.0 : transmittance);
    if (coverage < 0.00001 && dot(accumulated.rgb, vec3(1.0)) < 0.00001) {
        discard;
    }
    float normalization = accumulated.a > 0.00001 ? coverage / accumulated.a : 1.0;
    out_color = vec4(accumulated.rgb * normalization, coverage);
    gl_FragDepth = oit_fetch(oit_depth_bounds).r;
#endif
}
