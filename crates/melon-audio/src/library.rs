//! `sounds.json`.

use melon_core::util::random::JavaRandom;
use miraculix::cast::Cast;
use serde_json::Value;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

/// How deep events may point at events before the chain is given up.
const MAX_DEPTH: usize = 8;

/// The sound the click on any button plays, when there is no `sounds.json`.
const CLICK_EVENT: &str = "ui.button.click";
const CLICK_FILE: &str = "random/click_stereo";

/// One file to play.
#[derive(Clone, Debug, PartialEq)]
pub struct Sound {
    /// The file under `sounds/`, without `.ogg`: `random/click_stereo`.
    pub name: Arc<str>,
    pub volume: f32,
    pub pitch: f32,
    /// Read from the file while playing instead of decoded at once: music.
    pub stream: bool,
    /// Decoded when the sounds load, not when first played (`Sound.preload`).
    pub preload: bool,
    /// Blocks it can be heard from at volume 1 (`Sound.attenuationDistance`).
    pub attenuation_distance: f32,
}

/// `Sound.DEFAULT_ATTENUATION_DISTANCE`.
pub(crate) const DEFAULT_ATTENUATION: f32 = 16.0;

#[derive(Debug)]
enum Kind {
    Sound(Sound),
    /// Another event, whose own pick is played.
    Event(Box<str>),
}

#[derive(Debug)]
struct Entry {
    kind: Kind,
    weight: u32,
    volume: f32,
    pitch: f32,
}

#[derive(Debug, Default)]
pub(crate) struct SoundEvents {
    events: HashMap<Box<str>, Vec<Entry>>,
    /// `WeighedSoundEvents.getSubtitle`: the translation key of each event
    /// that has one.
    subtitles: HashMap<Box<str>, Arc<str>>,
}

/// `minecraft:` is the default namespace; names are kept without it.
fn plain(name: &str) -> &str {
    name.strip_prefix("minecraft:").unwrap_or(name)
}

fn number(value: &Value, key: &str, default: f64) -> f32 {
    value
        .get(key)
        .and_then(Value::as_f64)
        .unwrap_or(default)
        .nearest_as::<f32>()
}

impl SoundEvents {
    /// Reads `sounds.json`.
    #[cfg(test)]
    pub(crate) fn parse(json: &str) -> Option<Self> {
        let mut events = Self::default();
        events.merge("minecraft", json.as_bytes())?;
        Some(events)
    }

    /// Adds one `sounds.json` of `namespace` on top, as vanilla's `SoundManager` merges them.
    pub(crate) fn merge(&mut self, namespace: &str, json: &[u8]) -> Option<()> {
        let root: Value =
            serde_json::from_slice(melon_assets::assets::packs::meta::strip_bom(json)).ok()?;
        for (name, event) in root.as_object()? {
            let key: Box<str> = if namespace == "minecraft" {
                plain(name).into()
            } else {
                format!("{namespace}:{name}").into()
            };
            if event.get("replace").and_then(Value::as_bool) == Some(true) {
                self.events.remove(&key);
            }
            if let Some(subtitle) = event.get("subtitle").and_then(Value::as_str) {
                self.subtitles.insert(key.clone(), subtitle.into());
            }
            let Some(sounds) = event.get("sounds").and_then(Value::as_array) else {
                continue;
            };
            let entries: Vec<Entry> = sounds.iter().filter_map(parse_entry).collect();
            if !entries.is_empty() {
                self.events.entry(key).or_default().extend(entries);
            }
        }
        Some(())
    }

    /// Just the button click.
    pub(crate) fn builtin() -> Self {
        let click = Entry {
            kind: Kind::Sound(Sound {
                name: CLICK_FILE.into(),
                volume: 1.0,
                pitch: 1.0,
                stream: false,
                preload: false,
                attenuation_distance: DEFAULT_ATTENUATION,
            }),
            weight: 1,
            volume: 1.0,
            pitch: 1.0,
        };
        Self {
            events: HashMap::from([(CLICK_EVENT.into(), vec![click])]),
            subtitles: HashMap::new(),
        }
    }

    /// Every namespace's `sounds.json`, vanilla's and each resource pack's, merged.
    pub(crate) fn load(assets_root: &Path) -> Self {
        let mut events = Self::default();
        for namespace in melon_assets::assets::namespaces(assets_root) {
            for json in melon_assets::assets::resource_stack(assets_root, &namespace, "sounds.json")
            {
                if events.merge(&namespace, &json).is_none() {
                    melon_base::warn!("{namespace}:sounds.json unreadable");
                }
            }
        }
        if events.events.is_empty() {
            Self::builtin()
        } else {
            events.events.shrink_to_fit();
            events.subtitles.shrink_to_fit();
            events.events.values_mut().for_each(Vec::shrink_to_fit);
            events
        }
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.events.len()
    }

    /// The files to decode as the sounds load (`SoundEngine.requestPreload`).
    pub(crate) fn preloads(&self) -> impl Iterator<Item = &Sound> {
        self.events
            .values()
            .flatten()
            .filter_map(|entry| match &entry.kind {
                Kind::Sound(sound) if sound.preload && !sound.stream => Some(sound),
                _ => None,
            })
    }

    /// The subtitle's translation key of `event`, if it has one.
    pub(crate) fn subtitle(&self, event: &str) -> Option<&Arc<str>> {
        self.subtitles.get(plain(event))
    }

    /// The sound `event` plays this time, drawn from the instance's random
    /// (`WeighedSoundEvents.getSound`).
    pub(crate) fn pick(&self, event: &str, random: &mut JavaRandom) -> Option<Sound> {
        if melon_core::probe::enabled() && !self.events.contains_key(plain(event)) {
            melon_core::probe::count("sound.unknown", event);
        }
        self.pick_at(plain(event), random, 0)
    }

    /// `WeighedSoundEvents.getWeight`: an entry naming another event weighs
    /// all of that event, whatever weight it was given.
    fn weight_of(&self, event: &str, depth: usize) -> u32 {
        if depth > MAX_DEPTH {
            return 0;
        }
        self.events.get(event).map_or(0, |entries| {
            entries
                .iter()
                .map(|entry| self.entry_weight(entry, depth))
                .fold(0, u32::saturating_add)
        })
    }

    fn entry_weight(&self, entry: &Entry, depth: usize) -> u32 {
        match &entry.kind {
            Kind::Sound(_) => entry.weight,
            Kind::Event(inner) => self.weight_of(inner, depth + 1),
        }
    }

    /// `WeighedSoundEvents.getSound`: `nextInt` of the whole weight, then
    /// the entry it lands in; an event entry draws again from its own.
    fn pick_at(&self, event: &str, random: &mut JavaRandom, depth: usize) -> Option<Sound> {
        if depth > MAX_DEPTH {
            return None;
        }
        let entries = self.events.get(event)?;
        let total = self.weight_of(event, depth);
        if entries.is_empty() || total == 0 {
            return None;
        }
        let mut index = random.next_int(total.saturating_as::<i32>());
        for entry in entries {
            index -= self.entry_weight(entry, depth).saturating_as::<i32>();
            if index < 0 {
                let mut sound = match &entry.kind {
                    Kind::Sound(sound) => sound.clone(),
                    Kind::Event(inner) => self.pick_at(inner, random, depth + 1)?,
                };
                sound.volume *= entry.volume;
                sound.pitch *= entry.pitch;
                return Some(sound);
            }
        }
        None
    }
}

fn parse_entry(value: &Value) -> Option<Entry> {
    if let Some(name) = value.as_str() {
        return Some(sound_entry(
            plain(name),
            1,
            (1.0, 1.0),
            (false, false, DEFAULT_ATTENUATION),
        ));
    }
    let name = plain(value.get("name")?.as_str()?);
    let weight = (value
        .get("weight")
        .and_then(Value::as_u64)
        .unwrap_or(1)
        .max(1))
    .wrapping_as::<u32>();
    let (volume, pitch) = (number(value, "volume", 1.0), number(value, "pitch", 1.0));
    if value.get("type").and_then(Value::as_str) == Some("event") {
        return Some(Entry {
            kind: Kind::Event(name.into()),
            weight,
            volume,
            pitch,
        });
    }
    let stream = value
        .get("stream")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let preload = value
        .get("preload")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let attenuation = number(
        value,
        "attenuation_distance",
        f64::from(DEFAULT_ATTENUATION),
    );
    Some(sound_entry(
        name,
        weight,
        (volume, pitch),
        (stream, preload, attenuation),
    ))
}

/// A file entry carries its volume and pitch on the entry itself.
fn sound_entry(
    name: &str,
    weight: u32,
    (volume, pitch): (f32, f32),
    (stream, preload, attenuation_distance): (bool, bool, f32),
) -> Entry {
    Entry {
        kind: Kind::Sound(Sound {
            name: name.into(),
            volume: 1.0,
            pitch: 1.0,
            stream,
            preload,
            attenuation_distance,
        }),
        weight,
        volume,
        pitch,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A random whose first `nextInt` draw is `pick`, for a bound of `bound`.
    fn drawing(pick: i32, bound: i32) -> JavaRandom {
        (0..i64::MAX)
            .map(JavaRandom::new)
            .find(|r| r.clone().next_int(bound) == pick)
            .unwrap()
    }

    fn any() -> JavaRandom {
        JavaRandom::new(0)
    }

    const JSON: &str = r#"{
        "ui.button.click": {"sounds": ["random/click_stereo"]},
        "minecraft:block.stone.break": {"sounds": [
            {"name": "dig/stone1", "weight": 3},
            {"name": "minecraft:dig/stone2", "volume": 0.5, "pitch": 1.5}
        ], "subtitle": "subtitles.block.generic.break"},
        "music.menu": {"sounds": [{"name": "music/menu/a", "stream": true}]},
        "block.bell.use": {"sounds": [{"name": "bell", "attenuation_distance": 48, "preload": true}]},
        "alias": {"sounds": [{"name": "block.stone.break", "type": "event", "volume": 0.5}]},
        "loop": {"sounds": [{"name": "loop", "type": "event"}]},
        "empty": {"sounds": []},
        "broken": 7
    }"#;

    /// A pack's `sounds.json` adds to an event, or replaces it with `replace`.
    #[test]
    fn packs_merge_on_top_of_vanilla() {
        let mut events = SoundEvents::default();
        events
            .merge("minecraft", br#"{"x":{"sounds":["one"]}}"#)
            .unwrap();
        events
            .merge(
                "minecraft",
                br#"{"x":{"sounds":["two"]},"y":{"replace":true,"sounds":["three"]}}"#,
            )
            .unwrap();
        assert_eq!(events.len(), 2, "x merged, y added");
    }

    #[test]
    fn events_and_entries_are_read_in_every_form() {
        let events = SoundEvents::parse(JSON).unwrap();
        assert_eq!(events.len(), 6);
        let click = events.pick("ui.button.click", &mut any()).unwrap();
        assert_eq!(&*click.name, "random/click_stereo");
        assert_eq!((click.volume, click.pitch, click.stream), (1.0, 1.0, false));
        let music = events.pick("minecraft:music.menu", &mut any()).unwrap();
        assert!(music.stream);
        assert_eq!(music.attenuation_distance, 16.0);
        assert_eq!(
            events
                .pick("block.bell.use", &mut any())
                .unwrap()
                .attenuation_distance,
            48.0
        );
        assert!(events.pick("nothing", &mut any()).is_none());
        let preloads: Vec<&str> = events.preloads().map(|s| &*s.name).collect();
        assert_eq!(preloads, ["bell"]);
        assert!(SoundEvents::parse("not json").is_none());
    }

    /// Weights 3 and 1: `nextInt(4)` of 0 to 2 is the first, 3 the second.
    #[test]
    fn a_pick_follows_the_weights() {
        let events = SoundEvents::parse(JSON).unwrap();
        for draw in 0..3 {
            let first = events.pick("block.stone.break", &mut drawing(draw, 4));
            assert_eq!(&*first.unwrap().name, "dig/stone1");
        }
        let second = events
            .pick("block.stone.break", &mut drawing(3, 4))
            .unwrap();
        assert_eq!(&*second.name, "dig/stone2");
        assert_eq!((second.volume, second.pitch), (0.5, 1.5));
    }

    /// An event entry weighs its whole event and draws again inside it,
    /// as vanilla's `SoundManager.Preparations` wraps it.
    #[test]
    fn an_event_entry_weighs_its_event_and_draws_again() {
        let events = SoundEvents::parse(
            r#"{
                "inner": {"sounds": [{"name": "a", "weight": 2}, "b"]},
                "outer": {"sounds": ["own", {"name": "inner", "type": "event", "weight": 9}]}
            }"#,
        )
        .unwrap();
        // 1 + 3: the event's own weight of 9 counts for nothing.
        assert_eq!(events.weight_of("outer", 0), 4);
        let mut random = JavaRandom::new(7);
        let expected = {
            let mut copy = random.clone();
            match copy.next_int(4) {
                0 => "own",
                _ if copy.next_int(3) < 2 => "a",
                _ => "b",
            }
        };
        assert_eq!(&*events.pick("outer", &mut random).unwrap().name, expected);
    }

    #[test]
    fn events_pointing_at_events_multiply_and_cannot_loop() {
        let events = SoundEvents::parse(JSON).unwrap();
        assert_eq!(
            events.subtitle("minecraft:block.stone.break").map(|s| &**s),
            Some("subtitles.block.generic.break")
        );
        assert!(events.subtitle("ui.button.click").is_none());
        // One draw for `alias`'s one entry, one inside `block.stone.break`.
        let mut copy = any();
        copy.next_int(4);
        let stone1 = copy.next_int(4) < 3;
        let alias = events.pick("alias", &mut any()).unwrap();
        let (name, volume) = if stone1 {
            ("dig/stone1", 0.5)
        } else {
            ("dig/stone2", 0.25)
        };
        assert_eq!((&*alias.name, alias.volume), (name, volume));
        assert!(events.pick("loop", &mut any()).is_none());
    }

    #[test]
    fn the_builtin_events_have_the_click() {
        let events = SoundEvents::builtin();
        assert_eq!(
            &*events.pick("ui.button.click", &mut any()).unwrap().name,
            "random/click_stereo"
        );
    }
}
