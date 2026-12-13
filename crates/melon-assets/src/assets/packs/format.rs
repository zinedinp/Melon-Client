//! `PackFormat`: the format fields of `pack.mcmeta`, read and checked as vanilla does.

use super::meta::Format;
use serde_json::{Map, Value};

/// `PackFormat.lastPreMinorVersion(CLIENT_RESOURCES)`: the last resource format without minors.
pub(crate) const LAST_PRE_MINOR: i64 = 64;

/// A broken format declaration, worded like vanilla's `DataResult` errors.
pub(crate) type Parsed<T> = Result<T, String>;

/// `PackFormat.IntermediaryFormat`: the format fields as the pack wrote them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Declared {
    min: Option<Format>,
    max: Option<Format>,
    format: Option<i32>,
    supported: Option<(i32, i32)>,
}

impl Declared {
    /// `IntermediaryFormat.PACK_CODEC`: `min_format`, `max_format`, `pack_format`,
    /// `supported_formats`.
    pub(crate) fn pack(map: &Map<String, Value>) -> Parsed<Self> {
        Ok(Self {
            min: field(map, "min_format", |v| format(v, 0))?,
            max: field(map, "max_format", |v| format(v, u32::MAX))?,
            format: field(map, "pack_format", int)?,
            supported: field(map, "supported_formats", int_range)?,
        })
    }

    /// `IntermediaryFormat.OVERLAY_CODEC`: `min_format`, `max_format`, `formats`; the main
    /// format is `min_format`'s major.
    pub(crate) fn overlay(map: &Map<String, Value>) -> Parsed<Self> {
        let min = field(map, "min_format", |v| format(v, 0))?;
        Ok(Self {
            min,
            max: field(map, "max_format", |v| format(v, u32::MAX))?,
            format: min.and_then(|(major, _)| i32::try_from(major).ok()),
            supported: field(map, "formats", int_range)?,
        })
    }

    /// Whether nothing at all was declared.
    pub(crate) fn is_empty(&self) -> bool {
        self.min.is_none() && self.max.is_none() && self.supported.is_none()
    }

    /// `IntermediaryFormat.effectiveMinMajorVersion`.
    pub(crate) fn effective_min_major(&self) -> i64 {
        let min = self.min.map(|(major, _)| i64::from(major));
        let supported = self.supported.map(|(low, _)| i64::from(low));
        match (min, supported) {
            (Some(min), Some(supported)) => min.min(supported),
            (Some(only), None) | (None, Some(only)) => only,
            (None, None) => i64::from(i32::MAX),
        }
    }

    /// `IntermediaryFormat.validate`: the range the pack supports, or why its declaration
    /// is broken.
    pub(crate) fn validate(
        &self,
        has_pack_format_field: bool,
        require_old_field: bool,
        context: &str,
        old_field: &str,
    ) -> Parsed<(Format, Format)> {
        if self.min.is_some() != self.max.is_some() {
            return Err(format!(
                "{context} missing field, must declare both min_format and max_format"
            ));
        }
        if require_old_field && self.supported.is_none() {
            return Err(format!(
                "{context} missing required field {old_field}, must be present in all overlays \
                 for any overlays to work across game versions"
            ));
        }
        if let (Some(min), Some(max)) = (self.min, self.max) {
            return self.validate_new(
                min,
                max,
                has_pack_format_field,
                require_old_field,
                context,
                old_field,
            );
        }
        if let Some(supported) = self.supported {
            return self.validate_old(supported, has_pack_format_field, context);
        }
        match self.format {
            Some(main) if has_pack_format_field => {
                if i64::from(main) > LAST_PRE_MINOR {
                    Err(format!(
                        "{context} declares support for version newer than {LAST_PRE_MINOR}, but \
                         is missing mandatory fields min_format and max_format"
                    ))
                } else {
                    Ok((of(main), of(main)))
                }
            }
            _ => Err(format!(
                "{context} could not be parsed, missing format version information"
            )),
        }
    }

    /// `IntermediaryFormat.validateNewFormat`.
    fn validate_new(
        &self,
        min: Format,
        max: Format,
        has_pack_format_field: bool,
        require_old_field: bool,
        context: &str,
        old_field: &str,
    ) -> Parsed<(Format, Format)> {
        let (major_min, major_max) = (i64::from(min.0), i64::from(max.0));
        if min > max {
            return Err(format!(
                "{context} min_format ({}) is greater than max_format ({})",
                show(min),
                show(max)
            ));
        }
        if major_min > LAST_PRE_MINOR && !require_old_field {
            if self.supported.is_some() {
                return Err(format!(
                    "{context} key {old_field} is deprecated starting from pack format {}. \
                     Remove {old_field} from your pack.mcmeta.",
                    LAST_PRE_MINOR + 1
                ));
            }
            if has_pack_format_field {
                self.check_main_format(major_min, major_max)?;
            }
        } else {
            let Some((old_min, old_max)) = self.supported else {
                return Err(format!(
                    "{context} declares support for format {major_min}, but game versions \
                     supporting formats 15 to {LAST_PRE_MINOR} require a {old_field} field. Add \
                     \"{old_field}\": [{major_min}, {LAST_PRE_MINOR}] or require a version \
                     greater or equal to {}.0.",
                    LAST_PRE_MINOR + 1
                ));
            };
            if i64::from(old_min) != major_min {
                return Err(format!(
                    "{context} version declaration mismatch between {old_field} (from {old_min}) \
                     and min_format ({})",
                    show(min)
                ));
            }
            let old_max = i64::from(old_max);
            if old_max != major_max && old_max != LAST_PRE_MINOR {
                return Err(format!(
                    "{context} version declaration mismatch between {old_field} (up to \
                     {old_max}) and max_format ({})",
                    show(max)
                ));
            }
            if has_pack_format_field {
                self.require_main_format(major_min, context)?;
                self.check_main_format(major_min, major_max)?;
            }
        }
        Ok((min, max))
    }

    /// `IntermediaryFormat.validateOldFormat`.
    fn validate_old(
        &self,
        (min, max): (i32, i32),
        has_pack_format_field: bool,
        context: &str,
    ) -> Parsed<(Format, Format)> {
        if i64::from(max) > LAST_PRE_MINOR {
            return Err(format!(
                "{context} declares support for version newer than {LAST_PRE_MINOR}, but is \
                 missing mandatory fields min_format and max_format"
            ));
        }
        if has_pack_format_field {
            self.require_main_format(i64::from(min), context)?;
            self.check_main_format(i64::from(min), i64::from(max))?;
        }
        Ok((of(min), of(max)))
    }

    /// The `pack_format` field that game versions up to [`LAST_PRE_MINOR`] read.
    fn require_main_format(&self, min: i64, context: &str) -> Parsed<()> {
        if self.format.is_some() {
            return Ok(());
        }
        Err(format!(
            "{context} declares support for formats up to {LAST_PRE_MINOR}, but game versions \
             supporting formats 15 to {LAST_PRE_MINOR} require a pack_format field. Add \
             \"pack_format\": {min} or require a version greater or equal to {}.0.",
            LAST_PRE_MINOR + 1
        ))
    }

    /// `IntermediaryFormat.validatePackFormatForRange`.
    fn check_main_format(&self, min: i64, max: i64) -> Parsed<()> {
        let Some(declared) = self.format.map(i64::from) else {
            return Ok(());
        };
        if declared < min || declared > max {
            Err(format!(
                "Pack declared support for versions {min} to {max} but declared main format is \
                 {declared}"
            ))
        } else if declared < 15 {
            Err(
                "Multi-version packs cannot support minimum version of less than 15, since this \
                 will leave versions in range unable to load pack."
                    .to_owned(),
            )
        } else {
            Ok(())
        }
    }
}

/// `PackFormat.of(major)`; a negative major (only old-style ranges allow one) as 0.
fn of(major: i32) -> Format {
    (u32::try_from(major).unwrap_or(0), 0)
}

/// `PackFormat.toString`: `major.minor`, or `major.*` for every minor.
fn show((major, minor): Format) -> String {
    if minor == u32::MAX {
        format!("{major}.*")
    } else {
        format!("{major}.{minor}")
    }
}

/// An optional field; JSON `null` counts as absent, as in `JsonOps`.
fn field<T>(
    map: &Map<String, Value>,
    key: &str,
    parse: impl Fn(&Value) -> Parsed<T>,
) -> Parsed<Option<T>> {
    match map.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => parse(value).map(Some),
    }
}

/// `Codec.INT`.
pub(crate) fn int(value: &Value) -> Parsed<i32> {
    value
        .as_i64()
        .and_then(|n| i32::try_from(n).ok())
        .ok_or_else(|| format!("Not a number: {value}"))
}

/// `ExtraCodecs.NON_NEGATIVE_INT`.
fn non_negative(value: &Value) -> Parsed<u32> {
    let n = int(value)?;
    u32::try_from(n).map_err(|_| format!("Value must be non-negative: {n}"))
}

/// `PackFormat.fullCodec`: `n`, `[major]` (minor `default_minor`) or `[major, minor, ..]`.
fn format(value: &Value, default_minor: u32) -> Parsed<Format> {
    match value {
        Value::Array(parts) => {
            if parts.is_empty() || parts.len() > 256 {
                return Err(format!("List must have 1 to 256 elements: {value}"));
            }
            let parts = parts
                .iter()
                .map(non_negative)
                .collect::<Parsed<Vec<u32>>>()?;
            Ok((parts[0], parts.get(1).copied().unwrap_or(default_minor)))
        }
        _ => Ok((non_negative(value)?, default_minor)),
    }
}

/// `InclusiveRange.codec(Codec.INT)`: `n`, `[min, max]` or `{min_inclusive, max_inclusive}`.
fn int_range(value: &Value) -> Parsed<(i32, i32)> {
    let bound = |map: &Map<String, Value>, key: &str| {
        map.get(key)
            .ok_or_else(|| format!("No key {key} in {value}"))
            .and_then(int)
    };
    let (min, max) = match value {
        Value::Array(parts) => match parts.as_slice() {
            [min, max] => (int(min)?, int(max)?),
            _ => return Err(format!("Input is not a list of 2 elements: {value}")),
        },
        Value::Object(map) => (bound(map, "min_inclusive")?, bound(map, "max_inclusive")?),
        _ => {
            let n = int(value)?;
            (n, n)
        }
    };
    if min > max {
        return Err("min_inclusive must be less than or equal to max_inclusive".to_owned());
    }
    Ok((min, max))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pack(json: &str) -> Parsed<(Format, Format)> {
        let value: Value = serde_json::from_str(json).unwrap();
        Declared::pack(value.as_object().unwrap())?.validate(
            true,
            false,
            "Pack",
            "supported_formats",
        )
    }

    #[test]
    fn accepts_what_vanilla_accepts() {
        assert_eq!(pack(r#"{"pack_format":34}"#), Ok(((34, 0), (34, 0))));
        assert_eq!(
            pack(r#"{"min_format":[104,0],"max_format":105}"#),
            Ok(((104, 0), (105, u32::MAX)))
        );
        assert_eq!(
            pack(
                r#"{"pack_format":15,"supported_formats":[15,64],"min_format":15,"max_format":200}"#
            ),
            Ok(((15, 0), (200, u32::MAX)))
        );
        assert_eq!(
            pack(
                r#"{"pack_format":18,"supported_formats":{"min_inclusive":15,"max_inclusive":34}}"#
            ),
            Ok(((15, 0), (34, 0)))
        );
    }

    #[test]
    fn refuses_what_vanilla_refuses() {
        let broken = [
            r#"{"pack_format":104}"#,
            r#"{"min_format":104}"#,
            r#"{"min_format":105,"max_format":104}"#,
            r#"{"min_format":104,"max_format":105,"supported_formats":[104,105]}"#,
            r#"{"pack_format":15,"supported_formats":[15,200]}"#,
            r#"{"pack_format":34,"min_format":34,"max_format":104}"#,
            r#"{"pack_format":15,"supported_formats":[16,64],"min_format":15,"max_format":104}"#,
            r#"{"pack_format":40,"supported_formats":[15,34]}"#,
            r#"{"pack_format":10,"supported_formats":[5,34]}"#,
            r#"{"supported_formats":[34,15]}"#,
            r#"{"min_format":-1,"max_format":104}"#,
            r#"{"pack_format":"34"}"#,
            "{}",
        ];
        for json in broken {
            assert!(pack(json).is_err(), "{json} should be refused");
        }
    }
}
