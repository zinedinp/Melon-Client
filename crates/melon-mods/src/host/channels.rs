//! `mod-client:channels`: a module's mod's plugin channels, as agreed at
//! login. Sending encodes here, so a packet that does not fit fails at once;
//! the game writes the payload. Packets that arrive come as `packet` events.

use std::sync::Arc;

use pumpkin_mod::channel::{self, Agreed, ChannelSpec, Sender};

use crate::bindings::{channel_types as types, channels};
use crate::runtime::state::HostState;
use crate::shared::{Action, lock, read};

/// A channel agreed on with the server, with this client's spec of it.
#[derive(Clone, Debug)]
pub(crate) struct Active {
    pub agreed: Agreed,
    pub spec: Arc<ChannelSpec>,
    /// The agreed features as the spec's bits.
    pub features: u64,
}

impl Active {
    /// `agreed` with the spec this client runs; `None` without one.
    pub(crate) fn of(agreed: Agreed) -> Option<Self> {
        let spec = channel::find(&agreed.name)?;
        Some(Self::with_spec(agreed, spec))
    }

    pub(crate) fn with_spec(agreed: Agreed, spec: Arc<ChannelSpec>) -> Self {
        let features = spec.feature_bits(&agreed.features);
        Self {
            agreed,
            spec,
            features,
        }
    }

    /// What modules see of it: the server's version, the shared features.
    pub(crate) fn negotiated(&self) -> types::Negotiated {
        types::Negotiated {
            channel: self.agreed.name.clone(),
            version: self.agreed.server_version.to_string(),
            features: self.agreed.features.clone(),
        }
    }
}

impl types::Host for HostState {}

impl channels::Host for HostState {
    fn send(&mut self, channel: String, packet: types::Packet) -> Result<(), String> {
        let active = self.active_channel(&channel)?;
        let data = channel::encode(
            &active.spec,
            &from_wit(packet),
            active.features,
            Sender::Client,
        )?;
        lock(&self.shared.actions).push(Action::Payload { channel, data });
        Ok(())
    }

    fn active(&mut self, channel: String) -> Option<types::Negotiated> {
        self.active_channel(&channel)
            .ok()
            .map(|active| active.negotiated())
    }
}

impl HostState {
    /// The agreed channel `name` of this module's mod.
    fn active_channel(&self, name: &str) -> Result<Active, String> {
        let channels = read(&self.shared.channels);
        let found = channels
            .iter()
            .find(|c| c.agreed.name == name)
            .ok_or_else(|| format!("channel {name} is not active"))?;
        if found.agreed.owner != self.id {
            return Err(format!(
                "channel {name} belongs to mod '{}', not '{}'",
                found.agreed.owner, self.id
            ));
        }
        Ok(found.clone())
    }
}

fn scalar_from_wit(scalar: types::Scalar) -> channel::Scalar {
    use channel::Scalar as S;
    match scalar {
        types::Scalar::Boolean(b) => S::Bool(b),
        types::Scalar::Signed(n) => S::Signed(n),
        types::Scalar::Unsigned(n) => S::Unsigned(n),
        types::Scalar::Float(f) => S::Float(f),
        types::Scalar::Text(t) => S::Text(t),
        types::Scalar::Bytes(b) => S::Bytes(b),
        types::Scalar::Uuid(u) => S::Uuid(u),
        types::Scalar::Pos((x, y, z)) => S::Pos(x, y, z),
    }
}

fn scalar_to_wit(scalar: channel::Scalar) -> types::Scalar {
    use channel::Scalar as S;
    match scalar {
        S::Bool(b) => types::Scalar::Boolean(b),
        S::Signed(n) => types::Scalar::Signed(n),
        S::Unsigned(n) => types::Scalar::Unsigned(n),
        S::Float(f) => types::Scalar::Float(f),
        S::Text(t) => types::Scalar::Text(t),
        S::Bytes(b) => types::Scalar::Bytes(b),
        S::Uuid(u) => types::Scalar::Uuid(u),
        S::Pos(x, y, z) => types::Scalar::Pos((x, y, z)),
    }
}

/// A module's packet as the codec takes it.
pub(crate) fn from_wit(packet: types::Packet) -> channel::Packet {
    channel::Packet {
        name: packet.name,
        fields: packet
            .fields
            .into_iter()
            .map(|field| channel::Field {
                name: field.name,
                value: match field.value {
                    types::Value::One(one) => channel::Value::One(scalar_from_wit(one)),
                    types::Value::Many(many) => {
                        channel::Value::Many(many.into_iter().map(scalar_from_wit).collect())
                    }
                },
            })
            .collect(),
    }
}

/// A decoded packet as modules see it.
pub(crate) fn to_wit(packet: channel::Packet) -> types::Packet {
    types::Packet {
        name: packet.name,
        fields: packet
            .fields
            .into_iter()
            .map(|field| types::Field {
                name: field.name,
                value: match field.value {
                    channel::Value::One(one) => types::Value::One(scalar_to_wit(one)),
                    channel::Value::Many(many) => {
                        types::Value::Many(many.into_iter().map(scalar_to_wit).collect())
                    }
                },
            })
            .collect(),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A channel of the mod `echo_mod` with a packet each way.
    pub(crate) const ECHO: &str = r#"
name = "echo_mod:echo"
version = "1.0.0"

[header]
bits = 8
kind = { mask = "0xF0" }

[packet.ping]
kind = 1
direction = "c2s"
fields = [
  { name = "text", type = "string", max = 64 },
  { name = "at", type = "block-pos" },
]

[packet.pong]
kind = 2
direction = "s2c"
fields = [
  { name = "text", type = "string", max = 64 },
]
"#;

    pub(crate) fn echo() -> Active {
        let spec = Arc::new(ChannelSpec::parse(ECHO, "echo_mod").expect("spec"));
        Active::with_spec(
            Agreed {
                name: spec.name.clone(),
                owner: "echo_mod".into(),
                server_version: "1.1.0".parse().expect("version"),
                client_version: spec.version.clone(),
                features: Vec::new(),
            },
            spec,
        )
    }

    fn ping() -> types::Packet {
        types::Packet {
            name: "ping".into(),
            fields: vec![
                types::Field {
                    name: "text".into(),
                    value: types::Value::One(types::Scalar::Text("hi".into())),
                },
                types::Field {
                    name: "at".into(),
                    value: types::Value::One(types::Scalar::Pos((1, 2, 3))),
                },
            ],
        }
    }

    #[test]
    fn a_module_sends_on_its_mods_agreed_channels_only() {
        use crate::bindings::channels::Host as _;
        let shared = Arc::new(crate::shared::Shared::default());
        let mut own = HostState::for_test("echo_mod", &[], shared.clone());
        let mut other = HostState::for_test("other_mod", &[], shared.clone());
        assert!(
            own.active("echo_mod:echo".into()).is_none(),
            "not agreed yet"
        );
        assert!(own.send("echo_mod:echo".into(), ping()).is_err());
        *shared.channels.write().unwrap() = Arc::from([echo()]);
        let negotiated = own.active("echo_mod:echo".into()).expect("agreed");
        assert_eq!(negotiated.version, "1.1.0", "the server's version");
        assert!(
            other.active("echo_mod:echo".into()).is_none(),
            "another mod's"
        );
        assert!(other.send("echo_mod:echo".into(), ping()).is_err());
        own.send("echo_mod:echo".into(), ping()).expect("sent");
        let pong = types::Packet {
            name: "pong".into(),
            fields: Vec::new(),
        };
        assert!(
            own.send("echo_mod:echo".into(), pong).is_err(),
            "the server's packet"
        );
        let actions = std::mem::take(&mut *lock(&shared.actions));
        let [Action::Payload { channel, data }] = actions.as_slice() else {
            panic!("one payload");
        };
        assert_eq!(channel, "echo_mod:echo");
        let echo = echo();
        let back = channel::decode(&echo.spec, data, 0, Sender::Client).expect("reads");
        assert_eq!(to_wit(back), ping());
    }

    #[test]
    fn packets_convert_both_ways() {
        let packet = channel::Packet {
            name: "ping".into(),
            fields: vec![
                channel::Field {
                    name: "text".into(),
                    value: channel::Value::One(channel::Scalar::Text("hi".into())),
                },
                channel::Field {
                    name: "list".into(),
                    value: channel::Value::Many(vec![
                        channel::Scalar::Pos(1, -2, 3),
                        channel::Scalar::Float(0.5),
                    ]),
                },
            ],
        };
        assert_eq!(from_wit(to_wit(packet.clone())), packet);
    }
}
