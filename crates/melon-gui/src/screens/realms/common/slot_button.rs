//! `RealmsWorldSlotButton`: a world slot's picture, frame and name, for the Configure World
//! screen's Worlds tab and the broken world screen (later parts); the state and the drawing
//! live here, the screens own the buttons.

use melon_services::realms::RealmsMessage;
use melon_services::realms::dto::{Compatibility, RealmsServer};

use super::screen::{COLOR_GRAY, COLOR_SOFT_RED, rgb};
use super::texture::{self, DEFAULT_WORLD_SLOTS, EMPTY_SLOT_LOCATION, TemplateTexture};
use crate::screen::ScreenContext;
use crate::widgets::{Rect, Ui};

/// The minigame slot's index (`slotIndex == 4`).
pub const MINIGAME_SLOT: i32 = 4;
/// `ARGB.colorFromFloat(1, 0.56, 0.56, 0.56)`: an inactive slot's tint.
const INACTIVE_TINT: [f32; 4] = [0.56, 0.56, 0.56, 1.0];
/// `ARGB.colorFromFloat(1, 0.8, 0.8, 0.8)`: the active slot's frame.
const ACTIVE_FRAME_TINT: [f32; 4] = [0.8, 0.8, 0.8, 1.0];

/// `RealmsWorldSlotButton.Action`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlotAction {
    /// `NOTHING`.
    Nothing,
    /// `SWITCH_SLOT`.
    SwitchSlot,
}

/// `RealmsWorldSlotButton.State`.
#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "vanilla's State, field for field"
)]
pub struct SlotState {
    /// `slotName`: the minigame's `mco.worldSlot.minigame`, else the slot's name.
    pub slot_name: RealmsMessage,
    /// `slotVersion`.
    pub slot_version: String,
    /// `compatibility`.
    pub compatibility: Compatibility,
    /// `imageId`.
    pub image_id: i64,
    /// `image`: a template's base64 picture.
    pub image: Option<String>,
    pub empty: bool,
    pub minigame: bool,
    pub action: SlotAction,
    pub hardcore: bool,
    pub active_slot: bool,
}

impl SlotState {
    /// `new State(serverData, slotIndex)`.
    #[must_use]
    pub fn new(server: &RealmsServer, slot_index: i32) -> Self {
        let minigame = slot_index == MINIGAME_SLOT;
        let state = if minigame {
            Self {
                slot_name: RealmsMessage::translatable("mco.worldSlot.minigame"),
                slot_version: String::new(),
                compatibility: Compatibility::Unverifiable,
                image_id: i64::from(server.minigame_id),
                image: server.minigame_image.clone(),
                empty: server.minigame_id == -1,
                minigame,
                action: SlotAction::Nothing,
                hardcore: false,
                active_slot: server.is_minigame_active(),
            }
        } else {
            let slot = server.slot(slot_index);
            Self {
                slot_name: slot.options.slot_name(slot_index),
                slot_version: slot.options.version.clone(),
                compatibility: slot.options.compatibility,
                image_id: slot.options.template_id,
                image: slot.options.template_image.clone(),
                empty: slot.options.empty,
                minigame,
                action: SlotAction::Nothing,
                hardcore: slot.is_hardcore(),
                active_slot: server.active_slot == slot_index && !server.is_minigame_active(),
            }
        };
        Self {
            action: action(state.active_slot, state.empty, server.expired),
            ..state
        }
    }

    /// `isActive()`: a slot without an action can't be pressed.
    #[must_use]
    pub fn is_active(&self) -> bool {
        self.action != SlotAction::Nothing
    }

    /// `setTooltipAndNarration`'s tooltip key: only for a slot that can be switched to.
    #[must_use]
    pub fn tooltip_key(&self) -> Option<&'static str> {
        match self.action {
            SlotAction::SwitchSlot if self.minigame => {
                Some("mco.configure.world.slot.tooltip.minigame")
            }
            SlotAction::SwitchSlot => Some("mco.configure.world.slot.tooltip"),
            SlotAction::Nothing => None,
        }
    }

    /// `extractContents`' picture for slot `slot_index`.
    #[must_use]
    pub fn texture(&self, slot_index: i32) -> TemplateTexture<'_> {
        if self.minigame || (self.image.is_some() && self.image_id != -1 && !self.empty) {
            return match &self.image {
                Some(image) => TemplateTexture::Template { id: "", image },
                None => texture::world_template("", None),
            };
        }
        if self.empty {
            return TemplateTexture::Asset(EMPTY_SLOT_LOCATION);
        }
        usize::try_from(slot_index - 1)
            .ok()
            .and_then(|index| DEFAULT_WORLD_SLOTS.get(index))
            .map_or(TemplateTexture::Asset(EMPTY_SLOT_LOCATION), |id| {
                TemplateTexture::Asset(id)
            })
    }
}

/// `RealmsWorldSlotButton.getAction`.
#[must_use]
pub fn action(active_slot: bool, empty: bool, expired: bool) -> SlotAction {
    if active_slot || (empty && expired) {
        SlotAction::Nothing
    } else {
        SlotAction::SwitchSlot
    }
}

/// `RealmsMainScreen.getVersionComponent(version, isCompatible)`: gray, or soft red when
/// incompatible; nothing for a blank version.
#[must_use]
pub fn version_color(compatible: bool) -> u32 {
    if compatible {
        COLOR_GRAY
    } else {
        COLOR_SOFT_RED
    }
}

/// `RealmsWorldSlotButton.extractContents`: the picture (74x74 scaled into the button less 1
/// on each side), tinted unless active; the frame, highlighted when hovered and switchable;
/// the hardcore heart; the name 14 above the bottom; the active slot's version under it.
///
/// `label` is the button's message (the slot name, and the minigame's name after it).
pub fn draw(
    ui: &mut Ui,
    ctx: &ScreenContext,
    rect: Rect,
    state: &SlotState,
    slot_index: i32,
    highlighted: bool,
    label: &str,
) {
    // `RealmsTextureManager.worldTemplate(String.valueOf(imageId), image)`.
    let id = state.image_id.to_string();
    let texture = match state.texture(slot_index) {
        TemplateTexture::Template { image, .. } => texture::template(&id, image),
        TemplateTexture::Asset(asset) => texture::asset(ctx.assets_root, asset),
    };
    let tint = if state.active_slot {
        [1.0; 4]
    } else {
        INACTIVE_TINT
    };
    if let Some(texture) = texture {
        ui.draw_list.push_rect(
            texture,
            [rect.x + 1.0, rect.y + 1.0, rect.w - 2.0, rect.h - 2.0],
            [0.0, 0.0, 1.0, 1.0],
            tint,
        );
    }
    let frame = ui.assets.realms.slot_frame;
    let frame_tint = if highlighted && state.is_active() {
        [1.0; 4]
    } else if state.active_slot {
        ACTIVE_FRAME_TINT
    } else {
        INACTIVE_TINT
    };
    frame.draw_tinted(ui.draw_list, rect.x, rect.y, rect.w, rect.h, frame_tint);
    if state.hardcore {
        ui.sprite(
            ui.assets.realms.hardcore,
            Rect::new(rect.x + 3.0, rect.y + 4.0, 9.0, 8.0),
        );
    }
    // `slotNameWidget`: scrolling when too wide; cut here.
    let max_w = rect.w - if state.active_slot { 2.0 } else { 0.0 };
    let name = ui.ellipsize(label, max_w);
    let name_w = ui.text_width(&name);
    let center = rect.x + (rect.w / 2.0).floor();
    ui.text(
        &name,
        center - (name_w / 2.0).floor(),
        rect.y + rect.h - 14.0,
        [1.0; 4],
    );
    if state.active_slot && !state.slot_version.trim().is_empty() {
        let color = version_color(state.compatibility.is_compatible());
        ui.centered(
            &state.slot_version,
            center,
            rect.y + rect.h + 2.0,
            rgb(color),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use melon_services::realms::dto::RealmsSlot;

    fn server() -> RealmsServer {
        let mut server = RealmsServer::parse("{}");
        for slot in 1..=3 {
            server.slots.insert(slot, RealmsSlot::defaults(slot));
        }
        server.active_slot = 2;
        server
    }

    #[test]
    fn slot_states_follow_the_server() {
        let mut server = server();
        let active = SlotState::new(&server, 2);
        assert!(active.active_slot);
        assert_eq!(active.action, SlotAction::Nothing);
        assert_eq!(active.tooltip_key(), None);
        let other = SlotState::new(&server, 1);
        assert_eq!(other.action, SlotAction::SwitchSlot);
        assert_eq!(
            other.tooltip_key(),
            Some("mco.configure.world.slot.tooltip")
        );
        let minigame = SlotState::new(&server, MINIGAME_SLOT);
        assert!(minigame.minigame && minigame.empty);
        assert_eq!(
            minigame.tooltip_key(),
            Some("mco.configure.world.slot.tooltip.minigame")
        );
        server.expired = true;
        assert_eq!(
            SlotState::new(&server, MINIGAME_SLOT).action,
            SlotAction::Nothing
        );
        assert_eq!(action(false, true, false), SlotAction::SwitchSlot);
    }

    #[test]
    fn slot_pictures_fall_back_to_the_panoramas() {
        let server = server();
        // `RealmsSlot.defaults` are empty slots; a world fills this one.
        let state = SlotState {
            empty: false,
            ..SlotState::new(&server, 3)
        };
        assert_eq!(
            state.texture(3),
            TemplateTexture::Asset(DEFAULT_WORLD_SLOTS[2])
        );
        let empty = SlotState {
            empty: true,
            ..state.clone()
        };
        assert_eq!(
            empty.texture(3),
            TemplateTexture::Asset(EMPTY_SLOT_LOCATION)
        );
        let template = SlotState {
            image: Some("abc".into()),
            image_id: 5,
            ..state
        };
        assert!(matches!(
            template.texture(3),
            TemplateTexture::Template { image: "abc", .. }
        ));
        assert_eq!(version_color(false), COLOR_SOFT_RED);
    }
}
