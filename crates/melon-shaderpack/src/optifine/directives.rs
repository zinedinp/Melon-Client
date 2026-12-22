//! The settings packs write as `const` lines in their shaders, often in a
//! comment (`const int colortex1Format = RGB16F;`): buffer formats and
//! clears, mipmaps, and the shadow and world constants. Read from the
//! preprocessed code, so only what the active branches hold counts.

use rustc_hash::FxHashMap;

/// `const` names to their values' text, the first one seen kept.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Consts(FxHashMap<String, String>);

impl Consts {
    /// Takes in the `const <type> <name> = <value>;` of `code`.
    pub fn scan(&mut self, code: &str) {
        for (name, value) in consts(code) {
            self.0.entry(name).or_insert(value);
        }
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.0.get(name).map(String::as_str)
    }

    fn number(&self, name: &str) -> Option<f32> {
        let v = self.get(name)?.trim_end_matches(['f', 'F']);
        v.parse().ok()
    }

    fn flag(&self, name: &str) -> Option<bool> {
        match self.get(name)? {
            "true" => Some(true),
            "false" => Some(false),
            _ => None,
        }
    }
}

/// Every `const <type> <name> = <value>;` in `code`, comments included.
fn consts(code: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = code;
    while let Some(at) = rest.find("const") {
        let before = rest[..at].chars().next_back();
        rest = &rest[at + "const".len()..];
        if before.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_') {
            continue;
        }
        let Some((statement, _)) = rest.split_once(';') else {
            break;
        };
        let Some((head, value)) = statement.split_once('=') else {
            continue;
        };
        let words: Vec<&str> = head.split_whitespace().collect();
        if let [_ty, name] = words.as_slice()
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        {
            out.push(((*name).to_owned(), value.trim().to_owned()));
        }
    }
    out
}

/// One buffer's settings.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Buffer {
    /// The format's name (`RGBA8`, `R11F_G11F_B10F`).
    pub format: String,
    /// Cleared each frame.
    pub clear: bool,
    /// The clear colour; `None` for the default (see [`Settings::read`]).
    pub clear_color: Option<[f32; 4]>,
}

/// The colortex aliases, by index.
pub const ALIASES: [&str; 8] = [
    "gcolor",
    "gdepth",
    "gnormal",
    "composite",
    "gaux1",
    "gaux2",
    "gaux3",
    "gaux4",
];

/// A pack's constants, read.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Settings {
    pub colortex: Vec<Buffer>,
    pub shadowcolor: Vec<Buffer>,
    pub shadow_map_resolution: u32,
    pub shadow_distance: f32,
    pub shadow_distance_render_mul: f32,
    /// `voxelDistance` (Iris): with `shadow.culling=reversed`, the cube
    /// this far around the eye the shadow pass draws whole.
    #[serde(default)]
    pub voxel_distance: f32,
    pub shadow_interval_size: f32,
    /// A perspective shadow camera's field of view; `None` is orthographic.
    pub shadow_map_fov: Option<f32>,
    pub shadow_near_plane: f32,
    pub shadow_far_plane: f32,
    /// `shadowHardwareFiltering[0|1]`: comparison samplers for shadowtex0/1.
    pub shadow_hardware_filtering: [bool; 2],
    /// `shadowtex<n>Nearest` (`shadowtexNearest`, `shadow<n>MinMagNearest`):
    /// shadowtex0/1 read unfiltered; linear else.
    pub shadowtex_nearest: [bool; 2],
    /// `shadowcolor<n>Nearest` (`shadowColor<n>Nearest`,
    /// `shadowColor<n>MinMagNearest`): shadowcolor0..7 read unfiltered.
    pub shadowcolor_nearest: [bool; 8],
    /// `shadowcolor<n>Mipmap` (`shadowColor<n>Mipmap`, all by
    /// `generateShadowColorMipmap`): mips made after the shadow pass.
    #[serde(default)]
    pub shadowcolor_mipmap: [bool; 8],
    /// `shadowtex<n>Mipmap` (`shadowtexMipmap`, all by
    /// `generateShadowMipmap`).
    #[serde(default)]
    pub shadowtex_mipmap: [bool; 2],
    pub sun_path_rotation: f32,
    pub ambient_occlusion_level: f32,
    pub noise_texture_resolution: u32,
    pub eye_brightness_half_life: f32,
    pub center_depth_half_life: f32,
    pub wetness_half_life: f32,
    pub dryness_half_life: f32,
}

/// `vec4(r, g, b, a)` (or one number for all four).
fn color(text: &str) -> Option<[f32; 4]> {
    let inner = text.trim().strip_prefix("vec4").map_or(text, |t| {
        t.trim().trim_start_matches('(').trim_end_matches(')')
    });
    let parts: Vec<f32> = inner
        .split(',')
        .map(|p| p.trim().trim_end_matches(['f', 'F']).parse().ok())
        .collect::<Option<_>>()?;
    match parts.as_slice() {
        [v] => Some([*v; 4]),
        [r, g, b, a] => Some([*r, *g, *b, *a]),
        _ => None,
    }
}

impl Settings {
    /// The settings `consts` make; `samples_gdepth` is whether a program
    /// samples `gdepth` (its default format is then RGBA32F).
    #[must_use]
    pub fn read(consts: &Consts, samples_gdepth: bool) -> Self {
        let buffer = |names: &[&str], default_format: &str| Buffer {
            format: names
                .iter()
                .find_map(|n| consts.get(&format!("{n}Format")))
                .unwrap_or(default_format)
                .to_owned(),
            clear: names
                .iter()
                .find_map(|n| consts.flag(&format!("{n}Clear")))
                .unwrap_or(true),
            clear_color: names
                .iter()
                .find_map(|n| consts.get(&format!("{n}ClearColor")))
                .and_then(color),
        };
        let colortex = (0..16)
            .map(|i| {
                let name = format!("colortex{i}");
                let mut names = vec![name.as_str()];
                if let Some(alias) = ALIASES.get(i) {
                    names.push(alias);
                }
                let default = if i == 1 && samples_gdepth {
                    "RGBA32F"
                } else {
                    "RGBA8"
                };
                buffer(&names, default)
            })
            .collect();
        let shadowcolor = (0..8)
            .map(|i| {
                let name = format!("shadowcolor{i}");
                let mut names = vec![name.as_str()];
                if i == 0 {
                    names.push("shadowcolor");
                }
                buffer(&names, "RGBA8")
            })
            .collect();
        let all = consts.flag("shadowHardwareFiltering");
        let filtering = |i: usize| {
            consts
                .flag(&format!("shadowHardwareFiltering{i}"))
                .or(all)
                .unwrap_or(false)
        };
        Self {
            colortex,
            shadowcolor,
            shadow_map_resolution: consts
                .number("shadowMapResolution")
                .map_or(1024, miraculix::cast::Cast::saturating_as::<u32>),
            shadow_distance: consts.number("shadowDistance").unwrap_or(160.0),
            shadow_distance_render_mul: consts.number("shadowDistanceRenderMul").unwrap_or(-1.0),
            voxel_distance: consts.number("voxelDistance").unwrap_or(0.0),
            shadow_interval_size: consts.number("shadowIntervalSize").unwrap_or(2.0),
            shadow_map_fov: consts.number("shadowMapFov"),
            shadow_near_plane: consts.number("shadowNearPlane").unwrap_or(0.05),
            shadow_far_plane: consts.number("shadowFarPlane").unwrap_or(256.0),
            shadow_hardware_filtering: [filtering(0), filtering(1)],
            shadowtex_nearest: shadowtex_nearest(consts),
            shadowcolor_nearest: shadowcolor_nearest(consts),
            shadowcolor_mipmap: shadowcolor_mipmap(consts),
            shadowtex_mipmap: shadowtex_mipmap(consts),
            sun_path_rotation: consts.number("sunPathRotation").unwrap_or(0.0),
            ambient_occlusion_level: consts.number("ambientOcclusionLevel").unwrap_or(1.0),
            noise_texture_resolution: consts
                .number("noiseTextureResolution")
                .map_or(256, miraculix::cast::Cast::saturating_as::<u32>),
            eye_brightness_half_life: consts.number("eyeBrightnessHalflife").unwrap_or(10.0),
            center_depth_half_life: consts.number("centerDepthHalflife").unwrap_or(1.0),
            wetness_half_life: consts.number("wetnessHalflife").unwrap_or(600.0),
            dryness_half_life: consts.number("drynessHalflife").unwrap_or(200.0),
        }
    }
}

/// A compute program's groups: `const ivec3 workGroups`, else
/// `const vec2 workGroupsRender` (the whole screen without either, as
/// Iris has it) in groups of its `local_size_x` and `_y`.
#[must_use]
pub fn work_groups(code: &str) -> crate::ir::WorkGroups {
    use crate::ir::WorkGroups;
    let all = consts(code);
    let numbers = |name: &str| -> Option<Vec<f32>> {
        let (_, value) = all.iter().find(|(n, _)| n == name)?;
        let (_, inner) = value.split_once('(')?;
        inner
            .trim_end_matches(')')
            .split(',')
            .map(|n| n.trim().trim_end_matches(['f', 'F']).parse().ok())
            .collect()
    };
    let whole = |n: f32| n >= 1.0 && n.fract() == 0.0;
    if let Some(&[x, y, z]) = numbers("workGroups").as_deref()
        && [x, y, z].into_iter().all(whole)
    {
        use miraculix::cast::Cast;
        return WorkGroups::Fixed([x, y, z].map(Cast::saturating_as::<u32>));
    }
    let share = match numbers("workGroupsRender").as_deref() {
        Some(&[x, y]) => [x, y],
        _ => [1.0, 1.0],
    };
    let local = |axis: &str| -> u32 {
        let key = format!("local_size_{axis}");
        code.find(&key)
            .and_then(|at| code[at + key.len()..].trim_start().strip_prefix('='))
            .and_then(|rest| {
                let digits: String = rest
                    .trim_start()
                    .chars()
                    .take_while(char::is_ascii_digit)
                    .collect();
                digits.parse().ok()
            })
            .unwrap_or(1)
    };
    WorkGroups::Render {
        share,
        local: [local("x"), local("y")],
    }
}

/// The colortex buffers a program's fragment code wants mipmapped
/// before it runs (`const bool colortexNMipmapEnabled = true;`).
#[must_use]
pub fn mipmapped(code: &str) -> Vec<u32> {
    let mut out: Vec<u32> = consts(code)
        .into_iter()
        .filter(|(_, v)| v == "true")
        .filter_map(|(name, _)| {
            let buffer = name.strip_suffix("MipmapEnabled")?;
            buffer
                .strip_prefix("colortex")
                .and_then(|n| n.parse().ok())
                .or_else(|| {
                    ALIASES
                        .iter()
                        .position(|a| *a == buffer)
                        .map(miraculix::cast::Cast::wrapping_as::<u32>)
                })
        })
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// `shadowtex<n>Nearest` by any of its names.
fn shadowtex_nearest(consts: &Consts) -> [bool; 2] {
    std::array::from_fn(|i| {
        let mut names = vec![
            format!("shadowtex{i}Nearest"),
            format!("shadow{i}MinMagNearest"),
        ];
        if i == 0 {
            names.push("shadowtexNearest".to_owned());
        }
        names.iter().any(|n| consts.flag(n) == Some(true))
    })
}

/// `shadowcolor<n>Nearest` by any of its names.
fn shadowcolor_nearest(consts: &Consts) -> [bool; 8] {
    std::array::from_fn(|i| {
        [
            format!("shadowcolor{i}Nearest"),
            format!("shadowColor{i}Nearest"),
            format!("shadowColor{i}MinMagNearest"),
        ]
        .iter()
        .any(|n| consts.flag(n) == Some(true))
    })
}

/// `shadowcolor<n>Mipmap` by its names, else `generateShadowColorMipmap`.
fn shadowcolor_mipmap(consts: &Consts) -> [bool; 8] {
    std::array::from_fn(|i| {
        [
            format!("shadowcolor{i}Mipmap"),
            format!("shadowColor{i}Mipmap"),
        ]
        .iter()
        .find_map(|n| consts.flag(n))
        .or_else(|| consts.flag("generateShadowColorMipmap"))
        .unwrap_or(false)
    })
}

/// `shadowtex<n>Mipmap` by its names, else `generateShadowMipmap`.
fn shadowtex_mipmap(consts: &Consts) -> [bool; 2] {
    std::array::from_fn(|i| {
        let mut names = vec![format!("shadowtex{i}Mipmap")];
        if i == 0 {
            names.push("shadowtexMipmap".to_owned());
        }
        names
            .iter()
            .find_map(|n| consts.flag(n))
            .or_else(|| consts.flag("generateShadowMipmap"))
            .unwrap_or(false)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn work_groups_fixed_or_by_the_screen() {
        use crate::ir::WorkGroups;
        let fixed = "layout (local_size_x = 8, local_size_y = 8, local_size_z = 8) in;\nconst ivec3 workGroups = ivec3(24, 12, 24);\n";
        assert_eq!(work_groups(fixed), WorkGroups::Fixed([24, 12, 24]));
        let render = "layout(local_size_x = 16, local_size_y = 8) in;\nconst vec2 workGroupsRender = vec2(0.5f, 1.0f);\n";
        let groups = work_groups(render);
        assert_eq!(
            groups,
            WorkGroups::Render {
                share: [0.5, 1.0],
                local: [16, 8]
            }
        );
        assert_eq!(groups.count((1920, 1080)), [60, 135, 1]);
        assert_eq!(work_groups("void main() {}").count((3, 2)), [3, 2, 1]);
    }

    #[test]
    fn constants_in_code_and_comments() {
        let mut consts = Consts::default();
        consts.scan(
            "/*\nconst int colortex1Format = RGB8;\nconst int gaux1Format = R11F_G11F_B10F;\nconst bool colortex7Clear = false;\n*/\nconst float sunPathRotation = -40.0f;\nconst int shadowMapResolution = 3072; //[1024 3072]\nconst vec4 colortex2ClearColor = vec4(0.5, 0.5, 0.5, 1.0);\nconst bool shadowHardwareFiltering0 = true;\nconstant_not = 1;\n",
        );
        consts.scan("const float sunPathRotation = 10.0;");
        let s = Settings::read(&consts, true);
        assert_eq!(s.colortex[1].format, "RGB8");
        assert_eq!(s.colortex[4].format, "R11F_G11F_B10F");
        assert_eq!(s.colortex[0].format, "RGBA8");
        assert!(!s.colortex[7].clear && s.colortex[6].clear);
        assert_eq!(s.colortex[2].clear_color, Some([0.5, 0.5, 0.5, 1.0]));
        assert_eq!(s.sun_path_rotation, -40.0, "the first one stays");
        assert_eq!(s.shadow_map_resolution, 3072);
        assert_eq!(s.shadow_hardware_filtering, [true, false]);
        assert_eq!(s.shadow_distance, 160.0);
    }

    /// The shadow maps read linear unless a `*Nearest` constant (by any of
    /// its names) says otherwise.
    #[test]
    fn shadow_maps_read_nearest_by_their_constants() {
        let s = Settings::read(&Consts::default(), false);
        assert_eq!(s.shadowtex_nearest, [false; 2]);
        assert_eq!(s.shadowcolor_nearest, [false; 8]);
        let mut consts = Consts::default();
        consts.scan(
            "const bool shadowtexNearest = true;\nconst bool shadow1MinMagNearest = true;\nconst bool shadowcolor0Nearest = true;\nconst bool shadowColor3MinMagNearest = true;\nconst bool shadowColor5Nearest = false;\n",
        );
        let s = Settings::read(&consts, false);
        assert_eq!(s.shadowtex_nearest, [true, true]);
        let nearest: Vec<usize> = (0..8).filter(|&i| s.shadowcolor_nearest[i]).collect();
        assert_eq!(nearest, [0, 3]);
    }

    /// Mips by a map's own constant over the general one.
    #[test]
    fn shadow_maps_mipmap_by_their_constants() {
        let s = Settings::read(&Consts::default(), false);
        assert_eq!(
            (s.shadowtex_mipmap, s.shadowcolor_mipmap),
            ([false; 2], [false; 8])
        );
        let mut consts = Consts::default();
        consts.scan(
            "const bool generateShadowColorMipmap = true;\nconst bool shadowColor2Mipmap = false;\nconst bool shadowtexMipmap = true;\n",
        );
        let s = Settings::read(&consts, false);
        assert_eq!(s.shadowtex_mipmap, [true, false]);
        let mipped: Vec<usize> = (0..8).filter(|&i| s.shadowcolor_mipmap[i]).collect();
        assert_eq!(mipped, [0, 1, 3, 4, 5, 6, 7]);
    }

    #[test]
    fn gdepth_is_wide_when_sampled_and_unset() {
        assert_eq!(
            Settings::read(&Consts::default(), true).colortex[1].format,
            "RGBA32F"
        );
        assert_eq!(
            Settings::read(&Consts::default(), false).colortex[1].format,
            "RGBA8"
        );
    }

    #[test]
    fn mipmaps_by_buffer() {
        assert_eq!(
            mipmapped(
                "const bool colortex3MipmapEnabled = true;\nconst bool gaux1MipmapEnabled = true;\nconst bool colortex5MipmapEnabled = false;"
            ),
            [3, 4]
        );
    }
}
