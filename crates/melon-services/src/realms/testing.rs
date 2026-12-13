//! A scripted [`HttpTransport`] for the tests: no network.

use super::http::{
    HttpMethod, HttpRequest, HttpResponse, HttpTransport, RequestBody, StreamingResponse,
    TransportError,
};
use std::io::{Cursor, Read};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

/// A request as the fake saw it, the body read in full.
#[derive(Clone, Debug)]
pub(crate) struct Recorded {
    pub(crate) method: HttpMethod,
    pub(crate) url: String,
    pub(crate) headers: Vec<(String, String)>,
    pub(crate) body: Vec<u8>,
    pub(crate) follow_redirects: bool,
    pub(crate) connect_timeout: Option<Duration>,
    pub(crate) read_timeout: Option<Duration>,
    pub(crate) call_timeout: Option<Duration>,
}

impl Recorded {
    pub(crate) fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(existing, _)| existing.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    pub(crate) fn body_text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

/// A response with a binary body.
pub(crate) struct FakeResponse {
    pub(crate) status: u16,
    pub(crate) headers: Vec<(String, String)>,
    pub(crate) body: Vec<u8>,
}

impl From<HttpResponse> for FakeResponse {
    fn from(response: HttpResponse) -> Self {
        Self {
            status: response.status,
            headers: response.headers,
            body: response.body.into_bytes(),
        }
    }
}

type Handler = Box<dyn Fn(&Recorded) -> Result<FakeResponse, TransportError> + Send + Sync>;

/// Answers every request with its handler and records it.
pub(crate) struct FakeTransport {
    handler: Handler,
    pub(crate) requests: Mutex<Vec<Recorded>>,
}

impl FakeTransport {
    pub(crate) fn new(
        handler: impl Fn(&Recorded) -> Result<HttpResponse, TransportError> + Send + Sync + 'static,
    ) -> Self {
        Self::binary(move |request| handler(request).map(FakeResponse::from))
    }

    pub(crate) fn binary(
        handler: impl Fn(&Recorded) -> Result<FakeResponse, TransportError> + Send + Sync + 'static,
    ) -> Self {
        Self {
            handler: Box::new(handler),
            requests: Mutex::new(Vec::new()),
        }
    }

    /// Answers `200` with `body` to everything.
    pub(crate) fn ok(body: &'static str) -> Self {
        Self::new(move |_| Ok(HttpResponse::new(200, body)))
    }

    pub(crate) fn requests(&self) -> Vec<Recorded> {
        self.requests
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl HttpTransport for FakeTransport {
    fn open(&self, request: HttpRequest<'_>) -> Result<StreamingResponse, TransportError> {
        let body = match request.body {
            RequestBody::Empty => Vec::new(),
            RequestBody::Bytes(bytes) => bytes,
            RequestBody::Reader { reader, length } => {
                let mut bytes = Vec::new();
                reader
                    .take(length)
                    .read_to_end(&mut bytes)
                    .map_err(|e| TransportError::Io(e.to_string()))?;
                bytes
            }
        };
        let recorded = Recorded {
            method: request.method,
            url: request.url,
            headers: request.headers,
            body,
            follow_redirects: request.follow_redirects,
            connect_timeout: request.connect_timeout,
            read_timeout: request.read_timeout,
            call_timeout: request.call_timeout,
        };
        let response = (self.handler)(&recorded);
        self.requests
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(recorded);
        let response = response?;
        Ok(StreamingResponse {
            status: response.status,
            headers: response.headers,
            body: Box::new(Cursor::new(response.body)),
        })
    }
}

/// A fresh directory under the system temp dir, removed on drop.
pub(crate) struct TempDir(pub(crate) std::path::PathBuf);

impl TempDir {
    pub(crate) fn new(name: &str) -> Self {
        use std::sync::atomic::{AtomicU32, Ordering};
        static COUNTER: AtomicU32 = AtomicU32::new(0);
        let path = std::env::temp_dir().join(format!(
            "melon-realms-{name}-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
