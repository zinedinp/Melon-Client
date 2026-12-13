//! authlib's `MinecraftClient`: the services' blocking JSON-over-HTTP calls.

use crate::error::{ClientError, ErrorResponse, HttpError};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::fmt;
use std::time::Duration;
use ureq::http::Response;
use ureq::typestate::{WithBody, WithoutBody};
use ureq::{Body, RequestBuilder};

/// `MinecraftClient.CONNECT_TIMEOUT_MS`.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// `MinecraftClient.READ_TIMEOUT_MS`: per read, as `HttpURLConnection.setReadTimeout`.
pub const READ_TIMEOUT: Duration = Duration::from_secs(5);

pub(crate) const USER_AGENT: &str = concat!(
    "Melon/",
    env!("CARGO_PKG_VERSION"),
    " (https://github.com/zinedinp/Melon-Client)"
);
const HTTP_NOT_MODIFIED: u16 = 304;
const JSON_CONTENT_TYPE: &str = "application/json; charset=utf-8";

/// `MinecraftClient.ServiceResponse`: the body (`None` on 304 or an empty body), `ETag`, `Retry-After`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServiceResponse<T> {
    /// The parsed body; `None` when not modified or empty.
    pub body: Option<T>,
    /// The response's `ETag`; on 304 the one sent.
    pub etag: Option<String>,
    /// `Retry-After` in whole seconds, when positive.
    pub retry_after: Option<Duration>,
}

/// `MinecraftClient`: an optional bearer token over one connection pool.
#[derive(Clone)]
pub struct MinecraftClient {
    agent: ureq::Agent,
    access_token: Option<String>,
}

impl fmt::Debug for MinecraftClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MinecraftClient")
            .field("authenticated", &self.access_token.is_some())
            .finish_non_exhaustive()
    }
}

/// An HTTP method, with its JSON body where it has one.
enum Method {
    Get,
    Delete,
    Post(Vec<u8>),
    Put(Vec<u8>),
}

impl Method {
    fn name(&self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Delete => "DELETE",
            Self::Post(_) => "POST",
            Self::Put(_) => "PUT",
        }
    }
}

/// A finished exchange before its body is parsed.
struct Exchange {
    /// `None` for 304.
    text: Option<String>,
    etag: Option<String>,
    retry_after: Option<Duration>,
}

impl MinecraftClient {
    /// `new MinecraftClient(accessToken, proxy)`: sends `Authorization: Bearer <token>`.
    #[must_use]
    pub fn new(access_token: impl Into<String>) -> Self {
        Self::with_token(Some(access_token.into()))
    }

    /// `MinecraftClient.unauthenticated`.
    #[must_use]
    pub fn unauthenticated() -> Self {
        Self::with_token(None)
    }

    fn with_token(access_token: Option<String>) -> Self {
        let config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_connect(Some(CONNECT_TIMEOUT))
            .timeout_per_read(Some(READ_TIMEOUT))
            .user_agent(USER_AGENT)
            .tls_config(melon_base::util::crypto::tls::ureq_config())
            .build();
        Self {
            agent: ureq::Agent::new_with_config(config),
            access_token,
        }
    }

    /// `get`.
    ///
    /// # Errors
    ///
    /// See [`ClientError`].
    pub fn get<T: DeserializeOwned>(&self, url: &str) -> Result<Option<T>, ClientError> {
        Ok(self.get_with_etag(url, None)?.body)
    }

    /// `getWithEtag`: sends `If-None-Match` with `cached_etag`.
    ///
    /// # Errors
    ///
    /// See [`ClientError`].
    pub fn get_with_etag<T: DeserializeOwned>(
        &self,
        url: &str,
        cached_etag: Option<&str>,
    ) -> Result<ServiceResponse<T>, ClientError> {
        decode(self.exchange(Method::Get, url, cached_etag)?)
    }

    /// `post(url, responseClass)`: an empty JSON-typed body.
    ///
    /// # Errors
    ///
    /// See [`ClientError`].
    pub fn post_empty<T: DeserializeOwned>(&self, url: &str) -> Result<Option<T>, ClientError> {
        let exchange = self.exchange(Method::Post(Vec::new()), url, None)?;
        Ok(decode(exchange)?.body)
    }

    /// `post(url, body, responseClass)`.
    ///
    /// # Errors
    ///
    /// See [`ClientError`].
    pub fn post<B: Serialize, T: DeserializeOwned>(
        &self,
        url: &str,
        body: &B,
    ) -> Result<Option<T>, ClientError> {
        Ok(self.post_with_etag(url, body, None)?.body)
    }

    /// `post(url, body, Void.class)`: the answer's body is not read as JSON.
    ///
    /// # Errors
    ///
    /// See [`ClientError`].
    pub fn post_ignoring_response<B: Serialize>(
        &self,
        url: &str,
        body: &B,
    ) -> Result<(), ClientError> {
        self.exchange(Method::Post(serialize(body)?), url, None)
            .map(drop)
    }

    /// `postWithEtag`.
    ///
    /// # Errors
    ///
    /// See [`ClientError`].
    pub fn post_with_etag<B: Serialize, T: DeserializeOwned>(
        &self,
        url: &str,
        body: &B,
        cached_etag: Option<&str>,
    ) -> Result<ServiceResponse<T>, ClientError> {
        let exchange = self.exchange(Method::Post(serialize(body)?), url, cached_etag)?;
        decode(exchange)
    }

    /// `put`.
    ///
    /// # Errors
    ///
    /// See [`ClientError`].
    pub fn put<B: Serialize, T: DeserializeOwned>(
        &self,
        url: &str,
        body: &B,
    ) -> Result<Option<T>, ClientError> {
        let exchange = self.exchange(Method::Put(serialize(body)?), url, None)?;
        Ok(decode(exchange)?.body)
    }

    /// `delete`.
    ///
    /// # Errors
    ///
    /// See [`ClientError`].
    pub fn delete<T: DeserializeOwned>(&self, url: &str) -> Result<Option<T>, ClientError> {
        Ok(decode(self.exchange(Method::Delete, url, None)?)?.body)
    }

    /// `prepareRequest` + `withBody` + `readServiceResponse` up to the body text.
    fn exchange(
        &self,
        method: Method,
        url: &str,
        cached_etag: Option<&str>,
    ) -> Result<Exchange, ClientError> {
        let name = method.name();
        let sent = match method {
            Method::Get => self
                .prepare::<WithoutBody>(self.agent.get(url), cached_etag)
                .call(),
            Method::Delete => self
                .prepare::<WithoutBody>(self.agent.delete(url), cached_etag)
                .call(),
            Method::Post(body) => self.send(self.agent.post(url), body, cached_etag),
            Method::Put(body) => self.send(self.agent.put(url), body, cached_etag),
        };
        let response = sent.map_err(|error| {
            ClientError::ServiceUnavailable(format!("Failed to {name} {url} due to {error}"))
        })?;
        read_response(url, response, cached_etag)
    }

    /// `withBody`: a JSON body.
    fn send(
        &self,
        request: RequestBuilder<WithBody>,
        body: Vec<u8>,
        cached_etag: Option<&str>,
    ) -> Result<Response<Body>, ureq::Error> {
        self.prepare(request, cached_etag)
            .header("Content-Type", JSON_CONTENT_TYPE)
            .send(body)
    }

    fn prepare<B>(
        &self,
        request: RequestBuilder<B>,
        cached_etag: Option<&str>,
    ) -> RequestBuilder<B> {
        let request = match &self.access_token {
            Some(token) => request.header("Authorization", format!("Bearer {token}")),
            None => request,
        };
        match cached_etag {
            Some(etag) => request.header("If-None-Match", etag),
            None => request,
        }
    }
}

/// `readServiceResponse` / `buildHttpException` over a received response.
fn read_response(
    url: &str,
    mut response: Response<Body>,
    cached_etag: Option<&str>,
) -> Result<Exchange, ClientError> {
    let status = response.status().as_u16();
    let header = |name: &str| {
        response
            .headers()
            .get(name)
            .and_then(|value| value.to_str().ok())
            .map(ToOwned::to_owned)
    };
    let retry_after = parse_retry_after(header("Retry-After").as_deref());
    if status == HTTP_NOT_MODIFIED {
        return Ok(Exchange {
            text: None,
            etag: cached_etag.map(ToOwned::to_owned),
            retry_after,
        });
    }
    let etag = header("ETag");
    let content_type = header("Content-Type");
    let text = response.body_mut().read_to_string().map_err(|error| {
        ClientError::ServiceUnavailable(format!("Failed to read from {url} due to {error}"))
    })?;
    if status >= 400 {
        return Err(http_error(
            status,
            content_type.as_deref(),
            &text,
            retry_after,
        ));
    }
    Ok(Exchange {
        text: Some(text),
        etag,
        retry_after,
    })
}

/// `buildHttpException`: a JSON `ErrorResponse` unless the body is `text/html`.
pub(crate) fn http_error(
    status: u16,
    content_type: Option<&str>,
    text: &str,
    retry_after: Option<Duration>,
) -> ClientError {
    let html = content_type.is_some_and(|content_type| content_type.starts_with("text/html"));
    let response = if html {
        None
    } else {
        match read_json::<ErrorResponse>(text) {
            Ok(response) => response,
            Err(error) => return error,
        }
    };
    ClientError::Http(Box::new(HttpError {
        status,
        response,
        retry_after,
    }))
}

fn decode<T: DeserializeOwned>(exchange: Exchange) -> Result<ServiceResponse<T>, ClientError> {
    let body = match exchange.text.as_deref() {
        None | Some("") => None,
        Some(text) => read_json(text)?,
    };
    Ok(ServiceResponse {
        body,
        etag: exchange.etag,
        retry_after: exchange.retry_after,
    })
}

/// `ObjectMapper.readValue`: blank or `null` text reads as `None`, as Gson's `fromJson`.
pub(crate) fn read_json<T: DeserializeOwned>(text: &str) -> Result<Option<T>, ClientError> {
    if text.trim().is_empty() {
        return Ok(None);
    }
    serde_json::from_str::<Option<T>>(text)
        .map_err(|error| ClientError::Json(format!("Failed to read value {text}: {error}")))
}

/// `ObjectMapper.writeValueAsString`.
fn serialize<B: Serialize>(body: &B) -> Result<Vec<u8>, ClientError> {
    serde_json::to_vec(body)
        .map_err(|error| ClientError::Json(format!("Failed to write value: {error}")))
}

/// `parseRetryAfter`: whole seconds, only when positive.
#[must_use]
pub fn parse_retry_after(value: Option<&str>) -> Option<Duration> {
    let seconds = value?.trim().parse::<i64>().ok()?;
    u64::try_from(seconds)
        .ok()
        .filter(|&seconds| seconds > 0)
        .map(Duration::from_secs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ErrorType;

    #[test]
    fn retry_after() {
        assert_eq!(parse_retry_after(None), None);
        assert_eq!(
            parse_retry_after(Some(" 30 ")),
            Some(Duration::from_secs(30))
        );
        assert_eq!(parse_retry_after(Some("+5")), Some(Duration::from_secs(5)));
        assert_eq!(parse_retry_after(Some("0")), None);
        assert_eq!(parse_retry_after(Some("-3")), None);
        assert_eq!(
            parse_retry_after(Some("Wed, 21 Oct 2015 07:28:00 GMT")),
            None
        );
    }

    #[test]
    fn http_error_reads_json_unless_html() {
        let error = http_error(
            429,
            Some("application/json"),
            r#"{"path":"/friends","errorMessage":"slow down"}"#,
            Some(Duration::from_secs(9)),
        );
        let ClientError::Http(http) = error else {
            panic!("not an HTTP error: {error:?}");
        };
        assert_eq!(http.status, 429);
        assert_eq!(http.message(), "slow down");
        assert_eq!(http.retry_after, Some(Duration::from_secs(9)));

        let html = http_error(502, Some("text/html; charset=utf-8"), "<html></html>", None);
        assert_eq!(html.http().map(|http| http.response.is_none()), Some(true));

        let empty = http_error(404, None, "", None);
        assert_eq!(empty.http().map(|http| http.response.is_none()), Some(true));

        // Gson fails on a non-HTML, non-JSON error body: that's a JSON error, not an HTTP one.
        assert_eq!(
            http_error(500, Some("text/plain"), "Bad Gateway", None).kind(),
            ErrorType::JsonError
        );
    }

    #[test]
    fn read_json_like_gson() {
        assert_eq!(read_json::<Vec<u8>>("  "), Ok(None));
        assert_eq!(read_json::<Vec<u8>>("null"), Ok(None));
        assert_eq!(read_json::<Vec<u8>>("[1]"), Ok(Some(vec![1])));
        assert_eq!(
            read_json::<Vec<u8>>("{").map_err(|error| error.kind()),
            Err(ErrorType::JsonError)
        );
    }

    #[test]
    fn debug_hides_token() {
        let client = MinecraftClient::new("secret-token");
        assert!(!format!("{client:?}").contains("secret"));
    }
}
