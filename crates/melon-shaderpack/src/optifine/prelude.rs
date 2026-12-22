//! What feeds a translated stage's fixed-function inputs (`_m_init`): per
//! kind of draw, Melon's vertex data and the draw's matrices and fog.
//!
//! The generic preludes read plain vertex attributes and a draw block
//! (set 2); the renderer's own draw categories bring theirs.

/// The draw block both generic preludes read: GL's matrices and fog.
const DRAW_BLOCK: &str = "\
layout(set = 2, binding = 0, std140) uniform _m_DrawBlock {
    mat4 model_view;
    mat4 projection;
    mat4 texture0;
    mat4 texture1;
    vec4 fog_color;
    // density, start, end, 1 / (end - start)
    vec4 fog;
} _m_draw;
void _m_draw_state() {
    _m_ModelViewMatrix = _m_draw.model_view;
    _m_ProjectionMatrix = _m_draw.projection;
    _m_TextureMatrix[0] = _m_draw.texture0;
    _m_TextureMatrix[1] = _m_draw.texture1;
    _m_Fog = _m_FogParameters(_m_draw.fog_color, _m_draw.fog.x, _m_draw.fog.y, _m_draw.fog.z, _m_draw.fog.w);
}
";

/// Vertex attributes at fixed locations and the draw block.
pub(crate) fn generic_vertex() -> String {
    format!(
        "{DRAW_BLOCK}\
layout(location = 0) in vec3 _m_in_position;
layout(location = 1) in vec4 _m_in_color;
layout(location = 2) in vec2 _m_in_uv0;
layout(location = 3) in vec2 _m_in_uv1;
layout(location = 4) in vec3 _m_in_normal;
layout(location = 5) in vec4 _m_in_entity;
layout(location = 6) in vec2 _m_in_mid;
layout(location = 7) in vec4 _m_in_tangent;
void _m_init() {{
    _m_draw_state();
    _m_Vertex = vec4(_m_in_position, 1.0);
    _m_Color = _m_in_color;
    _m_MultiTexCoord0 = vec4(_m_in_uv0, 0.0, 1.0);
    _m_MultiTexCoord1 = vec4(_m_in_uv1, 0.0, 1.0);
    _m_MultiTexCoord2 = _m_MultiTexCoord1;
    _m_Normal = _m_in_normal;
    _m_a_mc_Entity = _m_in_entity;
    _m_a_mc_midTexCoord = vec4(_m_in_mid, 0.0, 1.0);
    _m_a_at_tangent = _m_in_tangent;
}}
void _m_finish() {{}}
"
    )
}

/// The draw block only: a fragment stage's matrices and fog.
pub(crate) fn generic_fragment() -> String {
    format!("{DRAW_BLOCK}void _m_init() {{\n    _m_draw_state();\n}}\n")
}

/// A full-screen pass's vertices (`composite`, `deferred`, `final`):
/// a quad over `0..1` from `gl_VertexIndex` (two triangles, six indices),
/// with GL's `glOrtho(0, 1, 0, 1, -1, 1)` as the projection; `fog` when
/// it reads `gl_Fog`.
pub(crate) fn fullscreen_vertex(fog: bool) -> String {
    format!(
        "\
void _m_init() {{
    const vec2 corners[6] = vec2[6](vec2(0, 0), vec2(1, 0), vec2(1, 1), vec2(0, 0), vec2(1, 1), vec2(0, 1));
    vec2 at = corners[gl_VertexIndex % 6];
    _m_Vertex = vec4(at, 0.0, 1.0);
    _m_MultiTexCoord0 = vec4(at, 0.0, 1.0);
    _m_Color = vec4(1.0);
    _m_ProjectionMatrix = mat4(2.0, 0.0, 0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 0.0, -1.0, 0.0, -1.0, -1.0, 0.0, 1.0);
{}}}
void _m_finish() {{}}
",
        if fog { FOG } else { "" }
    )
}

/// The frame's fog as `gl_Fog`, from [`FOG_UNIFORMS`]: a full-screen pass
/// has no draw to take it from.
const FOG: &str = "    _m_Fog = _m_FogParameters(vec4(_m_fogColor, 1.0), 0.0, _m_fogStart, _m_fogEnd, 1.0 / max(_m_fogEnd - _m_fogStart, 1e-3));\n";

/// The uniforms a stage reading `gl_Fog` gets, for [`FOG`]: the frame's
/// `fogColor`, `fogStart`, `fogEnd` under names of Melon's own.
pub(crate) const FOG_UNIFORMS: [(&str, &str); 3] = [
    ("vec3", "_m_fogColor"),
    ("float", "_m_fogStart"),
    ("float", "_m_fogEnd"),
];

/// A full-screen pass's fragments: nothing to fill.
pub(crate) const FULLSCREEN_FRAGMENT: &str = "void _m_init() {}\n";

/// A full-screen pass's fragments reading `gl_Fog`.
pub(crate) fn fullscreen_fragment(fog: bool) -> String {
    if fog {
        format!("void _m_init() {{\n{FOG}}}\n")
    } else {
        FULLSCREEN_FRAGMENT.to_owned()
    }
}
