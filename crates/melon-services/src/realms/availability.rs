//! `RealmsAvailability`: whether this client may use Realms at all.

use super::client::{CompatibleVersionResponse, RealmsClient};
use super::error::RealmsServiceError;
use std::sync::{Mutex, PoisonError};

/// `RealmsAvailability.Type`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AvailabilityType {
    /// `SUCCESS`.
    Success,
    /// `INCOMPATIBLE_CLIENT`: `RealmsClientOutdatedScreen`.
    IncompatibleClient,
    /// `NEEDS_PARENTAL_CONSENT`: `RealmsParentalConsentScreen`.
    NeedsParentalConsent,
    /// `AUTHENTICATION_ERROR`: `mco.error.invalid.session.title` / `.message`.
    AuthenticationError,
    /// `UNEXPECTED_ERROR`: a generic error screen for the error.
    UnexpectedError,
}

/// `RealmsAvailability.Result`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AvailabilityResult {
    /// `type`.
    pub kind: AvailabilityType,
    /// `exception`: set for [`AvailabilityType::UnexpectedError`].
    pub error: Option<RealmsServiceError>,
}

impl AvailabilityResult {
    /// `new Result(type)`.
    #[must_use]
    pub fn of(kind: AvailabilityType) -> Self {
        Self { kind, error: None }
    }

    /// `new Result(exception)`.
    #[must_use]
    pub fn unexpected(error: RealmsServiceError) -> Self {
        Self {
            kind: AvailabilityType::UnexpectedError,
            error: Some(error),
        }
    }

    /// Whether Realms can be used.
    #[must_use]
    pub fn is_success(&self) -> bool {
        self.kind == AvailabilityType::Success
    }
}

/// `RealmsAvailability.check`: the client must be compatible and the player have parental
/// consent; a 401 is an authentication error. Blocks.
#[must_use]
pub fn check(client: &RealmsClient) -> AvailabilityResult {
    let checked = (|| -> Result<AvailabilityType, RealmsServiceError> {
        if client.client_compatible()? != CompatibleVersionResponse::Compatible {
            return Ok(AvailabilityType::IncompatibleClient);
        }
        if !client.has_parental_consent()? {
            return Ok(AvailabilityType::NeedsParentalConsent);
        }
        Ok(AvailabilityType::Success)
    })();
    match checked {
        Ok(kind) => AvailabilityResult::of(kind),
        Err(error) => {
            melon_base::warn!("Couldn't connect to realms: {error}");
            if error.error_code() == 401 {
                AvailabilityResult::of(AvailabilityType::AuthenticationError)
            } else {
                AvailabilityResult::unexpected(error)
            }
        }
    }
}

/// `RealmsAvailability.get`: one check per session, repeated only after an unexpected error.
/// Concurrent callers wait for the check in progress.
#[derive(Debug, Default)]
pub struct RealmsAvailability {
    result: Mutex<Option<AvailabilityResult>>,
}

impl RealmsAvailability {
    /// No check yet.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The cached result, checking (blocking) when there is none or it was an error.
    #[must_use]
    pub fn get(&self, client: &RealmsClient) -> AvailabilityResult {
        let mut result = self.result.lock().unwrap_or_else(PoisonError::into_inner);
        match &*result {
            Some(cached) if cached.error.is_none() => cached.clone(),
            _ => {
                let fresh = check(client);
                *result = Some(fresh.clone());
                fresh
            }
        }
    }

    /// The cached result without checking.
    #[must_use]
    pub fn cached(&self) -> Option<AvailabilityResult> {
        self.result
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::realms::client::{Environment, RealmsSession};
    use crate::realms::http::{HttpResponse, HttpTransport};
    use crate::realms::testing::FakeTransport;
    use std::sync::Arc;

    fn client(
        compatible: &'static str,
        available: &'static str,
        status: u16,
    ) -> (Arc<FakeTransport>, RealmsClient) {
        let transport = Arc::new(FakeTransport::new(move |request| {
            Ok(if request.url.ends_with("compatible") {
                HttpResponse::new(status, compatible)
            } else {
                HttpResponse::new(200, available)
            })
        }));
        let client = RealmsClient::with_transport(
            RealmsSession::new("Steve", uuid::Uuid::nil(), "t"),
            Arc::clone(&transport) as Arc<dyn HttpTransport>,
            Environment::Production,
        )
        .with_feature_flags(Vec::new());
        (transport, client)
    }

    #[test]
    fn availability_types() {
        assert_eq!(
            check(&client("COMPATIBLE", "true", 200).1).kind,
            AvailabilityType::Success
        );
        assert_eq!(
            check(&client("OUTDATED", "true", 200).1).kind,
            AvailabilityType::IncompatibleClient
        );
        assert_eq!(
            check(&client("COMPATIBLE", "false", 200).1).kind,
            AvailabilityType::NeedsParentalConsent
        );
        assert_eq!(
            check(&client("", "true", 401).1).kind,
            AvailabilityType::AuthenticationError
        );
        let unexpected = check(&client("", "", 500).1);
        assert_eq!(unexpected.kind, AvailabilityType::UnexpectedError);
        assert!(unexpected.error.is_some());
    }

    #[test]
    fn cache_retries_only_errors() {
        let (transport, ok) = client("COMPATIBLE", "true", 200);
        let availability = RealmsAvailability::new();
        assert!(availability.get(&ok).is_success());
        assert!(availability.get(&ok).is_success());
        assert_eq!(transport.requests().len(), 2);

        let (transport, failing) = client("", "", 500);
        let availability = RealmsAvailability::new();
        let _ = availability.get(&failing);
        let _ = availability.get(&failing);
        assert_eq!(transport.requests().len(), 2);
        assert_eq!(
            availability.cached().map(|result| result.kind),
            Some(AvailabilityType::UnexpectedError)
        );
    }
}
