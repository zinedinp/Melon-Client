#ifndef MELON_OIT_GLSL
#define MELON_OIT_GLSL

// Vanilla 26.4's order-independent transparency by depth bins
// (`include/oit_common.glsl`, `oit_depth_sample.glsl`,
// `oit_add_transmittance.glsl`, `oit_sample.glsl`). Vanilla reads its
// targets as subpass inputs; Melon draws each stage in a pass of its own and
// fetches them per pixel from set `OIT_SET` (`pass::oit`):
// 0: the depth bounds, 1 and 2: the transmittance bins, 3: the accumulated
// colour. Vanilla's culled bounds (`OIT_DEPTH_BOUNDS_CULL`) are the bounds
// with the far one pulled in to the nearest fully opaque fragment: worked
// out where they are read (`oit_culled_bounds`) instead of kept.

#ifndef OIT_SET
#define OIT_SET 6
#endif

layout(set = OIT_SET, binding = 0) uniform sampler2D oit_depth_bounds;
layout(set = OIT_SET, binding = 1) uniform sampler2D oit_bins0;
layout(set = OIT_SET, binding = 2) uniform sampler2D oit_bins1;
layout(set = OIT_SET, binding = 3) uniform sampler2D oit_accumulate;

// `OIT_NUMBER_OF_DEPTH_BINS`, `OIT_TRANSMITTANCE_TARGET_COUNT` (four bins to
// a target).
const int OIT_NUMBER_OF_DEPTH_BINS = 8;
const int OIT_TRANSMITTANCE_TARGET_COUNT = 2;

const float OIT_FULLY_OPAQUE_ALPHA = 0.99;
const float OIT_FULLY_OPAQUE_TOTAL_TRANSMITTANCE = 0.02;
const float OIT_HIGH_PRECISION_DEPTH_THRESHOLD = 10.0;
const int OIT_LOW_PRECISION_DEPTH_BINS = 2;

// `deviceToLinearDepth`, depth zero to one (reversed: near is 1); `terms`
// are the projection's [2][2] and [3][2] (`Globals.depth`).
float oit_linear_depth(float device_depth, vec2 terms) {
    return terms.y / (device_depth + terms.x);
}

float oit_to_absorbance(float transmittance) {
    return clamp(-log(max(transmittance, 0.0001)), 0.0, 4.0);
}

float oit_to_transmittance(float absorbance) {
    return clamp(exp(-absorbance), 0.0001, 1.0);
}

vec4 oit_fetch(sampler2D target) {
    return texelFetch(target, ivec2(gl_FragCoord.xy), 0);
}

// `core/oit_depth_bounds_cull`'s culled bounds, linear: the nearest, and the
// furthest no further than the nearest fully opaque fragment (none: the far
// plane, at depth 0).
vec2 oit_culled_bounds(vec2 terms) {
    vec4 bounds = oit_fetch(oit_depth_bounds);
    return vec2(oit_linear_depth(bounds.r, terms),
        min(bounds.g, oit_linear_depth(bounds.a, terms)));
}

// `normalizeDepth`: where the fragment lies between the culled bounds, the
// nearest ten blocks over all but the last two bins.
float oit_normalize_depth(float device_depth, vec2 terms) {
    vec2 bounds = oit_culled_bounds(terms);
    float closest = bounds.x;
    float furthest = bounds.y;

    float linear_depth = oit_linear_depth(device_depth, terms);
    float range = max(furthest - closest, 0.0001);
    float within = clamp(linear_depth - closest, 0.0, range);

    const float high_fraction = float(OIT_NUMBER_OF_DEPTH_BINS - OIT_LOW_PRECISION_DEPTH_BINS)
        / float(OIT_NUMBER_OF_DEPTH_BINS);
    float high_depth = high_fraction * range;

    if (high_depth <= OIT_HIGH_PRECISION_DEPTH_THRESHOLD) {
        return within / range;
    } else if (within <= OIT_HIGH_PRECISION_DEPTH_THRESHOLD) {
        return (within / OIT_HIGH_PRECISION_DEPTH_THRESHOLD) * high_fraction;
    }
    return high_fraction + ((within - OIT_HIGH_PRECISION_DEPTH_THRESHOLD)
        / (range - OIT_HIGH_PRECISION_DEPTH_THRESHOLD)) * (1.0 - high_fraction);
}

// `sampleAbsorbance`: the absorbance in front of `depth` (0 to 1 over the
// bins), the fragment's own taken off its bin.
float oit_sample_absorbance(float bins[OIT_NUMBER_OF_DEPTH_BINS], float depth, float own) {
    float total = bins[OIT_NUMBER_OF_DEPTH_BINS - 1];
    if (total == 0.0) {
        return 0.0;
    }
    float in_bins = depth * float(OIT_NUMBER_OF_DEPTH_BINS - 1);
    float within_bin = fract(in_bins);

    int index_b = clamp(int(floor(in_bins)), 0, OIT_NUMBER_OF_DEPTH_BINS - 1);
    bool sample_a = index_b >= 1;
    int index_a = sample_a ? index_b - 1 : index_b;

    float b = bins[index_b] - own * (1.0 - within_bin);
    float a = sample_a ? bins[index_a] : 0.0;
    float lerp_alpha = in_bins >= float(OIT_NUMBER_OF_DEPTH_BINS) ? 1.0 : within_bin;
    return mix(a, b, lerp_alpha);
}

// `sampleTransmittance`: how much of what lies at `depth` shows through
// what is in front of it.
float oit_sample_transmittance(float depth, float own_transmittance) {
    vec4 b0 = oit_fetch(oit_bins0);
    vec4 b1 = oit_fetch(oit_bins1);
    float bins[OIT_NUMBER_OF_DEPTH_BINS] =
        float[OIT_NUMBER_OF_DEPTH_BINS](b0.x, b0.y, b0.z, b0.w, b1.x, b1.y, b1.z, b1.w);
    return oit_to_transmittance(
        oit_sample_absorbance(bins, depth, oit_to_absorbance(own_transmittance)));
}

#ifdef OIT_STAGE_OUTPUTS
// The stage's outputs from a fragment's colour at `device_depth`
// (`executeAlphaOnlyPhase`, `sampleColorForAccumulation`); `terms` as for
// `oit_linear_depth`. `oit_write` takes the fragment's own depth; a
// full-screen blit passes the depth it writes (`core/blit_clouds`).
#if defined(OIT_DEPTH_BOUNDS)
layout(location = 0) out vec4 oit_out;

// `calculateDepthBounds`, blended `MAX`: the nearest fragment's depth, the
// furthest's linear depth, and the nearest fully opaque one's depth. Vanilla
// also keeps the nearest's linear depth, negated, which needs a clear to
// `-FLT_MAX`; the depth is reversed, so its maximum is the nearest and the
// linear depth follows from it. Cleared to nothing, all of it: what a
// GPU clears without writing the image.
void oit_write_at(vec4 color, float device_depth, vec2 terms) {
    if (color.a < 0.01) {
        discard;
    }
    float linear_depth = oit_linear_depth(device_depth, terms);
    float opaque = color.a > OIT_FULLY_OPAQUE_ALPHA ? device_depth : 0.0;
    oit_out = vec4(device_depth, linear_depth, 0.0, opaque);
}
#elif defined(OIT_TRANSMITTANCE)
layout(location = 0) out vec4 oit_bins[OIT_TRANSMITTANCE_TARGET_COUNT];

// `addTransmittance`, added: the fragment's absorbance into every bin
// behind it, its own in part.
void oit_write_at(vec4 color, float device_depth, vec2 terms) {
    float absorbance = oit_to_absorbance(1.0 - color.a);
    float bin_f = oit_normalize_depth(device_depth, terms)
        * float(OIT_NUMBER_OF_DEPTH_BINS - 1);
    int bin = int(floor(bin_f));
    float in_this_bin = absorbance * (1.0 - fract(bin_f));
    for (int target = 0; target < OIT_TRANSMITTANCE_TARGET_COUNT; target++) {
        vec4 bins;
        for (int i = 0; i < 4; i++) {
            int out_bin = target * 4 + i;
            bins[i] = out_bin > bin ? absorbance : (out_bin == bin ? in_this_bin : 0.0);
        }
        oit_bins[target] = bins;
    }
}
#elif defined(OIT_ACCUMULATE)
layout(location = 0) out vec4 oit_out;

// `sampleColorForAccumulation`, added: the colour premultiplied, weighed by
// what lies in front of it.
void oit_write_at(vec4 color, float device_depth, vec2 terms) {
    float sampled = oit_sample_transmittance(
        oit_normalize_depth(device_depth, terms), 1.0 - color.a);
    oit_out = vec4(color.rgb * color.a, color.a) * sampled;
}
#endif

void oit_write(vec4 color, vec2 terms) {
    oit_write_at(color, gl_FragCoord.z, terms);
}
#endif

#endif
