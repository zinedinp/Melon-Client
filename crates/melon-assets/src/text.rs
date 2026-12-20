//! Styled text: components resolved against a language into runs of one
//! style each. The fonts that draw them and their layout are the GUI's.

use std::sync::Arc;

use crate::i18n::Lang;
use melon_protocol::component::{ClickEvent, Component, Contents, HoverEvent, ObjectInfo, Style};
use miraculix::cast::Cast;

/// The font a run without one of its own is drawn in.
pub const DEFAULT_FONT: &str = "minecraft:default";

/// Text that holds an inline sprite (a `sprite` object component) carries it as a private-use
/// character.
pub const SPRITE_FIRST: char = '\u{E000}';
pub const SPRITE_COUNT: usize = 256;

/// Which sprite a placeholder character stands for.
#[must_use]
pub fn sprite_index(c: char) -> Option<usize> {
    let offset = (c as usize).checked_sub(SPRITE_FIRST as usize)?;
    (offset < SPRITE_COUNT).then_some(offset)
}

/// The placeholder character for sprite `index`.
#[must_use]
pub fn sprite_char(index: usize) -> Option<char> {
    char::from_u32(
        SPRITE_FIRST as u32
            + u32::try_from(index)
                .ok()
                .filter(|i| *i < SPRITE_COUNT.wrapping_as::<u32>())?,
    )
}

/// `ChatFormatting`'s sixteen colours, by `§` code.
pub(crate) const FORMATTING_COLORS: [[u8; 3]; 16] = [
    [0, 0, 0],
    [0, 0, 170],
    [0, 170, 0],
    [0, 170, 170],
    [170, 0, 0],
    [170, 0, 170],
    [255, 170, 0],
    [170, 170, 170],
    [85, 85, 85],
    [85, 85, 255],
    [85, 255, 85],
    [85, 255, 255],
    [255, 85, 85],
    [255, 85, 255],
    [255, 255, 85],
    [255, 255, 255],
];

/// `Style.applyLegacyFormat` for the `§` code `code`, `§r` going back to `base`.
pub fn apply_code(style: &mut TextStyle, code: char, base: &TextStyle) {
    match code.to_ascii_lowercase() {
        digit @ ('0'..='9' | 'a'..='f') => {
            let index = digit.to_digit(16).unwrap_or(15) as usize;
            *style = TextStyle {
                color: Some(rgb(FORMATTING_COLORS[index])),
                ..base.clone()
            };
            style.formats = Formats::default();
        }
        'k' => style.formats.set(Format::Obfuscated, true),
        'l' => style.formats.set(Format::Bold, true),
        'm' => style.formats.set(Format::Strikethrough, true),
        'n' => style.formats.set(Format::Underlined, true),
        'o' => style.formats.set(Format::Italic, true),
        'r' => *style = base.clone(),
        _ => {}
    }
}

#[must_use]
pub fn rgb(color: [u8; 3]) -> [f32; 3] {
    color.map(|c| f32::from(c) / 255.0)
}

/// `ChatFormatting.GRAY` and friends, as RGB.
pub mod colors {
    pub const DARK_PURPLE: [f32; 3] = [170.0 / 255.0, 0.0, 170.0 / 255.0];
    pub const GOLD: [f32; 3] = [1.0, 170.0 / 255.0, 0.0];
    pub const GRAY: [f32; 3] = [170.0 / 255.0; 3];
    pub const DARK_GRAY: [f32; 3] = [85.0 / 255.0; 3];
    pub const BLUE: [f32; 3] = [85.0 / 255.0, 85.0 / 255.0, 1.0];
    pub const GREEN: [f32; 3] = [85.0 / 255.0, 1.0, 85.0 / 255.0];
    pub const DARK_GREEN: [f32; 3] = [0.0, 170.0 / 255.0, 0.0];
    pub const AQUA: [f32; 3] = [85.0 / 255.0, 1.0, 1.0];
    pub const RED: [f32; 3] = [1.0, 85.0 / 255.0, 85.0 / 255.0];
    pub const YELLOW: [f32; 3] = [1.0, 1.0, 85.0 / 255.0];
    pub const LIGHT_PURPLE: [f32; 3] = [1.0, 85.0 / 255.0, 1.0];
    pub const WHITE: [f32; 3] = [1.0, 1.0, 1.0];
}

/// What a hover shows (`HoverEvent`), already turned into text.
#[derive(Clone, Debug, PartialEq)]
pub enum Hover {
    Text(StyledText),
    /// `ShowItem`.
    Item {
        id: String,
        count: i32,
        components: Option<serde_json::Value>,
    },
    /// `EntityTooltipInfo.getTooltipLines`.
    Entity(Vec<StyledText>),
}

/// `ChatFormatting`'s style codes: `§l`, `§o`, `§n`, `§m`, `§k`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Bold,
    Italic,
    Underlined,
    Strikethrough,
    Obfuscated,
}

impl Format {
    pub const ALL: [Self; 5] = [
        Self::Bold,
        Self::Italic,
        Self::Underlined,
        Self::Strikethrough,
        Self::Obfuscated,
    ];

    const fn bit(self) -> u8 {
        1 << self as u8
    }
}

/// Which [`Format`]s a run has.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Formats(u8);

impl Formats {
    #[must_use]
    pub const fn on(self, format: Format) -> bool {
        self.0 & format.bit() != 0
    }

    pub fn set(&mut self, format: Format, on: bool) {
        if on {
            self.0 |= format.bit();
        } else {
            self.0 &= !format.bit();
        }
    }

    pub fn flip(&mut self, format: Format) {
        self.0 ^= format.bit();
    }

    /// These with `format` on.
    #[must_use]
    pub const fn with(self, format: Format) -> Self {
        Self(self.0 | format.bit())
    }
}

/// One run's look and events (`Style`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextStyle {
    /// `None`: the colour the text is drawn in.
    pub color: Option<[f32; 3]>,
    /// Bold, italic, underlined, struck through, obfuscated.
    pub formats: Formats,
    /// `Style.shadowColor`.
    pub shadow_color: Option<[f32; 4]>,
    /// `Style.font`: the font the run is drawn in, `None` for the default.
    pub font: Option<Arc<str>>,
    pub click: Option<Arc<ClickEvent>>,
    pub hover: Option<Arc<Hover>>,
    /// Shift-click inserts it into the chat box.
    pub insertion: Option<Arc<str>>,
    /// The sprite an `object` component's placeholder ([`OBJECT_CHAR`])
    pub sprite: Option<Arc<ObjectInfo>>,
}

/// `ObjectContents.PLACEHOLDER`: the character of an `object` component.
pub const OBJECT_CHAR: char = '\u{FFFC}';

impl TextStyle {
    #[must_use]
    pub fn colored(color: [f32; 3]) -> Self {
        Self {
            color: Some(color),
            ..Self::default()
        }
    }

    /// `Style.applyTo`: this component's own style over its parent's.
    fn apply(&self, style: &Style, lang: &Lang) -> Self {
        let mut out = self.clone();
        if let Some(color) = style.color {
            out.color = Some(color.rgb());
        }
        for (format, own) in [
            (Format::Bold, style.bold),
            (Format::Italic, style.italic),
            (Format::Underlined, style.underlined),
            (Format::Strikethrough, style.strikethrough),
            (Format::Obfuscated, style.obfuscated),
        ] {
            if let Some(on) = own {
                out.formats.set(format, on);
            }
        }
        if let Some(c) = style.shadow_color {
            out.shadow_color = Some(c.map(|v| f32::from(v) / 255.0));
        }
        if let Some(font) = &style.font {
            out.font =
                (font.0 != DEFAULT_FONT && font.0 != "default").then(|| font.0.as_str().into());
        }
        if let Some(click) = &style.click_event {
            out.click = Some(Arc::new(click.clone()));
        }
        if let Some(hover) = &style.hover_event {
            out.hover = Some(Arc::new(match hover {
                HoverEvent::ShowText(value) => Hover::Text(StyledText::from_component(value, lang)),
                HoverEvent::ShowItem {
                    id,
                    count,
                    components,
                } => Hover::Item {
                    id: id.clone(),
                    count: *count,
                    components: components.clone(),
                },
                HoverEvent::ShowEntity { name, id, uuid } => {
                    let (namespace, path) = id.split_once(':').unwrap_or(("minecraft", id));
                    let kind =
                        Component::translatable(format!("entity.{namespace}.{path}"), Vec::new());
                    let kind = Component::translatable("gui.entity_tooltip.type", vec![kind]);
                    Hover::Entity(
                        name.iter()
                            .map(|name| StyledText::from_component(name, lang))
                            .chain([StyledText::from_component(&kind, lang)])
                            .chain(uuid.map(|uuid| StyledText::plain(&uuid.to_string())))
                            .collect(),
                    )
                }
            }));
        }
        if let Some(insertion) = &style.insertion {
            out.insertion = Some(insertion.as_str().into());
        }
        out
    }
}

/// A run of text in one style.
#[derive(Clone, Debug, PartialEq)]
pub struct Span {
    pub text: String,
    pub style: TextStyle,
}

/// A line (or paragraph) of styled runs.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StyledText {
    pub spans: Vec<Span>,
}

impl From<&str> for StyledText {
    fn from(text: &str) -> Self {
        Self::plain(text)
    }
}

impl From<String> for StyledText {
    fn from(text: String) -> Self {
        Self::plain(&text)
    }
}

impl StyledText {
    /// Unstyled text.
    #[must_use]
    pub fn plain(text: &str) -> Self {
        Self::formatted(text)
    }

    /// Text in `color`; its `§` codes override it, `§r` returns to it.
    #[must_use]
    pub fn colored(text: &str, color: [f32; 3]) -> Self {
        let mut out = Self::default();
        out.push_formatted(text, &TextStyle::colored(color));
        out
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.spans.iter().all(|s| s.text.is_empty())
    }

    /// `Component.getString`: the text without its styles.
    #[must_use]
    pub fn to_plain(&self) -> String {
        let mut out = String::new();
        for span in &self.spans {
            match &span.style.sprite {
                Some(info) => {
                    for _ in span.text.chars() {
                        out.push_str(&info.default_fallback());
                    }
                }
                None => out.push_str(&span.text),
            }
        }
        out
    }

    /// Appends `text`, merged into the last run when the style matches.
    pub fn push(&mut self, text: &str, style: &TextStyle) {
        if text.is_empty() {
            return;
        }
        if let Some(last) = self.spans.last_mut()
            && last.style == *style
        {
            last.text.push_str(text);
            return;
        }
        self.spans.push(Span {
            text: text.to_owned(),
            style: style.clone(),
        });
    }

    pub fn append(&mut self, other: &StyledText) {
        for span in &other.spans {
            self.push(&span.text, &span.style);
        }
    }

    /// `Component.withStyle` for all runs that don't set their own colour.
    #[must_use]
    pub fn with_default_color(mut self, color: [f32; 3]) -> Self {
        for span in &mut self.spans {
            span.style.color.get_or_insert(color);
        }
        self
    }

    /// Appends `text`, reading `§` codes in it the way vanilla's legacy formatting does.
    pub fn push_formatted(&mut self, text: &str, base: &TextStyle) {
        let mut style = base.clone();
        let mut chars = text.chars();
        let mut run = String::new();
        while let Some(c) = chars.next() {
            if c != '§' {
                run.push(c);
                continue;
            }
            let Some(code) = chars.next() else { break };
            self.push(&run, &style);
            run.clear();
            apply_code(&mut style, code, base);
        }
        self.push(&run, &style);
    }

    #[must_use]
    pub fn formatted(text: &str) -> Self {
        let mut out = Self::default();
        out.push_formatted(text, &TextStyle::default());
        out
    }

    /// A component, translated with `lang`.
    #[must_use]
    pub fn from_component(component: &Component, lang: &Lang) -> Self {
        let mut out = Self::default();
        out.push_base(component, &TextStyle::default(), lang, Codes::Read);
        out
    }

    /// [`Self::from_component`] with the `§` codes taken out of every string first
    /// (`ComponentRenderUtils.stripColor`, chat colours off).
    #[must_use]
    pub fn from_component_stripped(component: &Component, lang: &Lang) -> Self {
        let mut out = Self::default();
        out.push_base(component, &TextStyle::default(), lang, Codes::Strip);
        out
    }

    /// Appends `component` with `parent` as the style it inherits.
    pub fn push_component(&mut self, component: &Component, parent: &TextStyle, lang: &Lang) {
        self.push_base(component, parent, lang, Codes::Read);
    }

    /// One string of a component, with its `§` codes read or stripped.
    fn push_contents(&mut self, text: &str, style: &TextStyle, codes: Codes) {
        match codes {
            Codes::Read => self.push_formatted(text, style),
            Codes::Strip => self.push_formatted(&strip_formatting(text), style),
        }
    }

    /// `Component.visit`.
    fn push_base(&mut self, base: &Component, parent: &TextStyle, lang: &Lang, codes: Codes) {
        let style = parent.apply(&base.style, lang);
        match &*base.contents {
            Contents::Text(text) => self.push_contents(text, &style, codes),
            Contents::Translatable {
                key,
                fallback,
                args,
            } => self.push_translation(key, fallback.as_deref(), args, (&style, codes), lang),
            Contents::Keybind(keybind) => {
                self.push_contents(&keybind_name(keybind, lang), &style, codes);
            }
            Contents::Selector { selector, .. } => self.push_contents(selector, &style, codes),
            Contents::Score { .. } | Contents::Nbt { .. } => {
                if melon_core::probe::enabled() {
                    let kind = if matches!(&*base.contents, Contents::Score { .. }) {
                        "score"
                    } else {
                        "nbt"
                    };
                    melon_core::probe::count(
                        "text.unsupported",
                        format!("{kind} component (the server resolves it)"),
                    );
                }
            }
            Contents::Object { info, .. } => {
                let mut sprite_style = style.clone();
                sprite_style.sprite = Some(Arc::new(info.clone()));
                let mut text = [0; 4];
                self.push(OBJECT_CHAR.encode_utf8(&mut text), &sprite_style);
            }
        }
        for child in &base.extra {
            self.push_base(child, &style, lang, codes);
        }
    }

    /// `TranslatableContents.decompose`.
    fn push_translation(
        &mut self,
        key: &str,
        fallback: Option<&str>,
        with: &[Component],
        (style, codes): (&TextStyle, Codes),
        lang: &Lang,
    ) {
        let pattern = lang.raw_dynamic(key).or(fallback).unwrap_or(key);
        if melon_core::probe::enabled() && lang.raw_dynamic(key).is_none() {
            melon_core::probe::note("lang.missing", key, || {
                format!("fallback: {}", fallback.unwrap_or("(none)"))
            });
        }
        let mut next = 0;
        let mut rest = pattern;
        while let Some(at) = rest.find('%') {
            self.push_contents(&rest[..at], style, codes);
            rest = &rest[at + 1..];
            let index = if let Some(after) = rest.strip_prefix('%') {
                self.push("%", style);
                rest = after;
                continue;
            } else if let Some(after) = rest.strip_prefix('s') {
                rest = after;
                next += 1;
                next - 1
            } else if let Some((n, after)) = rest
                .split_once("$s")
                .and_then(|(n, after)| Some((n.parse::<usize>().ok()?, after)))
            {
                rest = after;
                n.wrapping_sub(1)
            } else {
                self.push("%", style);
                continue;
            };
            if let Some(arg) = with.get(index) {
                self.push_base(arg, style, lang, codes);
            }
        }
        self.push_contents(rest, style, codes);
    }
}

/// What a component's strings do with their `§` codes.
#[derive(Clone, Copy)]
enum Codes {
    Read,
    Strip,
}

/// `ChatFormatting.stripFormatting`: `text` without its valid `§` codes (`(?i)§[0-9A-FK-OR]`).
#[must_use]
pub fn strip_formatting(text: &str) -> std::borrow::Cow<'_, str> {
    if !text.contains('§') {
        return std::borrow::Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '§'
            && chars.peek().is_some_and(
                |code| matches!(code.to_ascii_lowercase(), '0'..='9' | 'a'..='f' | 'k'..='o' | 'r'),
            )
        {
            chars.next();
        } else {
            out.push(c);
        }
    }
    std::borrow::Cow::Owned(out)
}

/// `KeybindContents`: the key a binding is on, by Melon's fixed defaults.
fn keybind_name(keybind: &str, lang: &Lang) -> String {
    let key = match keybind {
        "key.forward" => "W",
        "key.left" => "A",
        "key.back" => "S",
        "key.right" => "D",
        "key.inventory" => "E",
        "key.drop" => "Q",
        "key.chat" => "T",
        "key.command" => "/",
        "key.otherPlayers" => "P",
        "key.swapOffhand" => "F",
        "key.jump" => "key.keyboard.space",
        "key.sneak" => "key.keyboard.left.shift",
        "key.sprint" => "key.keyboard.left.control",
        "key.playerlist" => "key.keyboard.tab",
        "key.attack" => "key.mouse.left",
        "key.use" => "key.mouse.right",
        "key.pickItem" => "key.mouse.middle",
        "key.togglePerspective" => "key.keyboard.f5",
        "key.screenshot" => "key.keyboard.f2",
        "key.fullscreen" => "key.keyboard.f11",
        other => {
            if let Some(n) = other.strip_prefix("key.hotbar.") {
                return n.to_owned();
            }
            other
        }
    };
    lang.raw_dynamic(key).unwrap_or(key).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stripping_drops_only_valid_codes() {
        assert_eq!(strip_formatting("§cred§Lbold§xkept"), "redbold§xkept");
        assert_eq!(strip_formatting("§§c"), "§");
        let component = Component::text("§cred §lbold");
        let text = StyledText::from_component_stripped(&component, &Lang::empty());
        assert_eq!(text.spans.len(), 1);
        assert_eq!(text.to_plain(), "red bold");
        assert_eq!(text.spans[0].style, TextStyle::default());
    }

    #[test]
    fn formatting_codes_split_runs() {
        let text = StyledText::formatted("a§cb§lc§rd");
        assert_eq!(text.spans.len(), 4);
        assert_eq!(text.spans[1].style.color, Some(rgb([255, 85, 85])));
        assert!(text.spans[2].style.formats.on(Format::Bold));
        assert_eq!(text.spans[2].style.color, Some(rgb([255, 85, 85])));
        assert_eq!(text.spans[3].style, TextStyle::default());
        assert_eq!(text.to_plain(), "abcd");
    }

    #[test]
    fn translations_fill_in_their_arguments() {
        let lang = Lang::empty();
        let component = Component::translatable(
            "chat.type.text",
            vec![Component::text("Steve"), Component::text("hi")],
        );
        assert_eq!(
            StyledText::from_component(&component, &lang).to_plain(),
            "chat.type.text"
        );
        let lang = Lang::from_pairs(&[("chat.type.text", "<%s> %s")]);
        assert_eq!(
            StyledText::from_component(&component, &lang).to_plain(),
            "<Steve> hi"
        );
    }

    #[test]
    fn a_missing_translation_shows_its_fallback() {
        let component = Component::new(Contents::Translatable {
            key: "no.such.key".into(),
            fallback: Some("Hallo %s".into()),
            args: vec![Component::text("Welt")],
        });
        assert_eq!(
            StyledText::from_component(&component, &Lang::empty()).to_plain(),
            "Hallo Welt"
        );
        let lang = Lang::from_pairs(&[("no.such.key", "Hi %s")]);
        assert_eq!(
            StyledText::from_component(&component, &lang).to_plain(),
            "Hi Welt"
        );
    }

    #[test]
    fn an_object_is_one_placeholder_with_its_sprite() {
        let component = melon_protocol::component::decode::component(&serde_json::json!(
            ["a", {"object": "atlas", "sprite": "block/stone", "bold": true}]
        ));
        let text = StyledText::from_component(&component, &Lang::empty());
        assert_eq!(text.to_plain(), "a[block/stone]");
        assert_eq!(text.spans[1].text, "\u{FFFC}");
        assert!(text.spans[0].style.sprite.is_none());
        assert!(text.spans[1].style.sprite.is_some());
        assert!(text.spans[1].style.formats.on(Format::Bold));
    }
}
