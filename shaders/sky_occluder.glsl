#ifndef MELON_SKY_OCCLUDER_GLSL
#define MELON_SKY_OCCLUDER_GLSL

// The sky occluder's push constants (`pipeline::sky::OCCLUDER_PUSH_SIZE`):
// vanilla's `DynamicTransforms` and `SkyOccluderInfo` for it.
layout(push_constant) uniform Occluder {
    // The inverse of the sky's `projection * rotation`.
    layout(offset = 0) mat4 inverse_view_proj;
    // rgb: the fog's colour (`ColorModulator`).
    layout(offset = 64) vec4 color;
    // x: `OcclusionStartAngle`, y: `OcclusionEndAngle`, in degrees above
    // the horizon.
    layout(offset = 80) vec4 angles;
} pc;

#endif
