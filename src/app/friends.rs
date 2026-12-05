//! The friends list's part of the app: its key and its share of each frame.

use melon_gui::screen::FriendsRole;
use melon_net::friends::Whereabouts;
use winit::event_loop::ActiveEventLoop;

use super::RunningState;

impl RunningState {
    /// The friends' part of a frame: fetched skins, toasts, presence.
    pub(super) fn friends_frame(&mut self) {
        let renderer = &mut self.renderer;
        melon_gui::skin_cache::upload(&mut |image| renderer.load_texture(image).ok());
        melon_gui::screens::friends::frame(
            &self.env.lang,
            &self.env.config,
            self.friends_role(),
            self.whereabouts(),
        );
    }

    /// The top screen's part in `toggleFriendsScreen`; the world's overlays
    /// are vanilla screens, not the title or pause screen.
    fn friends_role(&self) -> Option<FriendsRole> {
        match self.screens.top() {
            Some(screen) => Some(screen.friends_role()),
            None if self.overlay_open() => Some(FriendsRole::Other),
            None => None,
        }
    }

    /// Where the player is, for `PresenceHandler.getStatus`.
    fn whereabouts(&self) -> Whereabouts {
        let Some(world) = &self.world else {
            return Whereabouts::Menus;
        };
        match world.integrated_server() {
            Some(server) if server.published().is_some() => Whereabouts::Lan,
            Some(_) => Whereabouts::Singleplayer,
            None => Whereabouts::Server,
        }
    }

    /// `Minecraft.toggleFriendsScreen`: whether the key was taken.
    pub(super) fn toggle_friends(&mut self, event_loop: &ActiveEventLoop) -> bool {
        let in_world = self.world.is_some();
        let Some(action) = melon_gui::screens::friends::toggle(self.friends_role(), in_world)
        else {
            return false;
        };
        self.apply(action, event_loop);
        true
    }
}
