//! Vanilla `WorldOptionsScreen` (26.3): the world's game modes, commands and
//! difficulty, and opening it to the LAN, which replaced "Open to LAN".
//! Melon adds whether guests are verified, and Bedrock players with their port.

use crate::overlay::chat::abilities::ChatAbilities;
use crate::screen::{CursorKind, Screen, ScreenAction, ScreenContext, TextEvent};
use crate::text::{StyledText, TextStyle, colors};
use crate::widgets::button::Button;
use crate::widgets::edit_box::EditBox;
use crate::widgets::layout::{BUTTON_H, HeaderFooter};
use crate::widgets::set::{KeyResult, WidgetSet};
use crate::widgets::{Label, Rect, Ui, Widget};
use melon_core::bits::Bits;
use melon_net::singleplayer::server::{BEDROCK_PORT, Publish};
use melon_world::game_mode::GameMode;
use miraculix::cast::Cast;

/// `Button.builder`'s and `CycleButton`'s default width, and the grids' gap.
const W: f32 = 150.0;
const GAP: f32 = 8.0;
/// A button spanning both columns of a grid.
const WIDE: f32 = W * 2.0 + GAP;
const ROW_GAP: f32 = 4.0;
/// `FocusableTextWidget`: a line and its padding.
const HEADER_H: f32 = 17.0;
/// `LinearLayout.vertical().spacing(8)` with `padding(8)` per cell.
const SECTION_PAD: f32 = 8.0;
/// `LockIconButton`.
const LOCK: f32 = 20.0;
/// `WorldOptionsScreen.PORT_LOWER_BOUND` / `PORT_HIGHER_BOUND`.
const PORTS: std::ops::RangeInclusive<u16> = 1024..=65535;
/// `HttpUtil.getAvailablePort`'s port when none is free.
const FALLBACK_PORT: u16 = 25564;
/// `EditBox.setTextColor`: `-2039584` and `-2142128`.
const PORT_OK: [f32; 4] = [0.878, 0.878, 0.878, 1.0];
const PORT_BAD: [f32; 4] = [0.871, 0.314, 0.314, 1.0];
const SCROLL_RATE: f32 = 10.0;

melon_core::bits! {
    /// [`WorldOptionsState`]'s on/off fields.
    pub enum WorldFlag {
        AllowCommands,
        Hardcore,
        DifficultyLocked,
        GuestCommandAccess,
        ForceGameMode,
    }
}

/// What the screen starts from: the world as it is now.
#[derive(Clone, Debug)]
pub struct WorldOptionsState {
    pub default_game_mode: GameMode,
    /// The host's own; `None` without its player on the server.
    pub personal_game_mode: Option<GameMode>,
    /// The [`WorldFlag`]s that are on.
    pub flags: Bits<WorldFlag>,
    /// The player's permission level (`COMMANDS_OWNER` is 4).
    pub permission_level: u8,
    pub difficulty: u8,
    pub published: Option<Publish>,
}

/// What Apply Changes asks the world to do; `None` leaves a value as it is.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WorldOptionsChange {
    pub difficulty: Option<u8>,
    pub lock_difficulty: bool,
    pub allow_commands: Option<bool>,
    pub force_game_mode: Option<bool>,
    pub default_game_mode: Option<GameMode>,
    pub personal_game_mode: Option<GameMode>,
    pub guest_command_access: Option<bool>,
    /// `changeMultiplayerScope`: unpublish, then publish this when `Some`.
    pub publish: Option<Option<Publish>>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Id {
    DefaultGameMode,
    PersonalGameMode,
    AllowCommands,
    Difficulty,
    Lock,
    GameRules,
    Restrictions,
    Lan,
    Port,
    GuestCommands,
    ForceGameMode,
    OnlineMode,
    Bedrock,
    BedrockPort,
    Apply,
    Cancel,
    /// The difficulty lock's confirmation.
    Yes,
    No,
}

melon_core::bits! {
    /// [`WorldOptionsScreen`]'s on/off fields.
    enum ScreenFlag {
        Locked,
        AllowCommands,
        Lan,
        OnlineMode,
        Bedrock,
        GuestCommandAccess,
        ForceGameMode,
        /// Asking whether to lock the difficulty for good.
        Confirming,
    }
}

pub struct WorldOptionsScreen {
    initial: WorldOptionsState,
    difficulty: u8,
    /// The [`ScreenFlag`]s that are on.
    flags: Bits<ScreenFlag>,
    default_game_mode: GameMode,
    personal_game_mode: Option<GameMode>,
    /// The port a publish uses: the field's, or a free one while it is blank.
    port: u16,
    port_error: Option<&'static str>,
    /// Bedrock's port: the field's, or [`BEDROCK_PORT`] while it is blank.
    bedrock_port: u16,
    bedrock_port_error: Option<&'static str>,
    widgets: WidgetSet<Id>,
    scroll: f32,
    content_h: f32,
    /// Where the General and Multiplayer headers' text goes, from the last layout.
    headers: (f32, f32),
    /// The GUI size of the last layout.
    size: (f32, f32),
    mouse: (f32, f32),
}

/// `HttpUtil.getAvailablePort`: one the OS hands out.
fn available_port() -> u16 {
    std::net::TcpListener::bind(("0.0.0.0", 0))
        .and_then(|listener| listener.local_addr())
        .map_or(FALLBACK_PORT, |address| address.port())
}

/// `HttpUtil.isPortAvailable`.
fn port_available(port: u16) -> bool {
    std::net::TcpListener::bind(("0.0.0.0", port)).is_ok()
}

/// Bedrock takes the port over UDP and TCP both.
fn bedrock_port_available(port: u16) -> bool {
    port_available(port) && std::net::UdpSocket::bind(("0.0.0.0", port)).is_ok()
}

/// `tryParsePort`: the port and no error, or the error. `None` for a blank field.
fn parse_port(
    value: &str,
    initial: Option<u16>,
    available: impl Fn(u16) -> bool,
) -> Result<Option<u16>, &'static str> {
    let value = value.trim();
    if value.is_empty() {
        return Ok(None);
    }
    let Ok(port) = value.parse::<u32>() else {
        return Err("lanServer.port.invalid");
    };
    let Some(port) = u16::try_from(port).ok().filter(|p| PORTS.contains(p)) else {
        return Err("lanServer.port.invalid");
    };
    if Some(port) != initial && !available(port) {
        return Err("lanServer.port.unavailable");
    }
    Ok(Some(port))
}

/// [`parse_port`] for Bedrock: blank is [`BEDROCK_PORT`], and the Java port is taken.
fn parse_bedrock_port(
    value: &str,
    initial: Option<u16>,
    java: u16,
    available: impl Fn(u16) -> bool,
) -> Result<u16, &'static str> {
    let port = parse_port(value, initial, &available)?.unwrap_or(BEDROCK_PORT);
    if port == java || (Some(port) != initial && !available(port)) {
        return Err("lanServer.port.unavailable");
    }
    Ok(port)
}

impl WorldOptionsScreen {
    pub fn new(state: WorldOptionsState) -> Self {
        let cycle = |w| Button::sized(String::new(), w, BUTTON_H);
        let mut port = EditBox::new("lanServer.port", W, BUTTON_H);
        port.set_max_length(5);
        let initial_port = state.published.map(|p| p.port);
        if let Some(value) = initial_port {
            port.set_value(&value.to_string());
        }
        let mut bedrock_port = EditBox::new("melon.worldOptions.bedrockPort", W, BUTTON_H);
        bedrock_port.set_max_length(5);
        let initial_bedrock = state.published.and_then(|p| p.bedrock);
        if let Some(value) = initial_bedrock {
            bedrock_port.set_value(&value.to_string());
        }
        let widgets = WidgetSet::new()
            .with_button(Id::DefaultGameMode, cycle(WIDE))
            .with_button(Id::PersonalGameMode, cycle(WIDE))
            .with_button(Id::AllowCommands, cycle(W))
            .with_button(Id::Difficulty, cycle(W - LOCK))
            .with_button(Id::Lock, Button::sized(String::new(), LOCK, LOCK))
            .with_button(
                Id::GameRules,
                Button::sized("editGamerule.inGame.button", W, BUTTON_H),
            )
            .with_button(
                Id::Restrictions,
                Button::sized("restrictions_screen.button", W, BUTTON_H),
            )
            .with_button(Id::Lan, cycle(W))
            .with_field(Id::Port, port)
            .with_button(Id::GuestCommands, cycle(W))
            .with_button(Id::ForceGameMode, cycle(W))
            .with_button(Id::OnlineMode, cycle(WIDE))
            .with_button(Id::Bedrock, cycle(W))
            .with_field(Id::BedrockPort, bedrock_port)
            .with_button(
                Id::Apply,
                Button::sized("menu.multiplayerOptions.applyChanges", W, BUTTON_H),
            )
            .with_button(Id::Cancel, Button::sized("gui.cancel", W, BUTTON_H))
            .with_button(Id::Yes, Button::sized("gui.yes", W, BUTTON_H))
            .with_button(Id::No, Button::sized("gui.no", W, BUTTON_H));
        let mut screen = Self {
            difficulty: state.difficulty,
            flags: Bits::NONE
                .with(
                    ScreenFlag::Locked,
                    state.flags.on(WorldFlag::DifficultyLocked)
                        || state.flags.on(WorldFlag::Hardcore),
                )
                .with(
                    ScreenFlag::AllowCommands,
                    state.flags.on(WorldFlag::AllowCommands),
                )
                .with(ScreenFlag::Lan, state.published.is_some())
                .with(
                    ScreenFlag::OnlineMode,
                    state.published.is_none_or(|p| p.online_mode),
                )
                .with(ScreenFlag::Bedrock, initial_bedrock.is_some())
                .with(
                    ScreenFlag::GuestCommandAccess,
                    state.flags.on(WorldFlag::GuestCommandAccess),
                )
                .with(
                    ScreenFlag::ForceGameMode,
                    state.flags.on(WorldFlag::ForceGameMode),
                ),
            default_game_mode: state.default_game_mode,
            personal_game_mode: state.personal_game_mode,
            port: initial_port.unwrap_or_else(available_port),
            port_error: None,
            bedrock_port: initial_bedrock.unwrap_or(BEDROCK_PORT),
            bedrock_port_error: None,
            initial: state,
            widgets,
            scroll: 0.0,
            content_h: 0.0,
            headers: (0.0, 0.0),
            size: (0.0, 0.0),
            mouse: (0.0, 0.0),
        };
        screen.widgets.set_visible(Id::Yes, false);
        screen.widgets.set_visible(Id::No, false);
        screen
            .widgets
            .set_visible(Id::PersonalGameMode, screen.personal_game_mode.is_some());
        screen.refresh_guest_access();
        screen.update();
        screen
    }

    fn initial_port(&self) -> Option<u16> {
        self.initial.published.map(|p| p.port)
    }

    fn initial_bedrock_port(&self) -> Option<u16> {
        self.initial.published.and_then(|p| p.bedrock)
    }

    /// For a port field, whether it takes input (`setEditable`).
    fn field_live(&self, id: Id) -> Option<bool> {
        match id {
            Id::Port => Some(self.flags.on(ScreenFlag::Lan)),
            Id::BedrockPort => Some(self.bedrock_wanted()),
            _ => None,
        }
    }

    /// Whether the Bedrock port is asked for.
    fn bedrock_wanted(&self) -> bool {
        self.flags.on(ScreenFlag::Lan) && self.flags.on(ScreenFlag::Bedrock)
    }

    /// `updateButton`'s rule: game modes and game rules need commands, and
    /// no hardcore.
    fn commands_usable(&self) -> bool {
        !self.initial.flags.on(WorldFlag::Hardcore) && self.flags.on(ScreenFlag::AllowCommands)
    }

    /// The difficulty buttons' `updateDifficultyButtonsState`: the host may
    /// change it unless the level's is locked or hardcore.
    fn difficulty_usable(&self) -> bool {
        !self.initial.flags.on(WorldFlag::DifficultyLocked)
            && !self.initial.flags.on(WorldFlag::Hardcore)
    }

    /// `updateGuestCommandAccessButton`: guests get commands only with the
    /// LAN and commands on, and then start from the server's choice.
    fn refresh_guest_access(&mut self) {
        let on = self.flags.on(ScreenFlag::Lan)
            && self.flags.on(ScreenFlag::AllowCommands)
            && self.initial.flags.on(WorldFlag::GuestCommandAccess);
        self.flags.set(ScreenFlag::GuestCommandAccess, on);
        self.refresh_force_game_mode();
    }

    /// `updateForceGameModeButton`.
    fn refresh_force_game_mode(&mut self) {
        let on = if self.initial.flags.on(WorldFlag::Hardcore) || !self.flags.on(ScreenFlag::Lan) {
            true
        } else if self.flags.on(ScreenFlag::GuestCommandAccess) {
            false
        } else {
            self.initial.flags.on(WorldFlag::ForceGameMode)
        };
        self.flags.set(ScreenFlag::ForceGameMode, on);
    }

    /// Which widgets are live, and whether Apply Changes is.
    fn update(&mut self) {
        let guests_free = self.flags.on(ScreenFlag::Lan)
            && !self.flags.on(ScreenFlag::GuestCommandAccess)
            && !self.initial.flags.on(WorldFlag::Hardcore);
        let commands = self.commands_usable();
        let can_allow =
            !self.initial.flags.on(WorldFlag::Hardcore) || self.initial.permission_level >= 4;
        let difficulty = self.difficulty_usable();
        let bedrock = self.bedrock_wanted();
        let apply = self.has_changes()
            && (!self.flags.on(ScreenFlag::Lan) || self.port_error.is_none())
            && (!bedrock || self.bedrock_port_error.is_none());
        let color = |error: Option<&str>| if error.is_some() { PORT_BAD } else { PORT_OK };
        let port_color = color(self.port_error);
        let bedrock_color = color(self.bedrock_port_error);
        // `updatePortControlsState`: the port a blank field stands for, or what the field is.
        let port_hint = if self.flags.on(ScreenFlag::Lan) {
            Label::Text(self.port.to_string())
        } else {
            Label::Key("lanServer.port")
        };
        let bedrock_hint = if bedrock {
            Label::Text(self.bedrock_port.to_string())
        } else {
            Label::Key("melon.worldOptions.bedrockPort")
        };
        let w = &mut self.widgets;
        w.set_enabled(Id::DefaultGameMode, commands);
        w.set_enabled(Id::PersonalGameMode, commands);
        w.set_enabled(Id::GameRules, false);
        w.set_enabled(Id::AllowCommands, can_allow);
        w.set_enabled(Id::Difficulty, difficulty);
        w.set_enabled(Id::Lock, difficulty && !self.flags.on(ScreenFlag::Locked));
        w.set_enabled(
            Id::GuestCommands,
            self.flags.on(ScreenFlag::Lan) && self.flags.on(ScreenFlag::AllowCommands),
        );
        w.set_enabled(Id::ForceGameMode, guests_free);
        w.set_enabled(Id::OnlineMode, self.flags.on(ScreenFlag::Lan));
        w.set_enabled(Id::Bedrock, self.flags.on(ScreenFlag::Lan));
        w.set_enabled(Id::Apply, apply);
        for (id, live) in [
            (Id::Port, self.flags.on(ScreenFlag::Lan)),
            (Id::BedrockPort, bedrock),
        ] {
            if !live {
                w.field_mut(id).set_value("");
                if w.focused() == Some(id) {
                    w.blur();
                }
            }
        }
        let port = w.field_mut(Id::Port);
        port.set_text_color(Some(port_color));
        port.hint = port_hint;
        let field = w.field_mut(Id::BedrockPort);
        field.set_text_color(Some(bedrock_color));
        field.hint = bedrock_hint;
    }

    /// The publish this screen asks for, if the LAN is on.
    fn wanted_publish(&self) -> Option<Publish> {
        self.flags.on(ScreenFlag::Lan).then_some(Publish {
            port: self.port,
            online_mode: self.flags.on(ScreenFlag::OnlineMode),
            bedrock: self
                .flags
                .on(ScreenFlag::Bedrock)
                .then_some(self.bedrock_port),
        })
    }

    /// `applyChanges`, as a change for the world.
    fn change(&self) -> WorldOptionsChange {
        fn differs<T: PartialEq + Copy>(a: T, b: T) -> Option<T> {
            (a != b).then_some(a)
        }
        let s = &self.initial;
        WorldOptionsChange {
            difficulty: differs(self.difficulty, s.difficulty),
            lock_difficulty: self.flags.on(ScreenFlag::Locked)
                && !(s.flags.on(WorldFlag::DifficultyLocked) || s.flags.on(WorldFlag::Hardcore)),
            allow_commands: differs(
                self.flags.on(ScreenFlag::AllowCommands),
                s.flags.on(WorldFlag::AllowCommands),
            ),
            force_game_mode: differs(
                self.flags.on(ScreenFlag::ForceGameMode),
                s.flags.on(WorldFlag::ForceGameMode),
            ),
            default_game_mode: differs(self.default_game_mode, s.default_game_mode),
            personal_game_mode: self
                .personal_game_mode
                .filter(|&mode| Some(mode) != s.personal_game_mode),
            guest_command_access: differs(
                self.flags.on(ScreenFlag::GuestCommandAccess),
                s.flags.on(WorldFlag::GuestCommandAccess),
            ),
            publish: (self.wanted_publish() != s.published).then(|| self.wanted_publish()),
        }
    }

    /// The difficulty lock's question, over everything.
    fn draw_confirm(&self, ui: &mut Ui) {
        let middle = (ui.height / 2.0).floor();
        let question_title = ui.tr("difficulty.lock.title");
        ui.title(question_title, middle - 30.0);
        let difficulty = ui
            .lang
            .get(DIFFICULTIES[usize::from(self.difficulty.min(3))]);
        let question = ui.lang.format("difficulty.lock.question", &[difficulty]);
        for (i, line) in ui.font().wrap(&question, 300.0).iter().enumerate() {
            ui.title_colored(line, middle - 14.0 + i.nearest_as::<f32>() * 10.0, [1.0; 4]);
        }
        self.widgets.button(Id::Yes).draw(ui);
        self.widgets.button(Id::No).draw(ui);
    }

    /// The hovered widget's tooltip, inactive ones too.
    fn draw_tooltip(&self, ui: &mut Ui, frame: HeaderFooter) {
        let hovered = [
            Id::DefaultGameMode,
            Id::PersonalGameMode,
            Id::AllowCommands,
            Id::Difficulty,
            Id::GameRules,
            Id::Restrictions,
            Id::Lan,
            Id::Port,
            Id::GuestCommands,
            Id::ForceGameMode,
            Id::OnlineMode,
            Id::Bedrock,
            Id::BedrockPort,
        ]
        .into_iter()
        .filter(|&id| id != Id::PersonalGameMode || self.personal_game_mode.is_some())
        .find(|&id| {
            let rect = self.widgets.widget(id).rect();
            rect.contains(self.mouse.0, self.mouse.1)
                && self.mouse.1 >= frame.top()
                && self.mouse.1 < frame.bottom(ui.height)
        });
        if let Some(id) = hovered
            && let Some(key) = self.tooltip(id)
        {
            let text = ui.lang.get(key);
            let rect = self.widgets.widget(id).rect();
            ui.widget_tooltip(text, self.mouse, rect);
        }
    }

    fn has_changes(&self) -> bool {
        self.change() != WorldOptionsChange::default()
    }

    fn apply(&self) -> ScreenAction {
        ScreenAction::WorldOptions(Box::new(self.change()))
    }

    /// [`Self::press`], and `createRestrictionsButton`, which opens a screen
    /// from what the screen context knows.
    fn press_in(&mut self, id: Id, ctx: &ScreenContext) -> ScreenAction {
        if id == Id::Restrictions {
            return ScreenAction::open(super::restrictions::RestrictionsScreen::new(
                ChatAbilities::current(ctx.config.chat.visibility),
            ));
        }
        self.press(id)
    }

    fn press(&mut self, id: Id) -> ScreenAction {
        let next_mode = |mode: GameMode| {
            let i = GameMode::ALL.iter().position(|&m| m == mode).unwrap_or(0);
            GameMode::ALL[(i + 1) % GameMode::ALL.len()]
        };
        match id {
            Id::DefaultGameMode => self.default_game_mode = next_mode(self.default_game_mode),
            Id::PersonalGameMode => {
                self.personal_game_mode = self.personal_game_mode.map(next_mode);
            }
            Id::AllowCommands => {
                self.flags.flip(ScreenFlag::AllowCommands);
                // `updatePermissionDependentButtons`: without commands, both
                // game modes go back to the world's.
                if !self.flags.on(ScreenFlag::AllowCommands) {
                    self.default_game_mode = self.initial.default_game_mode;
                    if self.personal_game_mode.is_some() {
                        self.personal_game_mode = Some(self.default_game_mode);
                    }
                }
                self.refresh_guest_access();
            }
            Id::Difficulty => self.difficulty = (self.difficulty + 1) % 4,
            Id::Lock => self.flags.flip(ScreenFlag::Locked),
            Id::Lan => {
                self.flags.flip(ScreenFlag::Lan);
                self.port_error = None;
                if self.flags.on(ScreenFlag::Lan)
                    && let Some(port) = self.initial_port()
                {
                    self.widgets
                        .field_mut(Id::Port)
                        .set_value(&port.to_string());
                    self.port = port;
                }
                self.reset_bedrock_port();
                self.refresh_guest_access();
            }
            Id::GuestCommands => {
                self.flags.flip(ScreenFlag::GuestCommandAccess);
                self.refresh_force_game_mode();
            }
            Id::ForceGameMode => self.flags.flip(ScreenFlag::ForceGameMode),
            Id::OnlineMode => self.flags.flip(ScreenFlag::OnlineMode),
            Id::Bedrock => {
                self.flags.flip(ScreenFlag::Bedrock);
                self.reset_bedrock_port();
            }
            Id::Apply => {
                if self.flags.on(ScreenFlag::Locked)
                    != (self.initial.flags.on(WorldFlag::DifficultyLocked)
                        || self.initial.flags.on(WorldFlag::Hardcore))
                {
                    self.set_confirming(true);
                    return ScreenAction::None;
                }
                return self.apply();
            }
            Id::Cancel => return ScreenAction::Back,
            Id::Yes => return self.apply(),
            Id::No => self.set_confirming(false),
            Id::GameRules | Id::Restrictions | Id::Port | Id::BedrockPort => {}
        }
        self.update();
        ScreenAction::None
    }

    /// The Bedrock port field as the toggles leave it: the published port, or blank.
    fn reset_bedrock_port(&mut self) {
        let value = self
            .initial_bedrock_port()
            .filter(|_| self.bedrock_wanted())
            .map_or_default(|port| port.to_string());
        self.widgets.field_mut(Id::BedrockPort).set_value(&value);
        self.check_bedrock_port();
    }

    /// Checks the Bedrock port against its field and the Java port.
    fn check_bedrock_port(&mut self) {
        let value = self.widgets.field(Id::BedrockPort).value();
        let initial = self.initial_bedrock_port();
        let checked = if self.bedrock_wanted() {
            parse_bedrock_port(&value, initial, self.port, bedrock_port_available)
        } else {
            Ok(initial.unwrap_or(BEDROCK_PORT))
        };
        match checked {
            Ok(port) => {
                self.bedrock_port_error = None;
                self.bedrock_port = port;
            }
            Err(error) => self.bedrock_port_error = Some(error),
        }
    }

    fn set_confirming(&mut self, on: bool) {
        self.flags.set(ScreenFlag::Confirming, on);
        self.widgets.set_visible(Id::Yes, on);
        self.widgets.set_visible(Id::No, on);
    }

    /// The port field changed: `setPortError(tryParsePort(value))`.
    fn port_edited(&mut self) {
        let value = self.widgets.field(Id::Port).value();
        match parse_port(&value, self.initial_port(), port_available) {
            Ok(port) => {
                self.port_error = None;
                self.port = port.unwrap_or_else(available_port);
            }
            Err(error) => self.port_error = Some(error),
        }
        self.check_bedrock_port();
        self.update();
    }

    fn on_off(ui: &Ui, key: &'static str, on: bool) -> String {
        let value = ui.tr(if on { "options.on" } else { "options.off" });
        ui.lang
            .format("options.generic_value", &[ui.tr(key), value])
    }

    fn mode_label(ui: &Ui, key: &'static str, mode: GameMode) -> String {
        let value = ui.lang.get(mode.translation_key());
        ui.lang
            .format("options.generic_value", &[ui.tr(key), value])
    }

    fn label(&self, id: Id, ui: &Ui) -> Option<String> {
        Some(match id {
            Id::DefaultGameMode => {
                Self::mode_label(ui, "options.worldOptions.game_mode", self.default_game_mode)
            }
            Id::PersonalGameMode => Self::mode_label(
                ui,
                "options.worldOptions.personal_game_mode",
                self.personal_game_mode?,
            ),
            Id::AllowCommands => Self::on_off(
                ui,
                "selectWorld.allowCommands",
                self.flags.on(ScreenFlag::AllowCommands),
            ),
            Id::Difficulty => {
                let value = ui
                    .lang
                    .get(DIFFICULTIES[usize::from(self.difficulty.min(3))]);
                ui.lang.format(
                    "options.generic_value",
                    &[ui.tr("options.difficulty"), value],
                )
            }
            Id::Lan => Self::on_off(
                ui,
                "menu.multiplayerOptions.lan",
                self.flags.on(ScreenFlag::Lan),
            ),
            Id::GuestCommands => Self::on_off(
                ui,
                "options.worldOptions.guest.command_access",
                self.flags.on(ScreenFlag::GuestCommandAccess),
            ),
            Id::ForceGameMode => Self::on_off(
                ui,
                "options.worldOptions.guest.force_game_mode",
                self.flags.on(ScreenFlag::ForceGameMode),
            ),
            Id::OnlineMode => Self::on_off(
                ui,
                "melon.worldOptions.onlineMode",
                self.flags.on(ScreenFlag::OnlineMode),
            ),
            Id::Bedrock => Self::on_off(
                ui,
                "melon.worldOptions.bedrock",
                self.flags.on(ScreenFlag::Bedrock),
            ),
            Id::Lock => String::new(),
            _ => return None,
        })
    }

    /// The tooltip of `id` as it is now.
    fn tooltip(&self, id: Id) -> Option<&'static str> {
        let hardcore = self.initial.flags.on(WorldFlag::Hardcore);
        let mode_tooltip = |plain| {
            if hardcore {
                "options.worldOptions.game_mode.disabled.tooltip"
            } else if self.flags.on(ScreenFlag::AllowCommands) {
                plain
            } else {
                "options.worldOptions.game_mode.disabled.operator.tooltip"
            }
        };
        Some(match id {
            Id::DefaultGameMode => mode_tooltip("options.worldOptions.game_mode.tooltip"),
            Id::PersonalGameMode => mode_tooltip("options.worldOptions.personal_game_mode.tooltip"),
            Id::AllowCommands if hardcore && self.initial.permission_level < 4 => {
                "options.worldOptions.allow_commands.disabled.tooltip"
            }
            Id::AllowCommands => "options.worldOptions.allow_commands.tooltip",
            Id::Difficulty if self.initial.flags.on(WorldFlag::DifficultyLocked) => {
                "options.worldOptions.difficulty.disabled.locked.tooltip"
            }
            Id::Difficulty if hardcore => {
                "options.worldOptions.difficulty.disabled.hardcore.tooltip"
            }
            Id::GameRules => "melon.worldOptions.unavailable.tooltip",
            // `MultiplayerScope.getTooltip`.
            Id::Lan if self.flags.on(ScreenFlag::Lan) => {
                "menu.multiplayerOptions.network.lan.tooltip"
            }
            Id::Lan => "menu.multiplayerOptions.network.off.tooltip",
            Id::Port => self.port_error.unwrap_or("lanServer.port"),
            Id::GuestCommands if !self.flags.on(ScreenFlag::Lan) => {
                "options.worldOptions.guest.command_access.disabled.scope.tooltip"
            }
            Id::GuestCommands if !self.flags.on(ScreenFlag::AllowCommands) => {
                "options.worldOptions.guest.command_access.disabled.commands.tooltip"
            }
            Id::GuestCommands => "options.worldOptions.guest.command_access.tooltip",
            Id::ForceGameMode if hardcore => {
                "options.worldOptions.guest.force_game_mode.off.hardcore.tooltip"
            }
            Id::ForceGameMode if !self.flags.on(ScreenFlag::Lan) => {
                "options.worldOptions.guest.force_game_mode.off.scope.tooltip"
            }
            Id::ForceGameMode if self.flags.on(ScreenFlag::GuestCommandAccess) => {
                "options.worldOptions.guest.force_game_mode.off.commands.tooltip"
            }
            Id::ForceGameMode if self.flags.on(ScreenFlag::ForceGameMode) => {
                "options.worldOptions.guest.force_game_mode.on.tooltip"
            }
            Id::ForceGameMode => "options.worldOptions.guest.force_game_mode.off.tooltip",
            Id::OnlineMode => "melon.worldOptions.onlineMode.tooltip",
            Id::Bedrock => "melon.worldOptions.bedrock.tooltip",
            Id::BedrockPort => self
                .bedrock_port_error
                .unwrap_or("melon.worldOptions.bedrockPort.tooltip"),
            _ => return None,
        })
    }

    /// Lays the grids out from the scroll position.
    fn layout(&mut self, width: f32, height: f32) {
        self.size = (width, height);
        let frame = HeaderFooter::DEFAULT;
        let left = (width / 2.0 - WIDE / 2.0).floor();
        let right = left + W + GAP;
        let personal = self.personal_game_mode.is_some();
        let w = &mut self.widgets;
        let mut y = frame.top() + SECTION_PAD - self.scroll;
        // General; `FocusableTextWidget` pads its text by 4.
        let general = y + 4.0;
        y += HEADER_H + ROW_GAP;
        w.set_position(Id::DefaultGameMode, left, y);
        y += BUTTON_H + ROW_GAP;
        if personal {
            w.set_position(Id::PersonalGameMode, left, y);
            y += BUTTON_H + ROW_GAP;
        }
        w.set_position(Id::AllowCommands, left, y);
        w.set_position(Id::Difficulty, right, y);
        w.set_position(Id::Lock, right + W - LOCK, y);
        y += BUTTON_H + ROW_GAP;
        w.row(&[Id::GameRules, Id::Restrictions], left, y, GAP);
        y += BUTTON_H + SECTION_PAD * 2.0 + GAP;
        // Multiplayer.
        let multiplayer = y + 4.0;
        y += HEADER_H + ROW_GAP;
        w.row(&[Id::Lan, Id::Port], left, y, GAP);
        y += BUTTON_H + ROW_GAP;
        w.row(&[Id::GuestCommands, Id::ForceGameMode], left, y, GAP);
        y += BUTTON_H + ROW_GAP;
        w.set_position(Id::OnlineMode, left, y);
        y += BUTTON_H + ROW_GAP;
        w.row(&[Id::Bedrock, Id::BedrockPort], left, y, GAP);
        y += BUTTON_H + SECTION_PAD;
        self.content_h = y + self.scroll - frame.top();
        let footer = frame.footer_y(height, BUTTON_H);
        w.row(&[Id::Apply, Id::Cancel], left, footer, GAP);
        let middle = (height / 2.0).floor();
        w.row(&[Id::Yes, Id::No], left, middle + 10.0, GAP);
        self.headers = (general, multiplayer);
    }

    fn max_scroll(&self, height: f32) -> f32 {
        let frame = HeaderFooter::DEFAULT;
        (self.content_h - (frame.bottom(height) - frame.top())).max(0.0)
    }
}

/// `Difficulty.getDisplayName`, by id.
const DIFFICULTIES: [&str; 4] = [
    "options.difficulty.peaceful",
    "options.difficulty.easy",
    "options.difficulty.normal",
    "options.difficulty.hard",
];

impl Screen for WorldOptionsScreen {
    fn resize(&mut self, ctx: &ScreenContext) {
        let (width, height) = ctx.size();
        self.layout(width, height);
        self.scroll = self.scroll.min(self.max_scroll(height));
        self.layout(width, height);
    }

    fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.mouse = (x, y);
        self.widgets.hover(x, y);
    }

    fn on_scroll(&mut self, delta: f32) {
        if self.flags.on(ScreenFlag::Confirming) {
            return;
        }
        let (width, height) = self.size;
        self.scroll = (self.scroll - delta * SCROLL_RATE).clamp(0.0, self.max_scroll(height));
        self.layout(width, height);
        self.widgets.hover(self.mouse.0, self.mouse.1);
    }

    fn cursor(&self) -> CursorKind {
        self.widgets.cursor().unwrap_or_default()
    }

    fn on_click(&mut self, x: f32, y: f32, ctx: &ScreenContext) -> ScreenAction {
        let (width, height) = ctx.size();
        self.scroll = self.scroll.min(self.max_scroll(height));
        self.layout(width, height);
        let frame = HeaderFooter::DEFAULT;
        let in_list = y >= frame.top() && y < frame.bottom(height);
        let Some(id) = self.widgets.click(x, y) else {
            return ScreenAction::None;
        };
        let confirm = matches!(id, Id::Yes | Id::No);
        if self.flags.on(ScreenFlag::Confirming) != confirm {
            return ScreenAction::None;
        }
        if !confirm && !matches!(id, Id::Apply | Id::Cancel) && !in_list {
            return ScreenAction::None;
        }
        if let Some(live) = self.field_live(id) {
            if !live {
                self.widgets.blur();
            }
            return ScreenAction::None;
        }
        ctx.click();
        let action = self.press_in(id, ctx);
        self.layout(width, height);
        action
    }

    fn on_text_event(&mut self, event: TextEvent, ctx: &ScreenContext) -> ScreenAction {
        if let Some(id) = self.widgets.focused()
            && self.field_live(id) == Some(false)
        {
            self.widgets.blur();
        }
        match self.widgets.key(&event) {
            KeyResult::Pressed(id) => {
                ctx.click();
                self.press_in(id, ctx)
            }
            KeyResult::Edited(Id::Port) => {
                self.port_edited();
                ScreenAction::None
            }
            KeyResult::Edited(Id::BedrockPort) => {
                self.check_bedrock_port();
                self.update();
                ScreenAction::None
            }
            _ => ScreenAction::None,
        }
    }

    fn draw(&self, ui: &mut Ui, _ctx: &ScreenContext) {
        ui.menu_background();
        let frame = HeaderFooter::DEFAULT;
        ui.list_background(frame.top(), frame.bottom(ui.height));
        let title = ui.tr("options.worldOptions.title");
        ui.title(title, frame.title_y());
        if self.flags.on(ScreenFlag::Confirming) {
            self.draw_confirm(ui);
            return;
        }
        ui.clip(Rect::new(
            0.0,
            frame.top(),
            ui.width,
            frame.bottom(ui.height) - frame.top(),
        ));
        let (general, multiplayer) = self.headers;
        let header = |ui: &mut Ui, key: &'static str, y: f32| {
            let style = TextStyle {
                formats: melon_assets::text::Formats::default()
                    .with(melon_assets::text::Format::Bold)
                    .with(melon_assets::text::Format::Underlined),
                ..Default::default()
            };
            let mut text = StyledText::default();
            text.push(ui.tr(key), &style);
            let x = (ui.width / 2.0 - ui.styled_width(&text) / 2.0).floor();
            ui.styled(&text, x, y, colors::WHITE);
        };
        header(ui, "options.worldOptions.general.title", general);
        header(ui, "options.worldOptions.multiplayer.title", multiplayer);
        let list_ids = [
            Id::DefaultGameMode,
            Id::PersonalGameMode,
            Id::AllowCommands,
            Id::Difficulty,
            Id::GameRules,
            Id::Restrictions,
            Id::Lan,
            Id::GuestCommands,
            Id::ForceGameMode,
            Id::OnlineMode,
            Id::Bedrock,
        ];
        for id in list_ids {
            if id == Id::PersonalGameMode && self.personal_game_mode.is_none() {
                continue;
            }
            let button = self.widgets.button(id);
            match self.label(id, ui) {
                Some(text) => button.draw_labeled(ui, &text),
                None => button.draw(ui),
            }
        }
        // `LockIconButton`.
        let lock = self.widgets.button(Id::Lock);
        let icons = &ui.assets.lock_icons[usize::from(!self.flags.on(ScreenFlag::Locked))];
        let sprite = if !lock.enabled {
            icons[2]
        } else if lock.hovered || lock.focused {
            icons[1]
        } else {
            icons[0]
        };
        ui.sprite(sprite, lock.rect());
        self.widgets.field(Id::Port).draw(ui);
        self.widgets.field(Id::BedrockPort).draw(ui);
        ui.unclip();
        self.widgets.button(Id::Apply).draw(ui);
        self.widgets.button(Id::Cancel).draw(ui);
        self.draw_tooltip(ui, frame);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> WorldOptionsState {
        WorldOptionsState {
            default_game_mode: GameMode::Survival,
            personal_game_mode: Some(GameMode::Survival),
            flags: Bits::of(&[WorldFlag::AllowCommands, WorldFlag::ForceGameMode]),
            permission_level: 4,
            difficulty: 2,
            published: None,
        }
    }

    #[test]
    fn a_port_is_checked_like_try_parse_port() {
        let free = |_| true;
        assert_eq!(parse_port("", None, free), Ok(None));
        assert_eq!(parse_port(" 25565 ", None, free), Ok(Some(25565)));
        assert_eq!(parse_port("80", None, free), Err("lanServer.port.invalid"));
        assert_eq!(
            parse_port("70000", None, free),
            Err("lanServer.port.invalid")
        );
        assert_eq!(parse_port("abc", None, free), Err("lanServer.port.invalid"));
        let taken = |_| false;
        assert_eq!(
            parse_port("25565", None, taken),
            Err("lanServer.port.unavailable")
        );
        // The port the world is published on is its own.
        assert_eq!(parse_port("25565", Some(25565), taken), Ok(Some(25565)));
    }

    #[test]
    fn a_bedrock_port_defaults_and_keeps_off_the_java_one() {
        let free = |_| true;
        assert_eq!(parse_bedrock_port("", None, 25565, free), Ok(BEDROCK_PORT));
        assert_eq!(parse_bedrock_port("19133", None, 25565, free), Ok(19133));
        assert_eq!(
            parse_bedrock_port("25565", None, 25565, free),
            Err("lanServer.port.unavailable")
        );
        assert_eq!(
            parse_bedrock_port("80", None, 25565, free),
            Err("lanServer.port.invalid")
        );
        let taken = |_| false;
        assert_eq!(
            parse_bedrock_port("", None, 25565, taken),
            Err("lanServer.port.unavailable")
        );
        assert_eq!(parse_bedrock_port("", Some(19132), 25565, taken), Ok(19132));
    }

    #[test]
    fn bedrock_players_join_at_the_bedrock_port() {
        let mut screen = WorldOptionsScreen::new(state());
        screen.press(Id::Lan);
        screen.press(Id::Bedrock);
        screen.widgets.field_mut(Id::BedrockPort).set_value("19140");
        screen.check_bedrock_port();
        screen.update();
        let publish = screen.change().publish.flatten().expect("a publish");
        // 19140 may be taken on the machine running the test.
        if screen.bedrock_port_error.is_none() {
            assert_eq!(publish.bedrock, Some(19140));
        }
        // Without Bedrock, the field is emptied again.
        screen.press(Id::Bedrock);
        assert_eq!(screen.widgets.field(Id::BedrockPort).value(), "");
        assert_eq!(screen.change().publish.flatten().unwrap().bedrock, None);
    }

    #[test]
    fn a_published_world_shows_its_ports() {
        let mut published = state();
        published.published = Some(Publish {
            port: 25570,
            online_mode: true,
            bedrock: Some(19150),
        });
        let screen = WorldOptionsScreen::new(published);
        assert_eq!(screen.widgets.field(Id::BedrockPort).value(), "19150");
        assert_eq!(screen.widgets.field(Id::Port).value(), "25570");
        assert!(!screen.has_changes());
    }

    #[test]
    fn each_header_sits_right_above_its_grid() {
        for personal in [Some(GameMode::Survival), None] {
            let mut screen = WorldOptionsScreen::new(WorldOptionsState {
                personal_game_mode: personal,
                ..state()
            });
            screen.personal_game_mode = personal;
            screen.layout(427.0, 240.0);
            let (general, multiplayer) = screen.headers;
            let first_row = |id| screen.widgets.widget(id).rect().y;
            assert_eq!(
                general - 4.0 + HEADER_H + ROW_GAP,
                first_row(Id::DefaultGameMode)
            );
            assert_eq!(multiplayer - 4.0 + HEADER_H + ROW_GAP, first_row(Id::Lan));
            // `LinearLayout.spacing(8)` and `padding(8)` between the grids.
            let rules_bottom = first_row(Id::GameRules) + BUTTON_H;
            assert_eq!(multiplayer - 4.0, rules_bottom + SECTION_PAD * 2.0 + GAP);
        }
    }

    #[test]
    fn nothing_changed_applies_nothing() {
        let screen = WorldOptionsScreen::new(state());
        assert!(!screen.has_changes());
        assert!(!screen.widgets.button(Id::Apply).enabled);
    }

    #[test]
    fn guests_get_commands_only_with_the_lan_and_commands_on() {
        let mut screen = WorldOptionsScreen::new(state());
        assert!(!screen.widgets.button(Id::GuestCommands).enabled);
        screen.press(Id::Lan);
        assert!(screen.widgets.button(Id::GuestCommands).enabled);
        screen.press(Id::GuestCommands);
        assert!(screen.flags.on(ScreenFlag::GuestCommandAccess));
        // Guests with commands play the game mode they want.
        assert!(!screen.flags.on(ScreenFlag::ForceGameMode));
        screen.press(Id::AllowCommands);
        assert!(!screen.flags.on(ScreenFlag::GuestCommandAccess));
        assert!(!screen.widgets.button(Id::GuestCommands).enabled);
    }

    #[test]
    fn opening_to_the_lan_asks_for_a_publish() {
        let mut screen = WorldOptionsScreen::new(state());
        screen.press(Id::Lan);
        let change = screen.change();
        let publish = change.publish.flatten().expect("a publish");
        assert!(publish.online_mode && publish.bedrock.is_none());
        assert!(screen.widgets.button(Id::Apply).enabled);
    }

    #[test]
    fn without_commands_the_game_modes_go_back_to_the_worlds() {
        let mut screen = WorldOptionsScreen::new(state());
        screen.press(Id::DefaultGameMode);
        assert_eq!(screen.default_game_mode, GameMode::Creative);
        screen.press(Id::AllowCommands);
        assert_eq!(screen.default_game_mode, GameMode::Survival);
        assert!(!screen.widgets.button(Id::DefaultGameMode).enabled);
    }

    #[test]
    fn locking_the_difficulty_asks_first() {
        let mut screen = WorldOptionsScreen::new(state());
        screen.press(Id::Lock);
        assert!(matches!(screen.press(Id::Apply), ScreenAction::None));
        assert!(screen.flags.on(ScreenFlag::Confirming));
        assert!(
            matches!(screen.press(Id::Yes), ScreenAction::WorldOptions(c) if c.lock_difficulty)
        );
    }

    #[test]
    fn hardcore_keeps_the_difficulty_and_the_game_mode() {
        let mut hardcore = state();
        hardcore.flags.set(WorldFlag::Hardcore, true);
        let screen = WorldOptionsScreen::new(hardcore);
        assert!(!screen.widgets.button(Id::Difficulty).enabled);
        assert!(!screen.widgets.button(Id::DefaultGameMode).enabled);
        assert!(screen.flags.on(ScreenFlag::ForceGameMode));
    }
}
