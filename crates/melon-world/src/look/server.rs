//! `melon:look`: asking the server what only it knows about the target, and
//! keeping its answers.

use super::element::{Line, parse_lines};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// The channel both ways.
pub const CHANNEL: &str = pumpkin_mod::proto::look::CHANNEL;
/// The protocol version this client speaks.
pub const VERSION: u32 = 2;
/// Ticks between repeated asks about one target (250 ms).
const REPEAT_TICKS: u32 = 5;
/// Ticks a source's lines stay without a fresh answer: the server only
/// answers with lines, so lines that stopped coming go after a second.
const KEEP_TICKS: u32 = 20;
/// Most lines one source may add.
const MAX_LINES: usize = 16;

/// What the player looks at, as the server knows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Block([i32; 3]),
    Entity(i32),
}

impl Target {
    fn to_json(self) -> Value {
        match self {
            Self::Block(pos) => json!({ "block": pos }),
            Self::Entity(id) => json!({ "entity": id }),
        }
    }

    fn from_json(json: &Value) -> Option<Self> {
        if let Some(pos) = json.get("block").and_then(Value::as_array) {
            let coord = |i: usize| pos.get(i)?.as_i64().and_then(|v| i32::try_from(v).ok());
            return Some(Self::Block([coord(0)?, coord(1)?, coord(2)?]));
        }
        json.get("entity")?
            .as_i64()
            .and_then(|id| i32::try_from(id).ok())
            .map(Self::Entity)
    }
}

/// The request body for `target`.
#[must_use]
pub fn request(target: Target) -> Vec<u8> {
    target.to_json().to_string().into_bytes()
}

/// The client's `{"hello":2}`, sent once before any request.
#[must_use]
pub fn hello() -> Vec<u8> {
    json!({ "hello": VERSION }).to_string().into_bytes()
}

/// One server answer.
#[derive(Clone, Debug, PartialEq)]
pub struct Answer {
    pub target: Target,
    pub source: String,
    pub order: i32,
    pub lines: Vec<Line>,
}

/// A server message.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// `{"hello":n}`: the server speaks version `n`.
    Hello(u32),
    Answer(Answer),
}

/// A server message's body; `None` when it is not one.
#[must_use]
pub fn parse_message(bytes: &[u8]) -> Option<Message> {
    let json: Value = serde_json::from_slice(bytes).ok()?;
    if let Some(hello) = json.get("hello") {
        return Some(Message::Hello(u32::try_from(hello.as_u64()?).ok()?));
    }
    let mut lines = parse_lines(json.get("lines")?);
    lines.truncate(MAX_LINES);
    Some(Message::Answer(Answer {
        target: Target::from_json(&json)?,
        source: json.get("source")?.as_str()?.to_owned(),
        order: json
            .get("order")
            .and_then(Value::as_i64)
            .and_then(|o| i32::try_from(o).ok())
            .unwrap_or(500),
        lines,
    }))
}

/// How far the handshake got.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Handshake {
    #[default]
    None,
    Sent,
    Done,
}

/// The target asked about and the answers for it.
#[derive(Debug, Default)]
pub struct Session {
    handshake: Handshake,
    target: Option<Target>,
    /// Ticks since the last ask.
    since: u32,
    asked: bool,
    /// By source: order, lines and ticks since they came.
    answers: BTreeMap<String, (i32, Vec<Line>, u32)>,
}

impl Session {
    /// One tick looking at `target`; the message to send, if any: the hello
    /// first, then the target when it changed and every 250 ms after. With
    /// `ask` off nothing is sent and old answers go.
    pub fn tick(&mut self, target: Option<Target>, ask: bool) -> Option<Vec<u8>> {
        if target == self.target {
            self.since += 1;
        } else {
            self.target = target;
            self.answers.clear();
            self.since = 0;
            self.asked = false;
        }
        for answer in self.answers.values_mut() {
            answer.2 += 1;
        }
        self.answers.retain(|_, answer| answer.2 <= KEEP_TICKS);
        if !ask {
            self.answers.clear();
            return None;
        }
        match self.handshake {
            Handshake::None => {
                self.handshake = Handshake::Sent;
                return Some(hello());
            }
            Handshake::Sent => return None,
            Handshake::Done => {}
        }
        let target = target?;
        if self.asked && self.since < REPEAT_TICKS {
            return None;
        }
        self.asked = true;
        self.since = 0;
        Some(request(target))
    }

    /// Takes a server message: the hello, or an answer about the current target.
    pub fn accept(&mut self, message: Message) {
        let answer = match message {
            Message::Hello(version) => {
                if version >= VERSION {
                    self.handshake = Handshake::Done;
                }
                return;
            }
            Message::Answer(answer) => answer,
        };
        if Some(answer.target) != self.target {
            return;
        }
        if answer.lines.is_empty() {
            self.answers.remove(&answer.source);
        } else {
            self.answers
                .insert(answer.source, (answer.order, answer.lines, 0));
        }
    }

    /// The answers' lines with their order.
    pub fn lines(&self) -> impl Iterator<Item = (i32, &Line)> {
        self.answers
            .values()
            .flat_map(|(order, lines, _)| lines.iter().map(move |line| (*order, line)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A session past the handshake.
    fn greeted() -> Session {
        let mut session = Session::default();
        assert_eq!(session.tick(None, true), Some(br#"{"hello":2}"#.to_vec()));
        assert_eq!(session.tick(None, true), None);
        session.accept(parse_message(br#"{"hello":2}"#).unwrap());
        session
    }

    fn answer(target: &str) -> Message {
        parse_message(
            format!(r#"{{{target}, "source": "glance", "lines": [[{{"text": "x"}}]]}}"#).as_bytes(),
        )
        .unwrap()
    }

    #[test]
    fn asks_only_after_the_hello() {
        let mut session = Session::default();
        let chest = Some(Target::Block([1, 2, 3]));
        assert_eq!(session.tick(chest, true), Some(br#"{"hello":2}"#.to_vec()));
        assert_eq!(session.tick(chest, true), None);
        session.accept(parse_message(br#"{"hello":1}"#).unwrap());
        assert_eq!(session.tick(chest, true), None);
        session.accept(parse_message(br#"{"hello":2}"#).unwrap());
        assert_eq!(
            session.tick(chest, true),
            Some(br#"{"block":[1,2,3]}"#.to_vec())
        );
    }

    #[test]
    fn asks_on_change_then_every_five_ticks() {
        let mut session = greeted();
        let chest = Some(Target::Block([1, 2, 3]));
        assert_eq!(
            session.tick(chest, true),
            Some(br#"{"block":[1,2,3]}"#.to_vec())
        );
        for _ in 0..4 {
            assert_eq!(session.tick(chest, true), None);
        }
        assert!(session.tick(chest, true).is_some());
        assert_eq!(
            session.tick(Some(Target::Entity(4)), true),
            Some(br#"{"entity":4}"#.to_vec())
        );
        assert_eq!(session.tick(None, true), None);
    }

    #[test]
    fn answers_for_another_target_are_dropped() {
        let mut session = greeted();
        session.tick(Some(Target::Entity(7)), true);
        session.accept(answer(r#""block": [0, 0, 0]"#));
        assert_eq!(session.lines().count(), 0);
        session.accept(answer(r#""entity": 7"#));
        assert_eq!(
            session.lines().map(|(order, _)| order).collect::<Vec<_>>(),
            [500]
        );
        session.tick(Some(Target::Entity(8)), true);
        assert_eq!(session.lines().count(), 0);
    }

    #[test]
    fn lines_go_when_answers_stop() {
        let mut session = greeted();
        let pig = Some(Target::Entity(7));
        session.tick(pig, true);
        session.accept(answer(r#""entity": 7"#));
        for _ in 0..KEEP_TICKS {
            session.tick(pig, true);
        }
        assert_eq!(session.lines().count(), 1);
        session.tick(pig, true);
        assert_eq!(session.lines().count(), 0);
    }

    #[test]
    fn answers_carry_icons() {
        let Some(Message::Answer(answer)) = parse_message(
            br#"{"entity": 3, "source": "glance", "lines": [[{"icon": "minecraft:icon/checkmark"}, {"text": "ok"}]]}"#,
        ) else {
            panic!("no answer");
        };
        assert_eq!(
            answer.lines[0][0],
            crate::look::element::Element::Icon("minecraft:icon/checkmark".into())
        );
        assert_eq!(answer.lines[0].len(), 2);
    }
}
