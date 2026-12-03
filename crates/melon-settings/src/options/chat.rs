//! `Options`' chat settings, grouped as `ChatScreen` and the chat HUD use them.

use super::ChatVisibility;
use melon_core::flags;
use melon_core::flags::Flags;
use miraculix::cast::Cast;

flags! {
    /// `ChatOptionsScreen`'s on/off options.
    pub enum ChatToggle {
        /// `chatColors`: show text colours, or everything in white.
        Colors = "chatColors", on;
        /// `chatLinks`: web links are clickable.
        Links = "chatLinks", on;
        /// `chatLinksPrompt`: ask before opening one.
        LinksPrompt = "chatLinksPrompt", on;
        /// `backgroundForChatOnly`: off puts that opacity behind name tags and text displays too.
        BackgroundForChatOnly = "backgroundForChatOnly", on;
        /// `autoSuggestions`: command suggestions pop up while typing.
        AutoSuggestions = "autoSuggestions", on;
        /// `hideMatchedNames`.
        HideMatchedNames = "hideMatchedNames", on;
        /// `reducedDebugInfo`.
        ReducedDebugInfo = "reducedDebugInfo", off;
        /// `onlyShowSecureChat`.
        OnlyShowSecureChat = "onlyShowSecureChat", off;
        /// `saveChatDrafts`: keep an unsent message when the chat is closed.
        SaveDrafts = "saveChatDrafts", off;
    }
}

/// The options of vanilla's `ChatOptionsScreen` (the narrator aside).
#[derive(Clone, Debug, PartialEq)]
pub struct ChatSettings {
    /// The on/off options.
    pub toggles: Flags<ChatToggle>,
    pub visibility: ChatVisibility,
    /// `chatOpacity`, `0..=1` (shown as `10%..=100%`).
    pub opacity: f64,
    /// `textBackgroundOpacity`, `0..=1`.
    pub background_opacity: f64,
    /// `chatScale`, `0..=1`.
    pub scale: f64,
    /// `chatLineSpacing`, `0..=1`.
    pub line_spacing: f64,
    /// `chatDelay`, seconds `0..=6` in tenths.
    pub delay: f64,
    /// `chatWidth`, `0..=1` of `40..=320` pixels.
    pub width: f64,
    /// `chatHeightFocused`/`chatHeightUnfocused`, `0..=1` of `20..=180`.
    pub height_focused: f64,
    pub height_unfocused: f64,
}

impl ChatSettings {
    /// `Options.getBackgroundOpacity`: the text background outside the chat.
    #[must_use]
    pub fn world_background_opacity(&self, default: f32) -> f32 {
        if self.toggles.on(ChatToggle::BackgroundForChatOnly) {
            default
        } else {
            self.background_opacity.nearest_as::<f32>()
        }
    }
}

impl Default for ChatSettings {
    fn default() -> Self {
        Self {
            toggles: Flags::default(),
            visibility: ChatVisibility::Full,
            opacity: 1.0,
            background_opacity: 0.5,
            scale: 1.0,
            line_spacing: 0.0,
            delay: 0.0,
            width: 1.0,
            height_focused: 1.0,
            height_unfocused: 70.0 / 160.0,
        }
    }
}
