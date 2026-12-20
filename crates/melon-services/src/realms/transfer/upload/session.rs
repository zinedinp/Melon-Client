//! `UploadSession` and `UploadPlan`: a `ContentV2` upload's session and how the archive is sent.

use super::error::{ContentV2Error, RealmsUploadError};
use crate::realms::dto::{UploadSessionResponseDto, UploadSessionResult};
use crate::realms::url::ParsedUrl;
use miraculix::cast::Cast;
use std::collections::BTreeSet;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// `UploadSession`: where and how to upload, from `createContentV2UploadSession`.
#[derive(Clone, PartialEq, Eq)]
pub struct UploadSession {
    /// `token`: the bearer token of the session's own calls.
    pub token: String,
    /// `uploadUrl`: the blob's SAS URL (replaced on renewal).
    pub upload_url: String,
    /// `statusUrl`.
    pub status_url: String,
    /// `completeUrl` (`<statusUrl>/complete` when not given).
    pub complete_url: String,
    /// `cancelUrl` (`<statusUrl>/cancel` when not given).
    pub cancel_url: String,
    /// `renewUrl` (`<statusUrl>/renew` when not given).
    pub renew_url: String,
    /// `expiresAt`.
    pub expires_at: SystemTime,
    /// `supportsBlockUpload`.
    pub supports_block_upload: bool,
    /// `maxSinglePutSizeBytes`.
    pub max_single_put_size_bytes: i64,
    /// `recommendedBlockSizeBytes` (0 without block upload).
    pub recommended_block_size_bytes: i64,
    /// `maxBlockCount` (0 without block upload).
    pub max_block_count: i64,
    /// `maxUploadSizeBytes`.
    pub max_upload_size_bytes: i64,
    /// `maxParallelPuts` (1 when not given).
    pub max_parallel_puts: i64,
    /// `acceptedArchiveFormats`, such as `.tar.gz`.
    pub accepted_archive_formats: BTreeSet<String>,
}

impl fmt::Debug for UploadSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UploadSession")
            .field("status_url", &self.status_url)
            .field("expires_at", &self.expires_at)
            .field("supports_block_upload", &self.supports_block_upload)
            .field("max_single_put_size_bytes", &self.max_single_put_size_bytes)
            .field(
                "recommended_block_size_bytes",
                &self.recommended_block_size_bytes,
            )
            .field("max_block_count", &self.max_block_count)
            .field("max_upload_size_bytes", &self.max_upload_size_bytes)
            .field("max_parallel_puts", &self.max_parallel_puts)
            .field("accepted_archive_formats", &self.accepted_archive_formats)
            .finish_non_exhaustive()
    }
}

/// Vanilla's `IllegalArgumentException` messages.
type Invalid = String;

impl UploadSession {
    /// `parseCreateResponse`.
    ///
    /// # Errors
    /// A missing or malformed field, named in the message.
    pub fn parse_create_response(
        response: &str,
        allow_insecure_urls: bool,
    ) -> Result<Self, Invalid> {
        let result = parse_response(response)?;
        let token = required_string(result.token.as_deref(), "token")?.to_owned();
        let upload_url = required_uri(
            result.upload_url.as_deref(),
            "uploadUrl",
            allow_insecure_urls,
        )?;
        let status_url = required_uri(
            result.status_url.as_deref(),
            "statusUrl",
            allow_insecure_urls,
        )?;
        let action = |value: Option<&str>, name: &str, action: &str| match value {
            None => append_path(&status_url, action),
            Some(value) => required_uri(Some(value), name, allow_insecure_urls),
        };
        let complete_url = action(result.complete_url.as_deref(), "completeUrl", "complete")?;
        let cancel_url = action(result.cancel_url.as_deref(), "cancelUrl", "cancel")?;
        let renew_url = action(result.renew_url.as_deref(), "renewUrl", "renew")?;
        let expires_at = required_instant(result.expires_at_utc.as_deref(), "expiresAtUtc")?;
        let supports_block_upload = result
            .supports_block_upload
            .ok_or("Missing boolean field: supportsBlockUpload")?;
        let max_single_put_size_bytes = required_long(
            result.max_single_put_size_bytes.as_ref(),
            "maxSinglePutSizeBytes",
        )?;
        let (recommended_block_size_bytes, max_block_count) = if supports_block_upload {
            (
                required_positive_long(
                    result.recommended_block_size_bytes.as_ref(),
                    "recommendedBlockSizeBytes",
                )?,
                required_positive_long(result.max_block_count.as_ref(), "maxBlockCount")?,
            )
        } else {
            (0, 0)
        };
        let max_upload_size_bytes =
            required_long(result.max_upload_size_bytes.as_ref(), "maxUploadSizeBytes")?;
        let max_parallel_puts = match &result.max_parallel_puts {
            None => 1,
            Some(value) => required_positive_long(Some(value), "maxParallelPuts")?,
        };
        let accepted_archive_formats = match &result.accepted_archive_formats {
            Some(formats) if formats.iter().all(Option::is_some) => {
                formats.iter().flatten().cloned().collect()
            }
            _ => return Err("Missing archive formats".to_owned()),
        };
        Ok(Self {
            token,
            upload_url,
            status_url,
            complete_url,
            cancel_url,
            renew_url,
            expires_at,
            supports_block_upload,
            max_single_put_size_bytes,
            recommended_block_size_bytes,
            max_block_count,
            max_upload_size_bytes,
            max_parallel_puts,
            accepted_archive_formats,
        })
    }

    /// `applyRenewalResponse`: a new upload URL and expiry, the rest kept.
    ///
    /// # Errors
    /// A missing or malformed field.
    pub fn apply_renewal_response(
        &self,
        response: &str,
        allow_insecure_urls: bool,
    ) -> Result<Self, Invalid> {
        let result = parse_response(response)?;
        let upload_url = required_uri(
            result.upload_url.as_deref(),
            "uploadUrl",
            allow_insecure_urls,
        )?;
        let expires_at = required_instant(result.expires_at_utc.as_deref(), "expiresAtUtc")?;
        Ok(Self {
            upload_url,
            expires_at,
            ..self.clone()
        })
    }
}

fn parse_response(response: &str) -> Result<UploadSessionResult, Invalid> {
    match crate::realms::json::gson_from_str::<UploadSessionResponseDto>(response) {
        Ok(Some(UploadSessionResponseDto {
            result: Some(result),
        })) => Ok(result),
        _ => Err("Malformed upload response".to_owned()),
    }
}

fn required_string<'a>(value: Option<&'a str>, name: &str) -> Result<&'a str, Invalid> {
    match value {
        Some(value) if !value.trim().is_empty() => Ok(value),
        _ => Err(format!("Missing or empty string field: {name}")),
    }
}

/// `requiredUri`: https (or http when allowed), a host, no user info or fragment.
fn required_uri(
    value: Option<&str>,
    name: &str,
    allow_insecure_urls: bool,
) -> Result<String, Invalid> {
    let text = required_string(value, name)?;
    let invalid = || format!("Invalid URL field: {name}");
    let url = ParsedUrl::parse(text).ok_or_else(invalid)?;
    let allowed_scheme = url.scheme.eq_ignore_ascii_case("https")
        || (allow_insecure_urls && url.scheme.eq_ignore_ascii_case("http"));
    if url.host.is_empty() || url.user_info.is_some() || url.fragment.is_some() || !allowed_scheme {
        return Err(invalid());
    }
    Ok(text.to_owned())
}

/// `appendPath`: `<statusUrl path>/<action>`, the query kept.
fn append_path(status_url: &str, action: &str) -> Result<String, Invalid> {
    let url = ParsedUrl::parse(status_url).ok_or("Invalid URL field: statusUrl")?;
    let separator = if url.path.ends_with('/') { "" } else { "/" };
    let query = url
        .query
        .as_ref()
        .map_or_default(|query| format!("?{query}"));
    Ok(format!(
        "{}://{}{}{separator}{action}{query}",
        url.scheme,
        url.authority(),
        url.path
    ))
}

fn required_instant(value: Option<&str>, name: &str) -> Result<SystemTime, Invalid> {
    crate::time::parse_instant(required_string(value, name)?)
        .ok_or_else(|| format!("Malformed timestamp field: {name}"))
}

/// `requiredLong`: `BigDecimal.longValueExact`, so `5.0` is 5 but `5.5` is malformed.
fn required_long(value: Option<&serde_json::Number>, name: &str) -> Result<i64, Invalid> {
    let value = value.ok_or_else(|| format!("Missing integer field: {name}"))?;
    if let Some(value) = value.as_i64() {
        return Ok(value);
    }
    value
        .as_f64()
        .filter(|value| value.fract() == 0.0)
        .and_then(miraculix::cast::Cast::checked_as::<i64>)
        .ok_or_else(|| format!("Malformed integer field: {name}"))
}

fn required_positive_long(value: Option<&serde_json::Number>, name: &str) -> Result<i64, Invalid> {
    let value = required_long(value, name)?;
    if value <= 0 {
        return Err(format!("Field must be positive: {name}"));
    }
    Ok(value)
}

/// `UploadPlan`: one `PUT` or blocks of `block_size`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UploadPlan {
    /// `archive`.
    pub archive: PathBuf,
    /// `fileSize`.
    pub file_size: u64,
    /// `blockSize`; 0 for a single `PUT`.
    pub block_size: u64,
    /// `maxParallelPuts`.
    pub max_parallel_puts: u64,
}

impl UploadPlan {
    /// `UploadPlan.create`.
    ///
    /// # Errors
    /// The archive isn't a non-empty regular file, its format isn't accepted, it's too large
    /// for the session, or the session can't take it in blocks.
    pub fn create(
        archive: &Path,
        archive_format: &str,
        session: &UploadSession,
    ) -> Result<Self, RealmsUploadError> {
        let metadata = fs::symlink_metadata(archive).map_err(|_| ContentV2Error::InvalidArchive)?;
        let file_size = metadata.len();
        if !metadata.is_file() || file_size == 0 {
            return Err(ContentV2Error::InvalidArchive.into());
        }
        if !session
            .accepted_archive_formats
            .contains(&format!(".{archive_format}"))
        {
            return Err(ContentV2Error::UnsupportedArchiveFormat.into());
        }
        let size = file_size.saturating_as::<i64>();
        if size > session.max_upload_size_bytes {
            return Err(RealmsUploadError::TooLarge {
                size_limit: session.max_upload_size_bytes.saturating_as::<u64>(),
            });
        }
        let max_parallel_puts = session.max_parallel_puts.saturating_as::<u64>();
        if size <= session.max_single_put_size_bytes {
            return Ok(Self {
                archive: archive.to_owned(),
                file_size,
                block_size: 0,
                max_parallel_puts,
            });
        }
        if !session.supports_block_upload {
            return Err(ContentV2Error::BlockUploadUnsupported.into());
        }
        let block_size = session.recommended_block_size_bytes;
        let max_block_count = session.max_block_count;
        if block_size <= 0 || max_block_count <= 0 {
            return Err(ContentV2Error::InvalidSessionResponse.into());
        }
        let block_count = 1 + (size - 1) / block_size;
        if block_count > max_block_count {
            return Err(ContentV2Error::FileTooLarge.into());
        }
        Ok(Self {
            archive: archive.to_owned(),
            file_size,
            block_size: block_size.saturating_as::<u64>(),
            max_parallel_puts,
        })
    }

    /// `usesBlocks`.
    #[must_use]
    pub fn uses_blocks(&self) -> bool {
        self.block_size > 0
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::realms::testing::TempDir;

    pub(crate) fn session_json(extra: &str) -> String {
        session_json_sized(10, extra)
    }

    pub(crate) fn session_json_sized(single_put: u64, extra: &str) -> String {
        let mut result = serde_json::json!({
            "token": "tok",
            "uploadUrl": "https://blob.example/c/w?sig=1",
            "statusUrl": "https://api.example/uploads/9?x=y",
            "expiresAtUtc": "2030-01-01T00:00:00Z",
            "supportsBlockUpload": true,
            "maxSinglePutSizeBytes": single_put,
            "recommendedBlockSizeBytes": 4,
            "maxBlockCount": 8,
            "maxUploadSizeBytes": 1000,
            "acceptedArchiveFormats": [".tar.gz"],
        });
        let overrides: serde_json::Value =
            serde_json::from_str(&format!("{{{}}}", extra.trim_start_matches(','))).unwrap();
        for (key, value) in overrides.as_object().unwrap() {
            result[key] = value.clone();
        }
        serde_json::json!({ "result": result }).to_string()
    }

    #[test]
    fn parses_sessions() {
        let session = UploadSession::parse_create_response(&session_json(""), false).unwrap();
        assert_eq!(
            session.complete_url,
            "https://api.example/uploads/9/complete?x=y"
        );
        assert_eq!(
            session.cancel_url,
            "https://api.example/uploads/9/cancel?x=y"
        );
        assert_eq!(session.max_parallel_puts, 1);
        assert!(session.accepted_archive_formats.contains(".tar.gz"));
        assert!(!format!("{session:?}").contains("tok"));

        let explicit = UploadSession::parse_create_response(
            &session_json(r#","renewUrl":"https://api.example/r","maxParallelPuts":4.0"#),
            false,
        )
        .unwrap();
        assert_eq!(explicit.renew_url, "https://api.example/r");
        assert_eq!(explicit.max_parallel_puts, 4);

        for (extra, message) in [
            (
                r#","maxParallelPuts":0"#,
                "Field must be positive: maxParallelPuts",
            ),
            (
                r#","maxParallelPuts":1.5"#,
                "Malformed integer field: maxParallelPuts",
            ),
            (
                r#","cancelUrl":"https://u@api.example/c""#,
                "Invalid URL field: cancelUrl",
            ),
            (
                r#","cancelUrl":"http://api.example/c""#,
                "Invalid URL field: cancelUrl",
            ),
            (
                r#","acceptedArchiveFormats":[null]"#,
                "Missing archive formats",
            ),
            (
                r#","expiresAtUtc":"tomorrow""#,
                "Malformed timestamp field: expiresAtUtc",
            ),
            (r#","token":"  ""#, "Missing or empty string field: token"),
        ] {
            assert_eq!(
                UploadSession::parse_create_response(&session_json(extra), false).unwrap_err(),
                message
            );
        }
        assert!(
            UploadSession::parse_create_response(
                &session_json(r#","cancelUrl":"http://api.example/c""#),
                true
            )
            .is_ok()
        );
        assert_eq!(
            UploadSession::parse_create_response("[]", false).unwrap_err(),
            "Malformed upload response"
        );
        assert_eq!(
            UploadSession::parse_create_response("null", false).unwrap_err(),
            "Malformed upload response"
        );

        let renewed = session
            .apply_renewal_response(
                r#"{"result":{"uploadUrl":"https://blob.example/new","expiresAtUtc":"2031-01-01T00:00:00Z"}}"#,
                false,
            )
            .unwrap();
        assert_eq!(renewed.upload_url, "https://blob.example/new");
        assert_eq!(renewed.token, "tok");
        assert!(
            session
                .apply_renewal_response(r#"{"result":{}}"#, false)
                .is_err()
        );
    }

    #[test]
    fn plans() {
        let dir = TempDir::new("plan");
        let archive = dir.0.join("w.tar.gz");
        let session = UploadSession::parse_create_response(&session_json(""), false).unwrap();
        assert_eq!(
            UploadPlan::create(&archive, "tar.gz", &session),
            Err(ContentV2Error::InvalidArchive.into())
        );
        fs::write(&archive, b"").unwrap();
        assert_eq!(
            UploadPlan::create(&archive, "tar.gz", &session),
            Err(ContentV2Error::InvalidArchive.into())
        );
        fs::write(&archive, [0; 10]).unwrap();
        assert_eq!(
            UploadPlan::create(&archive, "zip", &session),
            Err(ContentV2Error::UnsupportedArchiveFormat.into())
        );
        let single = UploadPlan::create(&archive, "tar.gz", &session).unwrap();
        assert!(!single.uses_blocks());
        fs::write(&archive, [0; 11]).unwrap();
        let blocks = UploadPlan::create(&archive, "tar.gz", &session).unwrap();
        assert_eq!(blocks.block_size, 4);
        fs::write(&archive, [0; 33]).unwrap();
        assert_eq!(
            UploadPlan::create(&archive, "tar.gz", &session),
            Err(ContentV2Error::FileTooLarge.into())
        );
        let no_blocks = UploadSession {
            supports_block_upload: false,
            ..session.clone()
        };
        assert_eq!(
            UploadPlan::create(&archive, "tar.gz", &no_blocks),
            Err(ContentV2Error::BlockUploadUnsupported.into())
        );
        let small = UploadSession {
            max_upload_size_bytes: 20,
            ..session
        };
        assert_eq!(
            UploadPlan::create(&archive, "tar.gz", &small),
            Err(RealmsUploadError::TooLarge { size_limit: 20 })
        );
    }
}
