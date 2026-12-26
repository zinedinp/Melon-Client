//! The post chain of a resource pack, for the checks whose platform draws
//! packs' shaders.

use std::path::Path;

/// Writes a post chain and its shaders into the assets folder `root`: the
/// frame tinted by a uniform where its depth is clear, into a target of the
/// chain's own, and that back into the frame.
pub(crate) fn write(root: &Path) -> std::io::Result<()> {
    const JSON: &str = r#"{
  "targets": {"swap": {}},
  "passes": [
    {
      "vertex_shader": "minecraft:post/triangle",
      "fragment_shader": "minecraft:post/tint",
      "inputs": [
        {"sampler_name": "In", "target": "minecraft:main"},
        {"sampler_name": "Depth", "target": "minecraft:main", "use_depth_buffer": true}
      ],
      "uniforms": {"Tint": [{"name": "Near", "type": "vec4", "value": [0.2, 0.9, 0.5, 1.0]}]},
      "output": "swap"
    },
    {
      "vertex_shader": "minecraft:post/triangle",
      "fragment_shader": "minecraft:post/copy",
      "inputs": [{"sampler_name": "In", "target": "swap"}],
      "output": "minecraft:main"
    }
  ]
}"#;
    const TRIANGLE: &str = "#version 450
layout(location = 0) out vec2 uv;
void main() {
    uv = vec2(gl_VertexIndex == 1 ? 2.0 : 0.0, gl_VertexIndex == 2 ? 2.0 : 0.0);
    gl_Position = vec4(uv * 2.0 - 1.0, 0.0, 1.0);
}
";
    const TINT: &str = "#version 450
uniform sampler2D InSampler;
uniform sampler2D DepthSampler;
layout(std140) uniform Tint { vec4 Near; };
layout(location = 0) in vec2 uv;
layout(location = 0) out vec4 fragColor;
void main() {
    vec4 color = texture(InSampler, uv);
    // The hand's pass left the depth cleared.
    float near = texture(DepthSampler, uv).r > 0.0 ? 0.0 : 1.0;
    fragColor = vec4(mix(color.rgb, color.rgb * Near.rgb, near), 1.0);
}
";
    const COPY: &str = "#version 450
uniform sampler2D InSampler;
layout(location = 0) in vec2 uv;
layout(location = 0) out vec4 fragColor;
void main() {
    fragColor = vec4(texture(InSampler, uv).rgb, 1.0);
}
";
    let root = root.join("minecraft");
    std::fs::create_dir_all(root.join("post_effect"))?;
    std::fs::create_dir_all(root.join("shaders/post"))?;
    std::fs::write(root.join("post_effect/check.json"), JSON)?;
    std::fs::write(root.join("shaders/post/triangle.vsh"), TRIANGLE)?;
    std::fs::write(root.join("shaders/post/tint.fsh"), TINT)?;
    std::fs::write(root.join("shaders/post/copy.fsh"), COPY)
}
