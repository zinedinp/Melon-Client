//! What vanilla's Realms code shows as a `Component`, without a language: literal text, a
//! translation key with its arguments, or the first of several that the language has.

use std::fmt;

/// `mco.errorMessage.noDetails`: `RealmsError.NO_MESSAGE`.
pub const NO_MESSAGE_KEY: &str = "mco.errorMessage.noDetails";

/// A `Component` as the Realms service layer builds it; the GUI resolves the keys.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum RealmsMessage {
    /// `Component.literal`.
    Literal(String),
    /// `Component.translatable(key, args...)`.
    Translatable {
        /// The translation key.
        key: String,
        /// Its arguments, in order.
        args: Vec<RealmsMessage>,
    },
    /// The first alternative the language has a translation for; a [`Self::Literal`] always
    /// qualifies. Vanilla's `Language.getInstance().has(key) ? translatable : …` chains, such as
    /// `RealmsError.ErrorWithJsonPayload.errorMessage` and `RealmsText.createComponent(fallback)`.
    FirstAvailable(Vec<RealmsMessage>),
}

impl RealmsMessage {
    /// `Component.literal(text)`.
    #[must_use]
    pub fn literal(text: impl Into<String>) -> Self {
        Self::Literal(text.into())
    }

    /// `Component.translatable(key)`.
    #[must_use]
    pub fn translatable(key: impl Into<String>) -> Self {
        Self::Translatable {
            key: key.into(),
            args: Vec::new(),
        }
    }

    /// `Component.translatable(key, args...)`.
    #[must_use]
    pub fn translatable_with(key: impl Into<String>, args: Vec<RealmsMessage>) -> Self {
        Self::Translatable {
            key: key.into(),
            args,
        }
    }

    /// `RealmsError.NO_MESSAGE`.
    #[must_use]
    pub fn no_details() -> Self {
        Self::translatable(NO_MESSAGE_KEY)
    }

    /// The message to show: a [`Self::FirstAvailable`] narrowed to its first alternative that
    /// `has_translation` knows (or a literal), recursively; the last alternative when none does.
    /// Arguments are left as they are; resolve them the same way.
    #[must_use]
    pub fn resolve(&self, has_translation: &dyn Fn(&str) -> bool) -> &RealmsMessage {
        match self {
            Self::FirstAvailable(alternatives) => {
                for alternative in alternatives {
                    let resolved = alternative.resolve(has_translation);
                    match resolved {
                        Self::Literal(_) => return resolved,
                        Self::Translatable { key, .. } if has_translation(key) => return resolved,
                        _ => {}
                    }
                }
                alternatives
                    .last()
                    .map_or(self, |last| last.resolve(has_translation))
            }
            other => other,
        }
    }
}

impl fmt::Display for RealmsMessage {
    /// The untranslated form, for logs: literals as they are, keys as keys.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Literal(text) => f.write_str(text),
            Self::Translatable { key, args } => {
                f.write_str(key)?;
                if !args.is_empty() {
                    f.write_str("[")?;
                    for (i, arg) in args.iter().enumerate() {
                        if i > 0 {
                            f.write_str(", ")?;
                        }
                        write!(f, "{arg}")?;
                    }
                    f.write_str("]")?;
                }
                Ok(())
            }
            Self::FirstAvailable(alternatives) => match alternatives.first() {
                Some(first) => write!(f, "{first}"),
                None => Ok(()),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_the_first_known_alternative() {
        let message = RealmsMessage::FirstAvailable(vec![
            RealmsMessage::translatable("mco.errorMessage.6002"),
            RealmsMessage::translatable("mco.errorReason.x"),
            RealmsMessage::literal("raw"),
        ]);
        let none = |_: &str| false;
        assert_eq!(message.resolve(&none), &RealmsMessage::literal("raw"));
        let reason = |key: &str| key == "mco.errorReason.x";
        assert_eq!(
            message.resolve(&reason),
            &RealmsMessage::translatable("mco.errorReason.x")
        );
        let nothing = RealmsMessage::FirstAvailable(vec![RealmsMessage::no_details()]);
        assert_eq!(nothing.resolve(&none), &RealmsMessage::no_details());
        assert_eq!(
            RealmsMessage::translatable_with("a", vec![RealmsMessage::literal("b")]).to_string(),
            "a[b]"
        );
    }
}
