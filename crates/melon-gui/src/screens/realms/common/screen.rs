//! `RealmsScreen`'s constants and helpers, `LoadingDotsWidget`, the trusted
//! `ConfirmLinkScreen`, and how Realms screens talk to the one below them ([`Inbox`],
//! [`FlowDone`]).

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use melon_core::math::argb;
use miraculix::cast::Cast;

use crate::screen::ScreenAction;
use crate::widgets::dialog::DialogScreen;
use crate::widgets::{Rect, Ui};

/// `RealmsScreen.TITLE_HEIGHT`.
pub const TITLE_HEIGHT: f32 = 17.0;
/// `RealmsScreen.EXPIRATION_NOTIFICATION_DAYS`.
pub const EXPIRATION_NOTIFICATION_DAYS: i32 = 7;
/// `RealmsScreen.SKIN_FACE_SIZE`.
pub const SKIN_FACE_SIZE: f32 = 32.0;
/// `RealmsScreen.HARDCORE_HEART_SIZE`.
pub const HARDCORE_HEART_SIZE: f32 = 8.0;
/// `RealmsScreen.LOGO_WIDTH`, `LOGO_HEIGHT`, `LOGO_TEXTURE_HEIGHT`.
pub const LOGO_WIDTH: f32 = 128.0;
pub const LOGO_HEIGHT: f32 = 34.0;
const LOGO_TEXTURE_HEIGHT: f32 = 64.0;

/// `RealmsScreen.COLOR_DARK_GRAY` (-11776948).
pub const COLOR_DARK_GRAY: u32 = 0x4C_4C4C;
/// `RealmsScreen.COLOR_GREEN` (-8388737).
pub const COLOR_GREEN: u32 = 0x7F_FF7F;
/// `RealmsScreen.COLOR_LINK` (-13408581) and `COLOR_LINK_HOVER` (-9670204).
pub const COLOR_LINK: u32 = 0x33_66BB;
pub const COLOR_LINK_HOVER: u32 = 0x6C_71C4;
/// `CommonColors.GRAY` (-8355712).
pub const COLOR_GRAY: u32 = 0x80_8080;
/// `CommonColors.LIGHT_GRAY` (-6250336).
pub const COLOR_LIGHT_GRAY: u32 = 0xA0_A0A0;
/// `CommonColors.RED` (-65536).
pub const COLOR_RED: u32 = 0xFF_0000;
/// `CommonColors.SOFT_RED` (-2142128).
pub const COLOR_SOFT_RED: u32 = 0xDF_5050;
/// `CommonColors.YELLOW` (-256) and `ChatFormatting.YELLOW` (-171).
pub const COLOR_YELLOW: u32 = 0xFF_FF00;
pub const COLOR_FORMAT_YELLOW: u32 = 0xFF_FF55;
/// `CommonColors.WHITE`.
pub const COLOR_WHITE: u32 = 0xFF_FFFF;

/// `0xRRGGBB` as an opaque colour.
#[must_use]
pub fn rgb(color: u32) -> [f32; 4] {
    argb(0xFF00_0000 | color)
}

/// `0xRRGGBB` without alpha, for styled text.
#[must_use]
pub fn rgb3(color: u32) -> [f32; 3] {
    let [r, g, b, _] = rgb(color);
    [r, g, b]
}

/// `RealmsScreen.row(i)`: the y of the `i`th row of the older Realms screens.
#[must_use]
pub fn row(i: i32) -> f32 {
    (40 + i * 13).nearest_as::<f32>()
}

/// `RealmsScreen.realmsLogo()`: the top 128x34 of `textures/gui/title/realms.png`.
pub fn draw_logo(ui: &mut Ui, x: f32, y: f32) {
    let logo = ui
        .assets
        .realms
        .logo
        .within([0.0, 0.0, 1.0, LOGO_HEIGHT / LOGO_TEXTURE_HEIGHT]);
    ui.sprite(logo, Rect::new(x, y, LOGO_WIDTH, LOGO_HEIGHT));
}

/// `LoadingDotsWidget`'s height: `2 + 9 + 6 + 9 + 2`.
pub const LOADING_DOTS_HEIGHT: f32 = 28.0;

/// `LoadingDotsText.get(timeMs)`.
#[must_use]
pub fn loading_dots(time_ms: u128) -> &'static str {
    const FRAMES: [&str; 4] = ["O o o", "o O o", "o o O", "o O o"];
    FRAMES[(time_ms / 300 % 4).wrapping_as::<usize>()]
}

/// `Util.getMillis()` for animations.
fn millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis())
}

/// `LoadingDotsWidget`: `message` centred on `center_x` at `top + 2`, the dots in gray at the
/// bottom ([`LOADING_DOTS_HEIGHT`] in all).
pub fn draw_loading_dots(ui: &mut Ui, message: &crate::text::StyledText, center_x: f32, top: f32) {
    let width = ui.styled_width(message);
    ui.styled(
        message,
        center_x - (width / 2.0).floor(),
        top + 2.0,
        [1.0; 3],
    );
    let dots = loading_dots(millis());
    let dots_w = ui.text_width(dots);
    ui.text(
        dots,
        center_x - (dots_w / 2.0).floor(),
        top + LOADING_DOTS_HEIGHT - 9.0 - 2.0,
        rgb(COLOR_GRAY),
    );
}

/// `ConfirmLinkScreen.confirmLinkNow(screen, uri)` (trusted): the link, Open in Browser, Copy to
/// Clipboard and Cancel, each 100 wide.
#[must_use]
pub fn confirm_link(url: impl Into<String>) -> DialogScreen {
    /// `ConfirmLinkScreen.BUTTON_WIDTH`.
    const BUTTON_W: f32 = 100.0;
    let url = url.into();
    let open = url.clone();
    let copy = url.clone();
    DialogScreen::new()
        .line("chat.link.confirmTrusted", [1.0; 4])
        .line(url, [1.0; 4])
        .button("chat.link.open", BUTTON_W, move |_| {
            ScreenAction::OpenUrl(open.clone())
        })
        .button("chat.copy", BUTTON_W, move |_| {
            ScreenAction::Copy(copy.clone())
        })
        .button("gui.cancel", BUTTON_W, |_| ScreenAction::Back)
}

/// Messages from a screen on top (a popup, a confirm screen) to the one below it, read when
/// that one is the top again: vanilla's callbacks into the screen they return to.
///
/// Clones share the messages: keep one, hand the others to the screens that send.
#[derive(Debug)]
pub struct Inbox<T>(Rc<RefCell<Vec<T>>>);

impl<T> Clone for Inbox<T> {
    fn clone(&self) -> Self {
        Self(Rc::clone(&self.0))
    }
}

impl<T> Default for Inbox<T> {
    fn default() -> Self {
        Self(Rc::new(RefCell::new(Vec::new())))
    }
}

impl<T> Inbox<T> {
    /// An empty inbox.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Leaves `message` for the screen below.
    pub fn send(&self, message: T) {
        self.0.borrow_mut().push(message);
    }

    /// Every message left so far, oldest first; the inbox is empty after.
    #[must_use]
    pub fn take(&self) -> Vec<T> {
        std::mem::take(&mut *self.0.borrow_mut())
    }
}

/// A multi-screen flow that has finished (vanilla's `setScreen(lastScreen)` from deep inside
/// one): each screen of the flow returns `Back` from its `poll` while it is set, until the
/// screen that started the flow is the top again.
///
/// Clones share the flag.
#[derive(Clone, Debug, Default)]
pub struct FlowDone(Rc<Cell<bool>>);

impl FlowDone {
    /// A flow not yet done.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Ends the flow.
    pub fn finish(&self) {
        self.0.set(true);
    }

    /// Whether the flow ended.
    #[must_use]
    pub fn is_done(&self) -> bool {
        self.0.get()
    }

    /// `Back` while the flow is done, for a flow screen's `poll`.
    #[must_use]
    pub fn unwind(&self) -> ScreenAction {
        if self.is_done() {
            ScreenAction::Back
        } else {
            ScreenAction::None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_and_dots_follow_vanilla() {
        assert!((row(0) - 40.0).abs() < f32::EPSILON);
        assert!((row(12) - 196.0).abs() < f32::EPSILON);
        assert_eq!(loading_dots(0), "O o o");
        assert_eq!(loading_dots(300), "o O o");
        assert_eq!(loading_dots(600), "o o O");
        assert_eq!(loading_dots(900), "o O o");
        assert_eq!(loading_dots(1200), "O o o");
    }

    #[test]
    fn inbox_and_flow_are_shared() {
        let inbox = Inbox::new();
        inbox.clone().send(1);
        inbox.clone().send(2);
        assert_eq!(inbox.take(), vec![1, 2]);
        assert_eq!(inbox.take(), Vec::<i32>::new());
        let flow = FlowDone::new();
        assert!(matches!(flow.unwind(), ScreenAction::None));
        flow.clone().finish();
        assert!(flow.is_done());
        assert!(matches!(flow.unwind(), ScreenAction::Back));
    }
}
