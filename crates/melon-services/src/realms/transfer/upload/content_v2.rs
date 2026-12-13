//! `ContentV2WorldUploader`: the v2 upload's state machine (session, blob upload, complete,
//! processing), with the server told when it doesn't succeed.

use super::azure::AzureBlobUploader;
use super::error::RealmsUploadError;
use super::retry::UploadRetry;
use super::session::{UploadPlan, UploadSession};
use super::session_client::{ProcessingStatus, UploadSessionClient};
use super::status::UploadStatusTracker;
use crate::realms::cancel::Cancellation;
use crate::realms::client::RealmsClient;
use std::fmt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;

/// `ContentV2WorldUploader.State`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UploadState {
    /// `RUNNING`.
    Running,
    /// `SUCCEEDED`.
    Succeeded,
    /// `FAILED`.
    Failed,
    /// `CANCELED`.
    Canceled,
}

impl UploadState {
    fn to_u8(self) -> u8 {
        match self {
            Self::Running => 0,
            Self::Succeeded => 1,
            Self::Failed => 2,
            Self::Canceled => 3,
        }
    }

    fn from_u8(value: u8) -> Self {
        match value {
            1 => Self::Succeeded,
            2 => Self::Failed,
            3 => Self::Canceled,
            _ => Self::Running,
        }
    }
}

/// `ContentV2WorldUploader`. Shared between the uploading thread and whoever cancels.
pub struct ContentV2WorldUploader {
    session_client: UploadSessionClient,
    blob_uploader: AzureBlobUploader,
    tracker: Arc<UploadStatusTracker>,
    cancellation: Cancellation,
    state: AtomicU8,
    session: Mutex<Option<UploadSession>>,
    server_cancellation_sent: AtomicBool,
    cancel_request: Mutex<Option<JoinHandle<()>>>,
}

impl fmt::Debug for ContentV2WorldUploader {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ContentV2WorldUploader")
            .field("state", &self.state())
            .finish_non_exhaustive()
    }
}

impl ContentV2WorldUploader {
    /// `new ContentV2WorldUploader(realmsClient, statusTracker, cancellation)`, over the
    /// client's transport.
    pub(crate) fn new(
        client: Arc<RealmsClient>,
        tracker: Arc<UploadStatusTracker>,
        cancellation: Cancellation,
        retry: UploadRetry,
    ) -> Self {
        let session_client = UploadSessionClient::new(client, retry.clone());
        Self {
            blob_uploader: AzureBlobUploader::new(session_client.transport(), retry),
            session_client,
            tracker,
            cancellation,
            state: AtomicU8::new(UploadState::Running.to_u8()),
            session: Mutex::new(None),
            server_cancellation_sent: AtomicBool::new(false),
            cancel_request: Mutex::new(None),
        }
    }

    /// The state.
    #[must_use]
    pub fn state(&self) -> UploadState {
        UploadState::from_u8(self.state.load(Ordering::Acquire))
    }

    /// `upload`: blocks until the world is processed, failed or cancelled.
    ///
    /// # Errors
    /// [`RealmsUploadError::Canceled`] once cancelled, else the step's error.
    pub fn upload(
        &self,
        archive: &Path,
        realm_id: i64,
        slot_id: i32,
        archive_format: &str,
    ) -> Result<(), RealmsUploadError> {
        let result = self
            .run(archive, realm_id, slot_id, archive_format)
            .and_then(|()| {
                if self.set_terminal(UploadState::Succeeded) {
                    Ok(())
                } else {
                    Err(RealmsUploadError::Canceled)
                }
            });
        let result = result.map_err(|error| {
            let terminal = if error.is_canceled() || self.cancellation.is_cancelled() {
                UploadState::Canceled
            } else {
                UploadState::Failed
            };
            self.set_terminal(terminal);
            if self.state() == UploadState::Canceled {
                RealmsUploadError::Canceled
            } else {
                error
            }
        });
        if self.state() != UploadState::Succeeded {
            self.set_terminal(if self.cancellation.is_cancelled() {
                UploadState::Canceled
            } else {
                UploadState::Failed
            });
            self.cancel_server_best_effort();
        }
        result
    }

    fn run(
        &self,
        archive: &Path,
        realm_id: i64,
        slot_id: i32,
        archive_format: &str,
    ) -> Result<(), RealmsUploadError> {
        self.check_active()?;
        let created = self.session_client.create_session(
            realm_id,
            slot_id,
            archive_format,
            &self.cancellation,
        )?;
        *self.session.lock().unwrap_or_else(PoisonError::into_inner) = Some(created.clone());
        self.check_cancelled()?;
        let plan = UploadPlan::create(archive, archive_format, &created)?;
        self.check_active()?;
        self.tracker.set_uploading();
        self.blob_uploader.upload(
            &plan,
            &|| self.renew_session_if_required(),
            self.tracker.upload_status(),
            &self.cancellation,
            &|| {
                self.check_active()?;
                self.tracker.set_committing();
                Ok(())
            },
        )?;
        if !plan.uses_blocks() {
            self.tracker.set_committing();
        }
        self.check_active()?;
        let completion_session = self.renew_session_if_required()?;
        let status = self
            .session_client
            .complete(&completion_session, &self.cancellation)?;
        if status != ProcessingStatus::Completed {
            self.check_active()?;
            self.tracker.set_processing();
            self.session_client
                .poll_until_completed(&completion_session, &self.cancellation)?;
        }
        self.check_cancelled()
    }

    /// `cancel`: marks the upload cancelled, stops it, and tells the server.
    pub fn cancel(&self) {
        if self.set_terminal(UploadState::Canceled) {
            self.cancellation.cancel();
            self.cancel_server_best_effort();
        }
    }

    fn check_cancelled(&self) -> Result<(), RealmsUploadError> {
        if self.cancellation.is_cancelled() {
            Err(RealmsUploadError::Canceled)
        } else {
            Ok(())
        }
    }

    /// `checkActive`.
    fn check_active(&self) -> Result<(), RealmsUploadError> {
        self.check_cancelled()?;
        match self.state() {
            UploadState::Running => Ok(()),
            UploadState::Canceled => Err(RealmsUploadError::Canceled),
            _ => Err(RealmsUploadError::failed(
                "Upload already reached a terminal state",
            )),
        }
    }

    /// `setTerminal`: only from running.
    fn set_terminal(&self, terminal: UploadState) -> bool {
        self.state
            .compare_exchange(
                UploadState::Running.to_u8(),
                terminal.to_u8(),
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_ok()
    }

    /// `renewSessionIfRequired` (synchronized).
    fn renew_session_if_required(&self) -> Result<UploadSession, RealmsUploadError> {
        let mut session = self.session.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(current) = session.as_ref() else {
            return Err(RealmsUploadError::failed(
                "Upload session has not been created",
            ));
        };
        let renewed = self
            .session_client
            .renew_if_required(current, &self.cancellation)?;
        *session = Some(renewed.clone());
        Ok(renewed)
    }

    /// `cancelServerBestEffort`: once, if there is a session.
    fn cancel_server_best_effort(&self) {
        let current = self
            .session
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let Some(current) = current
            && !self.server_cancellation_sent.swap(true, Ordering::AcqRel)
        {
            let handle = self.session_client.cancel_best_effort(&current);
            *self
                .cancel_request
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = handle;
        }
    }

    /// Waits for the cancel request, if one was sent.
    #[cfg(test)]
    pub(crate) fn join_cancel_request(&self) {
        let handle = self
            .cancel_request
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(handle) = handle {
            let _ = handle.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::retry::testing::FakeClock;
    use super::super::session::tests::session_json;
    use super::super::status::UploadPhase;
    use super::*;
    use crate::realms::client::{Environment, RealmsSession};
    use crate::realms::http::{HttpMethod, HttpResponse, HttpTransport};
    use crate::realms::testing::{FakeTransport, Recorded, TempDir};
    use std::fs;

    fn uploader(
        handler: impl Fn(&Recorded) -> HttpResponse + Send + Sync + 'static,
    ) -> (
        Arc<FakeTransport>,
        ContentV2WorldUploader,
        Arc<UploadStatusTracker>,
    ) {
        let transport = Arc::new(FakeTransport::new(move |request| Ok(handler(request))));
        let client = Arc::new(
            RealmsClient::with_transport(
                RealmsSession::new("Steve", uuid::Uuid::nil(), "t"),
                Arc::clone(&transport) as Arc<dyn HttpTransport>,
                Environment::Production,
            )
            .with_feature_flags(Vec::new()),
        );
        let tracker = Arc::new(UploadStatusTracker::new());
        let uploader = ContentV2WorldUploader::new(
            client,
            Arc::clone(&tracker),
            Cancellation::new(),
            UploadRetry::new(FakeClock::at(0)),
        );
        (transport, uploader, tracker)
    }

    fn archive(dir: &TempDir, size: usize) -> std::path::PathBuf {
        let path = dir.0.join("w.tar.gz");
        fs::write(&path, vec![3; size]).unwrap();
        path
    }

    #[test]
    fn succeeds_through_processing() {
        let dir = TempDir::new("v2-ok");
        let (transport, uploader, tracker) = uploader(|request| {
            if request.url.ends_with("/upload") {
                HttpResponse::new(200, session_json(""))
            } else if request.url.contains("/complete") {
                HttpResponse::new(202, "")
            } else if request.url.starts_with("https://api.example/uploads/9") {
                HttpResponse::new(200, r#"{"result":{"status":"Completed"}}"#)
            } else {
                HttpResponse::new(201, "")
            }
        });
        uploader.upload(&archive(&dir, 11), 1, 2, "tar.gz").unwrap();
        assert_eq!(uploader.state(), UploadState::Succeeded);
        assert_eq!(tracker.phase(), UploadPhase::Processing);
        assert!(tracker.upload_status().upload_completed());
        uploader.join_cancel_request();
        let urls: Vec<String> = transport.requests().into_iter().map(|r| r.url).collect();
        // Session, three blocks, the list, complete, status; no cancel.
        assert_eq!(urls.len(), 7, "{urls:?}");
        assert!(!urls.iter().any(|url| url.contains("/cancel")));
    }

    #[test]
    fn failure_cancels_on_the_server() {
        let dir = TempDir::new("v2-fail");
        let (transport, uploader, _) = uploader(|request| {
            if request.url.ends_with("/upload") {
                HttpResponse::new(200, session_json(""))
            } else if request.method == HttpMethod::Put {
                HttpResponse::new(400, "")
            } else {
                HttpResponse::new(200, "")
            }
        });
        assert_eq!(
            uploader.upload(&archive(&dir, 5), 1, 2, "tar.gz"),
            Err(super::super::error::ContentV2Error::SingleUploadFailed.into())
        );
        assert_eq!(uploader.state(), UploadState::Failed);
        uploader.join_cancel_request();
        let last = transport.requests().pop().unwrap();
        assert_eq!(last.url, "https://api.example/uploads/9/cancel?x=y");
        assert_eq!(last.method, HttpMethod::Post);
    }

    #[test]
    fn cancel_wins() {
        let dir = TempDir::new("v2-cancel");
        let (transport, uploader, _) = uploader(|_| HttpResponse::new(200, session_json("")));
        uploader.cancel();
        assert_eq!(uploader.state(), UploadState::Canceled);
        assert_eq!(
            uploader.upload(&archive(&dir, 5), 1, 2, "tar.gz"),
            Err(RealmsUploadError::Canceled)
        );
        // No session was made, so nothing to cancel on the server.
        uploader.join_cancel_request();
        assert!(transport.requests().is_empty());
        uploader.cancel();
    }
}
