//! What the argument types vanilla's client parses itself accept (`ArgumentType.parse`).

use std::str::FromStr;
use std::sync::LazyLock;

use miraculix::cast::Cast;

use super::commands::{Argument, Parser};

/// A value an argument's parser rejects (`CommandSyntaxException`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseError {
    /// The message's translation key.
    pub key: &'static str,
    pub args: Vec<String>,
    /// Where `getContext` points, in bytes into the command (no slash); `None`
    /// for an exception without context.
    pub cursor: Option<usize>,
}

/// Brigadier's `StringReader` over one argument, `start` bytes into the command.
pub(crate) struct Cursor<'a> {
    text: &'a str,
    at: usize,
    start: usize,
}

/// A number type's message keys: expected, invalid, too low, too big.
struct NumberKeys([&'static str; 4]);

const INT: NumberKeys = NumberKeys([
    "parsing.int.expected",
    "parsing.int.invalid",
    "argument.integer.low",
    "argument.integer.big",
]);
const LONG: NumberKeys = NumberKeys([
    "parsing.long.expected",
    "parsing.long.invalid",
    "argument.long.low",
    "argument.long.big",
]);
const FLOAT: NumberKeys = NumberKeys([
    "parsing.float.expected",
    "parsing.float.invalid",
    "argument.float.low",
    "argument.float.big",
]);
const DOUBLE: NumberKeys = NumberKeys([
    "parsing.double.expected",
    "parsing.double.invalid",
    "argument.double.low",
    "argument.double.big",
]);

/// `StringReader.isAllowedInUnquotedString`.
fn unquoted(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '+')
}

impl<'a> Cursor<'a> {
    pub(crate) fn new(text: &'a str, start: usize) -> Self {
        Self { text, at: 0, start }
    }

    fn peek(&self) -> Option<char> {
        self.text[self.at..].chars().next()
    }

    fn can_read(&self) -> bool {
        self.at < self.text.len()
    }

    fn skip(&mut self) {
        if let Some(c) = self.peek() {
            self.at += c.len_utf8();
        }
    }

    /// The exception at the cursor (`createWithContext`).
    fn error(&self, key: &'static str, args: Vec<String>) -> ParseError {
        ParseError {
            key,
            args,
            cursor: Some(self.start + self.at),
        }
    }

    fn read_while(&mut self, keep: impl Fn(char) -> bool) -> &'a str {
        let rest = &self.text[self.at..];
        let len = rest.find(|c| !keep(c)).unwrap_or(rest.len());
        self.at += len;
        &rest[..len]
    }

    /// `readUnquotedString`.
    fn read_unquoted(&mut self) -> &'a str {
        self.read_while(unquoted)
    }

    /// `readInt`, `readLong`, `readFloat` or `readDouble`, by `T`.
    fn read_number<T: FromStr>(&mut self, keys: &NumberKeys) -> Result<T, ParseError> {
        let start = self.at;
        let number = self.read_while(|c| c.is_ascii_digit() || matches!(c, '.' | '-'));
        if number.is_empty() {
            return Err(self.error(keys.0[0], Vec::new()));
        }
        number.parse().map_err(|_| {
            self.at = start;
            self.error(keys.0[1], vec![number.to_owned()])
        })
    }

    /// The bound checks of `IntegerArgumentType` and the like, at the number's start.
    fn bounded<T: PartialOrd>(
        &mut self,
        start: usize,
        value: &T,
        (min, max): (&T, &T),
        (keys, show): (&NumberKeys, &dyn Fn(&T) -> String),
    ) -> Result<(), ParseError> {
        let key = if value < min {
            keys.0[2]
        } else if value > max {
            keys.0[3]
        } else {
            return Ok(());
        };
        let bound = if value < min { min } else { max };
        self.at = start;
        Err(self.error(key, vec![show(bound), show(value)]))
    }
}

/// Java's `Float.toString` / `Double.toString` for a value in a message.
fn java_float(value: f64, double: bool) -> String {
    let text = if double {
        format!("{value:?}")
    } else {
        format!("{:?}", value.nearest_as::<f32>())
    };
    let magnitude = value.abs();
    if magnitude == 0.0 || (1.0e-3..1.0e7).contains(&magnitude) {
        return text;
    }
    let scientific = if double {
        format!("{value:e}")
    } else {
        format!("{:e}", value.nearest_as::<f32>())
    };
    let (mantissa, exponent) = scientific.split_once('e').unwrap_or((&scientific, "0"));
    let dot = if mantissa.contains('.') { "" } else { ".0" };
    format!("{mantissa}{dot}E{exponent}")
}

/// `block_pos`, `column_pos`, `vec3` and `vec2`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Coordinates {
    BlockPos,
    ColumnPos,
    Vec3,
    Vec2,
}

impl Coordinates {
    /// Three values, or two (x and z).
    const fn count(self) -> usize {
        match self {
            Self::BlockPos | Self::Vec3 => 3,
            Self::ColumnPos | Self::Vec2 => 2,
        }
    }

    const fn incomplete(self) -> &'static str {
        match self {
            Self::BlockPos | Self::Vec3 => "argument.pos3d.incomplete",
            Self::ColumnPos | Self::Vec2 => "argument.pos2d.incomplete",
        }
    }

    /// Whether the absolute values are whole blocks (`parseInt`).
    const fn whole(self) -> bool {
        matches!(self, Self::BlockPos | Self::ColumnPos)
    }

    /// `BlockPosArgument.parse` and the others.
    fn parse(self, r: &mut Cursor) -> Result<(), ParseError> {
        let start = r.at;
        if self.count() == 3 && r.peek() == Some('^') {
            return local(r);
        }
        if self.count() == 2 && !r.can_read() {
            return Err(r.error(self.incomplete(), Vec::new()));
        }
        for i in 0..self.count() {
            if i > 0 {
                if r.peek() != Some(' ') {
                    r.at = start;
                    return Err(r.error(self.incomplete(), Vec::new()));
                }
                r.skip();
            }
            world_coordinate(r, self.whole())?;
        }
        Ok(())
    }

    /// Whether `text` parses whole (`Commands.createValidator`).
    pub(crate) fn accepts(self, text: &str) -> bool {
        self.parse(&mut Cursor::new(text, 0)).is_ok()
    }

    /// `BlockPos` and `ColumnPos` suggest the looked-at block, the others the hit point.
    pub(crate) const fn relevant(self) -> bool {
        self.whole()
    }

    /// `suggestCoordinates`, or `suggest2DCoordinates` for two values.
    pub(crate) fn suggest(self, typed: &str, all: &[[String; 3]]) -> Vec<String> {
        let mut fields: Vec<&str> = typed.split(' ').collect();
        // Java's `split` drops the trailing empty fields.
        while fields.last() == Some(&"") {
            fields.pop();
        }
        let mut out = Vec::new();
        for [x, y, z] in all {
            let values: Vec<&str> = if self.count() == 3 {
                vec![x, y, z]
            } else {
                vec![x, z]
            };
            let typed_count = if typed.is_empty() { 0 } else { fields.len() };
            if typed_count >= values.len() {
                continue;
            }
            let mut parts: Vec<&str> = fields[..typed_count].to_vec();
            parts.extend(&values[typed_count..]);
            let full = parts.join(" ");
            if !self.accepts(&full) {
                continue;
            }
            for end in typed_count + 1..=parts.len() {
                out.push(parts[..end].join(" "));
            }
        }
        out
    }
}

/// `WorldCoordinate.parseInt` / `parseDouble`.
fn world_coordinate(r: &mut Cursor, whole: bool) -> Result<(), ParseError> {
    if r.peek() == Some('^') {
        return Err(r.error("argument.pos.mixed", Vec::new()));
    }
    if !r.can_read() {
        let key = if whole {
            "argument.pos.missing.int"
        } else {
            "argument.pos.missing.double"
        };
        return Err(r.error(key, Vec::new()));
    }
    let relative = r.peek() == Some('~');
    if relative {
        r.skip();
    }
    if r.can_read() && r.peek() != Some(' ') {
        if relative || !whole {
            r.read_number::<f64>(&DOUBLE)?;
        } else {
            r.read_number::<i32>(&INT)?;
        }
    }
    Ok(())
}

/// `LocalCoordinates.parse`.
fn local(r: &mut Cursor) -> Result<(), ParseError> {
    let start = r.at;
    for i in 0..3 {
        if i > 0 {
            if r.peek() != Some(' ') {
                r.at = start;
                return Err(r.error("argument.pos3d.incomplete", Vec::new()));
            }
            r.skip();
        }
        if !r.can_read() {
            return Err(r.error("argument.pos.missing.double", Vec::new()));
        }
        if r.peek() != Some('^') {
            r.at = start;
            return Err(r.error("argument.pos.mixed", Vec::new()));
        }
        r.skip();
        if r.can_read() && r.peek() != Some(' ') {
            r.read_number::<f64>(&DOUBLE)?;
        }
    }
    Ok(())
}

/// `String.format("%.2f", value)` with `Locale.ROOT` (`ClientSuggestionProvider.prettyPrint`).
pub(crate) fn two_decimals(value: f64) -> String {
    // The exact digits, rounded half up as `Formatter` does.
    let exact = format!("{:.60}", value.abs());
    let (whole, fraction) = exact.split_once('.').unwrap_or((&exact, "0"));
    let digits: Vec<u8> = fraction.bytes().map(|b| b - b'0').chain([0; 3]).collect();
    let mut hundredths =
        whole.parse::<u64>().unwrap_or(0) * 100 + u64::from(digits[0]) * 10 + u64::from(digits[1]);
    if digits[2] >= 5 {
        hundredths += 1;
    }
    let sign = if value.is_sign_negative() { "-" } else { "" };
    format!("{sign}{}.{:02}", hundredths / 100, hundredths % 100)
}

/// An argument with a fixed set of names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    TeamColor,
    HexColor,
    Operation,
    ScoreboardSlot,
    ItemSlot,
    ItemSlots,
    EntityAnchor,
    TemplateMirror,
    TemplateRotation,
    Heightmap,
    SwingAnimation,
}

/// `TeamColor`'s names.
const COLORS: [&str; 16] = [
    "black",
    "dark_blue",
    "dark_green",
    "dark_aqua",
    "dark_red",
    "dark_purple",
    "gold",
    "gray",
    "dark_gray",
    "blue",
    "green",
    "aqua",
    "red",
    "light_purple",
    "yellow",
    "white",
];

/// `SlotRanges.SLOTS`: each name, and whether it is a single slot.
static SLOTS: LazyLock<Vec<(String, bool)>> = LazyLock::new(|| {
    let mut slots = vec![("contents".to_owned(), true)];
    let mut range = |prefix: &str, size: usize| {
        slots.extend((0..size).map(|i| (format!("{prefix}{i}"), true)));
        slots.push((format!("{prefix}*"), size == 1));
    };
    range("container.", 54);
    range("hotbar.", 9);
    range("inventory.", 27);
    range("enderchest.", 27);
    range("mob.inventory.", 8);
    range("horse.", 15);
    for (name, single) in [
        ("weapon", true),
        ("weapon.mainhand", true),
        ("weapon.offhand", true),
        ("weapon.*", false),
        ("armor.head", true),
        ("armor.chest", true),
        ("armor.legs", true),
        ("armor.feet", true),
        ("armor.body", true),
        ("armor.*", false),
        ("saddle", true),
        ("horse.chest", true),
        ("player.cursor", true),
    ] {
        slots.push((name.to_owned(), single));
    }
    slots.extend((0..4).map(|i| (format!("player.crafting.{i}"), true)));
    slots.push(("player.crafting.*".to_owned(), false));
    slots
});

/// `DisplaySlot`'s names.
static DISPLAY_SLOTS: LazyLock<Vec<String>> = LazyLock::new(|| {
    let mut slots: Vec<String> = ["list", "sidebar", "below_name"]
        .into_iter()
        .map(str::to_owned)
        .collect();
    slots.extend(COLORS.iter().map(|color| format!("sidebar.team.{color}")));
    slots
});

impl Choice {
    /// What `listSuggestions` offers.
    pub(crate) fn values(self) -> Vec<&'static str> {
        let fixed: &[&'static str] = match self {
            Self::TeamColor => &COLORS,
            // `HexColorArgument.EXAMPLES`.
            Self::HexColor => &["F00", "FF0000"],
            Self::Operation => &["=", "+=", "-=", "*=", "/=", "%=", "<", ">", "><"],
            Self::ScoreboardSlot => {
                return DISPLAY_SLOTS.iter().map(String::as_str).collect();
            }
            Self::ItemSlot | Self::ItemSlots => {
                let single = self == Self::ItemSlot;
                return SLOTS
                    .iter()
                    .filter(|(_, one)| *one || !single)
                    .map(|(name, _)| name.as_str())
                    .collect();
            }
            Self::EntityAnchor => &["feet", "eyes"],
            Self::TemplateMirror => &["none", "left_right", "front_back"],
            Self::TemplateRotation => &["none", "clockwise_90", "180", "counterclockwise_90"],
            // `keepAfterWorldgen` types, lower case.
            Self::Heightmap => &[
                "world_surface",
                "ocean_floor",
                "motion_blocking",
                "motion_blocking_no_leaves",
            ],
            Self::SwingAnimation => &["none", "whack", "stab"],
        };
        fixed.to_vec()
    }

    fn parse(self, r: &mut Cursor) -> Result<(), ParseError> {
        let start = r.at;
        let value = match self {
            Self::Operation => {
                if !r.can_read() {
                    return Err(r.error("arguments.operation.invalid", Vec::new()));
                }
                r.read_while(|c| c != ' ')
            }
            Self::ItemSlot | Self::ItemSlots => r.read_while(|c| c != ' '),
            _ => r.read_unquoted(),
        };
        let invalid = |key: &'static str| ParseError {
            key,
            args: vec![value.to_owned()],
            cursor: Some(r.start + r.at),
        };
        match self {
            // `getSimpleOperation` throws without a context.
            Self::Operation if !self.values().contains(&value) => Err(ParseError {
                key: "arguments.operation.invalid",
                args: Vec::new(),
                cursor: None,
            }),
            Self::ItemSlot | Self::ItemSlots => {
                match SLOTS.iter().find(|(name, _)| name == value) {
                    None => Err(invalid("slot.unknown")),
                    Some((_, false)) if self == Self::ItemSlot => {
                        Err(invalid("slot.only_single_allowed"))
                    }
                    Some(_) => Ok(()),
                }
            }
            // Vanilla's `Integer.parseInt` throws past the parser on a non-hex digit;
            // Melon reports it as the invalid colour.
            Self::HexColor => {
                let hex = value.chars().all(|c| c.is_ascii_hexdigit());
                if hex && matches!(value.len(), 3 | 6) {
                    Ok(())
                } else {
                    Err(invalid("argument.hexcolor.invalid"))
                }
            }
            _ if self.values().contains(&value) => Ok(()),
            Self::TeamColor => Err(invalid("argument.color.invalid")),
            Self::ScoreboardSlot => Err(invalid("argument.scoreboardDisplaySlot.invalid")),
            Self::EntityAnchor => {
                r.at = start;
                Err(r.error("argument.anchor.invalid", vec![value.to_owned()]))
            }
            Self::SwingAnimation => Err(invalid("argument.swing_animation.invalid")),
            _ => Err(invalid("argument.enum.invalid")),
        }
    }
}

/// `TimeArgument.UNITS`.
const TIME_UNITS: [(&str, f32); 4] = [("d", 24000.0), ("s", 20.0), ("t", 1.0), ("", 1.0)];

/// `TimeArgument.parse`.
fn time(r: &mut Cursor, min: i32, max: i32) -> Result<(), ParseError> {
    let value = r.read_number::<f32>(&FLOAT)?;
    let unit = r.read_unquoted();
    let Some(&(_, factor)) = TIME_UNITS.iter().find(|(name, _)| *name == unit) else {
        return Err(r.error("argument.time.invalid_unit", Vec::new()));
    };
    // `Math.round(float)`.
    let ticks = (f64::from(value * factor) + 0.5)
        .floor()
        .saturating_as::<i32>();
    if ticks < min {
        return Err(r.error(
            "argument.time.tick_count_too_low",
            vec![min.to_string(), ticks.to_string()],
        ));
    }
    if ticks > max {
        return Err(r.error(
            "argument.time.tick_count_too_high",
            vec![max.to_string(), ticks.to_string()],
        ));
    }
    Ok(())
}

/// `TimeArgument.listSuggestions`: the units after a number, and where they start.
pub(crate) fn time_units(word: &str) -> Option<(usize, Vec<&'static str>)> {
    let mut r = Cursor::new(word, 0);
    r.read_number::<f32>(&FLOAT).ok()?;
    Some((r.at, TIME_UNITS.iter().map(|(name, _)| *name).collect()))
}

impl Argument {
    /// `ArgumentType.parse` and the dispatcher's separator check, for the parsers
    /// the client can judge alone. `text` starts at byte `start` of the command.
    ///
    /// # Errors
    ///
    /// The exception vanilla throws for a value it rejects.
    pub fn check(&self, start: usize, text: &str) -> Result<(), ParseError> {
        let mut r = Cursor::new(text, start);
        match &self.parser {
            // `readBoolean` reads a quoted string too.
            Parser::Bool if text.starts_with(['"', '\'']) => return Ok(()),
            Parser::Bool => {
                let value = r.read_unquoted();
                if value.is_empty() {
                    return Err(r.error("parsing.bool.expected", Vec::new()));
                }
                if value != "true" && value != "false" {
                    r.at = 0;
                    return Err(r.error("parsing.bool.invalid", vec![value.into()]));
                }
            }
            // `GameModeArgument.parse`: the cursor stays after the name.
            Parser::GameMode => {
                let value = r.read_unquoted();
                if !["survival", "creative", "adventure", "spectator"].contains(&value) {
                    return Err(r.error("argument.gamemode.invalid", vec![value.into()]));
                }
            }
            &Parser::Integer { min, max, long } => {
                let (value, keys) = if long {
                    (r.read_number::<i64>(&LONG)?, &LONG)
                } else {
                    (i64::from(r.read_number::<i32>(&INT)?), &INT)
                };
                r.bounded(0, &value, (&min, &max), (keys, &i64::to_string))?;
            }
            &Parser::Float { min, max, double } => {
                let (value, keys) = if double {
                    (r.read_number::<f64>(&DOUBLE)?, &DOUBLE)
                } else {
                    (f64::from(r.read_number::<f32>(&FLOAT)?), &FLOAT)
                };
                let show = |v: &f64| java_float(*v, double);
                r.bounded(0, &value, (&min, &max), (keys, &show))?;
            }
            Parser::Coordinates(coordinates) => coordinates.parse(&mut r)?,
            Parser::Choice(choice) => choice.parse(&mut r)?,
            &Parser::Time { min, max } => time(&mut r, min, max)?,
            _ => return Ok(()),
        }
        if r.can_read() && r.peek() != Some(' ') {
            return Err(r.error("command.expected.separator", Vec::new()));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argument(parser: Parser) -> Argument {
        Argument {
            name: "value".into(),
            parser,
            parser_id: 0,
            greedy: false,
            words: 1,
            suggestions: None,
        }
    }

    fn key(parser: Parser, text: &str) -> Option<&'static str> {
        argument(parser).check(0, text).err().map(|e| e.key)
    }

    #[test]
    fn coordinates_parse_as_vanilla() {
        let pos = Parser::Coordinates(Coordinates::BlockPos);
        assert_eq!(key(pos.clone(), "1 ~2 ~"), None);
        assert_eq!(key(pos.clone(), "^ ^1 ^-2.5"), None);
        assert_eq!(key(pos.clone(), "1.5 2 3"), Some("parsing.int.invalid"));
        assert_eq!(key(pos.clone(), "1 2"), Some("argument.pos3d.incomplete"));
        assert_eq!(key(pos.clone(), "^ 1 2"), Some("argument.pos.mixed"));
        assert_eq!(key(pos, "1 x 2"), Some("parsing.int.expected"));
        let column = Parser::Coordinates(Coordinates::ColumnPos);
        assert_eq!(key(column.clone(), "~ -3"), None);
        assert_eq!(key(column, "4"), Some("argument.pos2d.incomplete"));
        assert_eq!(key(Parser::Coordinates(Coordinates::Vec3), "1.5 2 3"), None);
    }

    #[test]
    fn coordinates_suggest_what_parses() {
        let tilde = [["~".to_owned(), "~".to_owned(), "~".to_owned()]];
        assert_eq!(
            Coordinates::BlockPos.suggest("", &tilde),
            ["~", "~ ~", "~ ~ ~"]
        );
        assert_eq!(
            Coordinates::BlockPos.suggest("12 ", &tilde),
            ["12 ~", "12 ~ ~"]
        );
        assert_eq!(Coordinates::BlockPos.suggest("12 4", &tilde), ["12 4 ~"]);
        assert_eq!(
            Coordinates::BlockPos.suggest("x", &tilde),
            [] as [String; 0]
        );
        assert_eq!(Coordinates::Vec2.suggest("", &tilde), ["~", "~ ~"]);
        assert_eq!(two_decimals(12.125), "12.13");
        assert_eq!(two_decimals(-0.001), "-0.00");
        assert_eq!(two_decimals(64.0), "64.00");
    }

    #[test]
    fn names_and_units_follow_their_types() {
        assert_eq!(key(Parser::Choice(Choice::TeamColor), "red"), None);
        let invalid = argument(Parser::Choice(Choice::TeamColor))
            .check(3, "pink")
            .unwrap_err();
        assert_eq!(
            (invalid.key, invalid.cursor),
            ("argument.color.invalid", Some(7))
        );
        let operation = argument(Parser::Choice(Choice::Operation))
            .check(0, "=+")
            .unwrap_err();
        assert_eq!(operation.cursor, None);
        assert_eq!(key(Parser::Choice(Choice::ItemSlot), "container.5"), None);
        assert_eq!(
            key(Parser::Choice(Choice::ItemSlot), "armor.*"),
            Some("slot.only_single_allowed")
        );
        assert_eq!(key(Parser::Choice(Choice::ItemSlots), "armor.*"), None);
        assert_eq!(
            key(Parser::Choice(Choice::Heightmap), "WORLD_SURFACE"),
            Some("argument.enum.invalid")
        );
        assert_eq!(
            key(
                Parser::Time {
                    min: 0,
                    max: i32::MAX
                },
                "1.5d"
            ),
            None
        );
        assert_eq!(
            key(
                Parser::Time {
                    min: 0,
                    max: i32::MAX
                },
                "3x"
            ),
            Some("argument.time.invalid_unit")
        );
        assert_eq!(
            key(
                Parser::Time {
                    min: 1,
                    max: i32::MAX
                },
                "0s"
            ),
            Some("argument.time.tick_count_too_low")
        );
        assert_eq!(time_units("10"), Some((2, vec!["d", "s", "t", ""])));
        assert_eq!(time_units("d"), None);
    }
}
