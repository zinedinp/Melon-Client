#version 450

// A screenshot's UI: the UI layer (premultiplied) over the scene image, the
// pipeline blending it as the SDR image has it.

layout(set = 0, binding = 1) uniform sampler2D ui;

layout(location = 0) out vec4 out_color;

void main() {
    out_color = texelFetch(ui, ivec2(gl_FragCoord.xy), 0);
}
