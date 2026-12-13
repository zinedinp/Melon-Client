//! 26.4's `ContentV2` answers: `DownloadSessionResponseDto`, `UploadSessionResponseDto`,
//! `UploadProcessingStatusResponseDto`.

use serde::{Deserialize, Serialize};

/// `DownloadSessionResponseDto.Result`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DownloadSessionResult {
    /// `downloadUrl`.
    #[serde(
        rename = "downloadUrl",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub download_url: Option<String>,
    /// `status`: `Ready` when the download can start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    /// `resourcePackUrl`.
    #[serde(
        rename = "resourcePackUrl",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub resource_pack_url: Option<String>,
    /// `resourcePackHash`.
    #[serde(
        rename = "resourcePackHash",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub resource_pack_hash: Option<String>,
}

/// `DownloadSessionResponseDto`: `POST …/download/latest`'s answer.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DownloadSessionResponseDto {
    /// `result`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<DownloadSessionResult>,
}

/// `UploadSessionResponseDto.Result`: the raw session; `UploadSession` checks it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UploadSessionResult {
    /// `token`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
    /// `uploadUrl`.
    #[serde(rename = "uploadUrl", default, skip_serializing_if = "Option::is_none")]
    pub upload_url: Option<String>,
    /// `statusUrl`.
    #[serde(rename = "statusUrl", default, skip_serializing_if = "Option::is_none")]
    pub status_url: Option<String>,
    /// `completeUrl`.
    #[serde(
        rename = "completeUrl",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub complete_url: Option<String>,
    /// `cancelUrl`.
    #[serde(rename = "cancelUrl", default, skip_serializing_if = "Option::is_none")]
    pub cancel_url: Option<String>,
    /// `renewUrl`.
    #[serde(rename = "renewUrl", default, skip_serializing_if = "Option::is_none")]
    pub renew_url: Option<String>,
    /// `expiresAtUtc`: an ISO instant.
    #[serde(
        rename = "expiresAtUtc",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub expires_at_utc: Option<String>,
    /// `supportsBlockUpload`.
    #[serde(
        rename = "supportsBlockUpload",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub supports_block_upload: Option<bool>,
    /// `maxSinglePutSizeBytes` (a `BigDecimal`).
    #[serde(
        rename = "maxSinglePutSizeBytes",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub max_single_put_size_bytes: Option<serde_json::Number>,
    /// `recommendedBlockSizeBytes`.
    #[serde(
        rename = "recommendedBlockSizeBytes",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub recommended_block_size_bytes: Option<serde_json::Number>,
    /// `maxBlockCount`.
    #[serde(
        rename = "maxBlockCount",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub max_block_count: Option<serde_json::Number>,
    /// `maxUploadSizeBytes`.
    #[serde(
        rename = "maxUploadSizeBytes",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub max_upload_size_bytes: Option<serde_json::Number>,
    /// `maxParallelPuts`.
    #[serde(
        rename = "maxParallelPuts",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub max_parallel_puts: Option<serde_json::Number>,
    /// `acceptedArchiveFormats`, such as `.tar.gz`.
    #[serde(
        rename = "acceptedArchiveFormats",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub accepted_archive_formats: Option<Vec<Option<String>>>,
}

/// `UploadSessionResponseDto`: an upload session's create or renew answer.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UploadSessionResponseDto {
    /// `result`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<UploadSessionResult>,
}

/// `UploadProcessingStatusResponseDto.Result`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UploadProcessingStatus {
    /// `status`: `Queued`, `Processing`, `Completed` or `Failed`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
}

/// `UploadProcessingStatusResponseDto`: an uploaded world's processing status.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UploadProcessingStatusResponseDto {
    /// `result`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<UploadProcessingStatus>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_v2_dtos() {
        let download: DownloadSessionResponseDto = serde_json::from_str(
            r#"{"result":{"downloadUrl":"https://blob/x","status":"Ready","resourcePackUrl":null}}"#,
        )
        .unwrap();
        let result = download.result.unwrap();
        assert_eq!(result.status.as_deref(), Some("Ready"));
        assert_eq!(result.resource_pack_url, None);
        let upload: UploadSessionResponseDto = serde_json::from_str(
            r#"{"result":{"token":"t","maxSinglePutSizeBytes":1048576,"acceptedArchiveFormats":[".tar.gz",null]}}"#,
        )
        .unwrap();
        let result = upload.result.unwrap();
        assert_eq!(
            result.max_single_put_size_bytes.and_then(|n| n.as_i64()),
            Some(1_048_576)
        );
        assert_eq!(result.accepted_archive_formats.map(|f| f.len()), Some(2));
        let status: UploadProcessingStatusResponseDto =
            serde_json::from_str(r#"{"result":{"status":"Processing"}}"#).unwrap();
        assert_eq!(status.result.unwrap().status.as_deref(), Some("Processing"));
    }
}
