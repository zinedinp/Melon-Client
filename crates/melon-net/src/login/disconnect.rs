//! Why a connection ended, as the player reads it.

use melon_protocol::component::{Component, decode};
use melon_protocol::packet::Reader;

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

/// What the player is told about `error`: the server's reason if it gave one.
#[must_use]
pub fn disconnect_reason(error: &anyhow::Error) -> Component {
    error
        .chain()
        .find_map(|cause| cause.downcast_ref::<Disconnected>())
        .map_or_else(
            || Component::text(format!("{error:#}")),
            |disconnected| disconnected.0.clone(),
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
        assert_eq!(
            disconnect_reason(&error),
            Component::translatable(
                "multiplayer.disconnect.outdated_client",
                vec![Component::text("26.2")],
            )
        );
        let other = anyhow::anyhow!("refused").context("connecting");
        assert_eq!(
            disconnect_reason(&other),
            Component::text("connecting: refused")
        );
    }
}
