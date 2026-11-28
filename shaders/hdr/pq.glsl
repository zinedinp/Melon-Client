#ifndef MELON_HDR_PQ_GLSL
#define MELON_HDR_PQ_GLSL

#include "params.glsl"

// SMPTE ST 2084 both ways, absolute: 1.0 is 10 000 cd/m².
vec3 pq_encode(vec3 y) {
    vec3 ym = pow(max(y, vec3(0.0)), vec3(p.pq.x));
    return pow((p.pq.z + p.pq.w * ym) / (1.0 + p.pq_hlg.x * ym), vec3(p.pq.y));
}

vec3 pq_decode(vec3 e) {
    vec3 em = pow(max(e, vec3(0.0)), vec3(1.0 / p.pq.y));
    return pow(max(em - p.pq.z, vec3(0.0)) / (p.pq.w - p.pq_hlg.x * em), vec3(1.0 / p.pq.x));
}

#endif
