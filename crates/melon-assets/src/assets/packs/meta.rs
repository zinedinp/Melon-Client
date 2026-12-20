//! `pack.mcmeta`.

use super::format::{Declared, LAST_PRE_MINOR};
use regex::Regex;
use serde_json::Value;

/// A pack format: major and minor version (`PackFormat`).
pub type Format = (u32, u32);

/// `OverlayMetadataSection.OverlayEntry`: a folder and the formats it applies to.
pub type Overlay = (String, (Format, Format));

/// The resource pack format of the version Melon plays (26.4.1: `resource_major` 104).
pub(crate) const GAME_FORMAT: Format = (104, 0);

/// `PackCompatibility`: how a pack's formats compare to `GAME_FORMAT`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Compatibility {
    TooOld,
    TooNew,
    Unknown,
    Compatible,
}

impl Compatibility {
    /// `PackCompatibility.forVersion`.
    pub(crate) fn for_range(range: Option<(Format, Format)>) -> Self {
        match range {
            None => Self::Unknown,
            Some((_, max)) if max < GAME_FORMAT => Self::TooOld,
            Some((min, _)) if GAME_FORMAT < min => Self::TooNew,
            Some(_) => Self::Compatible,
        }
    }

    /// `pack.incompatible.<key>`.
    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Self::TooOld => "old",
            Self::TooNew => "new",
            Self::Unknown => "unknown",
            Self::Compatible => "compatible",
        }
    }

    /// `PackCompatibility.getConfirmation`: `pack.incompatible.confirm.<key>`.
    #[must_use]
    pub fn confirmation(self) -> &'static str {
        match self {
            Self::TooOld => "pack.incompatible.confirm.old",
            Self::TooNew => "pack.incompatible.confirm.new",
            Self::Unknown => "pack.incompatible.confirm.unknown",
            Self::Compatible => "pack.incompatible.confirm.compatible",
        }
    }
}

/// One `filter.block` entry (`IdentifierPattern`); a missing pattern matches everything.
pub struct FilterRule {
    namespace: Option<Regex>,
    path: Option<Regex>,
}

pub struct PackMeta {
    /// A text component.
    pub description: Value,
    /// The formats the pack supports, if it says.
    pub formats: Option<(Format, Format)>,
    /// `overlays.entries`: a folder and the formats it applies to.
    pub overlays: Vec<Overlay>,
    pub filter: Vec<FilterRule>,
}

impl PackMeta {
    /// Compatible meta for an extracted zip-mod (`assets/` at its root).
    #[must_use]
    pub(crate) fn for_mod() -> Self {
        Self {
            description: Value::String(String::new()),
            formats: Some((GAME_FORMAT, GAME_FORMAT)),
            overlays: Vec::new(),
            filter: Vec::new(),
        }
    }

    /// `Pack.readPackMetadata`. A broken format declaration only makes the pack's formats
    /// unknown (`PackMetadataSection.FALLBACK_TYPE`); without a `pack` section or its
    /// `description`, or with broken overlays, the pack is skipped.
    ///
    /// # Errors
    ///
    /// Why vanilla would skip the pack.
    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        let json: Value =
            serde_json::from_slice(strip_bom(bytes)).map_err(|e| format!("pack.mcmeta: {e}"))?;
        let pack = match json.get("pack") {
            None | Some(Value::Null) => return Err("Missing metadata".to_owned()),
            Some(Value::Object(pack)) => pack,
            Some(_) => return Err("pack is not an object".to_owned()),
        };
        let description = match pack.get("description") {
            None | Some(Value::Null) => return Err("No key description".to_owned()),
            Some(description) => description.clone(),
        };
        let formats = match Declared::pack(pack)
            .and_then(|declared| declared.validate(true, false, "Pack", "supported_formats"))
        {
            Ok(range) => Some(range),
            Err(e) => {
                melon_base::warn!("Error reading pack metadata, attempting fallback type: {e}");
                None
            }
        };
        let overlays = match json.get("overlays") {
            None | Some(Value::Null) => Vec::new(),
            Some(section) => overlays(section)?,
        };
        let filter = json["filter"]["block"].as_array().map_or_default(|rules| {
            rules
                .iter()
                .map(|rule| FilterRule {
                    namespace: rule["namespace"].as_str().and_then(|p| Regex::new(p).ok()),
                    path: rule["path"].as_str().and_then(|p| Regex::new(p).ok()),
                })
                .collect()
        });
        Ok(Self {
            description,
            formats,
            overlays,
            filter,
        })
    }

    #[must_use]
    pub fn compatibility(&self) -> Compatibility {
        Compatibility::for_range(self.formats)
    }

    /// The overlay folders for [`GAME_FORMAT`], in the order listed (later ones win).
    pub(crate) fn active_overlays(&self) -> Vec<String> {
        self.overlays
            .iter()
            .filter(|(_, (min, max))| (*min..=*max).contains(&GAME_FORMAT))
            .map(|(dir, _)| dir.clone())
            .collect()
    }

    /// Whether this pack hides `namespace:path` of the packs below it.
    #[must_use]
    pub fn filters(&self, namespace: &str, path: &str) -> bool {
        self.filters_namespace(namespace)
            && self
                .filter
                .iter()
                .any(|rule| rule.path.as_ref().is_none_or(|p| p.is_match(path)))
    }

    pub(crate) fn filters_namespace(&self, namespace: &str) -> bool {
        self.filter.iter().any(|rule| {
            rule.namespace
                .as_ref()
                .is_none_or(|p| p.is_match(namespace))
        })
    }
}

/// UTF-8 files saved by some editors start with a byte order mark.
#[must_use]
pub fn strip_bom(bytes: &[u8]) -> &[u8] {
    bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes)
}

/// `OverlayMetadataSection` with `PackFormat.validateHolderList`: every entry's folder and
/// formats. One broken entry breaks the whole section; one declaring nothing is skipped.
fn overlays(section: &Value) -> Result<Vec<Overlay>, String> {
    let entries = section
        .get("entries")
        .and_then(Value::as_array)
        .ok_or("overlays: No key entries")?;
    let mut declared = Vec::with_capacity(entries.len());
    for entry in entries {
        let entry = entry
            .as_object()
            .ok_or("overlays: entry is not an object")?;
        let directory = entry
            .get("directory")
            .and_then(Value::as_str)
            .ok_or("overlays: No key directory")?;
        let valid = !directory.is_empty()
            && directory
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b));
        if !valid {
            return Err(format!("{directory} is not accepted directory name"));
        }
        declared.push((directory, Declared::overlay(entry)?));
    }
    let min_version = declared
        .iter()
        .map(|(_, format)| format.effective_min_major())
        .min()
        .unwrap_or(i64::from(i32::MAX));
    let mut out = Vec::with_capacity(declared.len());
    for (directory, format) in declared {
        if format.is_empty() {
            melon_base::warn!("Unknown or broken overlay entry {directory}");
            continue;
        }
        let range = format.validate(
            false,
            min_version <= LAST_PRE_MINOR,
            &format!("Overlay \"{directory}\""),
            "formats",
        )?;
        out.push((directory.to_owned(), range));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_every_format_style() {
        let parse = |s: &str| PackMeta::parse(s.as_bytes()).unwrap();
        let new = parse(r#"{"pack":{"description":"x","min_format":[104,0],"max_format":105}}"#);
        assert_eq!(new.formats, Some(((104, 0), (105, u32::MAX))));
        assert_eq!(new.compatibility(), Compatibility::Compatible);
        let old = parse(r#"{"pack":{"description":"x","pack_format":34}}"#);
        assert_eq!(old.compatibility(), Compatibility::TooOld);
        let range = parse(
            r#"{"pack":{"description":"x","pack_format":15,"supported_formats":[15,64],"min_format":15,"max_format":200}}"#,
        );
        assert_eq!(range.compatibility(), Compatibility::Compatible);
        let future = parse(r#"{"pack":{"description":"x","min_format":120,"max_format":130}}"#);
        assert_eq!(future.compatibility(), Compatibility::TooNew);
        let unknown = parse(r#"{"pack":{"description":"x"}}"#);
        assert_eq!(unknown.compatibility(), Compatibility::Unknown);
    }

    #[test]
    fn a_broken_format_falls_back_to_unknown() {
        for pack in [
            r#"{"pack":{"description":"x","pack_format":104}}"#,
            r#"{"pack":{"description":"x","min_format":104}}"#,
            r#"{"pack":{"description":"x","pack_format":15,"supported_formats":[15,200]}}"#,
        ] {
            let meta = PackMeta::parse(pack.as_bytes()).unwrap();
            assert_eq!(meta.compatibility(), Compatibility::Unknown, "{pack}");
        }
    }

    #[test]
    fn skips_packs_vanilla_cannot_read() {
        for pack in [
            "{}",
            "not json",
            r#"{"pack":3}"#,
            r#"{"pack":{"pack_format":34}}"#,
            r#"{"pack":{"description":"x","min_format":104,"max_format":104},
                "overlays":{"entries":[{"directory":"../bad","min_format":104,"max_format":104}]}}"#,
            r#"{"pack":{"description":"x","min_format":104,"max_format":104},
                "overlays":{"entries":[
                    {"directory":"old","formats":[18,34]},
                    {"directory":"new","min_format":104,"max_format":104}]}}"#,
            r#"{"pack":{"description":"x","min_format":104,"max_format":104},"overlays":{}}"#,
        ] {
            assert!(PackMeta::parse(pack.as_bytes()).is_err(), "{pack}");
        }
    }

    #[test]
    fn picks_overlays_and_filters() {
        let meta = PackMeta::parse(
            br#"{"pack":{"description":"x","pack_format":34},
                "overlays":{"entries":[
                    {"directory":"old","formats":[18,34]},
                    {"directory":"new","formats":[18,64],"min_format":[18,0],"max_format":[104,9]},
                    {"directory":"empty"}]},
                "filter":{"block":[{"namespace":"minecraft","path":"^textures/block/"}]}}"#,
        )
        .unwrap();
        assert_eq!(meta.active_overlays(), ["new"]);
        assert!(meta.filters("minecraft", "textures/block/stone.png"));
        assert!(!meta.filters("minecraft", "textures/item/stick.png"));
        assert!(!meta.filters("other", "textures/block/stone.png"));
    }
}
