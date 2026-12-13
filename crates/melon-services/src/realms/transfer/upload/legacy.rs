//! `FileUpload` and `UploadResult`: the v1 upload, a `POST` of the archive to the upload
//! endpoint `requestUploadInfo` named.

use super::error::RealmsUploadError;
use super::retry::{MAX_ATTEMPTS, UploadRetry};
use super::status::UploadStatus;
use crate::realms::cancel::Cancellation;
use crate::realms::dto::UploadInfo;
use crate::realms::http::{HttpMethod, HttpRequest, HttpTransport, RequestBody};
use miraculix::cast::Cast;
use std::fs::File;
use std::io::{self, Read};
use std::path::Path;
use std::time::Duration;

/// `HttpClient.connectTimeout`.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// `HttpRequest.timeout`.
const REQUEST_TIMEOUT: Duration = Duration::from_mins(10);

/// `UploadResult`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UploadResult {
    /// `statusCode`.
    pub status_code: u16,
    /// `errorMessage`: the response's `errorMsg`.
    pub error_message: Option<String>,
}

impl UploadResult {
    /// `getSimplifiedErrorMessage`: none on a 2xx; a 400's `errorMsg` if it has one; else the
    /// status.
    #[must_use]
    pub fn simplified_error_message(&self) -> Option<String> {
        if (200..300).contains(&self.status_code) {
            return None;
        }
        if self.status_code == 400
            && let Some(message) = &self.error_message
        {
            return Some(message.clone());
        }
        Some(self.status_code.to_string())
    }
}

/// `FileUpload`.
#[derive(Debug)]
pub struct FileUpload<'a> {
    /// `file`.
    pub file: &'a Path,
    /// `realmId`.
    pub realm_id: i64,
    /// `slotId`.
    pub slot_id: i32,
    /// `uploadInfo`.
    pub upload_info: &'a UploadInfo,
    /// `sessionId`: `token:<access token>:<uuid>`.
    pub session_id: &'a str,
    /// `username`.
    pub username: &'a str,
    /// `clientVersion`.
    pub client_version: &'a str,
    /// `worldVersion`: the slot's `options.version`.
    pub world_version: &'a str,
}

/// Counts what is read into `uploadStatus.onWrite` (`UploadCountingInputStream`) and fails
/// once cancelled.
struct Counting<'a> {
    file: File,
    count: u64,
    status: &'a UploadStatus,
    cancel: &'a Cancellation,
}

impl Read for Counting<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.cancel.is_cancelled() {
            return Err(io::Error::other("Realms upload cancelled"));
        }
        let read = self.file.read(buf)?;
        self.count += read.saturating_as::<u64>();
        self.status.on_write(self.count);
        Ok(read)
    }
}

impl FileUpload<'_> {
    /// `uploadCookie`.
    fn cookie(&self) -> String {
        format!(
            "sid={};token={};user={};version={};worldVersion={}",
            self.session_id,
            self.upload_info.token.as_deref().unwrap_or("null"),
            self.username,
            self.client_version,
            self.world_version
        )
    }

    /// `startUpload`: up to five tries while the server answers with a `Retry-After`.
    ///
    /// # Errors
    /// [`RealmsUploadError::Canceled`], or the transfer's failure as
    /// [`RealmsUploadError::Failed`].
    pub(crate) fn upload(
        &self,
        transport: &dyn HttpTransport,
        status: &UploadStatus,
        retry: &UploadRetry,
        cancel: &Cancellation,
    ) -> Result<UploadResult, RealmsUploadError> {
        let failed = |error: io::Error| {
            if cancel.is_cancelled() {
                RealmsUploadError::Canceled
            } else {
                RealmsUploadError::failed(error.to_string())
            }
        };
        let file_size = std::fs::metadata(self.file).map_err(failed)?.len();
        status.set_total_bytes(file_size);
        let url = self.upload_info.upload_url(self.realm_id, self.slot_id);
        let mut attempt = 0;
        loop {
            if cancel.is_cancelled() {
                return Err(RealmsUploadError::Canceled);
            }
            let mut body = Counting {
                file: File::open(self.file).map_err(failed)?,
                count: 0,
                status,
                cancel,
            };
            let mut request =
                HttpRequest::new(HttpMethod::Post, &url).with_body(RequestBody::Reader {
                    reader: &mut body,
                    length: file_size,
                });
            request.connect_timeout = Some(CONNECT_TIMEOUT);
            request.call_timeout = Some(REQUEST_TIMEOUT);
            request.set_header("Cookie", self.cookie());
            request.set_header("Content-Type", "application/octet-stream");
            let response = transport.send(request).map_err(|error| {
                if cancel.is_cancelled() {
                    RealmsUploadError::Canceled
                } else {
                    RealmsUploadError::failed(error.message())
                }
            })?;
            let delay = response
                .header("retry-after")
                .and_then(|value| value.trim().parse::<i64>().ok())
                .unwrap_or(0);
            if delay > 0 && attempt + 1 < MAX_ATTEMPTS {
                status.restart();
                retry.sleep(Duration::from_secs(delay.unsigned_abs()), cancel)?;
                attempt += 1;
                continue;
            }
            return Ok(handle_response(response.status, &response.body));
        }
    }
}

/// `handleResponse`: the status and the body's `errorMsg`.
fn handle_response(status_code: u16, body: &str) -> UploadResult {
    let mut error_message = None;
    if !body.trim().is_empty() {
        if let Ok(serde_json::Value::Object(object)) =
            serde_json::from_str::<serde_json::Value>(body)
        {
            match object.get("errorMsg") {
                Some(serde_json::Value::String(message)) => error_message = Some(message.clone()),
                Some(serde_json::Value::Null) | None => {}
                Some(other) => error_message = Some(other.to_string()),
            }
        } else {
            melon_base::warn!("Failed to parse response {body}");
        }
    }
    UploadResult {
        status_code,
        error_message,
    }
}

#[cfg(test)]
mod tests {
    use super::super::retry::testing::FakeClock;
    use super::*;
    use crate::realms::http::HttpResponse;
    use crate::realms::testing::{FakeTransport, TempDir};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn simplified_errors() {
        let result = |status_code, message: Option<&str>| UploadResult {
            status_code,
            error_message: message.map(str::to_owned),
        };
        assert_eq!(result(200, Some("x")).simplified_error_message(), None);
        assert_eq!(
            result(400, Some("Bad world"))
                .simplified_error_message()
                .as_deref(),
            Some("Bad world")
        );
        assert_eq!(
            result(400, None).simplified_error_message().as_deref(),
            Some("400")
        );
        assert_eq!(
            result(500, Some("x")).simplified_error_message().as_deref(),
            Some("500")
        );
        assert_eq!(
            handle_response(400, r#"{"errorMsg":"m"}"#)
                .error_message
                .as_deref(),
            Some("m")
        );
        assert_eq!(handle_response(400, "not json").error_message, None);
    }

    #[test]
    fn uploads_with_cookie_and_retry_after() {
        let dir = TempDir::new("legacy");
        let archive = dir.0.join("w.tar.gz");
        std::fs::write(&archive, b"archive").unwrap();
        let calls = AtomicUsize::new(0);
        let transport = FakeTransport::new(move |request| {
            assert_eq!(request.body, b"archive");
            Ok(match calls.fetch_add(1, Ordering::SeqCst) {
                0 => HttpResponse::new(200, "").with_header("Retry-After", "3"),
                _ => HttpResponse::new(400, r#"{"errorMsg":"Nope"}"#),
            })
        });
        let info = UploadInfo {
            world_closed: true,
            token: Some("up".to_owned()),
            upload_endpoint: "http://upload.example:8080".to_owned(),
        };
        let upload = FileUpload {
            file: &archive,
            realm_id: 5,
            slot_id: 2,
            upload_info: &info,
            session_id: "token:a:b",
            username: "Steve",
            client_version: "26.4",
            world_version: "1.21",
        };
        let clock = FakeClock::at(0);
        let status = UploadStatus::new();
        let result = upload
            .upload(
                &transport,
                &status,
                &UploadRetry::new(Arc::clone(&clock) as _),
                &Cancellation::new(),
            )
            .unwrap();
        assert_eq!(result.simplified_error_message().as_deref(), Some("Nope"));
        assert_eq!(clock.slept(), Duration::from_secs(3));
        assert_eq!(status.bytes_written(), 7);
        let requests = transport.requests();
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[0].url, "http://upload.example:8080/upload/5/2");
        assert_eq!(
            requests[0].header("Cookie"),
            Some("sid=token:a:b;token=up;user=Steve;version=26.4;worldVersion=1.21")
        );
        assert_eq!(
            requests[0].header("Content-Type"),
            Some("application/octet-stream")
        );
    }
}
