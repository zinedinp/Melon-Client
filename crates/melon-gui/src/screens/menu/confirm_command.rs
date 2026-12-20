//! `ClientPacketListener.openCommandSendConfirmationWindow`.

use crate::screen::ScreenAction;
use crate::widgets::dialog::DialogScreen;
use crate::widgets::layout::BUTTON_W;
use melon_assets::i18n::Lang;
use melon_net::play::chat::commands::CommandCheck;

/// The question before `command` (no slash) from a click runs, if `check` found a
/// reason to ask. One that would be signed only goes to the clipboard.
#[must_use]
pub fn confirm_command_screen(
    command: &str,
    check: CommandCheck,
    lang: &Lang,
) -> Option<DialogScreen> {
    let message = match check {
        CommandCheck::NoIssues => return None,
        CommandCheck::ParseErrors => "multiplayer.confirm_command.parse_errors",
        CommandCheck::PermissionsRequired => "multiplayer.confirm_command.permissions_required",
        CommandCheck::SignatureRequired => "multiplayer.confirm_command.signature_required",
    };
    let screen = DialogScreen::new()
        .line("multiplayer.confirm_command.title", [1.0; 4])
        .line(lang.format(message, &[&format!("§e{command}")]), [1.0; 4]);
    let run = command.to_owned();
    let screen = if check == CommandCheck::SignatureRequired {
        screen.button("chat.copy", BUTTON_W, move |_| {
            ScreenAction::Copy(format!("/{run}"))
        })
    } else {
        screen.button(
            "multiplayer.confirm_command.run_command",
            BUTTON_W,
            move |_| ScreenAction::RunCommand(run.clone()),
        )
    };
    Some(screen.button("gui.back", BUTTON_W, |_| ScreenAction::Back))
}
