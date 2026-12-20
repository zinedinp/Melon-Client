//! Vanilla `ConnectScreen`.

use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::thread;

use anyhow::Result;

use crate::screen::{CursorKind, Screen, ScreenAction, ScreenContext, TextEvent};
use crate::widgets::button::Button;
use crate::widgets::dialog::DialogScreen;
use crate::widgets::layout::{BUTTON_H, WIDE_BUTTON_W, quarter, wide_column_left};
use crate::widgets::{Ui, Widget};
use melon_net::join::{self, Joined, Target};
use melon_net::login::disconnect_reason;
use melon_net::{ClientInfo, Identity};
use melon_protocol::component::Component;

/// `DisconnectedScreen`'s title colour (`-6250336`, `0xA0A0A0`).
const FAILURE_TITLE_COLOR: [f32; 4] = [0.63, 0.63, 0.63, 1.0];

/// `DisconnectedScreen`.
#[must_use]
pub fn disconnected_screen(
    title_key: &'static str,
    reason: Component,
    button_key: &'static str,
) -> DialogScreen {
    DialogScreen::new()
        .line(title_key, FAILURE_TITLE_COLOR)
        .component(reason, [1.0; 4])
        .copyable()
        .button(button_key, WIDE_BUTTON_W, |_| ScreenAction::Back)
}

pub struct ConnectingScreen {
    status_key: &'static str,
    /// `DisconnectedScreen`'s title on failure: `mco.connect.failed` for a Realm
    /// (`RealmsConnect`), else `connect.failed`.
    failed_key: &'static str,
    result: Receiver<Result<Joined>>,
    cancel: Button,
}

impl ConnectingScreen {
    /// Joins `target` on a thread of its own.
    ///
    /// A [`Target::Realm`] is neither saved as the last server nor looked up in the server
    /// list, and its server packs are left as the Realms screens set them up
    /// (`configureForServerControl(…, ALLOWED)`, the Realm's own pack pushed before).
    ///
    /// # Panics
    ///
    /// When the join's thread can't be spawned.
    #[must_use]
    pub fn new(target: Target, ctx: &ScreenContext) -> Self {
        // Refreshed on the join's thread; the name and UUID stay the same.
        let identity = Identity::stored(ctx.account_dir);
        let account_dir = ctx.account_dir.to_path_buf();
        if let Target::Server(address) = &target {
            melon_core::instances::save_last_server(ctx.game_dir, address);
        }
        let saved = match &target {
            Target::Server(address) => melon_settings::server_list::find(ctx.game_dir, address),
            Target::Lan(_) | Target::World { .. } | Target::Realm { .. } => None,
        };
        // `updateReportEnvironment`, and the name the social screen shows.
        let default_name = || ctx.lang.get("selectServer.defaultName").to_owned();
        match &target {
            Target::Realm {
                realm_id,
                slot_id,
                name,
                ..
            } => crate::screens::reporting::context::connecting_to(
                Some(melon_services::ReportServer::Realm {
                    realm_id: *realm_id,
                    slot_id: *slot_id,
                }),
                name.clone(),
                ctx.config.lang.code(),
            ),
            Target::Server(address) | Target::Lan(address) => {
                crate::screens::reporting::context::connecting(
                    Some(address.as_str()),
                    saved
                        .as_ref()
                        .map_or_else(default_name, |server| server.name.clone()),
                    ctx.config.lang.code(),
                );
            }
            Target::World { .. } => crate::screens::reporting::context::connecting(
                None,
                default_name(),
                ctx.config.lang.code(),
            ),
        }
        if !matches!(target, Target::Realm { .. }) {
            melon_assets::assets::packs::server::begin(
                ctx.game_dir,
                saved.as_ref().map(|s| s.ip.clone()),
                melon_assets::assets::packs::server::Policy::from_accept(
                    saved.as_ref().and_then(|s| s.accept_textures),
                ),
                melon_assets::assets::packs::server::User {
                    name: identity.username().to_owned(),
                    uuid: identity.uuid(),
                },
            );
        }
        let failed_key = if matches!(target, Target::Realm { .. }) {
            "mco.connect.failed"
        } else {
            "connect.failed"
        };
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
            cancel: Button::sized("gui.cancel", WIDE_BUTTON_W, BUTTON_H),
        }
    }

    fn failed(&self, reason: Component) -> ScreenAction {
        melon_base::warn!("Connection failed: {}", reason.plain_text());
        ScreenAction::Replace(Box::new(disconnected_screen(
            self.failed_key,
            reason,
            "gui.back",
        )))
    }

    /// The join's outcome once it is in (the part of [`Screen::poll`] the Realms connect screen
    /// shares): playing, or the failure screen; [`ScreenAction::None`] while it runs.
    pub fn poll_join(&mut self) -> ScreenAction {
        match self.result.try_recv() {
            Ok(Ok(joined)) => ScreenAction::EnterWorld(Box::new(joined)),
            Ok(Err(error)) => {
                melon_assets::assets::packs::server::end();
                self.failed(disconnect_reason(&error))
            }
            Err(TryRecvError::Disconnected) => {
                melon_assets::assets::packs::server::end();
                self.failed("the join thread stopped".into())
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
            melon_assets::assets::packs::server::end();
            ScreenAction::Back
        } else {
            ScreenAction::None
        }
    }

    /// Escape cancels like the button: the server's packs are dropped.
    fn on_escape(&mut self, _ctx: &ScreenContext) -> Option<ScreenAction> {
        melon_assets::assets::packs::server::end();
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
