//! Joining a realm: `RealmsMainScreen.play` (the compatibility questions), `GetServerDetailsTask`
//! (the address, the terms, a broken world, the realm's resource pack), and `ConnectTask` behind
//! `RealmsLongRunningMcoConnectTaskScreen` (the connection, with the region under it).

use std::sync::Arc;

use melon_assets::assets::packs::server as server_packs;
use melon_net::join::{Remote, Target};
use melon_protocol::component::Component;
use melon_services::realms::RealmsMessage;
use melon_services::realms::dto::{
    Compatibility, RealmsJoinInformation, RealmsServer, ServiceQuality,
};
use melon_services::realms::task::{TaskError, join_with_retries};
use uuid::Uuid;

use super::common::error::RealmsGenericErrorScreen;
use super::common::popup::{self, PopupBuilder};
use super::common::screen::{
    COLOR_FORMAT_YELLOW, COLOR_SOFT_RED, LOADING_DOTS_HEIGHT, LOGO_HEIGHT, LOGO_WIDTH,
    draw_loading_dots, draw_logo,
};
use super::common::session::Realms;
use super::common::task::{
    LongRunningTask, RealmsLongRunningMcoTaskScreen, Step, TaskFailure, title_text,
};
use super::common::text::{RealmsText, colored, key_component, key_with};
use super::hooks;
use super::terms::RealmsTermsScreen;
use crate::screen::{CursorKind, Screen, ScreenAction, ScreenContext, TextEvent};
use crate::screens::menu::connecting::ConnectingScreen;
use crate::text::StyledText;
use crate::widgets::button::Button;
use crate::widgets::layout::{BUTTON_H, BUTTON_W};
use crate::widgets::set::{KeyResult, WidgetSet};
use crate::widgets::{Rect, Ui};

/// `RealmsError` code for terms not accepted: `RealmsTermsScreen`.
const TERMS_NOT_ACCEPTED: i32 = 6002;
/// `RealmsError` code for a world that needs a reset: `RealmsBrokenWorldScreen`.
const BROKEN_WORLD: i32 = 6006;

/// What `RealmsMainScreen.play` does for a realm.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayChoice {
    /// Straight to `GetServerDetailsTask`.
    Join,
    /// `confirmToPlay` with `mco.compatibility.unverifiable.*`.
    ConfirmUnverifiable,
    /// `confirmToPlay` with the downgrade question.
    ConfirmDowngrade,
    /// `upgradeRealmAndPlay`.
    ConfirmUpgrade,
    /// The incompatible popup: `mco.compatibility.incompatible.series.popup.message`.
    Incompatible,
    /// The incompatible popup: `mco.compatibility.incompatible.releaseType.popup.message`.
    ReleaseTypeIncompatible,
}

/// `RealmsMainScreen.play(server, cancelScreen, skipCompatibility)`'s choice: a release client,
/// a skipped check and a minigame join at once; a snapshot asks by the server's compatibility.
#[must_use]
pub fn play_choice(server: &RealmsServer, snapshot: bool, skip_compatibility: bool) -> PlayChoice {
    if !snapshot || skip_compatibility || server.is_minigame_active() {
        return PlayChoice::Join;
    }
    match server.compatibility {
        Compatibility::Compatible => PlayChoice::Join,
        Compatibility::Unverifiable => PlayChoice::ConfirmUnverifiable,
        Compatibility::NeedsDowngrade => PlayChoice::ConfirmDowngrade,
        Compatibility::NeedsUpgrade => PlayChoice::ConfirmUpgrade,
        Compatibility::Incompatible => PlayChoice::Incompatible,
        Compatibility::ReleaseTypeIncompatible => PlayChoice::ReleaseTypeIncompatible,
    }
}

/// A version in `ChatFormatting.YELLOW` (-171).
fn yellow(text: &str) -> Component {
    colored(Component::text(text.to_owned()), COLOR_FORMAT_YELLOW)
}

/// `RealmsMainScreen.play(server, cancelScreen)`: joins `server`, asking first when a snapshot
/// client and the realm's version differ. The screens open over the one this is called from,
/// which they return to.
#[must_use]
pub fn play(
    session: &Arc<Realms>,
    server: &RealmsServer,
    skip_compatibility: bool,
) -> ScreenAction {
    let client_version = session.client().version().name.clone();
    let server_version = yellow(&server.active_version);
    let ours = yellow(&client_version);
    let confirm = |title: Component, message: Component, button: &'static str| {
        let session = Arc::clone(session);
        let server = server.clone();
        // `confirmToPlay`.
        ScreenAction::open(
            PopupBuilder::new(title)
                .message(message)
                .button(button, move |_| {
                    session.refresh_server_list();
                    ScreenAction::Replace(Box::new(server_details_screen(&session, server.clone())))
                })
                .close_button("gui.cancel")
                .build(),
        )
    };
    let incompatible = |message: Component| {
        ScreenAction::open(
            PopupBuilder::new("mco.compatibility.incompatible.popup.title")
                .message(message)
                .close_button("gui.back")
                .build(),
        )
    };
    match play_choice(server, session.snapshot(), skip_compatibility) {
        PlayChoice::Join => ScreenAction::open(server_details_screen(session, server.clone())),
        PlayChoice::ConfirmUnverifiable => confirm(
            colored(
                key_component("mco.compatibility.unverifiable.title"),
                COLOR_FORMAT_YELLOW,
            ),
            key_component("mco.compatibility.unverifiable.message"),
            "gui.continue",
        ),
        PlayChoice::ConfirmDowngrade => confirm(
            colored(
                key_component("selectWorld.backupQuestion.downgrade"),
                COLOR_SOFT_RED,
            ),
            key_with(
                "mco.compatibility.downgrade.description",
                vec![server_version, ours],
            ),
            "mco.compatibility.downgrade",
        ),
        // `upgradeRealmAndPlay`.
        PlayChoice::ConfirmUpgrade => {
            let key = if session.is_local_player(server.owner_uuid) {
                "mco.compatibility.upgrade.description"
            } else {
                "mco.compatibility.upgrade.friend.description"
            };
            confirm(
                colored(
                    key_component("mco.compatibility.upgrade.title"),
                    COLOR_FORMAT_YELLOW,
                ),
                key_with(key, vec![server_version, ours]),
                "mco.compatibility.upgrade",
            )
        }
        PlayChoice::Incompatible => incompatible(key_with(
            "mco.compatibility.incompatible.series.popup.message",
            vec![server_version, ours],
        )),
        PlayChoice::ReleaseTypeIncompatible => incompatible(key_component(
            "mco.compatibility.incompatible.releaseType.popup.message",
        )),
    }
}

/// How `GetServerDetailsTask.run` ended well.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ServerDetails {
    /// Error 6002: `RealmsTermsScreen`.
    Terms,
    /// Error 6006: `RealmsBrokenWorldScreen` for the owner, an error for the others.
    BrokenWorld { owner: bool },
    /// The address (and maybe a resource pack) to join.
    Join(RealmsJoinInformation),
}

/// `GetServerDetailsTask.run` after `fetchServerAddress`, as a value.
fn server_details(
    joined: Result<RealmsJoinInformation, TaskError>,
    owner: bool,
) -> Result<Step<ServerDetails>, TaskFailure> {
    let connection_failure = || {
        TaskFailure::Message(RealmsMessage::translatable(
            "mco.errorMessage.connectionFailure",
        ))
    };
    match joined {
        Ok(info) if info.address.is_none() => Err(connection_failure()),
        Ok(info) => Ok(Step::Done(ServerDetails::Join(info))),
        Err(TaskError::Service(error)) => match error.error_code() {
            TERMS_NOT_ACCEPTED => Ok(Step::Done(ServerDetails::Terms)),
            BROKEN_WORLD => Ok(Step::Done(ServerDetails::BrokenWorld { owner })),
            _ => {
                melon_base::warn!("Couldn't connect to world: {error}");
                Err(error.into())
            }
        },
        Err(error) => Err(error.into()),
    }
}

/// `new GetServerDetailsTask(lastScreen, server)`: `mco.connect.connecting`.
#[must_use]
pub fn server_details_task(
    session: &Realms,
    server: &RealmsServer,
) -> LongRunningTask<ServerDetails> {
    let client = session.client();
    let realm_id = server.id;
    let owner = session.is_local_player(server.owner_uuid);
    LongRunningTask::new("mco.connect.connecting", move |ctx| {
        server_details(
            join_with_retries(&client, realm_id, ctx.cancellation()),
            owner,
        )
    })
}

/// `new RealmsLongRunningMcoTaskScreen(cancelScreen, new GetServerDetailsTask(cancelScreen,
/// server))`.
#[must_use]
pub fn server_details_screen(
    session: &Arc<Realms>,
    server: RealmsServer,
) -> RealmsLongRunningMcoTaskScreen<ServerDetails> {
    let task = server_details_task(session, &server);
    let session = Arc::clone(session);
    RealmsLongRunningMcoTaskScreen::new(vec![task], move |details| {
        ScreenAction::Replace(details_screen(&session, server, details))
    })
}

/// The screen `GetServerDetailsTask` sets for its outcome.
fn details_screen(
    session: &Arc<Realms>,
    server: RealmsServer,
    details: ServerDetails,
) -> Box<dyn Screen> {
    match details {
        ServerDetails::Terms => Box::new(RealmsTermsScreen::new(Arc::clone(session), server)),
        ServerDetails::BrokenWorld { owner: true } => {
            hooks::broken_world(Arc::clone(session), server.id, server.is_minigame_active())
        }
        ServerDetails::BrokenWorld { owner: false } => Box::new(RealmsGenericErrorScreen::new(
            "mco.brokenworld.nonowner.title",
            "mco.brokenworld.nonowner.error",
        )),
        ServerDetails::Join(info) => match RealmPack::of(&server, &info) {
            // `resourcePackDownloadConfirmationScreen`.
            Some(pack) => Box::new(popup::info(
                "mco.configure.world.resourcepack.question",
                move |_| {
                    ScreenAction::Replace(Box::new(ApplyingPackScreen::new(
                        server.clone(),
                        info.clone(),
                        pack.clone(),
                    )))
                },
            )),
            None => Box::new(RealmsConnectScreen::new(server, info, false)),
        },
    }
}

/// The realm's resource pack: `RealmsJoinInformation.resourcePackUrl` and `Hash`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RealmPack {
    /// `generatePackId(server)`.
    pub id: Uuid,
    pub url: String,
    pub hash: String,
}

impl RealmPack {
    /// `requiresResourcePack`: both the URL and the hash given.
    #[must_use]
    pub fn of(server: &RealmsServer, info: &RealmsJoinInformation) -> Option<Self> {
        Some(Self {
            id: pack_id(server),
            url: info.resource_pack_url.clone()?,
            hash: info.resource_pack_hash.clone()?,
        })
    }
}

/// `GetServerDetailsTask.generatePackId`: from the minigame's name, else the realm's name and
/// active slot.
#[must_use]
pub fn pack_id(server: &RealmsServer) -> Uuid {
    let key = match &server.minigame_name {
        Some(minigame) => format!("minigame:{minigame}"),
        None => format!(
            "realms:{}:{}",
            server.name.as_deref().unwrap_or(""),
            server.active_slot
        ),
    };
    melon_base::auth::accounts::name_uuid(key.as_bytes())
}

/// `DownloadedPackSource.configureForServerControl(…, ALLOWED)` (`allowServerPacks`): server
/// packs on for the coming connection, without asking.
fn begin_server_packs(ctx: &ScreenContext) {
    let identity = melon_net::Identity::stored(ctx.account_dir);
    server_packs::begin(
        ctx.game_dir,
        None,
        server_packs::Policy::Enabled,
        server_packs::User {
            name: identity.username().to_owned(),
            uuid: identity.uuid(),
        },
    );
}

/// `GenericMessageScreen(multiplayer.applyingPack)` while `scheduleResourcePackDownload` runs:
/// the realm's pack pushed, then the connect screen once it is in, or
/// `mco.download.resourcePack.fail`.
pub struct ApplyingPackScreen {
    server: RealmsServer,
    info: RealmsJoinInformation,
    pack: RealmPack,
    pushed: bool,
    width: f32,
    height: f32,
}

impl ApplyingPackScreen {
    #[must_use]
    pub fn new(server: RealmsServer, info: RealmsJoinInformation, pack: RealmPack) -> Self {
        Self {
            server,
            info,
            pack,
            pushed: false,
            width: 0.0,
            height: 0.0,
        }
    }
}

impl Screen for ApplyingPackScreen {
    /// The first layout pushes the pack (`waitForPackFeedback`, `allowServerPacks`, `pushPack`).
    fn resize(&mut self, ctx: &ScreenContext) {
        (self.width, self.height) = ctx.size();
        if !self.pushed {
            self.pushed = true;
            begin_server_packs(ctx);
            server_packs::push(
                self.pack.id,
                self.pack.url.clone(),
                &self.pack.hash,
                false,
                None,
            );
        }
    }

    fn poll(&mut self) -> ScreenAction {
        match server_packs::progress(self.pack.id) {
            Some(server_packs::Progress::Waiting) => ScreenAction::None,
            Some(server_packs::Progress::Loaded) => ScreenAction::Replace(Box::new(
                RealmsConnectScreen::new(self.server.clone(), self.info.clone(), true),
            )),
            Some(server_packs::Progress::Failed) | None => {
                melon_base::warn!("Failed to download the Realm's resource pack");
                // `cleanupAfterDisconnect`.
                server_packs::end();
                ScreenAction::Replace(Box::new(RealmsGenericErrorScreen::generic(
                    "mco.download.resourcePack.fail",
                )))
            }
        }
    }

    fn on_mouse_move(&mut self, _x: f32, _y: f32) {}

    fn on_click(&mut self, _x: f32, _y: f32, _ctx: &ScreenContext) -> ScreenAction {
        ScreenAction::None
    }

    /// `GenericMessageScreen.shouldCloseOnEsc`: false.
    fn closes_on_escape(&self) -> bool {
        false
    }

    fn draw(&self, ui: &mut Ui, _ctx: &ScreenContext) {
        ui.menu_background();
        let text = ui.tr("multiplayer.applyingPack");
        ui.centered(text, (self.width / 2.0).floor(), 70.0, [1.0; 4]);
        let _ = self.height;
    }
}

/// `RealmsLongRunningMcoConnectTaskScreen` running `ConnectTask` (`RealmsConnect.connect`):
/// the logo, `mco.connect.connecting` with loading dots, Cancel, and the region with its
/// service quality 40 under them.
pub struct RealmsConnectScreen {
    server: RealmsServer,
    info: RealmsJoinInformation,
    /// The realm's pack was pushed already, server packs are on.
    packs_ready: bool,
    /// The join, started on the first layout (it needs the options).
    connecting: Option<ConnectingScreen>,
    cancel: WidgetSet<()>,
    region: Option<StyledText>,
    center: f32,
    top: f32,
}

/// The task screen's layout height: logo, dots with 10 above and 30 below, the button.
const LAYOUT_HEIGHT: f32 = LOGO_HEIGHT + 10.0 + LOADING_DOTS_HEIGHT + 30.0 + BUTTON_H;
/// `footer`'s `paddingTop(40)`.
const REGION_PADDING_TOP: f32 = 40.0;
/// The region row's spacing, and the service quality icon's size.
const REGION_SPACING: f32 = 10.0;
const QUALITY_W: f32 = 10.0;
const QUALITY_H: f32 = 8.0;

impl RealmsConnectScreen {
    /// `connectScreen(address)`: `new RealmsLongRunningMcoConnectTaskScreen(lastScreen, address,
    /// new ConnectTask(lastScreen, server, address))`.
    #[must_use]
    pub fn new(server: RealmsServer, info: RealmsJoinInformation, packs_ready: bool) -> Self {
        Self {
            server,
            info,
            packs_ready,
            connecting: None,
            cancel: WidgetSet::new()
                .with_button((), Button::sized("gui.cancel", BUTTON_W, BUTTON_H)),
            region: None,
            center: 0.0,
            top: 0.0,
        }
    }

    /// `ConnectTask.abortTask`: the connection dropped, the server packs cleaned up.
    fn cancel(&mut self) -> ScreenAction {
        self.connecting = None;
        server_packs::end();
        ScreenAction::Back
    }

    /// The region line: `mco.connect.region` with the region's name.
    fn region_text(&self, ctx: &ScreenContext) -> Option<StyledText> {
        let region = self.info.region_data.as_ref()?.region?;
        let component = key_with(
            "mco.connect.region",
            vec![key_component(region.translation_key())],
        );
        Some(RealmsText::from(component).styled(ctx.lang))
    }

    fn quality(&self) -> ServiceQuality {
        self.info
            .region_data
            .as_ref()
            .and_then(|data| data.service_quality)
            .unwrap_or(ServiceQuality::Unknown)
    }
}

impl Screen for RealmsConnectScreen {
    fn resize(&mut self, ctx: &ScreenContext) {
        let (width, height) = ctx.size();
        self.center = (width / 2.0).floor();
        self.top = ((height - LAYOUT_HEIGHT) / 2.0).floor();
        self.cancel.set_position(
            (),
            self.center - BUTTON_W / 2.0,
            self.top + LAYOUT_HEIGHT - BUTTON_H,
        );
        self.region = self.region_text(ctx);
        if self.connecting.is_none() {
            let Some(address) = self.info.address.clone() else {
                return;
            };
            if !self.packs_ready {
                begin_server_packs(ctx);
            }
            let realm = Remote::Realm {
                address,
                realm_id: self.server.id,
                slot_id: self.server.active_slot,
                name: self
                    .server
                    .name
                    .clone()
                    .unwrap_or_else(|| "unknown".to_owned()),
            };
            self.connecting = Some(ConnectingScreen::new(Target::Remote(realm), ctx));
        }
    }

    fn poll(&mut self) -> ScreenAction {
        match &mut self.connecting {
            Some(connecting) => connecting.poll_join(),
            // `ConnectTask.run` without an address aborts.
            None if self.info.address.is_none() => ScreenAction::Back,
            None => ScreenAction::None,
        }
    }

    fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.cancel.hover(x, y);
    }

    fn cursor(&self) -> CursorKind {
        self.cancel.cursor().unwrap_or_default()
    }

    fn on_click(&mut self, x: f32, y: f32, ctx: &ScreenContext) -> ScreenAction {
        match self.cancel.click(x, y) {
            Some(()) => {
                ctx.click();
                self.cancel()
            }
            None => ScreenAction::None,
        }
    }

    fn on_text_event(&mut self, event: TextEvent, ctx: &ScreenContext) -> ScreenAction {
        match self.cancel.key(&event) {
            KeyResult::Pressed(()) => {
                ctx.click();
                self.cancel()
            }
            _ => ScreenAction::None,
        }
    }

    fn on_escape(&mut self, _ctx: &ScreenContext) -> Option<ScreenAction> {
        Some(self.cancel())
    }

    fn is_level_loading(&self) -> bool {
        false
    }

    fn draw(&self, ui: &mut Ui, ctx: &ScreenContext) {
        ui.menu_background();
        draw_logo(ui, self.center - LOGO_WIDTH / 2.0, self.top);
        let title = title_text(&RealmsMessage::translatable("mco.connect.connecting"), ctx);
        draw_loading_dots(ui, &title, self.center, self.top + LOGO_HEIGHT + 10.0);
        self.cancel.draw(ui);
        if let Some(region) = &self.region {
            // `FrameLayout.alignInRectangle(footer, below the layout, 0.5, 0)`.
            let text_w = ui.styled_width(region);
            let row_w = text_w + REGION_SPACING + QUALITY_W;
            let x = self.center - (row_w / 2.0).floor();
            let y = self.top + LAYOUT_HEIGHT + REGION_PADDING_TOP;
            ui.styled(region, x, y, [1.0; 3]);
            let icon = ui.assets.realms.service_quality(self.quality());
            ui.sprite(
                icon,
                Rect::new(x + text_w + REGION_SPACING, y, QUALITY_W, QUALITY_H),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use melon_services::realms::dto::State;
    use melon_services::realms::{RealmsError, RealmsServiceError};

    fn server(compatibility: Compatibility) -> RealmsServer {
        let mut server = RealmsServer::parse("{}");
        server.compatibility = compatibility;
        server.state = State::Open;
        server
    }

    #[test]
    fn only_snapshots_ask_about_compatibility() {
        for compatibility in [Compatibility::Incompatible, Compatibility::NeedsUpgrade] {
            assert_eq!(
                play_choice(&server(compatibility), false, false),
                PlayChoice::Join
            );
            assert_eq!(
                play_choice(&server(compatibility), true, true),
                PlayChoice::Join
            );
        }
        let cases = [
            (Compatibility::Compatible, PlayChoice::Join),
            (Compatibility::Unverifiable, PlayChoice::ConfirmUnverifiable),
            (Compatibility::NeedsDowngrade, PlayChoice::ConfirmDowngrade),
            (Compatibility::NeedsUpgrade, PlayChoice::ConfirmUpgrade),
            (Compatibility::Incompatible, PlayChoice::Incompatible),
            (
                Compatibility::ReleaseTypeIncompatible,
                PlayChoice::ReleaseTypeIncompatible,
            ),
        ];
        for (compatibility, choice) in cases {
            assert_eq!(play_choice(&server(compatibility), true, false), choice);
        }
        let mut minigame = server(Compatibility::Incompatible);
        minigame.world_type = melon_services::realms::dto::WorldType::Minigame;
        assert_eq!(play_choice(&minigame, true, false), PlayChoice::Join);
    }

    fn service(code: i32) -> TaskError {
        TaskError::Service(RealmsServiceError::new(RealmsError::parse(
            500,
            &format!(r#"{{"errorCode":{code},"errorMsg":"x"}}"#),
        )))
    }

    #[test]
    fn details_errors_pick_their_screens() {
        assert_eq!(
            server_details(Err(service(6002)), false),
            Ok(Step::Done(ServerDetails::Terms))
        );
        assert_eq!(
            server_details(Err(service(6006)), true),
            Ok(Step::Done(ServerDetails::BrokenWorld { owner: true }))
        );
        assert!(matches!(
            server_details(Err(service(500)), true),
            Err(TaskFailure::Message(_))
        ));
        assert_eq!(
            server_details(Err(TaskError::Cancelled), true),
            Err(TaskFailure::Cancelled)
        );
        let no_address = RealmsJoinInformation::default();
        assert!(matches!(
            server_details(Ok(no_address), true),
            Err(TaskFailure::Message(_))
        ));
        let joined = RealmsJoinInformation {
            address: Some("realm:25565".into()),
            ..RealmsJoinInformation::default()
        };
        assert_eq!(
            server_details(Ok(joined.clone()), true),
            Ok(Step::Done(ServerDetails::Join(joined)))
        );
    }

    #[test]
    fn packs_need_a_url_and_a_hash_and_take_their_id_from_the_realm() {
        let mut realm = server(Compatibility::Compatible);
        realm.name = Some("Home".into());
        realm.active_slot = 2;
        let mut info = RealmsJoinInformation {
            resource_pack_url: Some("https://pack".into()),
            ..RealmsJoinInformation::default()
        };
        assert_eq!(RealmPack::of(&realm, &info), None);
        info.resource_pack_hash = Some("abc".into());
        let pack = RealmPack::of(&realm, &info).map(|pack| pack.id);
        assert_eq!(
            pack,
            Some(melon_base::auth::accounts::name_uuid(b"realms:Home:2"))
        );
        realm.minigame_name = Some("Race".into());
        assert_eq!(
            pack_id(&realm),
            melon_base::auth::accounts::name_uuid(b"minigame:Race")
        );
    }
}
