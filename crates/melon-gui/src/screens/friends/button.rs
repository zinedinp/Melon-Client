//! `FriendsButton`: the title screen's and pause menu's friends icon, with the
//! incoming requests' badge.

use crate::widgets::button::Button;
use crate::widgets::{Rect, Ui, Widget};

/// `FriendsButton.incomingRequestCount`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct FriendsButton {
    incoming: usize,
}

impl FriendsButton {
    /// `refreshIncomingRequestCount`, and whether the button can be used
    /// (`friendsAvailable`): the screen sets it active with it.
    pub(crate) fn refresh(&mut self) -> bool {
        let friends = melon_net::friends::get();
        self.incoming = friends
            .as_ref()
            .filter(|friends| friends.friend_list_enabled())
            .map_or(0, |friends| friends.incoming_requests().len());
        friends.is_some()
    }

    /// The badge over an active button, and its tooltip while hovered.
    pub(crate) fn draw(self, ui: &mut Ui, button: &Button, mouse: (f32, f32)) {
        if !button.enabled {
            return;
        }
        if self.incoming > 0 {
            let index = self.incoming.min(6) - 1;
            let badge = ui.assets.friends.notifications[index];
            ui.sprite(
                badge,
                Rect::new(button.x + button.w - 5.0, button.y - 3.0, 8.0, 8.0),
            );
        }
        if button.hovered || button.focused {
            let text = ui.tr("gui.friends.open.tooltip");
            ui.widget_tooltip(text, mouse, Widget::rect(button));
        }
    }
}
