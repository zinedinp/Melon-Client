//! The macros a loader defines for every pack file (the format's
//! documented `MC_*` and `IRIS_*` ones). Packs take different paths on
//! them, so Melon defines what the documentation gives Iris's packs.

use crate::glsl::preprocess::Defines;

/// `renderStage`'s values, in the documented order from 0.
pub const RENDER_STAGES: [&str; 24] = [
    "NONE",
    "SKY",
    "SUNSET",
    "CUSTOM_SKY",
    "SUN",
    "MOON",
    "STARS",
    "VOID",
    "TERRAIN_SOLID",
    "TERRAIN_CUTOUT_MIPPED",
    "TERRAIN_CUTOUT",
    "ENTITIES",
    "BLOCK_ENTITIES",
    "DESTROY",
    "OUTLINE",
    "DEBUG",
    "HAND_SOLID",
    "TERRAIN_TRANSLUCENT",
    "TRIPWIRE",
    "PARTICLES",
    "CLOUDS",
    "RAIN_SNOW",
    "WORLD_BORDER",
    "HAND_TRANSLUCENT",
];

/// `IRIS_VERSION`: the first version the documented macros and buffers
/// are all from (1.8.0). Features newer than it are behind their own
/// `IRIS_FEATURE_*` flags.
pub(crate) const IRIS_VERSION: i64 = 1_08_00;

/// The GL and GLSL version packs are told (`MC_GL_VERSION`,
/// `MC_GLSL_VERSION`): what the translation accepts.
pub(crate) const GL_VERSION: i64 = 460;

/// The macros of fixed value (`""`: defined, no value), from `OptiFine`'s
/// `shaders.txt` "Standard Macros" and the Iris documentation's macro
/// pages. Those for options Melon doesn't have (`MC_OLD_LIGHTING`,
/// `MC_OLD_HAND_LIGHT`, `MC_FXAA_LEVEL`, `MC_ANISOTROPIC_FILTERING`)
/// stay undefined, as with the option off.
pub const FIXED: [(&str, &str); 10] = [
    ("IS_IRIS", ""),
    // Iris always reads normal and specular maps; without a resource
    // pack's, a flat normal and black stand in (`Source::Normals`).
    ("MC_NORMAL_MAP", ""),
    ("MC_SPECULAR_MAP", ""),
    // Tags (`%name`) in `block.properties`, Iris 1.8's level.
    ("IRIS_TAG_SUPPORT", "2"),
    ("MAX_COLOR_BUFFERS", "16"),
    // The hand's depth, scaled toward the middle (Melon's prelude).
    ("MC_HAND_DEPTH", "0.125"),
    // Render and shadow quality: the buffers at the screen's size.
    ("MC_RENDER_QUALITY", "1.0"),
    ("MC_SHADOW_QUALITY", "1.0"),
    // One of each group is defined; Melon tells no vendor or GPU apart.
    ("MC_GL_VENDOR_OTHER", ""),
    ("MC_GL_RENDERER_OTHER", ""),
];

/// Defines the loader's macros in `defines`.
pub fn standard(defines: &mut Defines) {
    defines.set("MC_VERSION", &crate::MC_VERSION.to_string());
    defines.set("MC_GL_VERSION", &GL_VERSION.to_string());
    defines.set("MC_GLSL_VERSION", &GL_VERSION.to_string());
    defines.set("IRIS_VERSION", &IRIS_VERSION.to_string());
    for (name, value) in FIXED {
        if value.is_empty() {
            defines.flag(name);
        } else {
            defines.set(name, value);
        }
    }
    defines.flag(if cfg!(windows) {
        "MC_OS_WINDOWS"
    } else if cfg!(target_os = "macos") {
        "MC_OS_MAC"
    } else if cfg!(target_os = "linux") {
        "MC_OS_LINUX"
    } else {
        "MC_OS_OTHER"
    });
    for (value, name) in RENDER_STAGES.iter().enumerate() {
        defines.set(&format!("MC_RENDER_STAGE_{name}"), &value.to_string());
    }
}
