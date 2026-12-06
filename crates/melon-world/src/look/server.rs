//! `melon:look`: asking the server what only it knows about the target, and
//! keeping its answers.

use super::element::{Line, parse_lines};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// The channel both ways.
pub const CHANNEL: &str = "melon:look";
/// Ticks between repeated asks about one target.
const REPEAT_TICKS: u32 = 10;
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

/// The request body for `target`; `{}` for nothing.
#[must_use]
pub fn request(target: Option<Target>) -> Vec<u8> {
    target
        .map_or_else(|| json!({}), Target::to_json)
        .to_string()
        .into_bytes()
}

/// One server answer.
#[derive(Clone, Debug, PartialEq)]
pub struct Answer {
    pub target: Target,
    pub source: String,
    pub order: i32,
    pub lines: Vec<Line>,
}

/// An answer's body; `None` when it is not one.
#[must_use]
pub fn parse_answer(bytes: &[u8]) -> Option<Answer> {
    let json: Value = serde_json::from_slice(bytes).ok()?;
    let mut lines = parse_lines(json.get("lines")?);
    lines.truncate(MAX_LINES);
    Some(Answer {
        target: Target::from_json(&json)?,
        source: json.get("source")?.as_str()?.to_owned(),
        order: json
            .get("order")
            .and_then(Value::as_i64)
            .and_then(|o| i32::try_from(o).ok())
            .unwrap_or(500),
        lines,
    })
}

/// The target asked about and the answers for it.
#[derive(Debug, Default)]
pub struct Session {
    target: Option<Target>,
    /// Ticks since the last ask.
    since: u32,
    asked: bool,
    answers: BTreeMap<String, (i32, Vec<Line>)>,
}

impl Session {
    /// One tick looking at `target`; the request to send, if any. With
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
        if !ask {
            self.answers.clear();
            return None;
        }
        let due = !self.asked || (target.is_some() && self.since >= REPEAT_TICKS);
        if !due {
            return None;
        }
        self.asked = true;
        self.since = 0;
        Some(request(target))
    }

    /// Keeps `answer` when it is about the current target.
    pub fn accept(&mut self, answer: Answer) {
        if Some(answer.target) != self.target {
            return;
        }
        if answer.lines.is_empty() {
            self.answers.remove(&answer.source);
        } else {
            self.answers
                .insert(answer.source, (answer.order, answer.lines));
        }
    }

    /// The answers' lines with their order.
    pub fn lines(&self) -> impl Iterator<Item = (i32, &Line)> {
        self.answers
            .values()
            .flat_map(|(order, lines)| lines.iter().map(move |line| (*order, line)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks_on_change_then_every_ten_ticks() {
        let mut session = Session::default();
        let chest = Some(Target::Block([1, 2, 3]));
        assert_eq!(
            session.tick(chest, true),
            Some(br#"{"block":[1,2,3]}"#.to_vec())
        );
        for _ in 0..9 {
            assert_eq!(session.tick(chest, true), None);
        }
        assert!(session.tick(chest, true).is_some());
        assert_eq!(session.tick(None, true), Some(b"{}".to_vec()));
        assert_eq!(session.tick(None, true), None);
    }

    #[test]
    fn answers_for_another_target_are_dropped() {
        let mut session = Session::default();
        session.tick(Some(Target::Entity(7)), true);
        let answer = |target: &str| {
            parse_answer(
                format!(r#"{{{target}, "source": "glance", "lines": [[{{"text": "x"}}]]}}"#)
                    .as_bytes(),
            )
            .unwrap()
        };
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
}
