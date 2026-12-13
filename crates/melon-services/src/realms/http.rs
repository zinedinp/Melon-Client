//! The HTTP exchanges the Realms code makes (`Request`'s `HttpURLConnection`, `FileDownload`'s
//! and `UploadHttpClient`'s `HttpClient`), behind one blocking trait so tests can stand in.

use crate::client::USER_AGENT;
use std::fmt;
use std::io::Read;
use std::sync::Arc;
use std::time::Duration;

/// An HTTP method the Realms code uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HttpMethod {
    /// `GET`.
    Get,
    /// `HEAD`.
    Head,
    /// `POST`.
    Post,
    /// `PUT`.
    Put,
    /// `DELETE`.
    Delete,
}

impl HttpMethod {
    /// The method's name.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Head => "HEAD",
            Self::Post => "POST",
            Self::Put => "PUT",
            Self::Delete => "DELETE",
        }
    }
}

/// A request body.
pub enum RequestBody<'a> {
    /// No body.
    Empty,
    /// The bytes as they are.
    Bytes(Vec<u8>),
    /// A stream of exactly `length` bytes, sent with that `Content-Length`.
    Reader {
        /// The bytes.
        reader: &'a mut (dyn Read + Send),
        /// How many.
        length: u64,
    },
}

impl fmt::Debug for RequestBody<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("Empty"),
            Self::Bytes(bytes) => write!(f, "Bytes({} bytes)", bytes.len()),
            Self::Reader { length, .. } => write!(f, "Reader({length} bytes)"),
        }
    }
}

/// One HTTP request.
#[derive(Debug)]
pub struct HttpRequest<'a> {
    /// The method.
    pub method: HttpMethod,
    /// The absolute URL.
    pub url: String,
    /// Header names and values, in order.
    pub headers: Vec<(String, String)>,
    /// The body.
    pub body: RequestBody<'a>,
    /// `setConnectTimeout` / `connectTimeout`.
    pub connect_timeout: Option<Duration>,
    /// `setReadTimeout`: the most one read may wait.
    pub read_timeout: Option<Duration>,
    /// `HttpRequest.timeout`: the most the whole exchange may take.
    pub call_timeout: Option<Duration>,
    /// Whether redirects are followed (`setInstanceFollowRedirects`, `Redirect.NEVER`).
    pub follow_redirects: bool,
}

impl<'a> HttpRequest<'a> {
    /// A request without body, headers or timeouts that follows redirects.
    #[must_use]
    pub fn new(method: HttpMethod, url: impl Into<String>) -> Self {
        Self {
            method,
            url: url.into(),
            headers: Vec::new(),
            body: RequestBody::Empty,
            connect_timeout: None,
            read_timeout: None,
            call_timeout: None,
            follow_redirects: true,
        }
    }

    /// `setRequestProperty`: replaces a header of the same name (ignoring case).
    pub fn set_header(&mut self, name: &str, value: impl Into<String>) {
        self.headers
            .retain(|(existing, _)| !existing.eq_ignore_ascii_case(name));
        self.headers.push((name.to_owned(), value.into()));
    }

    /// A header's value (ignoring case).
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(existing, _)| existing.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    /// With this body.
    #[must_use]
    pub fn with_body(mut self, body: RequestBody<'a>) -> Self {
        self.body = body;
        self
    }
}

/// A response's status and headers, with the body still to read.
pub struct StreamingResponse {
    /// The status.
    pub status: u16,
    /// Header names (lowercase) and values.
    pub headers: Vec<(String, String)>,
    /// The body.
    pub body: Box<dyn Read + Send>,
}

impl fmt::Debug for StreamingResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StreamingResponse")
            .field("status", &self.status)
            .field("headers", &self.headers)
            .finish_non_exhaustive()
    }
}

/// A response read to its end.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpResponse {
    /// The status.
    pub status: u16,
    /// Header names (lowercase) and values.
    pub headers: Vec<(String, String)>,
    /// The body as UTF-8 (invalid sequences replaced).
    pub body: String,
}

fn find_header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(existing, _)| existing.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str())
}

impl StreamingResponse {
    /// `getHeaderField`: the first value of a header (ignoring case).
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&str> {
        find_header(&self.headers, name)
    }
}

impl HttpResponse {
    /// A response with this status and body and no headers.
    #[must_use]
    pub fn new(status: u16, body: impl Into<String>) -> Self {
        Self {
            status,
            headers: Vec::new(),
            body: body.into(),
        }
    }

    /// With one more header.
    #[must_use]
    pub fn with_header(mut self, name: &str, value: impl Into<String>) -> Self {
        self.headers.push((name.to_ascii_lowercase(), value.into()));
        self
    }

    /// `getHeaderField`: the first value of a header (ignoring case).
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&str> {
        find_header(&self.headers, name)
    }
}

/// Why no response came: vanilla's `IOException` (and `RealmsHttpException`) or a request the
/// client can't make (`IllegalArgumentException`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TransportError {
    /// No connection, a timeout, a broken stream: worth retrying.
    Io(String),
    /// A malformed URL or header: not worth retrying.
    InvalidRequest(String),
}

impl TransportError {
    /// The message.
    #[must_use]
    pub fn message(&self) -> &str {
        match self {
            Self::Io(message) | Self::InvalidRequest(message) => message,
        }
    }

    /// Whether it's [`Self::Io`] (`instanceof IOException`).
    #[must_use]
    pub fn is_io(&self) -> bool {
        matches!(self, Self::Io(_))
    }
}

impl fmt::Display for TransportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message())
    }
}

impl std::error::Error for TransportError {}

/// Blocking HTTP for the Realms code. [`UreqTransport`] is the real one.
pub trait HttpTransport: Send + Sync {
    /// Sends the request and returns the status and headers with the body unread.
    ///
    /// # Errors
    ///
    /// See [`TransportError`].
    fn open(&self, request: HttpRequest<'_>) -> Result<StreamingResponse, TransportError>;

    /// Sends the request and reads the whole body as text.
    ///
    /// # Errors
    ///
    /// See [`TransportError`]; a broken body is [`TransportError::Io`].
    fn send(&self, request: HttpRequest<'_>) -> Result<HttpResponse, TransportError> {
        let mut response = self.open(request)?;
        let mut bytes = Vec::new();
        response
            .body
            .read_to_end(&mut bytes)
            .map_err(|e| TransportError::Io(e.to_string()))?;
        Ok(HttpResponse {
            status: response.status,
            headers: response.headers,
            body: String::from_utf8_lossy(&bytes).into_owned(),
        })
    }
}

/// [`HttpTransport`] over one ureq agent with Melon's TLS setup and user agent. Statuses of
/// 400 and more are responses, not errors; there is no proxy (Melon has no proxy setting).
#[derive(Clone)]
pub struct UreqTransport {
    agent: ureq::Agent,
}

impl fmt::Debug for UreqTransport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UreqTransport").finish_non_exhaustive()
    }
}

impl Default for UreqTransport {
    fn default() -> Self {
        Self::new()
    }
}

impl UreqTransport {
    /// A transport with its own connection pool.
    #[must_use]
    pub fn new() -> Self {
        let config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .user_agent(USER_AGENT)
            .tls_config(melon_base::util::crypto::tls::ureq_config())
            .build();
        Self {
            agent: ureq::Agent::new_with_config(config),
        }
    }

    /// [`Self::new`] as a shared transport.
    #[must_use]
    pub fn shared() -> Arc<dyn HttpTransport> {
        Arc::new(Self::new())
    }
}

fn configure<B>(
    builder: ureq::RequestBuilder<B>,
    request: &HttpRequest<'_>,
) -> ureq::RequestBuilder<B> {
    let mut builder = builder
        .config()
        .timeout_connect(request.connect_timeout)
        .timeout_per_read(request.read_timeout)
        .timeout_per_call(request.call_timeout)
        .max_redirects(if request.follow_redirects { 10 } else { 0 })
        .build();
    for (name, value) in &request.headers {
        builder = builder.header(name.as_str(), value.as_str());
    }
    builder
}

fn transport_error(error: ureq::Error) -> TransportError {
    match error {
        ureq::Error::BadUri(message) => TransportError::InvalidRequest(message),
        ureq::Error::Http(error) => TransportError::InvalidRequest(error.to_string()),
        ureq::Error::InvalidProxyUrl => TransportError::InvalidRequest(error.to_string()),
        other => TransportError::Io(other.to_string()),
    }
}

impl HttpTransport for UreqTransport {
    fn open(&self, request: HttpRequest<'_>) -> Result<StreamingResponse, TransportError> {
        let url = request.url.as_str();
        let sent = match request.method {
            HttpMethod::Get => configure(self.agent.get(url), &request).call(),
            HttpMethod::Head => configure(self.agent.head(url), &request).call(),
            HttpMethod::Delete => configure(self.agent.delete(url), &request).call(),
            HttpMethod::Post | HttpMethod::Put => {
                let builder = if request.method == HttpMethod::Post {
                    self.agent.post(url)
                } else {
                    self.agent.put(url)
                };
                let builder = configure(builder, &request);
                match request.body {
                    RequestBody::Empty => builder.header("Content-Length", "0").send_empty(),
                    RequestBody::Bytes(bytes) => builder.send(bytes),
                    RequestBody::Reader { reader, length } => builder
                        .header("Content-Length", length.to_string())
                        .send(ureq::SendBody::from_reader(reader)),
                }
            }
        };
        let response = sent.map_err(transport_error)?;
        let (parts, body) = response.into_parts();
        let headers = parts
            .headers
            .iter()
            .filter_map(|(name, value)| {
                Some((
                    name.as_str().to_ascii_lowercase(),
                    value.to_str().ok()?.to_owned(),
                ))
            })
            .collect();
        Ok(StreamingResponse {
            status: parts.status.as_u16(),
            headers,
            body: Box::new(body.into_with_config().limit(u64::MAX).reader()),
        })
    }
}
