//! `UploadSessionClient`: a `ContentV2` upload session's own calls (create, renew, complete,
//! status, cancel), with `UploadRetry`'s retries.

use super::error::{ContentV2Error, RealmsUploadError};
use super::retry::{MAX_ATTEMPTS, UploadRetry};
use super::session::UploadSession;
use crate::realms::cancel::Cancellation;
use crate::realms::client::{Environment, RealmsClient};
use crate::realms::dto::UploadProcessingStatusResponseDto;
use crate::realms::error::RealmsServiceError;
use crate::realms::http::{HttpMethod, HttpRequest, HttpResponse, HttpTransport, TransportError};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

/// `UploadHttpClient.create`'s connect timeout.
pub(crate) const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// `RENEWAL_WINDOW`: renew when the session has less than this left.
const RENEWAL_WINDOW: Duration = Duration::from_mins(15);
/// `CANCEL_TIMEOUT`.
const CANCEL_TIMEOUT: Duration = Duration::from_secs(5);
/// `REQUEST_TIMEOUT`.
pub(crate) const REQUEST_TIMEOUT: Duration = Duration::from_mins(15);
/// `PROCESSING_TIMEOUT`.
const PROCESSING_TIMEOUT: Duration = Duration::from_mins(15);
/// `POLL_INTERVAL`.
const POLL_INTERVAL: Duration = Duration::from_secs(5);

/// `UploadSessionClient.ProcessingStatus`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProcessingStatus {
    Queued,
    Processing,
    Completed,
    Failed,
}

/// A request the way `UploadHttpClient` sends it: 15 s to connect, no redirects.
pub(crate) fn upload_request(
    method: HttpMethod,
    url: &str,
    timeout: Duration,
) -> HttpRequest<'static> {
    let mut request = HttpRequest::new(method, url);
    request.connect_timeout = Some(CONNECT_TIMEOUT);
    request.call_timeout = Some(timeout);
    request.follow_redirects = false;
    request
}

/// Why `send` didn't get a response.
enum SendError {
    /// Cancelled, or another upload error.
    Upload(RealmsUploadError),
    /// The transport failed: transient when it's I/O.
    Transport(TransportError),
}

/// `UploadSessionClient`.
pub(crate) struct UploadSessionClient {
    realms_client: Arc<RealmsClient>,
    transport: Arc<dyn HttpTransport>,
    /// `allowInsecureUrls`: only against a local Realms.
    allow_insecure_urls: bool,
    pub(crate) retry: UploadRetry,
}

impl UploadSessionClient {
    pub(crate) fn new(realms_client: Arc<RealmsClient>, retry: UploadRetry) -> Self {
        Self {
            transport: realms_client.transport(),
            allow_insecure_urls: realms_client.environment() == Environment::Local,
            realms_client,
            retry,
        }
    }

    pub(crate) fn transport(&self) -> Arc<dyn HttpTransport> {
        Arc::clone(&self.transport)
    }

    /// `createSession`: up to five tries, waiting as the error says.
    pub(crate) fn create_session(
        &self,
        realm_id: i64,
        slot_id: i32,
        archive_format: &str,
        cancel: &Cancellation,
    ) -> Result<UploadSession, RealmsUploadError> {
        for attempt in 0..MAX_ATTEMPTS {
            if cancel.is_cancelled() {
                return Err(RealmsUploadError::Canceled);
            }
            match self.realms_client.create_content_v2_upload_session(
                realm_id,
                slot_id,
                archive_format,
            ) {
                Ok(response) => {
                    if cancel.is_cancelled() {
                        return Err(RealmsUploadError::Canceled);
                    }
                    return UploadSession::parse_create_response(
                        &response,
                        self.allow_insecure_urls,
                    )
                    .map_err(|_| ContentV2Error::InvalidSessionResponse.into());
                }
                Err(error) => {
                    if cancel.is_cancelled() {
                        return Err(RealmsUploadError::Canceled);
                    }
                    if !is_transient_service_error(&error) || attempt + 1 == MAX_ATTEMPTS {
                        return Err(ContentV2Error::SessionCreateFailed.into());
                    }
                    let delay = if let Some(header) = &error.retry_after_header {
                        self.retry.delay_from_header(Some(header), attempt)
                    } else if let Some(delay) = error.retry_delay() {
                        delay
                    } else {
                        self.retry.delay_from_header(None, attempt)
                    };
                    self.retry.sleep(delay, cancel)?;
                }
            }
        }
        Err(ContentV2Error::SessionCreateFailed.into())
    }

    /// `renewIfRequired`: renews within 15 minutes of expiry.
    pub(crate) fn renew_if_required(
        &self,
        session: &UploadSession,
        cancel: &Cancellation,
    ) -> Result<UploadSession, RealmsUploadError> {
        if cancel.is_cancelled() {
            return Err(RealmsUploadError::Canceled);
        }
        let renew_at = session
            .expires_at
            .checked_sub(RENEWAL_WINDOW)
            .unwrap_or(session.expires_at);
        if self.retry.clock.now() < renew_at {
            return Ok(session.clone());
        }
        let response = self.send_with_retries(
            &session.renew_url,
            &session.token,
            HttpMethod::Post,
            ContentV2Error::RenewFailed,
            cancel,
        )?;
        session
            .apply_renewal_response(&response, self.allow_insecure_urls)
            .map_err(|_| ContentV2Error::RenewFailed.into())
    }

    /// `complete`: queued on a 2xx; after a transient failure, the status decides.
    pub(crate) fn complete(
        &self,
        session: &UploadSession,
        cancel: &Cancellation,
    ) -> Result<ProcessingStatus, RealmsUploadError> {
        match self.send(
            &session.complete_url,
            &session.token,
            HttpMethod::Post,
            REQUEST_TIMEOUT,
            cancel,
        ) {
            Ok(response) => {
                let status = i32::from(response.status);
                if UploadRetry::is_successful(status) {
                    return Ok(ProcessingStatus::Queued);
                }
                if !UploadRetry::is_transient(status) {
                    return Err(ContentV2Error::CompleteFailed.into());
                }
            }
            Err(SendError::Upload(error)) => return Err(error),
            Err(SendError::Transport(error)) => {
                if !error.is_io() {
                    return Err(ContentV2Error::CompleteFailed.into());
                }
            }
        }
        match self.request_status(session, cancel)? {
            ProcessingStatus::Failed => Err(ContentV2Error::ProcessingFailed.into()),
            status => Ok(status),
        }
    }

    /// `pollUntilCompleted`: every 5 s for up to 15 minutes.
    pub(crate) fn poll_until_completed(
        &self,
        session: &UploadSession,
        cancel: &Cancellation,
    ) -> Result<(), RealmsUploadError> {
        let deadline = self.retry.clock.now() + PROCESSING_TIMEOUT;
        while self.retry.clock.now() < deadline {
            let status = self.request_status(session, cancel)?;
            if cancel.is_cancelled() {
                return Err(RealmsUploadError::Canceled);
            }
            match status {
                ProcessingStatus::Queued | ProcessingStatus::Processing => {
                    self.retry.sleep(POLL_INTERVAL, cancel)?;
                }
                ProcessingStatus::Completed => return Ok(()),
                ProcessingStatus::Failed => return Err(ContentV2Error::ProcessingFailed.into()),
            }
        }
        Err(ContentV2Error::ProcessingFailed.into())
    }

    /// `cancelBestEffort`: a `POST` to the cancel URL on its own thread, failures logged.
    pub(crate) fn cancel_best_effort(&self, session: &UploadSession) -> Option<JoinHandle<()>> {
        let transport = Arc::clone(&self.transport);
        let request = action_request(
            &session.cancel_url,
            &session.token,
            HttpMethod::Post,
            CANCEL_TIMEOUT,
        );
        let spawned = std::thread::Builder::new()
            .name("Realms upload cancel".to_owned())
            .spawn(move || match transport.send(request) {
                Err(error) => melon_base::warn!("Failed to cancel Realms upload ({error})"),
                Ok(response) if !UploadRetry::is_successful(i32::from(response.status)) => {
                    melon_base::warn!("Failed to cancel Realms upload: HTTP {}", response.status);
                }
                Ok(_) => {}
            });
        match spawned {
            Ok(handle) => Some(handle),
            Err(error) => {
                melon_base::warn!("Failed to send Realms upload cancellation ({error})");
                None
            }
        }
    }

    fn request_status(
        &self,
        session: &UploadSession,
        cancel: &Cancellation,
    ) -> Result<ProcessingStatus, RealmsUploadError> {
        let response = self.send_with_retries(
            &session.status_url,
            &session.token,
            HttpMethod::Get,
            ContentV2Error::ProcessingFailed,
            cancel,
        )?;
        parse_status(&response)
    }

    /// `sendWithRetries`: five tries within 15 minutes; transient statuses and I/O failures
    /// are retried.
    fn send_with_retries(
        &self,
        url: &str,
        token: &str,
        method: HttpMethod,
        error: ContentV2Error,
        cancel: &Cancellation,
    ) -> Result<String, RealmsUploadError> {
        let deadline = self.retry.clock.now() + REQUEST_TIMEOUT;
        let remaining = || {
            deadline
                .duration_since(self.retry.clock.now())
                .unwrap_or(Duration::ZERO)
        };
        for attempt in 0..MAX_ATTEMPTS {
            if cancel.is_cancelled() {
                return Err(RealmsUploadError::Canceled);
            }
            let time_left = remaining();
            if time_left.is_zero() {
                break;
            }
            let mut retry_after = None;
            match self.send(url, token, method, time_left, cancel) {
                Ok(response) => {
                    let status = i32::from(response.status);
                    if UploadRetry::is_successful(status) {
                        return Ok(response.body);
                    }
                    if !UploadRetry::is_transient(status) || attempt + 1 == MAX_ATTEMPTS {
                        return Err(error.into());
                    }
                    retry_after = response.header("retry-after").map(str::to_owned);
                }
                Err(SendError::Upload(failure)) => return Err(failure),
                Err(SendError::Transport(failure)) => {
                    if !failure.is_io() || attempt + 1 == MAX_ATTEMPTS {
                        return Err(error.into());
                    }
                }
            }
            let delay = self
                .retry
                .delay_from_header(retry_after.as_deref(), attempt);
            self.retry.sleep(delay.min(remaining()), cancel)?;
        }
        Err(error.into())
    }

    fn send(
        &self,
        url: &str,
        token: &str,
        method: HttpMethod,
        timeout: Duration,
        cancel: &Cancellation,
    ) -> Result<HttpResponse, SendError> {
        if cancel.is_cancelled() {
            return Err(SendError::Upload(RealmsUploadError::Canceled));
        }
        let result = self
            .transport
            .send(action_request(url, token, method, timeout));
        if cancel.is_cancelled() {
            return Err(SendError::Upload(RealmsUploadError::Canceled));
        }
        result.map_err(SendError::Transport)
    }
}

/// `actionRequest`: the session token as bearer, `X-Realms-Platform: Java`, no body.
fn action_request(
    url: &str,
    token: &str,
    method: HttpMethod,
    timeout: Duration,
) -> HttpRequest<'static> {
    let mut request = upload_request(method, url, timeout);
    request.set_header("Authorization", format!("Bearer {token}"));
    request.set_header("X-Realms-Platform", "Java");
    request.set_header("Content-Type", "application/json");
    request
}

/// `parseStatus`.
fn parse_status(response: &str) -> Result<ProcessingStatus, RealmsUploadError> {
    let status = crate::realms::json::gson_from_str::<UploadProcessingStatusResponseDto>(response)
        .ok()
        .flatten()
        .and_then(|dto| dto.result)
        .and_then(|result| result.status);
    match status.as_deref() {
        Some("Queued") => Ok(ProcessingStatus::Queued),
        Some("Processing") => Ok(ProcessingStatus::Processing),
        Some("Completed") => Ok(ProcessingStatus::Completed),
        Some("Failed") => Ok(ProcessingStatus::Failed),
        _ => Err(ContentV2Error::UnexpectedProcessingStatus.into()),
    }
}

/// `isTransient` of a Realms call's failure: a retry call, or a transient status (a JSON
/// payload's `httpCode`, else the error code; connectivity failures are 500).
fn is_transient_service_error(error: &RealmsServiceError) -> bool {
    error.is_retry_call() || UploadRetry::is_transient(error.error.http_code())
}

#[cfg(test)]
mod tests {
    use super::super::retry::testing::FakeClock;
    use super::super::session::tests::session_json;
    use super::*;
    use crate::realms::client::RealmsSession;
    use crate::realms::testing::FakeTransport;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn client(transport: &Arc<FakeTransport>, clock: &Arc<FakeClock>) -> UploadSessionClient {
        let realms = Arc::new(
            RealmsClient::with_transport(
                RealmsSession::new("Steve", uuid::Uuid::nil(), "t"),
                Arc::clone(transport) as Arc<dyn HttpTransport>,
                Environment::Production,
            )
            .with_feature_flags(Vec::new()),
        );
        UploadSessionClient::new(realms, UploadRetry::new(Arc::clone(clock) as _))
    }

    fn session() -> UploadSession {
        UploadSession::parse_create_response(&session_json(""), false).unwrap()
    }

    #[test]
    fn creates_sessions_with_retries() {
        let calls = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&calls);
        let transport = Arc::new(FakeTransport::new(move |_| {
            Ok(match counter.fetch_add(1, Ordering::SeqCst) {
                0 => HttpResponse::new(500, "").with_header("Retry-After", "3"),
                1 => HttpResponse::new(503, ""),
                _ => HttpResponse::new(200, session_json("")),
            })
        }));
        let clock = FakeClock::at(0);
        let client = client(&transport, &clock);
        let created = client
            .create_session(1, 2, "tar.gz", &Cancellation::new())
            .unwrap();
        assert_eq!(created.token, "tok");
        assert_eq!(calls.load(Ordering::SeqCst), 3);
        // 3 s from the header, then the 503 is a retry call of 5 s.
        assert_eq!(clock.slept(), Duration::from_secs(8));
        let request = &transport.requests()[2];
        assert!(
            request.url.ends_with("api/v1.0/realms/1/slots/2/upload"),
            "{}",
            request.url
        );
        assert_eq!(request.body_text(), r#"{"archiveFormat":"tar.gz"}"#);

        let bad = Arc::new(FakeTransport::new(|_| Ok(HttpResponse::new(400, ""))));
        assert_eq!(
            client_for(&bad, &clock).create_session(1, 2, "tar.gz", &Cancellation::new()),
            Err(ContentV2Error::SessionCreateFailed.into())
        );
        let malformed = Arc::new(FakeTransport::ok("{}"));
        assert_eq!(
            client_for(&malformed, &clock).create_session(1, 2, "tar.gz", &Cancellation::new()),
            Err(ContentV2Error::InvalidSessionResponse.into())
        );
    }

    fn client_for(transport: &Arc<FakeTransport>, clock: &Arc<FakeClock>) -> UploadSessionClient {
        client(transport, clock)
    }

    #[test]
    fn renews_near_expiry() {
        let transport = Arc::new(FakeTransport::ok(
            r#"{"result":{"uploadUrl":"https://blob.example/renewed","expiresAtUtc":"2031-01-01T00:00:00Z"}}"#,
        ));
        // 2030-01-01T00:00:00Z is 1893456000.
        let early = FakeClock::at(1_893_456_000 - 16 * 60);
        let session = session();
        let kept = client(&transport, &early)
            .renew_if_required(&session, &Cancellation::new())
            .unwrap();
        assert_eq!(kept, session);
        assert!(transport.requests().is_empty());
        let late = FakeClock::at(1_893_456_000 - 14 * 60);
        let renewed = client(&transport, &late)
            .renew_if_required(&session, &Cancellation::new())
            .unwrap();
        assert_eq!(renewed.upload_url, "https://blob.example/renewed");
        let request = &transport.requests()[0];
        assert_eq!(request.method, HttpMethod::Post);
        assert_eq!(request.url, "https://api.example/uploads/9/renew?x=y");
        assert_eq!(request.header("Authorization"), Some("Bearer tok"));
        assert_eq!(request.header("X-Realms-Platform"), Some("Java"));
        assert!(!request.follow_redirects);
    }

    #[test]
    fn completes_and_polls() {
        let script = Arc::new(Mutex::new(vec![
            HttpResponse::new(503, ""),
            HttpResponse::new(200, r#"{"result":{"status":"Processing"}}"#),
            HttpResponse::new(200, r#"{"result":{"status":"Queued"}}"#),
            HttpResponse::new(500, ""),
            HttpResponse::new(200, r#"{"result":{"status":"Completed"}}"#),
        ]));
        let steps = Arc::clone(&script);
        let transport = Arc::new(FakeTransport::new(move |_| {
            Ok(steps.lock().unwrap().remove(0))
        }));
        let clock = FakeClock::at(0);
        let client = client(&transport, &clock);
        let session = session();
        let cancel = Cancellation::new();
        assert_eq!(
            client.complete(&session, &cancel),
            Ok(ProcessingStatus::Processing)
        );
        client.poll_until_completed(&session, &cancel).unwrap();
        assert!(script.lock().unwrap().is_empty());
        let urls: Vec<String> = transport.requests().into_iter().map(|r| r.url).collect();
        assert_eq!(urls[0], "https://api.example/uploads/9/complete?x=y");
        assert_eq!(urls[1], "https://api.example/uploads/9?x=y");

        let failed = Arc::new(FakeTransport::ok(r#"{"result":{"status":"Failed"}}"#));
        assert_eq!(
            client_for(&failed, &clock).poll_until_completed(&session, &cancel),
            Err(ContentV2Error::ProcessingFailed.into())
        );
        let odd = Arc::new(FakeTransport::ok(r#"{"result":{"status":"Weird"}}"#));
        assert_eq!(
            client_for(&odd, &clock).poll_until_completed(&session, &cancel),
            Err(ContentV2Error::UnexpectedProcessingStatus.into())
        );
        // Never finishing: 15 minutes of 5 s polls, then a failure.
        let slow = Arc::new(FakeTransport::ok(r#"{"result":{"status":"Queued"}}"#));
        let slow_clock = FakeClock::at(0);
        assert_eq!(
            client_for(&slow, &slow_clock).poll_until_completed(&session, &cancel),
            Err(ContentV2Error::ProcessingFailed.into())
        );
        assert_eq!(slow.requests().len(), 180);

        let rejected = Arc::new(FakeTransport::new(|_| Ok(HttpResponse::new(409, ""))));
        assert_eq!(
            client_for(&rejected, &clock).complete(&session, &cancel),
            Err(ContentV2Error::CompleteFailed.into())
        );
        let accepted = Arc::new(FakeTransport::new(|_| Ok(HttpResponse::new(202, ""))));
        assert_eq!(
            client_for(&accepted, &clock).complete(&session, &cancel),
            Ok(ProcessingStatus::Queued)
        );
    }

    #[test]
    fn retries_give_up() {
        let transport = Arc::new(FakeTransport::new(|_| {
            Err(TransportError::Io("reset".to_owned()))
        }));
        let clock = FakeClock::at(0);
        let client = client(&transport, &clock);
        assert_eq!(
            client.request_status(&session(), &Cancellation::new()),
            Err(ContentV2Error::ProcessingFailed.into())
        );
        assert_eq!(transport.requests().len(), 5);
        // 1 + 2 + 4 + 8 seconds of backoff.
        assert_eq!(clock.slept(), Duration::from_secs(15));

        let cancel = Cancellation::new();
        cancel.cancel();
        assert_eq!(
            client.request_status(&session(), &cancel),
            Err(RealmsUploadError::Canceled)
        );

        let handle = client.cancel_best_effort(&session()).unwrap();
        handle.join().unwrap();
        assert_eq!(
            transport.requests().last().unwrap().url,
            "https://api.example/uploads/9/cancel?x=y"
        );
    }
}
