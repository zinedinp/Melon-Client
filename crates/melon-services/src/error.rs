//! What a services request can fail with (`MinecraftClientException`, `MinecraftClientHttpException`).

use crate::json::nullable;
use serde::Deserialize;
use std::fmt;
use std::time::Duration;

/// `MinecraftClientException.ErrorType`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ErrorType {
    /// `SERVICE_UNAVAILABLE`: no discovery, no connection, no answer.
    ServiceUnavailable,
    /// `HTTP_ERROR`: a status of 400 or more.
    HttpError,
    /// `JSON_ERROR`: a body that isn't the expected JSON.
    JsonError,
}

/// `MinecraftClientException` and its `MinecraftClientHttpException` subclass.
#[derive(Clone, Debug, PartialEq)]
pub enum ClientError {
    /// `ErrorType.SERVICE_UNAVAILABLE` with its message.
    ServiceUnavailable(String),
    /// `MinecraftClientHttpException`.
    Http(Box<HttpError>),
    /// `ErrorType.JSON_ERROR` with its message.
    Json(String),
}

impl ClientError {
    /// `MinecraftClientException.getType`.
    #[must_use]
    pub fn kind(&self) -> ErrorType {
        match self {
            Self::ServiceUnavailable(_) => ErrorType::ServiceUnavailable,
            Self::Http(_) => ErrorType::HttpError,
            Self::Json(_) => ErrorType::JsonError,
        }
    }

    /// The HTTP error, if this is one.
    #[must_use]
    pub fn http(&self) -> Option<&HttpError> {
        match self {
            Self::Http(error) => Some(error),
            _ => None,
        }
    }

    /// `MinecraftClientException.toAuthenticationException` / the HTTP override.
    #[must_use]
    pub fn authentication_error(&self) -> AuthenticationError {
        match self {
            Self::ServiceUnavailable(_) => AuthenticationError::Unavailable,
            Self::Json(_) => AuthenticationError::Other,
            Self::Http(error) => error.authentication_error(),
        }
    }
}

impl fmt::Display for ClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ServiceUnavailable(message) | Self::Json(message) => f.write_str(message),
            Self::Http(error) => f.write_str(&error.message()),
        }
    }
}

impl std::error::Error for ClientError {}

/// `MinecraftClientHttpException`: the status, the parsed error body, `Retry-After`.
#[derive(Clone, Debug, PartialEq)]
pub struct HttpError {
    /// The HTTP status (400 or more).
    pub status: u16,
    /// The JSON error body; `None` without a body or with an HTML one.
    pub response: Option<ErrorResponse>,
    /// The `Retry-After` header in whole seconds, when positive.
    pub retry_after: Option<Duration>,
}

impl HttpError {
    /// `HTTP 401`.
    pub const UNAUTHORIZED: u16 = 401;
    /// `HTTP 403`.
    pub const FORBIDDEN: u16 = 403;

    /// `getErrorMessage`: the body's `errorMessage`, else its `error`, else `Status: <status>`.
    #[must_use]
    pub fn message(&self) -> String {
        let response = self.response.as_ref();
        response
            .and_then(|response| non_empty(response.error_message.as_deref()))
            .or_else(|| response.and_then(|response| non_empty(response.error.as_deref())))
            .map_or_else(|| format!("Status: {}", self.status), ToOwned::to_owned)
    }

    /// `getError`: the body's non-empty `error`.
    #[must_use]
    pub fn error(&self) -> Option<&str> {
        non_empty(self.response.as_ref()?.error.as_deref())
    }

    /// `hasError`: the body's `error` equals `error`, ignoring case.
    #[must_use]
    pub fn has_error(&self, error: &str) -> bool {
        self.error()
            .is_some_and(|value| value.eq_ignore_ascii_case(error))
    }

    /// `MinecraftClientHttpException.toAuthenticationException`.
    #[must_use]
    pub fn authentication_error(&self) -> AuthenticationError {
        if self.has_error("ForbiddenOperationException") {
            AuthenticationError::InvalidCredentials
        } else if self.has_error("multiplayer.access.banned") {
            AuthenticationError::UserBanned
        } else if self.has_error("FORCED_USERNAME_CHANGE") {
            AuthenticationError::ForcedUsernameChange
        } else if self.has_error("InsufficientPrivilegesException") {
            AuthenticationError::InsufficientPrivileges
        } else if self.status == Self::UNAUTHORIZED {
            AuthenticationError::InvalidCredentials
        } else if self.status >= 500 {
            AuthenticationError::Unavailable
        } else {
            AuthenticationError::Other
        }
    }
}

fn non_empty(text: Option<&str>) -> Option<&str> {
    text.filter(|text| !text.is_empty())
}

/// The `AuthenticationException` subclass authlib turns a client error into.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AuthenticationError {
    /// `InvalidCredentialsException`.
    InvalidCredentials,
    /// `UserBannedException`.
    UserBanned,
    /// `ForcedUsernameChangeException`.
    ForcedUsernameChange,
    /// `InsufficientPrivilegesException`.
    InsufficientPrivileges,
    /// `AuthenticationUnavailableException`.
    Unavailable,
    /// A plain `AuthenticationException`.
    Other,
}

/// `ErrorResponse`: a services error body.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ErrorResponse {
    /// `path`.
    #[serde(default)]
    pub path: Option<String>,
    /// `error`: a machine-readable name such as `ForbiddenOperationException`.
    #[serde(default)]
    pub error: Option<String>,
    /// `errorMessage`: a human-readable message.
    #[serde(default)]
    pub error_message: Option<String>,
    /// `details`: whatever else the service sent.
    #[serde(default, deserialize_with = "nullable")]
    pub details: serde_json::Map<String, serde_json::Value>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn http(status: u16, body: &str) -> HttpError {
        HttpError {
            status,
            response: serde_json::from_str(body).unwrap(),
            retry_after: None,
        }
    }

    #[test]
    fn error_response_fields() {
        let error = http(
            403,
            r#"{"path":"/player/report","error":"ForbiddenOperationException","errorMessage":"Nope","details":{"status":"X"}}"#,
        );
        let response = error.response.as_ref().unwrap();
        assert_eq!(response.path.as_deref(), Some("/player/report"));
        assert_eq!(response.details["status"], "X");
        assert_eq!(error.message(), "Nope");
        assert_eq!(
            error.authentication_error(),
            AuthenticationError::InvalidCredentials
        );
    }

    #[test]
    fn message_falls_back_like_get_error_message() {
        assert_eq!(
            http(400, r#"{"error":"bad","errorMessage":""}"#).message(),
            "bad"
        );
        assert_eq!(http(400, r#"{"path":"/x"}"#).message(), "Status: 400");
        let bare = HttpError {
            status: 502,
            response: None,
            retry_after: None,
        };
        assert_eq!(bare.message(), "Status: 502");
        assert_eq!(
            bare.authentication_error(),
            AuthenticationError::Unavailable
        );
    }

    #[test]
    fn authentication_mapping() {
        assert_eq!(
            http(403, r#"{"error":"MULTIPLAYER.ACCESS.BANNED"}"#).authentication_error(),
            AuthenticationError::UserBanned
        );
        assert_eq!(
            http(400, r#"{"error":"FORCED_USERNAME_CHANGE"}"#).authentication_error(),
            AuthenticationError::ForcedUsernameChange
        );
        assert_eq!(
            http(403, r#"{"error":"InsufficientPrivilegesException"}"#).authentication_error(),
            AuthenticationError::InsufficientPrivileges
        );
        assert_eq!(
            http(401, "{}").authentication_error(),
            AuthenticationError::InvalidCredentials
        );
        assert_eq!(
            http(404, "{}").authentication_error(),
            AuthenticationError::Other
        );
        assert_eq!(
            ClientError::ServiceUnavailable(String::new()).authentication_error(),
            AuthenticationError::Unavailable
        );
        assert_eq!(
            ClientError::Json(String::new()).authentication_error(),
            AuthenticationError::Other
        );
    }
}
