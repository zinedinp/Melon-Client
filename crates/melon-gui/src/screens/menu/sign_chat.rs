//! Melon only: the notice on a server that takes signed chat alone.

use crate::screen::ScreenAction;
use crate::widgets::dialog::DialogScreen;
use crate::widgets::layout::BUTTON_W;

/// Asks whether to sign chat until leaving the server; only says so when this account
/// `can_sign` nothing.
#[must_use]
pub fn sign_chat_screen(can_sign: bool) -> DialogScreen {
    let screen = DialogScreen::new().line("melon.signChat.title", [1.0; 4]);
    if can_sign {
        screen
            .line("melon.signChat.question", [1.0; 4])
            .button("melon.signChat.accept", BUTTON_W, |_| {
                ScreenAction::SignChat
            })
            .button("melon.signChat.decline", BUTTON_W, |_| ScreenAction::Back)
    } else {
        screen
            .line("melon.signChat.impossible", [1.0; 4])
            .button("gui.ok", BUTTON_W, |_| ScreenAction::Back)
    }
}
