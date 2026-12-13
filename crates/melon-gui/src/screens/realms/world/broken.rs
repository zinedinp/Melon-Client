//! `RealmsBrokenWorldScreen`: a realm whose world needs a reset. Each slot can be played
//! (switched to and joined) or, for the active one, downloaded first.

use std::sync::Arc;
use std::time::Instant;

use melon_services::realms::dto::{RealmsServer, State, WorldDownload};
use miraculix::cast::Cast;

use super::download::RealmsDownloadLatestWorldScreen;
use super::replacing;
use super::tasks::switch_slot_task;
use crate::screen::{CursorKind, Screen, ScreenAction, ScreenContext, TextEvent};
use crate::screens::realms::common::error::RealmsGenericErrorScreen;
use crate::screens::realms::common::popup;
use crate::screens::realms::common::screen::{COLOR_LIGHT_GRAY, Inbox, rgb, row};
use crate::screens::realms::common::session::Realms;
use crate::screens::realms::common::task::{RealmsLongRunningMcoTaskScreen, Step};
use crate::screens::realms::common::text::RealmsText;
use crate::screens::realms::common::texture::{
    self, DEFAULT_WORLD_SLOTS, EMPTY_SLOT_LOCATION, TemplateTexture,
};
use crate::screens::realms::common::util::{Pending, supply_async};
use crate::screens::realms::connect;
use crate::screens::realms::server_tasks::open_server_task;
use crate::widgets::Ui;
use crate::widgets::button::Button;
use crate::widgets::set::{KeyResult, WidgetSet};

/// `getFramePositionX`: 110 between the frames; the slot buttons are 80 wide.
const FRAME_STEP: f32 = 110.0;
const SLOT_BUTTON_W: f32 = 80.0;
const BUTTON_H: f32 = 20.0;
/// The Back button's width.
const BACK_W: f32 = 150.0;
/// `extractSlotFrame`: the frame, the picture inside it, the name's y.
const FRAME_SIZE: f32 = 80.0;
const PICTURE_INSET: f32 = 3.0;
const PICTURE_SIZE: f32 = 74.0;
const NAME_Y: f32 = 66.0;
/// The title's y and the message lines' step.
const TITLE_Y: f32 = 17.0;
const MESSAGE_STEP: f32 = 12.0;
/// `message`.
const MESSAGE: [&str; 2] = [
    "mco.brokenworld.message.line1",
    "mco.brokenworld.message.line2",
];
/// The inactive picture's and frame's tint (`ARGB.colorFromFloat(1, 0.56, 0.56, 0.56)`).
const INACTIVE_TINT: [f32; 4] = [0.56, 0.56, 0.56, 1.0];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Id {
    Back,
    Slot(i32),
}

/// What a slot's button does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlotKind {
    /// `mco.brokenworld.play`: switch to the slot and join.
    Play,
    /// `mco.brokenworld.download`: the active (broken) slot's world.
    Download,
}

/// `addButtons`' button for one slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SlotButton {
    pub slot: i32,
    pub kind: SlotKind,
    /// `active`.
    pub active: bool,
    /// The message: play, download, or downloaded.
    pub label: &'static str,
}

/// `addButtons`: a Play button for each slot that isn't the active one (any slot while a
/// minigame runs), off for an empty slot; Download for the active one; a downloaded slot's
/// button off and `mco.brokenworld.downloaded`.
#[must_use]
pub fn slot_buttons(server: &RealmsServer, downloaded: &[i32]) -> Vec<SlotButton> {
    server
        .slots
        .iter()
        .map(|(&slot, realms_slot)| {
            let can_play = slot != server.active_slot || server.is_minigame_active();
            let mut button = if can_play {
                SlotButton {
                    slot,
                    kind: SlotKind::Play,
                    active: !realms_slot.options.empty,
                    label: "mco.brokenworld.play",
                }
            } else {
                SlotButton {
                    slot,
                    kind: SlotKind::Download,
                    active: true,
                    label: "mco.brokenworld.download",
                }
            };
            if downloaded.contains(&slot) {
                button.active = false;
                button.label = "mco.brokenworld.downloaded";
            }
            button
        })
        .collect()
}

/// `extractSlotFrame`'s picture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SlotPicture {
    /// A pack texture.
    Asset(&'static str),
    /// A template's picture (`RealmsTextureManager.worldTemplate`); `None` is the default
    /// template icon.
    Template { id: String, image: Option<String> },
}

impl SlotPicture {
    fn texture(&self) -> TemplateTexture<'_> {
        match self {
            Self::Asset(id) => TemplateTexture::Asset(id),
            Self::Template { id, image } => texture::world_template(id, image.as_deref()),
        }
    }
}

/// The picture of `slot`: empty, its template's, the slot's default, else the minigame's.
#[must_use]
pub fn slot_picture(server: &RealmsServer, slot: i32) -> SlotPicture {
    let options = server.slot(slot).options;
    if options.empty {
        return SlotPicture::Asset(EMPTY_SLOT_LOCATION);
    }
    if let Some(image) = options.template_image.filter(|_| options.template_id != -1) {
        return SlotPicture::Template {
            id: options.template_id.to_string(),
            image: Some(image),
        };
    }
    let default = usize::try_from(slot - 1)
        .ok()
        .and_then(|index| DEFAULT_WORLD_SLOTS.get(index));
    match default {
        Some(id) => SlotPicture::Asset(id),
        None => SlotPicture::Template {
            id: server.minigame_id.to_string(),
            image: server.minigame_image.clone(),
        },
    }
}

/// `RealmsBrokenWorldScreen`.
pub struct RealmsBrokenWorldScreen {
    session: Arc<Realms>,
    server_id: i64,
    is_minigame_title: bool,
    /// `fetchServerData`.
    fetch: Option<Pending<RealmsServer>>,
    server: Option<RealmsServer>,
    /// `slotsThatHasBeenDownloaded`.
    downloaded: Vec<i32>,
    /// Slots whose world the download screen reported down.
    downloaded_inbox: Inbox<i32>,
    /// The switch-slot task ended: `doSwitchOrReset`.
    switched: Inbox<()>,
    /// `doSwitchOrReset`'s own realm fetch.
    own_realm: Option<Pending<RealmsServer>>,
    /// The download popup's Continue: the slot and its world name.
    download_asked: Inbox<(i32, String)>,
    /// `downloadWorld`'s `requestDownloadInfo`.
    download_info: Option<(Pending<WorldDownload>, i32, String)>,
    widgets: WidgetSet<Id>,
    opened: Instant,
    width: f32,
    left_x: f32,
}

impl RealmsBrokenWorldScreen {
    /// `new RealmsBrokenWorldScreen(lastScreen, serverId, isMinigame)`, fetching the realm.
    #[must_use]
    pub fn new(session: Arc<Realms>, server_id: i64, is_minigame: bool) -> Self {
        let fetch = supply_async(&session.client(), "Couldn't get own world", move |client| {
            client.get_own_realm(server_id)
        });
        Self {
            session,
            server_id,
            is_minigame_title: is_minigame,
            fetch: Some(fetch),
            server: None,
            downloaded: Vec::new(),
            downloaded_inbox: Inbox::new(),
            switched: Inbox::new(),
            own_realm: None,
            download_asked: Inbox::new(),
            download_info: None,
            widgets: Self::widgets(None, &[]),
            opened: Instant::now(),
            width: 0.0,
            left_x: 0.0,
        }
    }

    /// Back and the slot buttons.
    fn widgets(server: Option<&RealmsServer>, downloaded: &[i32]) -> WidgetSet<Id> {
        let mut widgets =
            WidgetSet::new().with_button(Id::Back, Button::sized("gui.back", BACK_W, BUTTON_H));
        let buttons = server.map(|server| slot_buttons(server, downloaded));
        for button in buttons.unwrap_or_default() {
            let id = Id::Slot(button.slot);
            widgets = widgets.with_button(id, Button::sized(button.label, SLOT_BUTTON_W, BUTTON_H));
            widgets.set_enabled(id, button.active);
        }
        widgets
    }

    /// `clearWidgets(); addButtons()`.
    fn rebuild(&mut self) {
        self.widgets = Self::widgets(self.server.as_ref(), &self.downloaded);
        self.layout();
    }

    fn frame_x(&self, slot: i32) -> f32 {
        self.left_x + (slot - 1).nearest_as::<f32>() * FRAME_STEP
    }

    fn layout(&mut self) {
        self.widgets.set_position(
            Id::Back,
            ((self.width - BACK_W) / 2.0).trunc(),
            row(13) - 5.0,
        );
        let slots: Vec<i32> = self
            .server
            .iter()
            .flat_map(|server| server.slots.keys().copied())
            .collect();
        for slot in slots {
            let x = self.frame_x(slot);
            self.widgets.set_position(Id::Slot(slot), x, row(8));
        }
    }

    fn is_minigame(&self) -> bool {
        self.server
            .as_ref()
            .is_some_and(RealmsServer::is_minigame_active)
    }

    /// A slot's button.
    fn slot_pressed(&mut self, slot: i32, ctx: &ScreenContext) -> ScreenAction {
        let Some(server) = &self.server else {
            return ScreenAction::None;
        };
        let kind = slot_buttons(server, &self.downloaded)
            .into_iter()
            .find(|button| button.slot == slot)
            .map(|button| button.kind);
        match kind {
            // `new RealmsLongRunningMcoTaskScreen(lastScreen, new SwitchSlotTask(serverId,
            // slot, this::doSwitchOrReset))`.
            Some(SlotKind::Play) => {
                let switched = self.switched.clone();
                ScreenAction::open(RealmsLongRunningMcoTaskScreen::new(
                    vec![switch_slot_task(
                        self.session.client(),
                        server.id,
                        slot,
                        Step::Done(()),
                    )],
                    move |()| {
                        switched.send(());
                        ScreenAction::Back
                    },
                ))
            }
            // The info popup, then `downloadWorld(slot)`.
            Some(SlotKind::Download) => {
                let name = server.world_name(slot, &|message| {
                    RealmsText::from(message.clone()).plain(ctx.lang)
                });
                let asked = self.download_asked.clone();
                ScreenAction::open(popup::info(
                    "mco.configure.world.restore.download.question.line1",
                    move |_| {
                        asked.send((slot, name.clone()));
                        ScreenAction::Back
                    },
                ))
            }
            None => ScreenAction::None,
        }
    }

    /// `doSwitchOrReset`: a closed realm opened and joined; an open one fetched again and
    /// joined.
    fn do_switch_or_reset(&mut self) -> ScreenAction {
        let Some(server) = self.server.clone() else {
            return ScreenAction::None;
        };
        if server.state == State::Closed {
            let session = Arc::clone(&self.session);
            let mut opened = server;
            return ScreenAction::open(RealmsLongRunningMcoTaskScreen::new(
                vec![open_server_task(self.session.client(), opened.id)],
                move |()| {
                    opened.state = State::Open;
                    replacing(connect::play(&session, &opened, false))
                },
            ));
        }
        let server_id = self.server_id;
        self.own_realm = Some(supply_async(
            &self.session.client(),
            "Couldn't get own world",
            move |client| client.get_own_realm(server_id),
        ));
        ScreenAction::None
    }

    fn press(&mut self, id: Id, ctx: &ScreenContext) -> ScreenAction {
        ctx.click();
        match id {
            Id::Back => ScreenAction::Back,
            Id::Slot(slot) => self.slot_pressed(slot, ctx),
        }
    }

    /// `extractSlotFrame`.
    fn draw_frame(&self, ui: &mut Ui, ctx: &ScreenContext, server: &RealmsServer, slot: i32) {
        let x = self.frame_x(slot);
        let y = row(1) + 5.0;
        let active = server.active_slot == slot && !self.is_minigame();
        let tint = if active {
            let ticks = (self.opened.elapsed().as_millis() / 50).nearest_as::<f32>();
            let c = 0.9 + 0.1 * (ticks * 0.2).cos();
            [c, c, c, 1.0]
        } else {
            INACTIVE_TINT
        };
        let picture = slot_picture(server, slot);
        if let Some(texture) = texture::get(ctx.assets_root, picture.texture()) {
            ui.draw_list.push_rect(
                texture,
                [
                    x + PICTURE_INSET,
                    y + PICTURE_INSET,
                    PICTURE_SIZE,
                    PICTURE_SIZE,
                ],
                [0.0, 0.0, 1.0, 1.0],
                tint,
            );
        }
        let frame = ui.assets.realms.slot_frame;
        let frame_tint = if active { [1.0; 4] } else { INACTIVE_TINT };
        frame.draw_tinted(ui.draw_list, x, y, FRAME_SIZE, FRAME_SIZE, frame_tint);
        let name = RealmsText::from(server.slot(slot).options.slot_name(slot)).plain(ctx.lang);
        ui.centered(&name, x + FRAME_SIZE / 2.0, y + NAME_Y, [1.0; 4]);
    }
}

impl Screen for RealmsBrokenWorldScreen {
    /// `init`: `leftX`, Back, and the slot buttons once the realm is in.
    fn resize(&mut self, ctx: &ScreenContext) {
        let (width, _) = ctx.size();
        self.width = width;
        self.left_x = (width / 2.0).floor() - 150.0;
        self.layout();
    }

    fn poll(&mut self) -> ScreenAction {
        if let Some(fetch) = &mut self.fetch
            && let Some(answer) = fetch.poll()
        {
            self.fetch = None;
            match answer {
                Ok(server) => {
                    self.server = Some(server);
                    self.rebuild();
                }
                // `createErrorScreen`: the error, then back to `lastScreen`.
                Err(error) => {
                    return ScreenAction::Replace(Box::new(RealmsGenericErrorScreen::service(
                        &error,
                    )));
                }
            }
        }
        let downloaded = self.downloaded_inbox.take();
        if !downloaded.is_empty() {
            self.downloaded.extend(downloaded);
            self.rebuild();
        }
        if !self.switched.take().is_empty() {
            return self.do_switch_or_reset();
        }
        if let Some(pending) = &mut self.own_realm
            && let Some(answer) = pending.poll()
        {
            self.own_realm = None;
            return match answer {
                Ok(own_realm) => connect::play(&self.session, &own_realm, false),
                Err(error) => ScreenAction::open(RealmsGenericErrorScreen::service(&error)),
            };
        }
        if let Some((slot, name)) = self.download_asked.take().pop() {
            let realm_id = self.server.as_ref().map_or(self.server_id, |s| s.id);
            let pending = supply_async(
                &self.session.client(),
                "Couldn't download world data",
                move |client| client.request_download_info(realm_id, slot),
            );
            self.download_info = Some((pending, slot, name));
        }
        if let Some((pending, slot, name)) = &mut self.download_info
            && let Some(answer) = pending.poll()
        {
            let (slot, name) = (*slot, name.clone());
            self.download_info = None;
            return match answer {
                Ok(download) => {
                    let inbox = self.downloaded_inbox.clone();
                    ScreenAction::open(RealmsDownloadLatestWorldScreen::new(
                        Arc::clone(&self.session),
                        download,
                        name,
                        Some(Box::new(move || inbox.send(slot))),
                    ))
                }
                Err(error) => ScreenAction::open(RealmsGenericErrorScreen::service(&error)),
            };
        }
        ScreenAction::None
    }

    fn upload_images(
        &mut self,
        upload: &mut dyn FnMut(&image::RgbaImage) -> Option<melon_base::gfx::TextureId>,
    ) {
        texture::upload_pending(upload);
    }

    fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.widgets.hover(x, y);
    }

    fn cursor(&self) -> CursorKind {
        self.widgets.cursor().unwrap_or_default()
    }

    fn on_click(&mut self, x: f32, y: f32, ctx: &ScreenContext) -> ScreenAction {
        match self.widgets.click(x, y) {
            Some(id) => self.press(id, ctx),
            None => ScreenAction::None,
        }
    }

    fn on_text_event(&mut self, event: TextEvent, ctx: &ScreenContext) -> ScreenAction {
        match self.widgets.key(&event) {
            KeyResult::Pressed(id) => self.press(id, ctx),
            _ => ScreenAction::None,
        }
    }

    fn draw(&self, ui: &mut Ui, ctx: &ScreenContext) {
        ui.menu_background();
        let center = (self.width / 2.0).floor();
        let title = ui.tr(if self.is_minigame_title {
            "mco.brokenworld.minigame.title"
        } else {
            "mco.brokenworld.title"
        });
        ui.centered(title, center, TITLE_Y, [1.0; 4]);
        for (i, key) in MESSAGE.iter().enumerate() {
            let line = ui.tr(key);
            let y = row(-1) + 3.0 + i.nearest_as::<f32>() * MESSAGE_STEP;
            ui.centered(line, center, y, rgb(COLOR_LIGHT_GRAY));
        }
        if let Some(server) = &self.server {
            for &slot in server.slots.keys() {
                self.draw_frame(ui, ctx, server, slot);
            }
        }
        self.widgets.draw(ui);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use melon_services::realms::dto::RealmsSlot;

    fn server() -> RealmsServer {
        let mut server = RealmsServer::parse("{}");
        for slot in 1..=3 {
            let mut realms_slot = RealmsSlot::defaults(slot);
            realms_slot.options.empty = false;
            server.slots.insert(slot, realms_slot);
        }
        server.active_slot = 2;
        server
    }

    #[test]
    fn the_active_slot_downloads_and_the_others_play() {
        let mut server = server();
        if let Some(slot) = server.slots.get_mut(&3) {
            slot.options.empty = true;
        }
        let buttons = slot_buttons(&server, &[]);
        assert_eq!(buttons.len(), 3);
        assert_eq!(
            buttons[0],
            SlotButton {
                slot: 1,
                kind: SlotKind::Play,
                active: true,
                label: "mco.brokenworld.play"
            }
        );
        assert_eq!(buttons[1].kind, SlotKind::Download);
        assert!(buttons[1].active);
        // An empty slot can't be played.
        assert_eq!(buttons[2].kind, SlotKind::Play);
        assert!(!buttons[2].active);

        let downloaded = slot_buttons(&server, &[2]);
        assert_eq!(downloaded[1].label, "mco.brokenworld.downloaded");
        assert!(!downloaded[1].active);
    }

    #[test]
    fn a_minigame_lets_every_slot_play() {
        let mut server = server();
        server.minigame_id = 5;
        server.world_type = melon_services::realms::dto::WorldType::Minigame;
        assert!(server.is_minigame_active());
        assert!(
            slot_buttons(&server, &[])
                .iter()
                .all(|button| button.kind == SlotKind::Play)
        );
    }

    #[test]
    fn slot_pictures_follow_vanilla() {
        let mut server = server();
        assert_eq!(
            slot_picture(&server, 1),
            SlotPicture::Asset(DEFAULT_WORLD_SLOTS[0])
        );
        if let Some(slot) = server.slots.get_mut(&2) {
            slot.options.template_id = 12;
            slot.options.template_image = Some("abc".into());
        }
        assert_eq!(
            slot_picture(&server, 2),
            SlotPicture::Template {
                id: "12".into(),
                image: Some("abc".into())
            }
        );
        if let Some(slot) = server.slots.get_mut(&3) {
            slot.options.empty = true;
            slot.options.template_image = Some("abc".into());
            slot.options.template_id = 3;
        }
        assert_eq!(
            slot_picture(&server, 3),
            SlotPicture::Asset(EMPTY_SLOT_LOCATION)
        );
        // A fourth slot (vanilla's maps only hold 1 to 3) shows the minigame.
        let mut fourth = RealmsSlot::defaults(4);
        fourth.options.empty = false;
        server.slots.insert(4, fourth);
        server.minigame_id = 9;
        server.minigame_image = Some("mini".into());
        assert_eq!(
            slot_picture(&server, 4),
            SlotPicture::Template {
                id: "9".into(),
                image: Some("mini".into())
            }
        );
    }
}
