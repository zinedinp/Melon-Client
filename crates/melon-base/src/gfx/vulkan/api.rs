//! Which Vulkan version Melon asks for, decided once at instance creation.
//!
//! Vulkan 1.0 is the floor: every path has a 1.0 way, and a newer version or
//! an extension only adds a faster one beside it (see [`super::features`]
//! for the choice, `renderer/record/scene/terrain.rs` for an example ladder). The
//! instance asks for the newest version the loader and numerobis's tables
//! both know (numerobis caps it by the loader); each device then works at the
//! lower of that and its own.
//!
//! The Vulkan version switch (`--vulkan-version`, `MELON_VULKAN`: `1.0` ...
//! `1.4`) caps it, so a new GPU runs the paths of an older one, as
//! `MELON_SIMD` does for the CPU's vector unit.

use numerobis::vulkan::ApiVersion;

/// The newest version to ask the instance for.
#[must_use]
pub fn ceiling() -> ApiVersion {
    cap().map_or(ApiVersion::NEWEST, |cap| cap.min(ApiVersion::NEWEST))
}

/// The version the switch names, if it names one.
fn cap() -> Option<ApiVersion> {
    let text = crate::gfx::switches::get().vulkan?;
    let cap = parse(&text);
    if cap.is_none() {
        crate::warn!("vulkan: version {text} is no version like 1.0, ignored");
    }
    cap
}

/// Whether `text` names a version like `1.0`.
#[must_use]
pub fn is_version(text: &str) -> bool {
    parse(text).is_some()
}

/// `"1.2"` as a version.
fn parse(text: &str) -> Option<ApiVersion> {
    let (major, minor) = text.trim().split_once('.')?;
    Some(ApiVersion::new(major.parse().ok()?, minor.parse().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_parse_as_major_dot_minor() {
        assert_eq!(parse("1.0"), Some(ApiVersion::V1_0));
        assert_eq!(parse(" 1.3 "), Some(ApiVersion::V1_3));
        assert_eq!(parse("1"), None);
        assert_eq!(parse("one.two"), None);
    }
}
