//! What a Realms screen shows: a `Component`, or a [`RealmsMessage`] from the service layer,
//! resolved against the language when the screen is laid out.

use crate::text::StyledText;
use melon_assets::i18n::Lang;
use melon_protocol::component::{Component, Style, TextColor};
use melon_services::realms::RealmsMessage;

/// A `Component` as the Realms screens take it.
#[derive(Clone, Debug, PartialEq)]
pub enum RealmsText {
    /// Built by the GUI, styles and all.
    Component(Component),
    /// From the service layer; its keys are looked up when shown.
    Service(RealmsMessage),
}

impl From<Component> for RealmsText {
    fn from(component: Component) -> Self {
        Self::Component(component)
    }
}

impl From<RealmsMessage> for RealmsText {
    fn from(message: RealmsMessage) -> Self {
        Self::Service(message)
    }
}

impl From<&'static str> for RealmsText {
    /// A translation key: `Component.translatable(key)`.
    fn from(key: &'static str) -> Self {
        Self::Component(key_component(key))
    }
}

impl RealmsText {
    /// The component in `lang`.
    #[must_use]
    pub fn component(&self, lang: &Lang) -> Component {
        match self {
            Self::Component(component) => component.clone(),
            Self::Service(message) => message_component(message, lang),
        }
    }

    /// The text in `lang`, styled.
    #[must_use]
    pub fn styled(&self, lang: &Lang) -> StyledText {
        StyledText::from_component(&self.component(lang), lang)
    }

    /// The text in `lang`, without its styles.
    #[must_use]
    pub fn plain(&self, lang: &Lang) -> String {
        self.styled(lang).to_plain()
    }
}

/// `Component.translatable(key)`.
#[must_use]
pub fn key_component(key: &str) -> Component {
    Component::translatable(key, Vec::new())
}

/// `Component.translatable(key, args...)`.
#[must_use]
pub fn key_with(key: &str, args: Vec<Component>) -> Component {
    Component::translatable(key, args)
}

/// `component.withColor(rgb)`.
#[must_use]
pub fn colored(component: Component, rgb: u32) -> Component {
    let [_, r, g, b] = rgb.to_be_bytes();
    component.with_style(Style::colored(TextColor([r, g, b])))
}

/// `component.withStyle(ChatFormatting.BOLD)`.
#[must_use]
pub fn bold(component: Component) -> Component {
    let style = Style {
        bold: Some(true),
        ..(*component.style).clone()
    };
    component.with_style(style)
}

/// A [`RealmsMessage`] as a component: its first alternative `lang` has
/// ([`RealmsMessage::resolve`]), arguments too.
#[must_use]
pub fn message_component(message: &RealmsMessage, lang: &Lang) -> Component {
    match message.resolve(&|key| lang.has(key)) {
        RealmsMessage::Literal(text) => Component::text(text.clone()),
        RealmsMessage::Translatable { key, args } => Component::translatable(
            key.clone(),
            args.iter()
                .map(|arg| message_component(arg, lang))
                .collect(),
        ),
        RealmsMessage::FirstAvailable(_) => Component::empty(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn service_messages_take_the_first_known_alternative() {
        let lang = Lang::from_pairs(&[
            ("mco.errorMessage.6002", "Terms of Service not accepted"),
            ("x.args", "%s and %s"),
        ]);
        let message = RealmsMessage::FirstAvailable(vec![
            RealmsMessage::translatable("mco.errorMessage.6002"),
            RealmsMessage::literal("raw"),
        ]);
        assert_eq!(
            RealmsText::from(message).plain(&lang),
            "Terms of Service not accepted"
        );
        let unknown = RealmsMessage::FirstAvailable(vec![
            RealmsMessage::translatable("mco.errorMessage.1"),
            RealmsMessage::literal("raw"),
        ]);
        assert_eq!(RealmsText::from(unknown).plain(&lang), "raw");
        let with_args = RealmsMessage::translatable_with(
            "x.args",
            vec![RealmsMessage::literal("a"), RealmsMessage::literal("b")],
        );
        assert_eq!(RealmsText::from(with_args).plain(&lang), "a and b");
        assert_eq!(RealmsText::from("x.args").plain(&lang), "%s and %s");
    }
}
