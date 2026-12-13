//! `AzureBlobUploader`: the archive `PUT` to the session's blob URL, whole or in blocks sent
//! in parallel and committed with a block list.

use super::error::{ContentV2Error, RealmsUploadError};
use super::retry::{MAX_ATTEMPTS, UploadRetry};
use super::session::{UploadPlan, UploadSession};
use super::session_client::{REQUEST_TIMEOUT, upload_request};
use super::status::UploadStatus;
use crate::realms::cancel::Cancellation;
use crate::realms::http::{HttpMethod, HttpRequest, HttpTransport, RequestBody};
use crate::realms::url::form_escape;
use miraculix::cast::Cast;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

/// `OCTET_STREAM`.
const OCTET_STREAM: &str = "application/octet-stream";
/// The most block uploads at once, whatever the session allows (vanilla's pool decides).
pub const MAX_PARALLEL_PUTS: u64 = 16;

/// `AzureBlobUploader.Block`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Block {
    pub(crate) id: String,
    pub(crate) offset: u64,
    pub(crate) length: u64,
}

/// The session's upload URL, renewed when due (`sessionSupplier`).
pub(crate) type SessionSupplier<'a> =
    &'a (dyn Fn() -> Result<UploadSession, RealmsUploadError> + Sync);

/// `AzureBlobUploader`.
pub(crate) struct AzureBlobUploader {
    transport: Arc<dyn HttpTransport>,
    retry: UploadRetry,
}

impl AzureBlobUploader {
    pub(crate) fn new(transport: Arc<dyn HttpTransport>, retry: UploadRetry) -> Self {
        Self { transport, retry }
    }

    /// `upload`: `before_block_commit` runs between the blocks and their list.
    pub(crate) fn upload(
        &self,
        plan: &UploadPlan,
        session: SessionSupplier<'_>,
        progress: &UploadStatus,
        cancel: &Cancellation,
        before_block_commit: &dyn Fn() -> Result<(), RealmsUploadError>,
    ) -> Result<(), RealmsUploadError> {
        if cancel.is_cancelled() {
            return Err(RealmsUploadError::Canceled);
        }
        progress.set_total_bytes(plan.file_size);
        progress.restart();
        if plan.uses_blocks() {
            self.upload_blocks(plan, session, progress, cancel, before_block_commit)
        } else {
            self.upload_single(plan, session, progress, cancel)
        }
    }

    fn upload_single(
        &self,
        plan: &UploadPlan,
        session: SessionSupplier<'_>,
        progress: &UploadStatus,
        cancel: &Cancellation,
    ) -> Result<(), RealmsUploadError> {
        let on_read = |read: u64| progress.on_progress(read);
        self.send_with_retry(
            &|| {
                open_segment(
                    &plan.archive,
                    0,
                    plan.file_size,
                    plan.file_size,
                    &on_read,
                    cancel,
                )
                .map(|segment| Box::new(segment) as Box<dyn Read + Send + '_>)
            },
            plan.file_size,
            &|| {
                let mut request = blob_request(&session()?.upload_url);
                request.set_header("x-ms-blob-type", "BlockBlob");
                Ok(request)
            },
            ContentV2Error::SingleUploadFailed,
            cancel,
        )?;
        progress.on_write(plan.file_size);
        Ok(())
    }

    fn upload_blocks(
        &self,
        plan: &UploadPlan,
        session: SessionSupplier<'_>,
        progress: &UploadStatus,
        cancel: &Cancellation,
        before_block_commit: &dyn Fn() -> Result<(), RealmsUploadError>,
    ) -> Result<(), RealmsUploadError> {
        let blocks = blocks(plan.file_size, plan.block_size)?;
        let next = AtomicUsize::new(0);
        let transferred = AtomicU64::new(0);
        // `blockCancellation`: stops the other workers when one fails, and with `cancel`.
        let block_cancel = cancel.child();
        let failure: Mutex<Option<RealmsUploadError>> = Mutex::new(None);
        let workers = plan
            .max_parallel_puts
            .min(MAX_PARALLEL_PUTS)
            .min(blocks.len().saturating_as::<u64>())
            .max(1);
        let worker = || {
            while let Some(block) = blocks.get(next.fetch_add(1, Ordering::Relaxed)) {
                let block_read = AtomicU64::new(0);
                let on_read = |read: u64| {
                    let previous = block_read.fetch_max(read, Ordering::Relaxed);
                    if read > previous {
                        progress.on_progress(
                            transferred.fetch_add(read - previous, Ordering::Relaxed) + read
                                - previous,
                        );
                    }
                };
                let result = self.send_with_retry(
                    &|| {
                        open_segment(
                            &plan.archive,
                            block.offset,
                            block.length,
                            plan.file_size,
                            &on_read,
                            &block_cancel,
                        )
                        .map(|segment| Box::new(segment) as Box<dyn Read + Send + '_>)
                    },
                    block.length,
                    &|| {
                        let url = append_query(
                            &session()?.upload_url,
                            &[("comp", "block"), ("blockid", &block.id)],
                        );
                        Ok(blob_request(&url))
                    },
                    ContentV2Error::BlockUploadFailed,
                    &block_cancel,
                );
                if let Err(error) = result {
                    if !block_cancel.is_cancelled() {
                        block_cancel.cancel();
                        *failure.lock().unwrap_or_else(PoisonError::into_inner) = Some(error);
                    }
                    return;
                }
            }
        };
        std::thread::scope(|scope| {
            let handles: Vec<_> = (1..workers)
                .filter_map(|index| {
                    std::thread::Builder::new()
                        .name(format!("Realms upload block {index}"))
                        .spawn_scoped(scope, worker)
                        .inspect_err(|error| {
                            melon_base::warn!("Could not start an upload worker: {error}");
                        })
                        .ok()
                })
                .collect();
            worker();
            for handle in handles {
                let _ = handle.join();
            }
        });
        block_cancel.cancel();
        if cancel.is_cancelled() {
            return Err(RealmsUploadError::Canceled);
        }
        if let Some(error) = failure.into_inner().unwrap_or_else(PoisonError::into_inner) {
            return Err(error);
        }
        progress.on_write(plan.file_size);
        if cancel.is_cancelled() {
            return Err(RealmsUploadError::Canceled);
        }
        before_block_commit()?;
        if cancel.is_cancelled() {
            return Err(RealmsUploadError::Canceled);
        }
        let list = block_list_xml(&blocks).into_bytes();
        self.send_with_retry(
            &|| Ok(Box::new(&list[..]) as Box<dyn Read + Send + '_>),
            list.len().saturating_as::<u64>(),
            &|| {
                let url = append_query(&session()?.upload_url, &[("comp", "blocklist")]);
                let mut request = upload_request(HttpMethod::Put, &url, REQUEST_TIMEOUT);
                request.set_header("Content-Type", "application/xml");
                request.set_header("x-ms-blob-content-type", OCTET_STREAM);
                Ok(request)
            },
            ContentV2Error::BlockListFailed,
            cancel,
        )
    }

    /// `sendWithRetry`: five tries; transient statuses and I/O failures are retried, any
    /// other failure is `error`.
    fn send_with_retry<'b>(
        &self,
        open_body: &dyn Fn() -> io::Result<Box<dyn Read + Send + 'b>>,
        body_length: u64,
        make_request: &dyn Fn() -> Result<HttpRequest<'static>, RealmsUploadError>,
        error: ContentV2Error,
        cancel: &Cancellation,
    ) -> Result<(), RealmsUploadError> {
        let canceled_or = |failure: RealmsUploadError| {
            if cancel.is_cancelled() {
                RealmsUploadError::Canceled
            } else {
                failure
            }
        };
        for attempt in 0..MAX_ATTEMPTS {
            if cancel.is_cancelled() {
                return Err(RealmsUploadError::Canceled);
            }
            let mut body = open_body().map_err(|_| canceled_or(error.into()))?;
            let request = make_request()?;
            if cancel.is_cancelled() {
                return Err(RealmsUploadError::Canceled);
            }
            let request = HttpRequest {
                body: RequestBody::Reader {
                    reader: &mut body,
                    length: body_length,
                },
                ..request
            };
            let mut retry_after = None;
            match self.transport.send(request) {
                Ok(response) => {
                    if cancel.is_cancelled() {
                        return Err(RealmsUploadError::Canceled);
                    }
                    let status = i32::from(response.status);
                    if UploadRetry::is_successful(status) {
                        return Ok(());
                    }
                    if !UploadRetry::is_transient(status) {
                        return Err(error.into());
                    }
                    retry_after = response.header("retry-after").map(str::to_owned);
                }
                Err(failure) => {
                    if cancel.is_cancelled() {
                        return Err(RealmsUploadError::Canceled);
                    }
                    if !failure.is_io() {
                        return Err(error.into());
                    }
                }
            }
            if attempt + 1 == MAX_ATTEMPTS {
                return Err(error.into());
            }
            self.retry.sleep(
                self.retry
                    .delay_from_header(retry_after.as_deref(), attempt),
                cancel,
            )?;
        }
        Err(error.into())
    }
}

/// `blobRequest`: a `PUT` of octets.
fn blob_request(url: &str) -> HttpRequest<'static> {
    let mut request = upload_request(HttpMethod::Put, url, REQUEST_TIMEOUT);
    request.set_header("Content-Type", OCTET_STREAM);
    request
}

/// `blocks`: `block_size` pieces, the last one shorter.
pub(crate) fn blocks(file_size: u64, block_size: u64) -> Result<Vec<Block>, RealmsUploadError> {
    if file_size == 0 || block_size == 0 {
        return Err(RealmsUploadError::failed(
            "Archive and block sizes must be positive",
        ));
    }
    let count = 1 + (file_size - 1) / block_size;
    if count > u64::from(i32::MAX.unsigned_abs()) {
        return Err(ContentV2Error::FileTooLarge.into());
    }
    let mut blocks = Vec::with_capacity(count.saturating_as::<usize>());
    let mut offset = 0;
    for number in 1..=count {
        let length = block_size.min(file_size - offset);
        blocks.push(Block {
            id: block_id(number),
            offset,
            length,
        });
        offset += length;
    }
    Ok(blocks)
}

/// `blockId`: `block-%06d` in unpadded URL-safe base64.
pub(crate) fn block_id(number: u64) -> String {
    melon_base::util::base64::encode(format!("block-{number:06}").as_bytes())
        .trim_end_matches('=')
        .replace('+', "-")
        .replace('/', "_")
}

/// `blockListXml`.
pub(crate) fn block_list_xml(blocks: &[Block]) -> String {
    let mut xml = String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?><BlockList>");
    for block in blocks {
        xml.push_str("<Latest>");
        xml.push_str(&block.id);
        xml.push_str("</Latest>");
    }
    xml.push_str("</BlockList>");
    xml
}

/// `appendQuery`: form-escaped parameters after `?` or `&`.
pub(crate) fn append_query(base: &str, parameters: &[(&str, &str)]) -> String {
    let query: Vec<String> = parameters
        .iter()
        .map(|(name, value)| format!("{}={}", form_escape(name), form_escape(value)))
        .collect();
    let separator = if base.contains('?') { '&' } else { '?' };
    format!("{base}{separator}{}", query.join("&"))
}

/// `openSegment`'s stream: `length` bytes from `offset`, counted into `on_read`, failing once
/// `cancel` is.
struct Segment<'a> {
    file: io::Take<File>,
    read: u64,
    on_read: &'a (dyn Fn(u64) + Sync),
    cancel: &'a Cancellation,
}

impl Read for Segment<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.cancel.is_cancelled() {
            return Err(io::Error::other("Realms upload cancelled"));
        }
        let read = self.file.read(buf)?;
        self.read += read.saturating_as::<u64>();
        (self.on_read)(self.read);
        Ok(read)
    }
}

/// `openSegment`: the archive must still be `expected_file_size` long.
fn open_segment<'a>(
    path: &Path,
    offset: u64,
    length: u64,
    expected_file_size: u64,
    on_read: &'a (dyn Fn(u64) + Sync),
    cancel: &'a Cancellation,
) -> io::Result<Segment<'a>> {
    if length == 0 || length > expected_file_size || offset > expected_file_size - length {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid archive range",
        ));
    }
    let mut file = File::open(path)?;
    if file.metadata()?.len() != expected_file_size {
        return Err(io::Error::other("Archive size changed during upload"));
    }
    file.seek(SeekFrom::Start(offset))?;
    Ok(Segment {
        file: file.take(length),
        read: 0,
        on_read,
        cancel,
    })
}

#[cfg(test)]
mod tests {
    use super::super::retry::testing::FakeClock;
    use super::*;
    use crate::realms::http::{HttpResponse, TransportError};
    use crate::realms::testing::{FakeTransport, TempDir};
    use std::collections::BTreeMap;
    use std::fs;
    use std::time::Duration;

    fn session() -> UploadSession {
        UploadSession::parse_create_response(&super::super::session::tests::session_json(""), false)
            .unwrap()
    }

    fn uploader(transport: &Arc<FakeTransport>) -> (AzureBlobUploader, Arc<FakeClock>) {
        let clock = FakeClock::at(0);
        (
            AzureBlobUploader::new(
                Arc::clone(transport) as Arc<dyn HttpTransport>,
                UploadRetry::new(Arc::clone(&clock) as _),
            ),
            clock,
        )
    }

    #[test]
    fn block_ids_and_list() {
        assert_eq!(block_id(1), "YmxvY2stMDAwMDAx");
        let blocks = blocks(10, 4).unwrap();
        assert_eq!(
            blocks
                .iter()
                .map(|b| (b.offset, b.length))
                .collect::<Vec<_>>(),
            [(0, 4), (4, 4), (8, 2)]
        );
        assert_eq!(
            block_list_xml(&blocks[..1]),
            "<?xml version=\"1.0\" encoding=\"utf-8\"?><BlockList><Latest>YmxvY2stMDAwMDAx</Latest></BlockList>"
        );
        assert!(super::blocks(0, 4).is_err());
        assert_eq!(
            append_query(
                "https://b/c?sig=a%2Fb",
                &[("comp", "block"), ("blockid", "a=b c")]
            ),
            "https://b/c?sig=a%2Fb&comp=block&blockid=a%3Db+c"
        );
        assert_eq!(
            append_query("https://b/c", &[("comp", "blocklist")]),
            "https://b/c?comp=blocklist"
        );
    }

    #[test]
    fn single_put_with_retry() {
        let dir = TempDir::new("azure-single");
        let archive = dir.0.join("w.tar.gz");
        fs::write(&archive, b"0123456789").unwrap();
        let calls = AtomicUsize::new(0);
        let transport = Arc::new(FakeTransport::new(move |request| {
            assert_eq!(request.body, b"0123456789");
            Ok(match calls.fetch_add(1, Ordering::SeqCst) {
                0 => HttpResponse::new(503, "").with_header("Retry-After", "2"),
                _ => HttpResponse::new(201, ""),
            })
        }));
        let (uploader, clock) = uploader(&transport);
        let plan = UploadPlan {
            archive,
            file_size: 10,
            block_size: 0,
            max_parallel_puts: 1,
        };
        let progress = UploadStatus::new();
        let session = session();
        uploader
            .upload(
                &plan,
                &|| Ok(session.clone()),
                &progress,
                &Cancellation::new(),
                &|| Ok(()),
            )
            .unwrap();
        assert_eq!(clock.slept(), Duration::from_secs(2));
        assert!(progress.upload_completed());
        let requests = transport.requests();
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[1].method, HttpMethod::Put);
        assert_eq!(requests[1].url, "https://blob.example/c/w?sig=1");
        assert_eq!(requests[1].header("x-ms-blob-type"), Some("BlockBlob"));
        assert_eq!(requests[1].header("Content-Type"), Some(OCTET_STREAM));
        assert_eq!(requests[1].call_timeout, Some(REQUEST_TIMEOUT));
    }

    #[test]
    fn parallel_blocks_then_list() {
        let dir = TempDir::new("azure-blocks");
        let archive = dir.0.join("w.tar.gz");
        let data: Vec<u8> = (0..=255u8).cycle().take(1000).collect();
        fs::write(&archive, &data).unwrap();
        let transport = Arc::new(FakeTransport::new(|_| Ok(HttpResponse::new(201, ""))));
        let (uploader, _) = uploader(&transport);
        let plan = UploadPlan {
            archive,
            file_size: 1000,
            block_size: 300,
            max_parallel_puts: 3,
        };
        let progress = UploadStatus::new();
        let session = session();
        let committed = AtomicUsize::new(0);
        uploader
            .upload(
                &plan,
                &|| Ok(session.clone()),
                &progress,
                &Cancellation::new(),
                &|| {
                    committed.fetch_add(1, Ordering::SeqCst);
                    Ok(())
                },
            )
            .unwrap();
        assert_eq!(committed.load(Ordering::SeqCst), 1);
        assert_eq!(progress.bytes_transferred(), 1000);
        let requests = transport.requests();
        assert_eq!(requests.len(), 5);
        let mut received = BTreeMap::new();
        for request in &requests[..4] {
            let id = request.url.rsplit("blockid=").next().unwrap().to_owned();
            received.insert(id, request.body.clone());
        }
        let ids: Vec<String> = (1..=4).map(block_id).collect();
        let joined: Vec<u8> = ids.iter().flat_map(|id| received[id].clone()).collect();
        assert_eq!(joined, data);
        let list = &requests[4];
        assert!(list.url.ends_with("&comp=blocklist"));
        assert_eq!(list.header("Content-Type"), Some("application/xml"));
        assert!(list.body_text().contains(&ids[3]));
    }

    #[test]
    fn failures() {
        let dir = TempDir::new("azure-fail");
        let archive = dir.0.join("w.tar.gz");
        fs::write(&archive, [1; 100]).unwrap();
        let plan = UploadPlan {
            archive: archive.clone(),
            file_size: 100,
            block_size: 10,
            max_parallel_puts: 4,
        };
        let session = session();
        let progress = UploadStatus::new();

        let rejected = Arc::new(FakeTransport::new(|_| Ok(HttpResponse::new(403, ""))));
        assert_eq!(
            uploader(&rejected).0.upload(
                &plan,
                &|| Ok(session.clone()),
                &progress,
                &Cancellation::new(),
                &|| Ok(())
            ),
            Err(ContentV2Error::BlockUploadFailed.into())
        );

        let flaky = Arc::new(FakeTransport::new(|_| {
            Err(TransportError::Io("reset".to_owned()))
        }));
        let (flaky_uploader, clock) = uploader(&flaky);
        let single = UploadPlan {
            block_size: 0,
            ..plan.clone()
        };
        assert_eq!(
            flaky_uploader.upload(
                &single,
                &|| Ok(session.clone()),
                &progress,
                &Cancellation::new(),
                &|| Ok(())
            ),
            Err(ContentV2Error::SingleUploadFailed.into())
        );
        assert_eq!(flaky.requests().len(), 5);
        assert_eq!(clock.slept(), Duration::from_secs(15));

        // The archive changed size under the plan.
        let changed = UploadPlan {
            file_size: 99,
            ..single.clone()
        };
        let ok = Arc::new(FakeTransport::ok(""));
        assert_eq!(
            uploader(&ok).0.upload(
                &changed,
                &|| Ok(session.clone()),
                &progress,
                &Cancellation::new(),
                &|| Ok(())
            ),
            Err(ContentV2Error::SingleUploadFailed.into())
        );

        let cancel = Cancellation::new();
        cancel.cancel();
        assert_eq!(
            uploader(&ok)
                .0
                .upload(&plan, &|| Ok(session.clone()), &progress, &cancel, &|| Ok(
                    ()
                )),
            Err(RealmsUploadError::Canceled)
        );
        // A renewal failure surfaces as it is.
        assert_eq!(
            uploader(&ok).0.upload(
                &single,
                &|| Err(ContentV2Error::RenewFailed.into()),
                &progress,
                &Cancellation::new(),
                &|| Ok(())
            ),
            Err(ContentV2Error::RenewFailed.into())
        );
    }
}
