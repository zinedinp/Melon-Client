#version 450

// An image laid over the whole frame: a shader pack's last image, which
// lies as GL's does (its first row the bottom) and is turned upright; or
// the frame kept still while a pack loads.

layout(set = 0, binding = 0) uniform sampler2D image;

layout(push_constant) uniform Push {
    // 1: the image's rows run bottom to top.
    float flip;
} push;

layout(location = 0) in vec2 frag_uv;
layout(location = 0) out vec4 out_color;

void main() {
    vec2 uv = vec2(frag_uv.x, push.flip > 0.5 ? 1.0 - frag_uv.y : frag_uv.y);
    out_color = vec4(texture(image, uv).rgb, 1.0);
}
