//! What a pack's sampler names read, by the format's documented names:
//! the colour buffers (`colortex0`..`15`, `gcolor`..`gaux4`), the depth
//! copies (`depthtex0`..`2`, `gdepthtex`), the shadow maps and the noise
//! texture; in gbuffers programs also the draw's own textures.

use serde::{Deserialize, Serialize};

use super::directives::ALIASES;
use miraculix::cast::Cast;

/// A sampler's resource.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Source {
    ColorTex(u32),
    ShadowColor(u32),
    DepthTex(u32),
    ShadowTex(u32),
    /// `noisetex`: random colours, `noiseTextureResolution` square.
    Noise,
    /// The draw's texture (`texture`, `gtexture`, `tex`).
    Atlas,
    /// The draw texture's normal and specular maps.
    Normals,
    Specular,
    Lightmap,
    /// A name the format doesn't give.
    Unknown,
}

/// The number after `prefix` in `name`, below `count`.
fn numbered(name: &str, prefix: &str, count: u32) -> Option<u32> {
    let n: u32 = name.strip_prefix(prefix)?.parse().ok()?;
    (n < count).then_some(n)
}

/// The resource the sampler `name` reads (as the translator names it:
/// `texture` is `_m_u_texture`). `watershadow` is whether the pack
/// samples `watershadow`, which makes `shadow` the map without water.
#[must_use]
pub fn source(name: &str, watershadow: bool) -> Source {
    if let Some(n) = numbered(name, "colortex", 16) {
        return Source::ColorTex(n);
    }
    if let Some(at) = ALIASES.iter().position(|a| *a == name) {
        return Source::ColorTex(at.wrapping_as::<u32>());
    }
    if let Some(n) = numbered(name, "depthtex", 3) {
        return Source::DepthTex(n);
    }
    if let Some(n) = numbered(name, "shadowtex", 2) {
        return Source::ShadowTex(n);
    }
    if let Some(n) = numbered(name, "shadowcolor", 8) {
        return Source::ShadowColor(n);
    }
    match name {
        "gdepthtex" => Source::DepthTex(0),
        "shadow" => Source::ShadowTex(u32::from(watershadow)),
        "watershadow" => Source::ShadowTex(0),
        "shadowcolor" => Source::ShadowColor(0),
        "noisetex" => Source::Noise,
        "_m_u_texture" | "gtexture" | "tex" => Source::Atlas,
        "normals" => Source::Normals,
        "specular" => Source::Specular,
        "lightmap" => Source::Lightmap,
        _ => Source::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_aliases() {
        assert_eq!(source("colortex12", false), Source::ColorTex(12));
        assert_eq!(source("colortex16", false), Source::Unknown);
        assert_eq!(source("gaux2", false), Source::ColorTex(5));
        assert_eq!(source("gdepth", false), Source::ColorTex(1));
        assert_eq!(source("gdepthtex", false), Source::DepthTex(0));
        assert_eq!(source("depthtex2", false), Source::DepthTex(2));
        assert_eq!(source("shadowcolor", false), Source::ShadowColor(0));
        assert_eq!(source("shadowcolor1", false), Source::ShadowColor(1));
        assert_eq!(source("_m_u_texture", false), Source::Atlas);
        assert_eq!(source("noisetex", false), Source::Noise);
        assert_eq!(source("myTexture", false), Source::Unknown);
    }

    #[test]
    fn shadow_is_the_map_without_water_once_watershadow_is_used() {
        assert_eq!(source("shadow", false), Source::ShadowTex(0));
        assert_eq!(source("shadow", true), Source::ShadowTex(1));
        assert_eq!(source("watershadow", true), Source::ShadowTex(0));
    }
}
