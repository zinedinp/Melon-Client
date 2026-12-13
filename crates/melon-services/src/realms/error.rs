//! `RealmsError` and the exceptions a Realms call throws (`RealmsServiceException`,
//! `RetryCallException`, `RealmsHttpException`).

use super::message::RealmsMessage;
use std::fmt;
use std::time::Duration;

/// `RealmsError`: what the Realms service answered instead of a result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RealmsError {
    /// `RealmsError.AuthenticationError`: a 401 with its `WWW-Authenticate` header.
    Authentication {
        /// The header; `None` when the answer had none (vanilla shows `null`).
        message: Option<String>,
    },
    /// `RealmsError.CustomError`: a status and an optional message.
    Custom {
        /// `httpCode`.
        http_code: i32,
        /// `payload`; `None` shows [`RealmsMessage::no_details`].
        payload: Option<RealmsMessage>,
    },
    /// `RealmsError.ErrorWithJsonPayload`: a body with `errorCode`, `reason` or `errorMsg`.
    JsonPayload {
        /// `httpCode`: the HTTP status.
        http_code: i32,
        /// `code`: the body's `errorCode`, else the status.
        code: i32,
        /// `reason`.
        reason: Option<String>,
        /// `message`: the body's `errorMsg`.
        message: Option<String>,
    },
    /// `RealmsError.ErrorWithRawPayload`: a body that isn't such JSON.
    RawPayload {
        /// `httpCode`.
        http_code: i32,
        /// `payload`: the body as it came.
        payload: String,
    },
}

/// `RealmsError.CustomError.BODY_TAG`.
const BODY_TAG: &str = "<body>";
/// `RealmsError.CustomError.CLOSING_BODY_TAG`.
const CLOSING_BODY_TAG: &str = "</body>";
/// `RealmsError.CustomError.RETRY_MESSAGE`'s key.
pub const RETRY_MESSAGE_KEY: &str = "mco.errorMessage.retry";

impl RealmsError {
    /// `RealmsError.parse`: 429 is [`Self::service_busy`]; an empty body
    /// [`Self::no_payload`]; a JSON object with `reason`, `errorMsg` or `errorCode` a
    /// [`Self::JsonPayload`]; anything else a [`Self::RawPayload`].
    #[must_use]
    pub fn parse(http_code: i32, payload: &str) -> Self {
        if http_code == 429 {
            return Self::service_busy();
        }
        if payload.is_empty() {
            return Self::no_payload(http_code);
        }
        match serde_json::from_str::<serde_json::Value>(payload) {
            Ok(serde_json::Value::Object(object)) => {
                let text = |key: &str| match object.get(key) {
                    None | Some(serde_json::Value::Null) => Ok(None),
                    Some(value) => super::json::as_string(value).map(Some),
                };
                let parsed = (|| {
                    let reason = text("reason")?;
                    let message = text("errorMsg")?;
                    let code = match object.get("errorCode") {
                        None | Some(serde_json::Value::Null) => -1,
                        Some(value) => super::json::as_i32(value)?,
                    };
                    Ok::<_, super::json::JsonError>((reason, message, code))
                })();
                match parsed {
                    Ok((reason, message, code))
                        if reason.is_some() || message.is_some() || code != -1 =>
                    {
                        return Self::JsonPayload {
                            http_code,
                            code: if code == -1 { http_code } else { code },
                            reason,
                            message,
                        };
                    }
                    Ok(_) => {}
                    Err(error) => melon_base::warn!("Could not parse RealmsError: {error}"),
                }
            }
            Ok(_) => melon_base::warn!("Could not parse RealmsError: not a JSON object"),
            Err(error) => melon_base::warn!("Could not parse RealmsError: {error}"),
        }
        Self::RawPayload {
            http_code,
            payload: payload.to_owned(),
        }
    }

    /// `CustomError.SERVICE_BUSY`.
    #[must_use]
    pub fn service_busy() -> Self {
        Self::custom(429, "mco.errorMessage.serviceBusy")
    }

    /// `CustomError.unknownCompatibilityResponse`.
    #[must_use]
    pub fn unknown_compatibility_response(response: &str) -> Self {
        Self::Custom {
            http_code: 500,
            payload: Some(RealmsMessage::translatable_with(
                "mco.errorMessage.realmsService.unknownCompatibility",
                vec![RealmsMessage::literal(response)],
            )),
        }
    }

    /// `CustomError.configurationError`.
    #[must_use]
    pub fn configuration_error() -> Self {
        Self::custom(500, "mco.errorMessage.realmsService.configurationError")
    }

    /// `CustomError.connectivityError`: a `RealmsHttpException` (no connection, no answer).
    #[must_use]
    pub fn connectivity_error(message: &str) -> Self {
        Self::Custom {
            http_code: 500,
            payload: Some(RealmsMessage::translatable_with(
                "mco.errorMessage.realmsService.connectivity",
                vec![RealmsMessage::literal(message)],
            )),
        }
    }

    /// `CustomError.retry`.
    #[must_use]
    pub fn retry(status_code: i32) -> Self {
        Self::custom(status_code, RETRY_MESSAGE_KEY)
    }

    /// `CustomError.noPayload`.
    #[must_use]
    pub fn no_payload(status_code: i32) -> Self {
        Self::Custom {
            http_code: status_code,
            payload: None,
        }
    }

    /// `CustomError.htmlPayload`: the text between `<body>` and `</body>`, trimmed.
    #[must_use]
    pub fn html_payload(status_code: i32, payload: &str) -> Self {
        if let Some(start) = payload.find(BODY_TAG)
            && let Some(end) = payload.find(CLOSING_BODY_TAG)
            && end > start
            && let Some(body) = payload.get(start + BODY_TAG.len()..end)
        {
            return Self::Custom {
                http_code: status_code,
                payload: Some(RealmsMessage::literal(body.trim())),
            };
        }
        melon_base::warn!("Got an error with an unreadable html body {payload}");
        Self::no_payload(status_code)
    }

    /// `CustomError.downloadFailed`.
    #[must_use]
    pub fn download_failed() -> Self {
        Self::custom(500, "mco.download.failed")
    }

    fn custom(http_code: i32, key: &str) -> Self {
        Self::Custom {
            http_code,
            payload: Some(RealmsMessage::translatable(key)),
        }
    }

    /// `errorCode`: 401 for authentication; the status, or a JSON body's `errorCode` (such as
    /// 6002 for unaccepted terms, 6006 for a broken world).
    #[must_use]
    pub fn error_code(&self) -> i32 {
        match self {
            Self::Authentication { .. } => 401,
            Self::Custom { http_code, .. } | Self::RawPayload { http_code, .. } => *http_code,
            Self::JsonPayload { code, .. } => *code,
        }
    }

    /// The HTTP status behind the error: what `UploadSessionClient.isTransient` looks at
    /// (`httpCode` of a JSON payload, else [`Self::error_code`]).
    #[must_use]
    pub fn http_code(&self) -> i32 {
        match self {
            Self::JsonPayload { http_code, .. } => *http_code,
            other => other.error_code(),
        }
    }

    /// `errorMessage`. A JSON payload's is `mco.errorMessage.<code>` if the language has it,
    /// else `mco.errorReason.<reason>`, else its `errorMsg`, else no details: a
    /// [`RealmsMessage::FirstAvailable`] for the GUI to resolve.
    #[must_use]
    pub fn error_message(&self) -> RealmsMessage {
        match self {
            Self::Authentication { message } => {
                RealmsMessage::literal(message.as_deref().unwrap_or("null"))
            }
            Self::Custom { payload, .. } => {
                payload.clone().unwrap_or_else(RealmsMessage::no_details)
            }
            Self::JsonPayload {
                code,
                reason,
                message,
                ..
            } => {
                let mut alternatives = vec![RealmsMessage::translatable(format!(
                    "mco.errorMessage.{code}"
                ))];
                if let Some(reason) = reason {
                    alternatives.push(RealmsMessage::translatable(format!(
                        "mco.errorReason.{reason}"
                    )));
                }
                alternatives.push(match message {
                    Some(message) => RealmsMessage::literal(message.clone()),
                    None => RealmsMessage::no_details(),
                });
                RealmsMessage::FirstAvailable(alternatives)
            }
            Self::RawPayload { payload, .. } => RealmsMessage::literal(payload.clone()),
        }
    }

    /// `logMessage`.
    #[must_use]
    pub fn log_message(&self) -> String {
        match self {
            Self::Authentication { message } => format!(
                "Realms authentication error with message '{}'",
                message.as_deref().unwrap_or("null")
            ),
            Self::Custom {
                http_code,
                payload: Some(payload),
            } => format!("Realms service error ({http_code}) with message '{payload}'"),
            Self::Custom {
                http_code,
                payload: None,
            } => format!("Realms service error ({http_code}) with no payload"),
            Self::JsonPayload {
                http_code,
                code,
                reason,
                message,
            } => format!(
                "Realms service error ({http_code}/{code}/{}) with message '{}'",
                reason.as_deref().unwrap_or("null"),
                message.as_deref().unwrap_or("null")
            ),
            Self::RawPayload { http_code, payload } => {
                format!("Realms service error ({http_code}) with raw payload '{payload}'")
            }
        }
    }
}

/// `RetryCallException.DEFAULT_DELAY`.
pub const DEFAULT_RETRY_DELAY_SECONDS: u32 = 5;

/// `RealmsServiceException`, and `RetryCallException` when [`Self::retry_delay_seconds`] is set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RealmsServiceError {
    /// `realmsError`.
    pub error: RealmsError,
    /// `retryAfterHeader`: the raw `Retry-After` of a call that required a 2xx answer
    /// (`ContentV2`), else `None`.
    pub retry_after_header: Option<String>,
    /// `RetryCallException.delaySeconds`: set when the service answered 503 or 277 and the
    /// call should be repeated after this many seconds (0 to 120, else 5).
    pub retry_delay_seconds: Option<u32>,
}

impl RealmsServiceError {
    /// `new RealmsServiceException(error)`.
    #[must_use]
    pub fn new(error: RealmsError) -> Self {
        Self {
            error,
            retry_after_header: None,
            retry_delay_seconds: None,
        }
    }

    /// `new RealmsServiceException(error, retryAfterHeader)`.
    #[must_use]
    pub fn with_retry_after(error: RealmsError, retry_after_header: Option<String>) -> Self {
        Self {
            error,
            retry_after_header,
            retry_delay_seconds: None,
        }
    }

    /// `new RetryCallException(delaySeconds, statusCode, retryAfterHeader)`: a delay outside
    /// 0 to 120 seconds becomes [`DEFAULT_RETRY_DELAY_SECONDS`].
    #[must_use]
    pub fn retry_call(
        delay_seconds: i64,
        status_code: i32,
        retry_after_header: Option<String>,
    ) -> Self {
        let delay = u32::try_from(delay_seconds)
            .ok()
            .filter(|delay| *delay <= 120)
            .unwrap_or(DEFAULT_RETRY_DELAY_SECONDS);
        Self {
            error: RealmsError::retry(status_code),
            retry_after_header,
            retry_delay_seconds: Some(delay),
        }
    }

    /// `CustomError.connectivityError` from a `RealmsHttpException`.
    #[must_use]
    pub fn connectivity(message: &str) -> Self {
        Self::new(RealmsError::connectivity_error(message))
    }

    /// Whether this is a `RetryCallException`.
    #[must_use]
    pub fn is_retry_call(&self) -> bool {
        self.retry_delay_seconds.is_some()
    }

    /// `RetryCallException.delaySeconds` as a duration.
    #[must_use]
    pub fn retry_delay(&self) -> Option<Duration> {
        self.retry_delay_seconds
            .map(|seconds| Duration::from_secs(u64::from(seconds)))
    }

    /// `realmsError.errorCode()`.
    #[must_use]
    pub fn error_code(&self) -> i32 {
        self.error.error_code()
    }

    /// `realmsError.errorMessage()`.
    #[must_use]
    pub fn error_message(&self) -> RealmsMessage {
        self.error.error_message()
    }
}

impl fmt::Display for RealmsServiceError {
    /// `getMessage`: the error's `logMessage`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.error.log_message())
    }
}

impl std::error::Error for RealmsServiceError {}

impl From<RealmsError> for RealmsServiceError {
    fn from(error: RealmsError) -> Self {
        Self::new(error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_error_payloads() {
        assert_eq!(
            RealmsError::parse(429, "whatever"),
            RealmsError::service_busy()
        );
        assert_eq!(RealmsError::parse(404, ""), RealmsError::no_payload(404));
        let json = RealmsError::parse(
            403,
            r#"{"errorCode":6002,"errorMsg":"Terms","reason":"tos"}"#,
        );
        assert_eq!(
            json,
            RealmsError::JsonPayload {
                http_code: 403,
                code: 6002,
                reason: Some("tos".into()),
                message: Some("Terms".into()),
            }
        );
        assert_eq!(json.error_code(), 6002);
        assert_eq!(json.http_code(), 403);
        assert_eq!(
            json.error_message(),
            RealmsMessage::FirstAvailable(vec![
                RealmsMessage::translatable("mco.errorMessage.6002"),
                RealmsMessage::translatable("mco.errorReason.tos"),
                RealmsMessage::literal("Terms"),
            ])
        );
        assert_eq!(
            json.log_message(),
            "Realms service error (403/6002/tos) with message 'Terms'"
        );
        // A message alone keeps the status as the code.
        assert_eq!(
            RealmsError::parse(400, r#"{"errorMsg":"Bad"}"#).error_code(),
            400
        );
        // Neither JSON with those fields nor JSON at all: the raw body.
        for body in [r#"{"other":1}"#, "[1,2]", "Bad Gateway"] {
            assert_eq!(
                RealmsError::parse(502, body),
                RealmsError::RawPayload {
                    http_code: 502,
                    payload: body.into()
                }
            );
        }
    }

    #[test]
    fn html_payloads_keep_their_body() {
        let error =
            RealmsError::html_payload(500, "<html><body> Down for maintenance </body></html>");
        assert_eq!(
            error.error_message(),
            RealmsMessage::literal("Down for maintenance")
        );
        assert_eq!(
            RealmsError::html_payload(500, "<html>nope</html>"),
            RealmsError::no_payload(500)
        );
        assert_eq!(
            RealmsError::no_payload(500).error_message(),
            RealmsMessage::no_details()
        );
        assert_eq!(
            RealmsError::no_payload(418).log_message(),
            "Realms service error (418) with no payload"
        );
    }

    #[test]
    fn retry_call_clamps_its_delay() {
        let error = RealmsServiceError::retry_call(30, 503, None);
        assert_eq!(error.retry_delay(), Some(Duration::from_secs(30)));
        assert_eq!(error.error_code(), 503);
        assert_eq!(
            error.error_message(),
            RealmsMessage::translatable(RETRY_MESSAGE_KEY)
        );
        assert_eq!(
            RealmsServiceError::retry_call(121, 277, None).retry_delay_seconds,
            Some(5)
        );
        assert_eq!(
            RealmsServiceError::retry_call(-1, 503, None).retry_delay_seconds,
            Some(5)
        );
        assert!(!RealmsServiceError::new(RealmsError::no_payload(500)).is_retry_call());
    }

    #[test]
    fn authentication_error() {
        let error = RealmsError::Authentication {
            message: Some("Bearer realm=x".into()),
        };
        assert_eq!(error.error_code(), 401);
        assert_eq!(
            error.error_message(),
            RealmsMessage::literal("Bearer realm=x")
        );
    }
}
