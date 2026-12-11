//! Mods' plugin channels (`pumpkin_mod::channel`) as agreed at login: the
//! play payloads on them read into typed packets for the client modules.

use std::sync::Arc;

use pumpkin_mod::channel::{self, Agreed, ChannelSpec, Packet, Sender};

/// A mod channel both sides agreed on, ready to read and write.
#[derive(Clone, Debug)]
pub struct ModChannel {
    pub agreed: Agreed,
    /// This client's spec of it.
    pub spec: Arc<ChannelSpec>,
    /// The agreed features as the spec's bits.
    pub features: u64,
}

impl ModChannel {
    /// `agreed` with this client's spec; `None` when the client runs no
    /// such channel (it can't have been agreed then).
    #[must_use]
    pub fn of(agreed: Agreed) -> Option<Self> {
        let spec = channel::find(&agreed.name)?;
        Some(Self::with_spec(agreed, spec))
    }

    /// `agreed` read and written with `spec`.
    #[must_use]
    pub fn with_spec(agreed: Agreed, spec: Arc<ChannelSpec>) -> Self {
        let features = spec.feature_bits(&agreed.features);
        Self {
            agreed,
            spec,
            features,
        }
    }

    /// A payload the server sent on it.
    ///
    /// # Errors
    /// When it does not read as a packet of the channel.
    pub fn decode(&self, data: &[u8]) -> Result<Packet, String> {
        channel::decode(&self.spec, data, self.features, Sender::Server)
    }

    /// `packet` as this client sends it.
    ///
    /// # Errors
    /// When it does not fit the spec.
    pub fn encode(&self, packet: &Packet) -> Result<Vec<u8>, String> {
        channel::encode(&self.spec, packet, self.features, Sender::Client)
    }
}

/// The channels agreed on at login, each with its spec.
#[must_use]
pub fn agreed(channels: Vec<Agreed>) -> Arc<[ModChannel]> {
    channels
        .into_iter()
        .filter_map(|agreed| {
            let name = agreed.name.clone();
            let found = ModChannel::of(agreed);
            if found.is_none() {
                melon_base::warn!("Mod channel {name}: agreed on, but this client runs no spec");
            }
            found
        })
        .collect()
}

/// The packet on `channel`, if it is an agreed one: `None` for another
/// channel, `Some(Err)` for a payload that does not read.
pub(crate) fn read(
    channels: &[ModChannel],
    channel: &str,
    data: &[u8],
) -> Option<Result<Packet, String>> {
    let found = channels.iter().find(|c| c.agreed.name == channel)?;
    Some(found.decode(data))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use pumpkin_mod::channel::{Field, Scalar, Value};

    /// A channel with a packet each way and a feature.
    pub(crate) const ECHO: &str = r#"
name = "net_test:echo"
version = "1.0.0"
features = ["loud"]

[header]
bits = 16
kind = { mask = "0xF000" }
features = { mask = "0x000F" }

[packet.ping]
kind = 1
direction = "c2s"
fields = [
  { name = "text", type = "string", max = 64 },
]

[packet.pong]
kind = 2
direction = "s2c"
fields = [
  { name = "text", type = "string", max = 64 },
  { name = "volume", type = "u8", feature = "loud" },
]
"#;

    pub(crate) fn echo() -> ModChannel {
        let spec = Arc::new(ChannelSpec::parse(ECHO, "net_test").expect("spec"));
        let agreed = Agreed {
            name: spec.name.clone(),
            owner: "net_test".into(),
            server_version: spec.version.clone(),
            client_version: spec.version.clone(),
            features: vec!["loud".into()],
        };
        ModChannel::with_spec(agreed, spec)
    }

    pub(crate) fn pong(text: &str) -> Packet {
        Packet {
            name: "pong".into(),
            fields: vec![
                Field {
                    name: "text".into(),
                    value: Value::One(Scalar::Text(text.into())),
                },
                Field {
                    name: "volume".into(),
                    value: Value::One(Scalar::Unsigned(7)),
                },
            ],
        }
    }

    #[test]
    fn a_packet_on_an_agreed_channel_reads() {
        let echo = echo();
        let bytes = channel::encode(&echo.spec, &pong("hi"), echo.features, Sender::Server)
            .expect("encode");
        let channels = [echo];
        let packet = read(&channels, "net_test:echo", &bytes)
            .expect("agreed")
            .expect("decodes");
        assert_eq!(packet.name, "pong");
        assert_eq!(
            packet.get("text"),
            Some(&Value::One(Scalar::Text("hi".into())))
        );
        assert_eq!(packet.get("volume"), Some(&Value::One(Scalar::Unsigned(7))));
        assert!(read(&channels, "other:channel", &bytes).is_none());
        assert!(
            read(&channels, "net_test:echo", &[0xFF])
                .expect("agreed")
                .is_err(),
            "a broken payload is an error"
        );
    }

    #[test]
    fn the_client_sends_only_its_own_direction() {
        let echo = echo();
        let ping = Packet {
            name: "ping".into(),
            fields: vec![Field {
                name: "text".into(),
                value: Value::One(Scalar::Text("hi".into())),
            }],
        };
        assert!(echo.encode(&ping).is_ok());
        assert!(echo.encode(&pong("no")).is_err(), "pong is the server's");
    }
}
