//! Why a connection ended, as the player reads it.

use std::path::PathBuf;

use melon_protocol::component::{Component, decode};
use melon_protocol::packet::Reader;

use super::report::{self, Phase};
use super::transfer::Transferred;
use crate::dialog::links::KnownLink;
use crate::status::CannotResolve;

/// `DisconnectionDetails`: the reason, the report written about it and the server's
/// bug report link.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DisconnectionDetails {
    pub reason: Component,
    pub report: Option<PathBuf>,
    pub bug_report_link: Option<String>,
}

impl From<Component> for DisconnectionDetails {
    fn from(reason: Component) -> Self {
        Self {
            reason,
            report: None,
            bug_report_link: None,
        }
    }
}

/// `DisconnectionDetails.reason`, as an error.
#[derive(Debug)]
pub struct Disconnected(pub Component);

impl std::fmt::Display for Disconnected {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0.plain_text())
    }
}

impl std::error::Error for Disconnected {}

impl Disconnected {
    /// `ClientboundLoginDisconnectPacket`: the login phase still sends its reason as JSON.
    pub(super) fn login(r: &mut Reader<'_>) -> Self {
        let json = r.string().unwrap_or_default();
        Self(
            serde_json::from_str(&json)
                .map_or_else(|_| Component::text(json), |value| decode::component(&value)),
        )
    }
}

/// `ClientCommonPacketListenerImpl.createDisconnectionInfo`'s details, as an error.
#[derive(Debug)]
pub struct Failed(pub DisconnectionDetails);

impl std::fmt::Display for Failed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0.reason.plain_text())
    }
}

impl std::error::Error for Failed {}

/// `ConnectScreen`'s failed connect: the socket's own message.
#[derive(Debug)]
pub(crate) struct ConnectFailed(pub std::io::Error);

impl std::fmt::Display for ConnectFailed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl std::error::Error for ConnectFailed {}

/// What the player is told about `error`; the server's reason if it gave one.
#[must_use]
pub fn disconnection_details(error: &anyhow::Error) -> DisconnectionDetails {
    known_details(error).unwrap_or_else(|| internal_exception(error).into())
}

/// `createDisconnectionInfo` past the login: an exception's report is written, and the
/// server's bug report link kept for the screen.
pub(crate) fn after_login(error: &anyhow::Error, phase: Phase) -> DisconnectionDetails {
    known_details(error).unwrap_or_else(|| {
        let bug_report_link = crate::dialog::connection::links()
            .into_iter()
            .find(|link| link.kind == Ok(KnownLink::BugReport))
            .map(|link| link.url);
        DisconnectionDetails {
            reason: internal_exception(error),
            report: report::store(error, phase, bug_report_link.as_deref()),
            bug_report_link,
        }
    })
}

/// [`after_login`] as an error, for a phase the login's caller sees fail. A transfer is no
/// failure and stays what it is.
pub(crate) fn failed_after_login(error: anyhow::Error, phase: Phase) -> anyhow::Error {
    if error.is::<Transferred>() {
        return error;
    }
    Failed(after_login(&error, phase)).into()
}

/// Every end but an exception: the server's reason, a closed or silent stream, a failed connect.
fn known_details(error: &anyhow::Error) -> Option<DisconnectionDetails> {
    let generic =
        |reason: Component| Component::translatable("disconnect.genericReason", vec![reason]);
    for cause in error.chain() {
        if let Some(Failed(details)) = cause.downcast_ref() {
            return Some(details.clone());
        }
        if let Some(Disconnected(reason)) = cause.downcast_ref() {
            return Some(reason.clone().into());
        }
        if cause.is::<CannotResolve>() {
            let unknown = Component::translatable("disconnect.unknownHost", Vec::new());
            return Some(generic(unknown).into());
        }
        if let Some(ConnectFailed(io)) = cause.downcast_ref() {
            return Some(generic(Component::text(io.to_string())).into());
        }
    }
    let key =
        error.chain().find_map(
            |cause| match cause.downcast_ref::<std::io::Error>()?.kind() {
                std::io::ErrorKind::UnexpectedEof => Some("disconnect.endOfStream"),
                std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut => {
                    Some("disconnect.timeout")
                }
                _ => None,
            },
        )?;
    Some(Component::translatable(key, Vec::new()).into())
}

/// `Connection.exceptionCaught`'s `Internal Exception: <cause>`.
fn internal_exception(error: &anyhow::Error) -> Component {
    Component::translatable(
        "disconnect.genericReason",
        vec![Component::text(format!("Internal Exception: {error:#}"))],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Context;

    #[test]
    fn a_login_reason_keeps_its_translation() {
        let json =
            r#"{"translate":"multiplayer.disconnect.outdated_client","with":[{"text":"26.2"}]}"#;
        let mut body = Vec::new();
        melon_protocol::packet::write_string(&mut body, json).unwrap();
        let error = Err::<(), _>(Disconnected::login(&mut Reader::new(&body)))
            .context("joining")
            .unwrap_err();
        let expected = Component::translatable(
            "multiplayer.disconnect.outdated_client",
            vec![Component::text("26.2")],
        );
        assert_eq!(disconnection_details(&error), expected.clone().into());
        assert_eq!(after_login(&error, Phase::Play), expected.into());
    }

    #[test]
    fn melons_own_errors_are_internal_exceptions() {
        let error = anyhow::anyhow!("refused").context("decoding");
        assert_eq!(
            disconnection_details(&error).reason,
            Component::translatable(
                "disconnect.genericReason",
                vec![Component::text("Internal Exception: decoding: refused")],
            )
        );
    }

    #[test]
    fn a_closed_or_silent_stream_has_its_own_reason() {
        let closed = anyhow::Error::from(std::io::Error::from(std::io::ErrorKind::UnexpectedEof))
            .context("packet length");
        assert_eq!(
            after_login(&closed, Phase::Play),
            Component::translatable("disconnect.endOfStream", Vec::new()).into()
        );
        let silent = anyhow::Error::from(std::io::Error::from(std::io::ErrorKind::TimedOut));
        assert_eq!(
            disconnection_details(&silent).reason,
            Component::translatable("disconnect.timeout", Vec::new())
        );
        let unknown = anyhow::Error::from(CannotResolve);
        assert_eq!(
            disconnection_details(&unknown).reason,
            Component::translatable(
                "disconnect.genericReason",
                vec![Component::translatable(
                    "disconnect.unknownHost",
                    Vec::new()
                )],
            )
        );
    }
}
