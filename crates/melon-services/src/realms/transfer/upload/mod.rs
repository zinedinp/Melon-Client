//! `RealmsWorldUpload` (`client.worldupload`) and `FileUpload`: a world packed and uploaded
//! into a Realm's slot, by the v1 upload endpoint or, with the `v2upload` feature flag, by a
//! `ContentV2` session and Azure blob `PUT`s.
//!
//! Vanilla's `SocksUploadHttpClient` (uploads through a SOCKS proxy from `RealmsClientConfig`)
//! isn't ported: Melon has no proxy setting, so uploads always go direct.

mod azure;
mod content_v2;
mod error;
mod legacy;
mod packer;
mod retry;
mod session;
mod session_client;
mod status;

pub use azure::MAX_PARALLEL_PUTS;
pub use content_v2::{ContentV2WorldUploader, UploadState};
pub use error::{ContentV2Error, RealmsUploadError};
pub use legacy::{FileUpload, UploadResult};
pub use packer::{WORLD_FOLDER_NAME, pack};
pub use retry::{SystemClock, UploadClock};
pub use session::{UploadPlan, UploadSession};
pub use status::{UploadPhase, UploadStatus, UploadStatusTracker};

use crate::realms::cancel::Cancellation;
use crate::realms::client::RealmsClient;
use crate::realms::dto::{RealmsSlot, UploadInfo};
use crate::realms::error::RealmsServiceError;
use crate::realms::token_cache;
use retry::UploadRetry;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

/// `UPLOAD_RETRIES`: how often `requestUploadInfo` is asked before giving up.
pub const UPLOAD_RETRIES: u32 = 20;
/// `LEGACY_SIZE_LIMIT`: 5 GiB, for the v1 endpoint; a v2 session names its own limit.
pub const LEGACY_SIZE_LIMIT: u64 = 5_368_709_120;
/// The archive format both paths send.
pub const ARCHIVE_FORMAT: &str = "tar.gz";

/// `RealmsWorldUpload`: one upload of `world_folder` into `slot` of `realm_id`.
///
/// Run [`Self::pack_and_upload`] on a worker thread; the screen reads [`Self::tracker`] each
/// frame and may call [`Self::cancel`] from its own thread.
pub struct RealmsWorldUpload {
    client: Arc<RealmsClient>,
    world_folder: PathBuf,
    slot: RealmsSlot,
    realm_id: i64,
    tracker: Arc<UploadStatusTracker>,
    allow_content_v2: bool,
    cancellation: Cancellation,
    content_v2: Mutex<Option<Arc<ContentV2WorldUploader>>>,
    retry: UploadRetry,
}

impl fmt::Debug for RealmsWorldUpload {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RealmsWorldUpload")
            .field("world_folder", &self.world_folder)
            .field("realm_id", &self.realm_id)
            .field("slot_id", &self.slot.slot_id)
            .finish_non_exhaustive()
    }
}

impl RealmsWorldUpload {
    /// `new RealmsWorldUpload(worldFolder, realmsSlot, user, realmId, statusCallback,
    /// allowContentV2Upload)`; the user is the client's session.
    #[must_use]
    pub fn new(
        client: Arc<RealmsClient>,
        world_folder: impl Into<PathBuf>,
        slot: RealmsSlot,
        realm_id: i64,
        tracker: Arc<UploadStatusTracker>,
        allow_content_v2: bool,
    ) -> Self {
        Self::with_clock(
            client,
            world_folder,
            slot,
            realm_id,
            tracker,
            allow_content_v2,
            Arc::new(SystemClock),
        )
    }

    /// The same with another clock for the retry waits.
    #[must_use]
    pub fn with_clock(
        client: Arc<RealmsClient>,
        world_folder: impl Into<PathBuf>,
        slot: RealmsSlot,
        realm_id: i64,
        tracker: Arc<UploadStatusTracker>,
        allow_content_v2: bool,
        clock: Arc<dyn UploadClock>,
    ) -> Self {
        Self {
            client,
            world_folder: world_folder.into(),
            slot,
            realm_id,
            tracker,
            allow_content_v2,
            cancellation: Cancellation::new(),
            content_v2: Mutex::new(None),
            retry: UploadRetry::new(clock),
        }
    }

    /// The progress the screen shows.
    #[must_use]
    pub fn tracker(&self) -> &Arc<UploadStatusTracker> {
        &self.tracker
    }

    /// The upload's cancel token.
    #[must_use]
    pub fn cancellation(&self) -> &Cancellation {
        &self.cancellation
    }

    /// `packAndUpload`: packs the world, uploads it (v2 when it is allowed and the `v2upload` flag is on), then
    /// `updateSlot`s the slot's options and settings. The archive is always deleted. Blocks.
    ///
    /// # Errors
    /// See [`RealmsUploadError`]; a Realms call's error is
    /// [`RealmsUploadError::Failed`] with its message.
    pub fn pack_and_upload(&self) -> Result<(), RealmsUploadError> {
        let mut archive: Option<PathBuf> = None;
        let result = self.pack_and_upload_into(&mut archive);
        if let Some(archive) = archive
            && let Err(error) = fs::remove_file(&archive)
        {
            melon_base::warn!(
                "Could not delete upload archive {}: {error}",
                archive.display()
            );
        }
        result
    }

    fn pack_and_upload_into(&self, archive: &mut Option<PathBuf>) -> Result<(), RealmsUploadError> {
        self.check_cancelled()?;
        let use_content_v2 = self.allow_content_v2 && self.client.is_content_v2_upload_enabled();
        let limit = if use_content_v2 {
            u64::MAX
        } else {
            LEGACY_SIZE_LIMIT
        };
        let packed = archive.insert(pack(&self.world_folder, limit, &self.cancellation)?);
        self.check_cancelled()?;
        if use_content_v2 {
            self.upload_content_v2(packed)?;
        } else {
            let info = self.request_upload_info_with_retries()?;
            self.upload_legacy(packed, &info)?;
        }
        self.client
            .update_slot(
                self.realm_id,
                self.slot.slot_id,
                &self.slot.options,
                &self.slot.settings,
            )
            .map_err(service_failure)
    }

    /// `cancel`: through the v2 uploader while it runs (it also tells the server).
    pub fn cancel(&self) {
        let uploader = self
            .content_v2
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        match uploader {
            Some(uploader) => uploader.cancel(),
            None => {
                self.cancellation.cancel();
            }
        }
    }

    fn check_cancelled(&self) -> Result<(), RealmsUploadError> {
        if self.cancellation.is_cancelled() {
            Err(RealmsUploadError::Canceled)
        } else {
            Ok(())
        }
    }

    fn upload_content_v2(&self, archive: &Path) -> Result<(), RealmsUploadError> {
        let uploader = Arc::new(ContentV2WorldUploader::new(
            Arc::clone(&self.client),
            Arc::clone(&self.tracker),
            self.cancellation.clone(),
            self.retry.clone(),
        ));
        *self
            .content_v2
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(Arc::clone(&uploader));
        let result = uploader.upload(archive, self.realm_id, self.slot.slot_id, ARCHIVE_FORMAT);
        *self
            .content_v2
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
        result
    }

    fn upload_legacy(&self, archive: &Path, info: &UploadInfo) -> Result<(), RealmsUploadError> {
        self.tracker.set_uploading();
        let session = self.client.session();
        let session_id = session.session_id();
        let upload = FileUpload {
            file: archive,
            realm_id: self.realm_id,
            slot_id: self.slot.slot_id,
            upload_info: info,
            session_id: &session_id,
            username: &session.name,
            client_version: &self.client.version().name,
            world_version: &self.slot.options.version,
        };
        let transport = self.client.transport();
        let result = upload.upload(
            transport.as_ref(),
            self.tracker.upload_status(),
            &self.retry,
            &self.cancellation,
        )?;
        if let Some(message) = result.simplified_error_message() {
            return Err(RealmsUploadError::failed(message));
        }
        token_cache::invalidate(self.realm_id);
        Ok(())
    }

    /// `requestUploadInfoWithRetries`: up to 20 asks, waiting out retry calls; the world must
    /// be closed.
    fn request_upload_info_with_retries(&self) -> Result<UploadInfo, RealmsUploadError> {
        for _ in 0..UPLOAD_RETRIES {
            self.check_cancelled()?;
            match self.client.request_upload_info(self.realm_id) {
                Ok(info) => {
                    self.check_cancelled()?;
                    if let Some(info) = info {
                        if !info.world_closed {
                            return Err(RealmsUploadError::WorldNotClosed);
                        }
                        return Ok(info);
                    }
                }
                Err(error) if error.is_retry_call() => {
                    let delay = error.retry_delay().unwrap_or(Duration::ZERO);
                    self.retry.sleep(delay, &self.cancellation)?;
                }
                Err(error) => return Err(service_failure(error)),
            }
        }
        Err(RealmsUploadError::WorldNotClosed)
    }
}

/// `catch (RealmsServiceException e)`: the error's message.
#[allow(clippy::needless_pass_by_value)] // Used as `map_err(service_failure)`.
fn service_failure(error: RealmsServiceError) -> RealmsUploadError {
    RealmsUploadError::Failed(error.error.error_message())
}

#[cfg(test)]
mod tests {
    use super::retry::testing::FakeClock;
    use super::*;
    use crate::realms::client::{Environment, RealmsSession};
    use crate::realms::dto::RealmsSlot;
    use crate::realms::http::{HttpMethod, HttpResponse, HttpTransport};
    use crate::realms::testing::{FakeTransport, Recorded, TempDir};
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn world(dir: &TempDir) -> PathBuf {
        let world = dir.0.join("world");
        fs::create_dir_all(&world).unwrap();
        fs::write(world.join("level.dat"), b"level").unwrap();
        world
    }

    fn upload(
        dir: &TempDir,
        flags: Vec<String>,
        allow_content_v2: bool,
        handler: impl Fn(&Recorded) -> HttpResponse + Send + Sync + 'static,
    ) -> (Arc<FakeTransport>, RealmsWorldUpload) {
        let transport = Arc::new(FakeTransport::new(move |request| Ok(handler(request))));
        let client = Arc::new(
            RealmsClient::with_transport(
                RealmsSession::new("Steve", uuid::Uuid::nil(), "t"),
                Arc::clone(&transport) as Arc<dyn HttpTransport>,
                Environment::Production,
            )
            .with_feature_flags(flags),
        );
        let upload = RealmsWorldUpload::with_clock(
            client,
            world(dir),
            RealmsSlot::defaults(1),
            42,
            Arc::new(UploadStatusTracker::new()),
            allow_content_v2,
            FakeClock::at(0),
        );
        (transport, upload)
    }

    #[test]
    fn legacy_upload_waits_for_upload_info() {
        let dir = TempDir::new("world-upload-v1");
        let asks = AtomicUsize::new(0);
        let (transport, upload) = upload(&dir, Vec::new(), true, move |request| {
            if request.url.ends_with("/backups/upload") {
                match asks.fetch_add(1, Ordering::SeqCst) {
                    0 => HttpResponse::new(503, ""),
                    _ => HttpResponse::new(
                        200,
                        r#"{"worldClosed":true,"token":"up","uploadEndpoint":"upload.example","port":1234}"#,
                    ),
                }
            } else {
                HttpResponse::new(200, "")
            }
        });
        upload.pack_and_upload().unwrap();
        let requests = transport.requests();
        let upload_request = requests
            .iter()
            .find(|request| {
                request
                    .url
                    .starts_with("http://upload.example:1234/upload/42/1")
            })
            .unwrap();
        assert!(
            upload_request
                .header("Cookie")
                .unwrap()
                .contains(";token=up;")
        );
        let slot = requests.last().unwrap();
        assert_eq!(slot.method, HttpMethod::Post);
        assert!(slot.url.ends_with("/worlds/42/slot/1"), "{}", slot.url);
        assert_eq!(upload.tracker().phase(), UploadPhase::Uploading);
    }

    #[test]
    fn legacy_failures() {
        let dir = TempDir::new("world-upload-v1-fail");
        let (_, open) = upload(&dir, Vec::new(), true, |_| {
            HttpResponse::new(200, r#"{"worldClosed":false,"uploadEndpoint":"u"}"#)
        });
        assert_eq!(
            open.pack_and_upload(),
            Err(RealmsUploadError::WorldNotClosed)
        );

        let (_, rejected) = upload(&dir, Vec::new(), true, |request| {
            if request.url.ends_with("/backups/upload") {
                HttpResponse::new(200, r#"{"worldClosed":true,"uploadEndpoint":"u"}"#)
            } else {
                HttpResponse::new(500, "")
            }
        });
        assert_eq!(
            rejected.pack_and_upload(),
            Err(RealmsUploadError::failed("500"))
        );

        let (transport, cancelled) = upload(&dir, Vec::new(), true, |_| HttpResponse::new(200, ""));
        cancelled.cancel();
        assert_eq!(
            cancelled.pack_and_upload(),
            Err(RealmsUploadError::Canceled)
        );
        assert!(transport.requests().is_empty());
    }

    #[test]
    fn content_v2_upload() {
        let dir = TempDir::new("world-upload-v2");
        let (transport, upload) = upload(&dir, vec!["v2upload".to_owned()], true, |request| {
            if request.url.ends_with("/slots/1/upload") {
                HttpResponse::new(
                    200,
                    super::session::tests::session_json_sized(1_000_000, ""),
                )
            } else if request.url.contains("/complete") {
                HttpResponse::new(200, "")
            } else if request.url.starts_with("https://api.example/uploads/9") {
                HttpResponse::new(200, r#"{"result":{"status":"Completed"}}"#)
            } else {
                HttpResponse::new(201, "")
            }
        });
        upload.pack_and_upload().unwrap();
        let requests = transport.requests();
        assert!(
            requests
                .iter()
                .any(|request| request.method == HttpMethod::Put
                    && request.header("x-ms-blob-type") == Some("BlockBlob"))
        );
        assert!(requests.last().unwrap().url.ends_with("/worlds/42/slot/1"));
        assert!(
            !requests
                .iter()
                .any(|request| request.url.ends_with("/backups/upload"))
        );
    }

    #[test]
    fn a_new_world_never_goes_through_content_v2() {
        let dir = TempDir::new("world-upload-create");
        let (transport, upload) = upload(&dir, vec!["v2upload".to_owned()], false, |request| {
            if request.url.ends_with("/backups/upload") {
                HttpResponse::new(200, r#"{"worldClosed":true,"uploadEndpoint":"u"}"#)
            } else {
                HttpResponse::new(200, "")
            }
        });
        upload.pack_and_upload().unwrap();
        assert!(
            !transport
                .requests()
                .iter()
                .any(|request| request.url.ends_with("/slots/1/upload"))
        );
    }
}
