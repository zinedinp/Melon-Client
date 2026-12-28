//! The screen interface the app's screen stack drives, and the GUI scale.

use std::path::Path;

use crate::assets::GuiAssets;
use crate::screens::social::feed::ListedPlayer;
use crate::widgets::Ui;
use melon_assets::i18n::Lang;
use melon_assets::i18n::languages::Language;
use melon_audio::AudioEngine;
use melon_base::gfx::TextureId;
use melon_settings::options::Config;
use miraculix::cast::Cast;

/// A change to the options, applied and saved at once, as vanilla's options screens do.
pub(crate) type ConfigChange = Box<dyn FnOnce(&mut Config)>;

/// Click result for the app's screen stack.
pub enum ScreenAction {
    None,
    Quit,
    Back,
    Open(Box<dyn Screen>),
    /// Closes this screen and opens another in its place.
    Replace(Box<dyn Screen>),
    SetLanguage(Language),
    /// Joined a world: leave the menus and start playing it.
    EnterWorld {
        joined: Box<melon_net::join::Joined>,
        /// The players seen on the servers before a transfer.
        seen: Vec<ListedPlayer>,
    },
    /// The server sent the player on while they were joining: on to that one.
    Transfer {
        transfer: Box<melon_net::join::Transfer>,
        /// The players seen so far.
        seen: Vec<ListedPlayer>,
    },
    /// The pause menu's Disconnect / Save and Quit to Title.
    LeaveWorld,
    /// The death screen's Respawn.
    Respawn,
    /// The command confirmation's Run Command (no slash), then back.
    RunCommand(String),
    /// The signed chat notice's answer: sign until leaving the server, then back.
    SignChat,
    /// The sign edit screen's lines changed.
    WriteSign([String; melon_world::sign::LINES]),
    /// A structure or jigsaw block was edited: tells the server, then back.
    EditOperatorBlock(Box<crate::screens::ingame::operator::OperatorEdit>),
    /// An options screen changed a setting.
    ChangeConfig(ConfigChange),
    /// `Util.getPlatform().openUri`, then back.
    OpenUrl(String),
    /// Puts text on the clipboard, then back.
    Copy(String),
    /// Puts text on the clipboard and leaves the screens as they are.
    Clipboard(String),
    /// `Screen.rebuildWidgets`: the top screen laid out again (its `resize`), for a screen
    /// whose content changed in `poll`, which has no context to lay it out with.
    Rebuild,
    /// The pack screen's Done.
    SetResourcePacks {
        selected: Vec<String>,
        incompatible: Vec<String>,
    },
    /// The answer to the server's resource pack prompt.
    AnswerServerPacks(bool),
    /// F3 + T: the resource packs read again.
    ReloadResources,
    /// A server dialog's button, link or Escape, or a dialog to open.
    Dialog(crate::screens::dialog::DialogRequest),
    /// The pause menu's World Options: opened by the app, which knows the world.
    OpenWorldOptions,
    /// The HDR info's re-query: the display, OS and compositor asked again,
    /// and a new swapchain.
    RequeryDisplay,
    /// The shader pack screen's Done: these settings saved, the pack loaded
    /// (or none), then back.
    SetShaderPack(melon_settings::options::ShaderPackSettings),
    /// A shader pack's options were saved: load it again if it runs.
    ReloadShaderPack(String),
    /// The shader pack screen's Clear Cache.
    ClearShaderCache,
    /// A controller's question answered: the device to the player, kept
    /// for the next time too if `remember`.
    ClaimDevice {
        device: u64,
        remember: bool,
    },
    /// World Options' Apply Changes, then back.
    WorldOptions(Box<crate::screens::ingame::world_options::WorldOptionsChange>),
    /// `setScreen(null)`: every screen closed, back to the game (in a world).
    CloseAll,
    /// Opens the screen made from the world's social feed (`None` out of a
    /// world): what vanilla reads from `ClientPacketListener` where it is, such
    /// as the friends overlay's Player Options.
    OpenWithFeed(FeedScreen),
}

/// Makes a screen from the world's social feed, if in a world.
pub type FeedScreen =
    Box<dyn FnOnce(Option<crate::screens::social::feed::Feed>) -> Box<dyn Screen>>;

impl ScreenAction {
    /// Opens a screen.
    pub fn open(screen: impl Screen + 'static) -> Self {
        ScreenAction::Open(Box::new(screen))
    }

    /// Several config changes as one.
    pub(crate) fn change_config(changes: Vec<ConfigChange>) -> Self {
        if changes.is_empty() {
            return ScreenAction::None;
        }
        ScreenAction::ChangeConfig(Box::new(move |config| {
            for change in changes {
                change(config);
            }
        }))
    }
}

/// `AbstractWidget.handleCursor`: `CursorTypes.POINTING_HAND`/`IBEAM` while hovered.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum CursorKind {
    #[default]
    Default,
    Pointer,
    Text,
    /// `AbstractScrollArea.extractScrollbar`.
    ResizeNs,
    /// `AbstractSliderButton.handleCursor`: `RESIZE_EW` while dragging.
    ResizeEw,
}

/// What the friends key does over a screen (`Minecraft.toggleFriendsScreen`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FriendsRole {
    /// Nothing: a screen the friends overlay doesn't open over.
    #[default]
    Other,
    /// The title screen or the pause menu: the key opens the overlay over it.
    Host,
    /// The friends overlay: the key closes it unless its text box takes the key.
    Overlay { typing: bool },
}

/// Keyboard input for the focused screen. Subset of `EditBox.keyPressed` / `charTyped`.
pub enum TextEvent {
    Char(char),
    /// Text an input method is composing (`Ime::Preedit`).
    Preedit(String),
    /// Backspace and Delete; with Control a whole word.
    Backspace {
        word: bool,
    },
    Delete {
        word: bool,
    },
    /// The arrow keys.
    Left {
        shift: bool,
        word: bool,
    },
    Right {
        shift: bool,
        word: bool,
    },
    Home {
        shift: bool,
    },
    End {
        shift: bool,
    },
    /// Control+A, Control+C, Control+X.
    SelectAll,
    Copy,
    Cut,
    Enter,
    Up,
    Down,
    PageUp,
    PageDown,
    /// The Insert key.
    Insert,
    /// Tab, `shift` for backwards.
    Tab {
        shift: bool,
    },
    /// Control+V: the clipboard's text.
    Paste(String),
}

/// Everything a screen may need besides its own state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub shift: bool,
    pub alt: bool,
    pub control: bool,
}

pub struct ScreenContext<'a> {
    pub assets: &'a GuiAssets,
    pub lang: &'a Lang,
    pub audio: &'a AudioEngine,
    /// The options as they are now.
    pub config: &'a Config,
    /// The `assets/` folder.
    pub assets_root: &'a Path,
    /// The game folder: `options.txt`, `servers.json`, `saves/`, beside `assets/`.
    pub game_dir: &'a Path,
    /// The main game folder, where the accounts are whichever instance runs.
    pub account_dir: &'a Path,
    pub scale: GuiScale,
    pub modifiers: Modifiers,
    /// What the HDR screens show.
    pub hdr: &'a crate::screens::options::hdr_status::HdrStatus,
    /// The graphics API the game draws with, set at start (`--api`).
    pub graphics_api: melon_base::gfx::Api,
}

impl ScreenContext<'_> {
    /// The GUI's size in GUI pixels.
    #[must_use]
    pub fn size(&self) -> (f32, f32) {
        self.scale.virtual_size()
    }

    #[must_use]
    pub fn width(&self) -> f32 {
        self.size().0
    }

    #[must_use]
    pub fn height(&self) -> f32 {
        self.size().1
    }

    /// `AbstractButton.playDownSound`.
    pub fn click(&self) {
        self.audio.play_click();
    }
}

pub trait Screen {
    /// Lays the screen out for the GUI's size (vanilla `Screen.init`).
    fn resize(&mut self, ctx: &ScreenContext);
    fn tick(&mut self) {}
    /// Called before each draw of the top menu screen.
    fn upload_images(&mut self, _upload: &mut dyn FnMut(&image::RgbaImage) -> Option<TextureId>) {}
    fn on_mouse_move(&mut self, x: f32, y: f32);
    fn on_click(&mut self, x: f32, y: f32, ctx: &ScreenContext) -> ScreenAction;
    /// Vanilla `AbstractScrollArea.onRelease`. Ends a scrollbar drag.
    fn on_mouse_up(&mut self, _x: f32, _y: f32, _ctx: &ScreenContext) {}
    /// Scroll wheel: positive = up/back.
    fn on_scroll(&mut self, _delta: f32) {}
    /// A key or typed text. Enter can submit, so it may act.
    fn on_text_event(&mut self, _event: TextEvent, _ctx: &ScreenContext) -> ScreenAction {
        ScreenAction::None
    }
    fn draw(&self, ui: &mut Ui, ctx: &ScreenContext);
    /// Rebuild text made from translations after a language change.
    fn refresh_lang(&mut self, _lang: &Lang) {}
    /// Options changed (here or in a sub-screen): show the new values.
    fn refresh_config(&mut self, _config: &Config) {}
    /// OS cursor for the last position reported to `on_mouse_move`.
    fn cursor(&self) -> CursorKind {
        CursorKind::Default
    }
    /// Checked once a frame for the top screen, for actions that aren't a click.
    fn poll(&mut self) -> ScreenAction {
        ScreenAction::None
    }
    /// Whether this is the screen shown while a new level loads.
    fn is_level_loading(&self) -> bool {
        false
    }
    /// Whether this is the Escape menu, which shows the song that plays.
    fn is_pause_menu(&self) -> bool {
        false
    }
    /// `Screen.isPauseScreen`: a singleplayer world stands still behind it.
    fn is_pause_screen(&self) -> bool {
        !self.is_level_loading()
    }
    /// Whether leaving a world returns to this screen (`Minecraft.disconnect`'s next screen).
    fn is_world_exit(&self, _integrated: bool) -> bool {
        false
    }
    /// `Screen.extractBackground`.
    fn blurs_background(&self) -> bool {
        true
    }
    /// A test pattern for the HDR output to show in place of the scene.
    fn hdr_pattern(&self) -> Option<melon_render::hdr::output::HdrPattern> {
        None
    }
    /// Escape on a screen that closes on it.
    fn on_escape(&mut self, _ctx: &ScreenContext) -> Option<ScreenAction> {
        None
    }
    /// `Screen.onFilesDrop`: files dropped on the window.
    fn on_files_dropped(
        &mut self,
        _paths: Vec<std::path::PathBuf>,
        _ctx: &ScreenContext,
    ) -> ScreenAction {
        ScreenAction::None
    }
    /// `Screen.shouldCloseOnEsc`: the death screen stays until a button.
    fn closes_on_escape(&self) -> bool {
        true
    }
    /// Top of the stack again after a sub-screen is popped (`Back`/Escape).
    fn on_resume(&mut self, _ctx: &ScreenContext) {}
    /// `KeyBindsScreen.selectedKey != null`: Escape unbinds instead of closing.
    fn capturing_bind(&self) -> bool {
        false
    }
    /// The input device this screen asks about: its buttons steer it.
    fn asks_about_device(&self) -> Option<u64> {
        None
    }
    /// What a server's dialog showing up makes of this screen: a dialog or
    /// the wait for one is replaced, the warning keeps it behind.
    fn dialog_layer(&self) -> Option<crate::screens::dialog::DialogLayer> {
        None
    }
    /// The item stacks this screen draws, so their icons are made before the
    /// frame (in a world; see [`crate::widgets::Ui::items`]).
    fn visit_stacks(&self, _visit: &mut dyn FnMut(&dyn melon_world::item_model::StackKey) -> bool) {
    }
    /// A pressed key's bind, before its text: `Some` takes it (`Screen.keyPressed`
    /// matching a key mapping, such as the social interactions key closing its screen).
    fn on_key(
        &mut self,
        _bind: &melon_settings::input::InputBind,
        _ctx: &ScreenContext,
    ) -> Option<ScreenAction> {
        None
    }
    /// Whether this is the sign edit screen: the sign is sent once none is open.
    fn edits_sign(&self) -> bool {
        false
    }
    /// What the friends key does over this screen.
    fn friends_role(&self) -> FriendsRole {
        FriendsRole::Other
    }
    /// Draws the screen under it first (vanilla's `backgroundScreen`: the
    /// friends overlay and the popups over it).
    fn draws_screen_below(&self) -> bool {
        false
    }
    /// A physical key or mouse button while [`Self::capturing_bind`].
    fn on_bind(
        &mut self,
        _bind: melon_settings::input::InputBind,
        _ctx: &ScreenContext,
    ) -> ScreenAction {
        ScreenAction::None
    }
}

/// The window's size in physical pixels and `Options.guiScale`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GuiScale {
    /// `0` for Auto (the largest scale that fits), otherwise the scale asked for.
    pub setting: u8,
    pub window_width: u32,
    pub window_height: u32,
}

impl GuiScale {
    #[must_use]
    pub fn new(setting: u8, window_width: u32, window_height: u32) -> Self {
        Self {
            setting,
            window_width: window_width.max(1),
            window_height: window_height.max(1),
        }
    }

    /// The scale the GUI is drawn at.
    #[must_use]
    pub fn scale(&self) -> u32 {
        calculate_scale(
            u32::from(self.setting),
            self.window_width,
            self.window_height,
        )
    }

    /// `ClampingLazyMaxIntRange`'s top.
    pub(crate) fn max_scale(&self) -> u8 {
        calculate_scale(0, self.window_width, self.window_height).min(255) as u8
    }

    /// `(virtual_width, virtual_height)`.
    #[must_use]
    pub fn virtual_size(&self) -> (f32, f32) {
        let scale = self.scale();
        (
            self.window_width.div_ceil(scale).max(1).nearest_as::<f32>(),
            self.window_height
                .div_ceil(scale)
                .max(1)
                .nearest_as::<f32>(),
        )
    }

    /// The GUI pixels the window shows, fractional (`GuiRenderer`'s ortho
    /// `width / guiScale`): drawn over this, one GUI pixel is exactly
    /// `scale` window pixels. [`Self::virtual_size`] rounds up for layout,
    /// so its last partial pixel runs off the edge, as in vanilla.
    #[must_use]
    pub fn projection_size(&self) -> (f32, f32) {
        let scale = self.scale().nearest_as::<f32>();
        (
            self.window_width.nearest_as::<f32>() / scale,
            self.window_height.nearest_as::<f32>() / scale,
        )
    }

    /// GUI pixels to window pixels: the inverse of [`Self::to_virtual`].
    #[must_use]
    pub fn to_physical(&self, position: (f32, f32)) -> (f64, f64) {
        let (virtual_w, virtual_h) = self.virtual_size();
        (
            f64::from(position.0) * f64::from(self.window_width) / f64::from(virtual_w),
            f64::from(position.1) * f64::from(self.window_height) / f64::from(virtual_h),
        )
    }

    /// `MouseHandler.getScaledXPos`/`getScaledYPos`: a physical cursor position in GUI pixels.
    #[must_use]
    pub fn to_virtual(&self, position: (f64, f64)) -> (f32, f32) {
        let (virtual_w, virtual_h) = self.virtual_size();
        (
            (position.0 * f64::from(virtual_w) / f64::from(self.window_width)).nearest_as::<f32>(),
            (position.1 * f64::from(virtual_h) / f64::from(self.window_height)).nearest_as::<f32>(),
        )
    }
}

/// `Window.calculateScale(maxScale, false)`.
#[must_use]
pub fn calculate_scale(max_scale: u32, window_width: u32, window_height: u32) -> u32 {
    let mut scale = 1;
    while scale != max_scale
        && scale < window_width
        && scale < window_height
        && window_width / (scale + 1) >= 320
        && window_height / (scale + 1) >= 240
    {
        scale += 1;
    }
    scale
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_is_capped_by_the_setting_and_the_window() {
        assert_eq!(calculate_scale(0, 1920, 1080), 4);
        assert_eq!(calculate_scale(2, 1920, 1080), 2);
        assert_eq!(calculate_scale(9, 1920, 1080), 4);
        assert_eq!(calculate_scale(0, 854, 480), 2);
        assert_eq!(calculate_scale(0, 300, 200), 1);
    }

    #[test]
    fn virtual_size_rounds_up() {
        let scale = GuiScale::new(0, 1921, 1081);
        assert_eq!(scale.virtual_size(), (481.0, 271.0));
        assert_eq!(scale.to_virtual((1921.0, 0.0)).0, 481.0);
        assert_eq!(scale.max_scale(), 4);
    }

    #[test]
    fn the_projection_keeps_whole_window_pixels_per_gui_pixel() {
        let scale = GuiScale::new(0, 1921, 1081);
        assert_eq!(scale.projection_size(), (480.25, 270.25));
        let (w, h) = scale.projection_size();
        assert_eq!((1921.0 / w, 1081.0 / h), (4.0, 4.0));
    }
}
