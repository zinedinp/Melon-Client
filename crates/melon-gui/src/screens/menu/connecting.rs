//! Vanilla `ConnectScreen`.

use std::path::Path;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::thread;

use anyhow::Result;

use crate::screen::{CursorKind, Screen, ScreenAction, ScreenContext, TextEvent};
use crate::screens::menu::confirm_link::confirm_link_screen;
use crate::screens::social::feed::ListedPlayer;
use crate::widgets::button::Button;
use crate::widgets::dialog::DialogScreen;
use crate::widgets::layout::{BUTTON_H, WIDE_BUTTON_W, quarter, wide_column_left};
use crate::widgets::{Ui, Widget};
use melon_assets::assets::packs::server as server_packs;
use melon_net::join::{self, Outcome, Remote, Target};
use melon_net::login::{DisconnectionDetails, disconnection_details};
use melon_net::{ClientInfo, Identity};
use melon_protocol::component::Component;

/// `DisconnectedScreen`'s title colour (`-6250336`, `0xA0A0A0`).
const FAILURE_TITLE_COLOR: [f32; 4] = [0.63, 0.63, 0.63, 1.0];

/// `DisconnectedScreen`: the reason, then `gui.report_to_server` for the server's bug report
/// link and `gui.open_report_dir` for a written report, each on a row of its own.
#[must_use]
pub fn disconnected_screen(
    title_key: &'static str,
    details: DisconnectionDetails,
    button_key: &'static str,
) -> DialogScreen {
    let mut screen = DialogScreen::new()
        .line(title_key, FAILURE_TITLE_COLOR)
        .component(details.reason, [1.0; 4])
        .copyable();
    if let Some(link) = details.bug_report_link {
        screen = screen
            .button("gui.report_to_server", WIDE_BUTTON_W, move |_| {
                ScreenAction::open(confirm_link_screen(link.clone()))
            })
            .new_row();
    }
    if let Some(dir) = details.report.as_deref().and_then(Path::parent) {
        let dir = dir.to_path_buf();
        screen = screen
            .button("gui.open_report_dir", WIDE_BUTTON_W, move |_| {
                melon_base::platform::open_dir(&dir);
                ScreenAction::None
            })
            .new_row();
    }
    screen.button(button_key, WIDE_BUTTON_W, |_| ScreenAction::Back)
}

pub struct ConnectingScreen {
    status_key: &'static str,
    /// `DisconnectedScreen`'s title on failure: `mco.connect.failed` for a Realm
    /// (`RealmsConnect`), `connect.failed.transfer` after a transfer, else `connect.failed`.
    failed_key: &'static str,
    result: Receiver<Result<Outcome>>,
    /// The players seen on the servers before a transfer (`TransferState.seenPlayers`).
    seen: Vec<ListedPlayer>,
    cancel: Button,
}

impl ConnectingScreen {
    /// Joins `target` on a thread of its own.
    ///
    /// A [`Remote::Realm`] is neither saved as the last server nor looked up in the server
    /// list, and its server packs are left as the Realms screens set them up
    /// (`configureForServerControl(…, ALLOWED)`, the Realm's own pack pushed before). A
    /// [`Target::Transfer`] goes on under the server the player chose: its name, its packs and
    /// the answer about them stay.
    ///
    /// # Panics
    ///
    /// When the join's thread can't be spawned.
    #[must_use]
    pub fn new(target: Target, ctx: &ScreenContext) -> Self {
        // Refreshed on the join's thread; the name and UUID stay the same.
        let identity = Identity::stored(ctx.account_dir);
        let account_dir = ctx.account_dir.to_path_buf();
        if let Target::Remote(Remote::Server(address)) = &target {
            melon_core::instances::save_last_server(ctx.game_dir, address);
        }
        let saved = match target.remote() {
            Some(Remote::Server(address)) => {
                melon_settings::server_list::find(ctx.game_dir, address)
            }
            Some(Remote::Lan(_) | Remote::Realm { .. }) | None => None,
        };
        // `updateReportEnvironment`, and the name the social screen shows.
        let default_name = || ctx.lang.get("selectServer.defaultName").to_owned();
        match (&target, target.remote()) {
            (
                Target::Remote(Remote::Realm {
                    realm_id,
                    slot_id,
                    name,
                    ..
                }),
                _,
            ) => crate::screens::reporting::context::connecting_to(
                Some(melon_services::ReportServer::Realm {
                    realm_id: *realm_id,
                    slot_id: *slot_id,
                }),
                name.clone(),
                ctx.config.lang.code(),
            ),
            (_, Some(remote)) => {
                let name = match (remote, &saved) {
                    (Remote::Realm { name, .. }, _) => name.clone(),
                    (_, Some(server)) => server.name.clone(),
                    (_, None) => default_name(),
                };
                crate::screens::reporting::context::connecting(
                    Some(remote.address()),
                    name,
                    ctx.config.lang.code(),
                );
            }
            (_, None) => crate::screens::reporting::context::connecting(
                None,
                default_name(),
                ctx.config.lang.code(),
            ),
        }
        let failed_key = match &target {
            Target::Remote(Remote::Realm { .. }) => "mco.connect.failed",
            Target::Transfer(_) => "connect.failed.transfer",
            Target::Remote(Remote::Server(_) | Remote::Lan(_)) | Target::World { .. } => {
                "connect.failed"
            }
        };
        match &target {
            Target::Remote(Remote::Realm { .. }) => {}
            Target::Transfer(_) => server_packs::transfer(),
            Target::Remote(Remote::Server(_) | Remote::Lan(_)) | Target::World { .. } => {
                server_packs::begin(
                    ctx.game_dir,
                    saved.as_ref().map(|s| s.ip.clone()),
                    server_packs::Policy::from_accept(
                        saved.as_ref().and_then(|s| s.accept_textures),
                    ),
                    server_packs::User {
                        name: identity.username().to_owned(),
                        uuid: identity.uuid(),
                    },
                );
            }
        }
        let client = ClientInfo::from_config(ctx.config);
        let simulation_distance = ctx.config.simulation_distance;
        let status_key = target.status_key();
        let (tx, result) = channel();
        thread::Builder::new()
            .name("join".to_owned())
            .spawn(move || {
                let identity = Identity::saved(&account_dir);
                let _ = tx.send(join::join(target, &identity, &client, simulation_distance));
            })
            .expect("spawning the join thread should not fail");
        Self {
            status_key,
            failed_key,
            result,
            seen: Vec::new(),
            cancel: Button::sized("gui.cancel", WIDE_BUTTON_W, BUTTON_H),
        }
    }

    /// With the players seen on the servers before a transfer.
    #[must_use]
    pub fn with_seen(mut self, seen: Vec<ListedPlayer>) -> Self {
        self.seen = seen;
        self
    }

    fn failed(&self, details: DisconnectionDetails) -> ScreenAction {
        melon_base::warn!("Connection failed: {}", details.reason.plain_text());
        ScreenAction::Replace(Box::new(disconnected_screen(
            self.failed_key,
            details,
            "gui.back",
        )))
    }

    /// The join's outcome once it is in (the part of [`Screen::poll`] the Realms connect screen
    /// shares): playing, on to another server, or the failure screen; [`ScreenAction::None`]
    /// while it runs.
    pub fn poll_join(&mut self) -> ScreenAction {
        match self.result.try_recv() {
            Ok(Ok(Outcome::Joined(joined))) => ScreenAction::EnterWorld {
                joined,
                seen: std::mem::take(&mut self.seen),
            },
            Ok(Ok(Outcome::Transferred(transfer))) => ScreenAction::Transfer {
                transfer,
                seen: std::mem::take(&mut self.seen),
            },
            Ok(Err(error)) => {
                server_packs::end();
                self.failed(disconnection_details(&error))
            }
            Err(TryRecvError::Disconnected) => {
                server_packs::end();
                self.failed(Component::from("the join thread stopped").into())
            }
            Err(TryRecvError::Empty) => ScreenAction::None,
        }
    }
}

impl Screen for ConnectingScreen {
    fn resize(&mut self, ctx: &ScreenContext) {
        let (width, height) = ctx.size();
        self.cancel
            .set_position(wide_column_left(width), quarter(height) + 132.0);
    }

    fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.cancel.update_hover(x, y);
    }

    fn cursor(&self) -> CursorKind {
        Widget::cursor(&self.cancel).unwrap_or_default()
    }

    fn poll(&mut self) -> ScreenAction {
        self.poll_join()
    }

    fn on_click(&mut self, x: f32, y: f32, ctx: &ScreenContext) -> ScreenAction {
        if self.cancel.clicked(x, y) {
            ctx.click();
            server_packs::end();
            ScreenAction::Back
        } else {
            ScreenAction::None
        }
    }

    /// Escape cancels like the button: the server's packs are dropped.
    fn on_escape(&mut self, _ctx: &ScreenContext) -> Option<ScreenAction> {
        server_packs::end();
        None
    }

    /// Tab focuses Cancel, Enter presses it.
    fn on_text_event(&mut self, event: TextEvent, ctx: &ScreenContext) -> ScreenAction {
        match event {
            TextEvent::Tab { .. } => {
                self.cancel.focused = true;
                ScreenAction::None
            }
            TextEvent::Enter if self.cancel.focused => {
                ctx.click();
                server_packs::end();
                ScreenAction::Back
            }
            _ => ScreenAction::None,
        }
    }

    fn draw(&self, ui: &mut Ui, _ctx: &ScreenContext) {
        ui.menu_background();
        let status = ui.tr(self.status_key);
        ui.title(status, (ui.height / 2.0 - 50.0).round());
        self.cancel.draw(ui);
    }
}
