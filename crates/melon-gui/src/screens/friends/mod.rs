//! Vanilla's friends screens (`client/gui/screens/friends`): the overlay with its
//! Friends and Pending tabs, the Friends List confirmation, the friends button, and
//! what the game does with the friends state each frame.

mod button;
mod confirm;
mod content;
mod overlay;
pub(crate) mod panel;
pub(crate) mod scroll;
#[cfg(test)]
mod tests;

use std::sync::Arc;

use melon_assets::assets::Assets;
use melon_assets::i18n::Lang;
use melon_base::gfx::TextureId;
use melon_net::friends::{Notice, Whereabouts, public_status};
use melon_settings::options::PresenceSharing;
use melon_protocol::component::ClickEvent;
use melon_render::Resources;
use melon_settings::options::{Config, Toggle};
use melon_world::entity::player::{DEFAULT_SKINS, default_skin, default_skin_texture};
use uuid::Uuid;

use crate::screen::{FriendsRole, ScreenAction};
use crate::sprite::GuiSprite;
use crate::text::{Format, StyledText, TextStyle, colors};
use crate::toast::friend::FriendToast;
use crate::toast::{SystemToast, SystemToastId};
use crate::widgets::button::TabTextures;
use crate::widgets::dialog::DialogScreen;

pub(crate) use button::FriendsButton;
pub use confirm::FriendsListConfirmScreen;
pub use overlay::FriendsOverlayScreen;

/// `CommonLinks.PRIVACY_AND_ONLINE_SETTINGS`.
pub(crate) const PRIVACY_AND_ONLINE_SETTINGS: &str =
    "https://aka.ms/MinecraftJavaXboxPrivacyAndSafety";

/// The friends screens' sprites, and the default skins faces fall back to.
pub struct FriendsSprites {
    /// `friends/background`, `friends/background_dark`, `popup/background`.
    pub background: GuiSprite,
    pub background_dark: GuiSprite,
    pub popup: GuiSprite,
    /// `FriendsOverlayTabButton`'s `friends/button*`, as a tab's states.
    pub tab: TabTextures,
    /// `HeaderAndFooterLayout`'s header behind the profile and search (26.4).
    pub background_light: GuiSprite,
    pub accept: [GuiSprite; 2],
    pub reject: [GuiSprite; 2],
    /// `FriendEntry.profileButton`: `friends/profile`, `friends/profile_highlighted`.
    pub profile: [GuiSprite; 2],
    /// `FriendsListOrder`'s icons.
    pub sort_presence: GuiSprite,
    pub sort_alphabetical: GuiSprite,
    /// `PresenceSharing`'s icons, `none`, `limited`, `all`.
    pub presence: [GuiSprite; 3],
    pub cancel: GuiSprite,
    pub send_request: GuiSprite,
    pub list_separator_top: GuiSprite,
    pub illustration: GuiSprite,
    /// `SpriteIconButton.LOADING_SPRITE`.
    pub loading: GuiSprite,
    pub toast_background: GuiSprite,
    /// `FriendsButton.NOTIFICATION_ICONS`: `notification/1` to `5`, then `more`.
    pub notifications: [GuiSprite; 6],
    /// `DefaultPlayerSkin`'s textures, in [`DEFAULT_SKINS`] order.
    default_skins: Vec<TextureId>,
}

impl FriendsSprites {
    /// Every sprite, uploaded.
    ///
    /// # Errors
    ///
    /// When one is missing from the packs or can't be uploaded.
    pub fn load(renderer: &mut dyn Resources, assets: &Assets) -> anyhow::Result<Self> {
        // 26.4's `FriendsOverlayTabButton`: `friends/tab*`; 26.3 had `friends/button*`.
        let mut first = |ids: &[&str]| {
            let ids: Vec<String> = ids
                .iter()
                .map(|name| format!("minecraft:gui/sprites/{name}.png"))
                .collect();
            let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
            GuiSprite::load_first(renderer, assets, &ids)
        };
        let tab = TabTextures {
            normal: first(&["friends/tab", "friends/button_disabled"])?,
            highlighted: first(&["friends/tab_highlighted", "friends/button_highlighted"])?,
            selected: first(&["friends/tab_selected", "friends/button"])?,
            selected_highlighted: first(&["friends/tab_focused", "friends/button_highlighted"])?,
        };
        // 26.4 moved `friends/loading` to `widget/loading`.
        let loading = first(&["widget/loading", "friends/loading"])?;
        let mut sprite = |name: &str| {
            GuiSprite::load(
                renderer,
                assets,
                &format!("minecraft:gui/sprites/{name}.png"),
            )
        };
        let notifications = [
            sprite("notification/1")?,
            sprite("notification/2")?,
            sprite("notification/3")?,
            sprite("notification/4")?,
            sprite("notification/5")?,
            sprite("notification/more")?,
        ];
        let sprites = Self {
            background: sprite("friends/background")?,
            background_dark: sprite("friends/background_dark")?,
            popup: sprite("popup/background")?,
            tab,
            accept: [
                sprite("friends/accept")?,
                sprite("friends/accept_highlighted")?,
            ],
            reject: [
                sprite("friends/reject")?,
                sprite("friends/reject_highlighted")?,
            ],
            background_light: sprite("friends/background_light")?,
            profile: [
                sprite("friends/profile")?,
                sprite("friends/profile_highlighted")?,
            ],
            sort_presence: sprite("friends/sort_presence")?,
            sort_alphabetical: sprite("friends/sort_alphabetical")?,
            presence: [
                sprite(PresenceSharing::None.sprite())?,
                sprite(PresenceSharing::Limited.sprite())?,
                sprite(PresenceSharing::All.sprite())?,
            ],
            cancel: sprite("friends/cancel")?,
            send_request: sprite("friends/send_request")?,
            list_separator_top: sprite("friends/list_separator_top")?,
            illustration: sprite("friends/illustrations_00")?,
            loading,
            toast_background: sprite("friends/toast_background")?,
            notifications,
            default_skins: Vec::new(),
        };
        let default_skins = (0..DEFAULT_SKINS.len())
            .map(|i| renderer.asset_texture(assets, &default_skin_texture(i)))
            .collect::<anyhow::Result<_>>()?;
        Ok(Self {
            default_skins,
            ..sprites
        })
    }

    /// `DefaultPlayerSkin.get(id)`'s texture.
    #[must_use]
    pub fn default_skin(&self, id: Uuid) -> TextureId {
        self.default_skins[default_skin(id)]
    }
}

/// Whether the friends feature can be used: a Microsoft account whose
/// attributes are in (vanilla's `!isDemo() && !isOfflineDeveloperMode()`).
#[must_use]
pub fn available() -> bool {
    melon_net::friends::get().is_some()
}

/// `OnlineOptionsScreen.confirmFriendsListEnabled` with the overlay as what is
/// opened: the overlay, or first the Friends List confirmation. `None` without
/// the friends feature. `has_background`: a screen stays drawn under it.
#[must_use]
pub fn open(has_background: bool) -> Option<ScreenAction> {
    let friends = melon_net::friends::get()?;
    Some(if friends.friend_list_enabled() {
        ScreenAction::open(FriendsOverlayScreen::new(has_background))
    } else {
        ScreenAction::open(FriendsListConfirmScreen::before_overlay(has_background))
    })
}

/// `Minecraft.toggleFriendsScreen` for the screen on top (`None`: none open):
/// what the friends key does, if anything.
#[must_use]
pub fn toggle(top: Option<FriendsRole>, in_world: bool) -> Option<ScreenAction> {
    match top {
        Some(FriendsRole::Overlay { typing: false }) => Some(ScreenAction::Back),
        Some(FriendsRole::Host) => open(true),
        None if in_world => open(false),
        Some(FriendsRole::Overlay { typing: true } | FriendsRole::Other) | None => None,
    }
}

/// The friends' part of a frame: the overlay's polling interval, the toasts that
/// came, and the presence (`PresenceHandler.tick`). `top` is the top screen's role,
/// `at` where the player is.
pub fn frame(lang: &Lang, config: &Config, top: Option<FriendsRole>, at: Whereabouts) {
    let Some(friends) = melon_net::friends::get() else {
        return;
    };
    friends.set_foreground(matches!(top, Some(FriendsRole::Overlay { .. })));
    let in_world = at != Whereabouts::Menus;
    friends.set_toasts_blocked(in_world && !config.toggles.on(Toggle::InGameNotification));
    friends.tick_presence(public_status(config.share_presence, at));
    show_notices(&friends, lang);
}

/// The toasts the friends state asked for.
fn show_notices(friends: &Arc<melon_net::friends::Friends>, lang: &Lang) {
    let notices = friends.take_notices();
    if notices.is_empty() {
        return;
    }
    let mut toasts = crate::toast::manager();
    for notice in notices {
        match notice {
            Notice::Toast { kind, name, face } => {
                let message = StyledText::plain(&lang.format(kind.message_key(), &[&name]));
                toasts.add(FriendToast::new(face, message));
            }
            Notice::Failure(key) => SystemToast::add_or_update(
                &mut toasts,
                SystemToastId::FriendSystemNotification,
                StyledText::plain(lang.get(key)),
                None,
            ),
        }
    }
}

/// `SystemToast.addOrUpdate(FRIEND_SYSTEM_NOTIFICATION, text)`.
pub(crate) fn system_toast(text: &str) {
    SystemToast::add_or_update(
        &mut crate::toast::manager(),
        SystemToastId::FriendSystemNotification,
        StyledText::plain(text),
        None,
    );
}

/// `key`'s text with `link_key`'s in place of its `%s`, the link underlined in
/// `link_color` and opening [`PRIVACY_AND_ONLINE_SETTINGS`].
pub(crate) fn linked_text(
    lang: &Lang,
    key: &'static str,
    link_key: &'static str,
    color: Option<[f32; 3]>,
    link_color: [f32; 3],
) -> StyledText {
    let base = TextStyle {
        color,
        ..TextStyle::default()
    };
    let link = TextStyle {
        color: Some(link_color),
        formats: base.formats.with(Format::Underlined),
        click: Some(Arc::new(ClickEvent::OpenUrl {
            url: PRIVACY_AND_ONLINE_SETTINGS.to_owned(),
        })),
        ..TextStyle::default()
    };
    let mut text = StyledText::default();
    let template = lang.get(key);
    let mut parts = template.splitn(2, "%s");
    text.push(parts.next().unwrap_or_default(), &base);
    if let Some(rest) = parts.next() {
        text.push(lang.get(link_key), &link);
        text.push(rest, &base);
    }
    text
}

/// `key`'s text in `color`, with `formats`.
pub(crate) fn styled_key(
    lang: &Lang,
    key: &'static str,
    color: Option<[f32; 3]>,
    formats: &[Format],
) -> StyledText {
    let mut style = TextStyle {
        color,
        ..TextStyle::default()
    };
    for &format in formats {
        style.formats.set(format, true);
    }
    let mut text = StyledText::default();
    text.push(lang.get(key), &style);
    text
}

/// `PrivacyConfirmLinkScreen.confirmLinkNow(PRIVACY_AND_ONLINE_SETTINGS)`.
///
/// Its title is yellow but not underlined: Melon's dialog screen draws plain lines.
#[must_use]
pub(crate) fn privacy_link_screen() -> DialogScreen {
    const BUTTON_W: f32 = 100.0;
    let url = PRIVACY_AND_ONLINE_SETTINGS.to_owned();
    DialogScreen::new()
        .line("gui.privacy_link.title", [1.0, 1.0, 0.0, 1.0])
        .line("gui.privacy_link.message", [1.0; 4])
        .line(url.clone(), [1.0; 4])
        .button("chat.link.open", BUTTON_W, |_| {
            ScreenAction::OpenUrl(PRIVACY_AND_ONLINE_SETTINGS.to_owned())
        })
        .button("chat.copy", BUTTON_W, move |_| {
            ScreenAction::Copy(url.clone())
        })
        .button("gui.cancel", BUTTON_W, |_| ScreenAction::Back)
}

/// `ChatFormatting.GRAY`.
pub(crate) const GRAY: [f32; 3] = colors::GRAY;
