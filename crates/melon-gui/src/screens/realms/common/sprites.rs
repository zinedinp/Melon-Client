//! The Realms screens' sprites and small textures, uploaded with the other GUI assets
//! ([`crate::assets::GuiAssets::realms`]). The big ones (the slot pictures) load when first
//! drawn: see [`super::texture::asset_texture`].

use crate::sprite::GuiSprite;
use crate::widgets::button::ButtonTextures;
use melon_assets::assets::Assets;
use melon_render::Resources;
use melon_services::realms::dto::ServiceQuality;

/// Every sprite the Realms screens draw that the other screens don't load already.
pub struct RealmsSprites {
    /// `RealmsScreen.LOGO_LOCATION`: `textures/gui/title/realms.png`, 128x64 of which the top
    /// 128x34 is the logo.
    pub logo: GuiSprite,
    /// `RealmsMainScreen.NO_REALMS_LOCATION`: `textures/gui/realms/no_realms.png`.
    pub no_realms: GuiSprite,
    /// `RealmsPdpScreen`'s `FRIENDS_IMAGE`, `MINIGAMES_IMAGE`, `PRIVATE_SERVER_IMAGE`.
    pub pdp_friends: GuiSprite,
    pub pdp_minigames: GuiSprite,
    pub pdp_private_server: GuiSprite,
    /// `realm_status/expired`, `expires_soon`, `open`, `closed`.
    pub status_expired: GuiSprite,
    pub status_expires_soon: GuiSprite,
    pub status_open: GuiSprite,
    pub status_closed: GuiSprite,
    /// `RealmsMainScreen.HARDCORE_MODE_SPRITE`: `hud/heart/hardcore_full`.
    pub hardcore: GuiSprite,
    /// `icon/info`, `icon/new_realm`, `icon/invite`, `icon/news`, `icon/unseen_notification`,
    /// `icon/trial_available`.
    pub info: GuiSprite,
    pub new_realm: GuiSprite,
    pub invite: GuiSprite,
    pub news: GuiSprite,
    pub unseen_notification: GuiSprite,
    pub trial_available: GuiSprite,
    /// `RealmsMainScreen.CrossButton.SPRITES`: `widget/cross_button`, `_highlighted`.
    pub cross_button: [GuiSprite; 2],
    /// `RealmsPendingInvitesScreen.Entry`'s `pending_invite/accept`, `reject` (each plain,
    /// highlighted).
    pub accept: [GuiSprite; 2],
    pub reject: [GuiSprite; 2],
    /// `RealmsButton.SPRITES`: `widget/realms_button*`.
    pub realms_button: ButtonTextures,
    /// `ServiceQuality.getIcon` in [`ServiceQuality::ALL`] order.
    pub service_quality: [GuiSprite; 5],
    /// `RealmsWorldSlotButton.SLOT_FRAME_SPRITE`: `widget/slot_frame`.
    pub slot_frame: GuiSprite,
    /// `RealmsPlayersTab.PlayerEntry`'s `MAKE_OP_SPRITE`, `REMOVE_OP_SPRITE`,
    /// `REMOVE_PLAYER_SPRITE`: `player_list/make_operator`, `remove_operator`, `remove_player`.
    pub make_operator: GuiSprite,
    pub remove_operator: GuiSprite,
    pub remove_player: GuiSprite,
}

impl RealmsSprites {
    /// Every sprite, uploaded.
    ///
    /// # Errors
    ///
    /// When one can't be uploaded (a missing one is drawn as the missing texture).
    pub fn load(renderer: &mut dyn Resources, assets: &Assets) -> anyhow::Result<Self> {
        // `gui/sprites/<name>.png`, or `gui/<name>.png` for a texture of its own.
        let mut load = |name: &str| {
            let path = if name.starts_with('/') {
                format!("minecraft:gui{name}.png")
            } else {
                format!("minecraft:gui/sprites/{name}.png")
            };
            GuiSprite::load(renderer, assets, &path)
        };
        Ok(Self {
            logo: load("/title/realms")?,
            no_realms: load("/realms/no_realms")?,
            pdp_friends: load("/realms/friends")?,
            pdp_minigames: load("/realms/minigames")?,
            pdp_private_server: load("/realms/private_server")?,
            status_expired: load("realm_status/expired")?,
            status_expires_soon: load("realm_status/expires_soon")?,
            status_open: load("realm_status/open")?,
            status_closed: load("realm_status/closed")?,
            hardcore: load("hud/heart/hardcore_full")?,
            info: load("icon/info")?,
            new_realm: load("icon/new_realm")?,
            invite: load("icon/invite")?,
            news: load("icon/news")?,
            unseen_notification: load("icon/unseen_notification")?,
            trial_available: load("icon/trial_available")?,
            cross_button: [
                load("widget/cross_button")?,
                load("widget/cross_button_highlighted")?,
            ],
            accept: [
                load("pending_invite/accept")?,
                load("pending_invite/accept_highlighted")?,
            ],
            reject: [
                load("pending_invite/reject")?,
                load("pending_invite/reject_highlighted")?,
            ],
            realms_button: ButtonTextures {
                normal: load("widget/realms_button")?,
                highlighted: load("widget/realms_button_highlighted")?,
                disabled: load("widget/realms_button_disabled")?,
            },
            service_quality: [
                load(ServiceQuality::Great.icon())?,
                load(ServiceQuality::Good.icon())?,
                load(ServiceQuality::Okay.icon())?,
                load(ServiceQuality::Poor.icon())?,
                load(ServiceQuality::Unknown.icon())?,
            ],
            slot_frame: load("widget/slot_frame")?,
            make_operator: load("player_list/make_operator")?,
            remove_operator: load("player_list/remove_operator")?,
            remove_player: load("player_list/remove_player")?,
        })
    }

    /// `RealmsButton`'s sprites, for [`Button::textures`](crate::widgets::button::Button).
    #[must_use]
    pub fn realms_button(assets: &crate::assets::GuiAssets) -> &ButtonTextures {
        &assets.realms.realms_button
    }

    /// `ServiceQuality.getIcon`.
    #[must_use]
    pub fn service_quality(&self, quality: ServiceQuality) -> GuiSprite {
        let index = ServiceQuality::ALL
            .iter()
            .position(|q| *q == quality)
            .unwrap_or(ServiceQuality::ALL.len() - 1);
        self.service_quality[index]
    }
}
