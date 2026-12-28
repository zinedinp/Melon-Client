//! Input devices through automatix: a new pad's first press asks whose it
//! is, the player's pads steer the menus and play: buttons by their binds
//! (`melon_input::pad`), sticks once a frame.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use automatix::{
    Automatix, Axis, Button, ButtonLayout, Claim, Controls, Delivery, Device, DeviceId, Event,
    Family, Kind, Mode, Requirement, SeatId, Side, VirtualPolicy,
};
use melon_gui::nav::{Direction, MenuNav, StickArrows};
use melon_gui::screen::ScreenAction;
use melon_gui::screens::menu::device_join::DeviceJoinScreen;
use melon_settings::input::pad::{PAUSE, PadAction, PadBind, PadContext, PadSettings, PadToggle};
use melon_settings::input::{Action, InputBind};
use winit::event::{DeviceEvent, WindowEvent};
use winit::event_loop::ActiveEventLoop;

use super::RunningState;

/// How long a pad rumbles when the player is hurt.
const HURT_RUMBLE: Duration = Duration::from_millis(180);

/// How often pad input tells the OS the player is there.
const ACTIVE_EVERY: Duration = Duration::from_secs(10);

/// The devices that are the player's without asking, one key per line.
const REMEMBERED: &str = "melon-controllers.txt";

/// The input hub and what the client keeps around it.
pub(super) struct Pads {
    hub: Option<Automatix>,
    file: PathBuf,
    /// The frame's events, kept to reuse the buffer.
    events: Vec<Event>,
    /// The settings the hub has, to notice changes.
    applied: PadSettings,
    last_frame: Instant,
    /// Pads that have played: losing one pauses the game.
    played: HashSet<DeviceId>,
    /// The player's health last frame, to rumble on damage.
    health: Option<f32>,
    /// When pad input last told the OS the player is there.
    told_active: Option<Instant>,
    /// The left stick as arrows in an open inventory or a menu.
    pub(super) stick: StickArrows,
    /// The right stick as the wheel in a menu.
    pub(super) wheel: StickArrows,
    /// What a controller can go to on the top screen.
    pub(super) menu: MenuNav,
    /// Where a controller put the pointer, in GUI pixels.
    pub(super) pointer: (f32, f32),
    /// The buttons that confirm and go back in menus on the controller in hand.
    pub(super) menu_buttons: (Button, Button),
    /// The keyboard on screen while a controller types.
    pub(super) keyboard: Option<super::pad_keyboard::Keyboard>,
    /// The open screens by their ids, each with where the pointer was on it: a
    /// screen come back to has it there again.
    pub(super) trail: Vec<(usize, (f32, f32))>,
    /// The top screen is new: the pointer goes to its first widget once drawn.
    pub(super) fresh: bool,
}

impl Pads {
    /// Starts the hub once for the game with the player's settings: its own
    /// thread reads the pads, the frame takes their events.
    pub(super) fn start(game_dir: &Path, settings: &PadSettings) -> Self {
        let file = game_dir.join(REMEMBERED);
        let mut builder = Automatix::builder()
            .mode(Mode::Single)
            .delivery(Delivery::Thread { waker: None })
            .virtual_policy(VirtualPolicy::Allow)
            .button_layout(settings.button_layout())
            .stick_curve(settings.stick_curve())
            .deadzone(settings.deadzone(Side::Left))
            .trigger_threshold(settings.trigger_threshold)
            .rumble_scale(settings.rumble_scale());
        for key in read_keys(&file) {
            builder = builder.remember(key, SeatId::FIRST);
        }
        let hub = builder
            .build()
            .inspect_err(|e| melon_base::warn!("No controllers: {e}"))
            .ok();
        let mut pads = Self {
            hub,
            file,
            events: Vec::new(),
            applied: settings.clone(),
            last_frame: Instant::now(),
            played: HashSet::new(),
            health: None,
            told_active: None,
            stick: StickArrows::default(),
            wheel: StickArrows::default(),
            menu: MenuNav::default(),
            pointer: (0.0, 0.0),
            menu_buttons: menu_buttons(None, ButtonLayout::ByLabel),
            keyboard: None,
            trail: Vec::new(),
            fresh: false,
        };
        pads.apply(settings);
        pads
    }

    /// Hands changed settings to the hub, for every pad.
    fn apply(&mut self, settings: &PadSettings) {
        self.applied = settings.clone();
        let Some(hub) = &self.hub else { return };
        hub.set_button_layout(settings.button_layout());
        hub.set_trigger_threshold(settings.trigger_threshold);
        hub.set_rumble_scale(settings.rumble_scale());
        for device in hub.devices().iter().filter(|d| d.kind == Kind::Gamepad) {
            configure(hub, device.id, settings);
        }
    }

    /// A raw keyboard or mouse event, for telling the devices apart.
    pub(super) fn feed_device_event(&mut self, id: winit::event::DeviceId, event: &DeviceEvent) {
        if let Some(hub) = &mut self.hub {
            hub.feed_device_event(id, event);
        }
    }

    /// A window event: touches register their screen.
    pub(super) fn feed_window_event(&mut self, event: &WindowEvent) {
        if let (Some(hub), WindowEvent::Touch(_)) = (&mut self.hub, event) {
            hub.feed_window_event(event);
        }
    }

    /// Whether one of the player's pads has a left stick.
    pub(super) fn has_stick(&self) -> bool {
        let stick = Controls::axis(Axis::LeftX).with(Controls::axis(Axis::LeftY));
        self.hub.as_ref().is_some_and(|hub| {
            hub.seat_devices(SeatId::FIRST)
                .into_iter()
                .filter_map(|id| hub.device(id))
                .any(|device| device.controls.contains(stick))
        })
    }

    /// Keeps `device` the player's from now on.
    fn remember(&mut self, device: &Device) {
        let key = device.key();
        if let Some(hub) = &mut self.hub {
            hub.remember(&key, SeatId::FIRST);
        }
        let mut keys = read_keys(&self.file);
        if !keys.contains(&key) {
            keys.push(key);
            let text = keys.join("\n") + "\n";
            if let Err(e) = std::fs::write(&self.file, text) {
                melon_base::warn!("Could not save {}: {e}", self.file.display());
            }
        }
    }
}

/// Pad input is input as keys and the mouse are: no AFK framerate limit,
/// and the OS, which doesn't see it, keeps the screen on.
fn pad_input(last_input: &mut Instant, told_active: &mut Option<Instant>, now: Instant) {
    *last_input = now;
    if told_active.is_none_or(|at| now - at >= ACTIVE_EVERY) {
        *told_active = Some(now);
        melon_base::platform::user_active();
    }
}

/// The glyph set of `device`'s controller.
fn glyph_set(device: &Device) -> &'static str {
    device.family.unwrap_or(Family::Generic).glyph_set()
}

/// One pad's sticks as the settings want them.
fn configure(hub: &Automatix, device: DeviceId, settings: &PadSettings) {
    for side in [Side::Left, Side::Right] {
        // A pad gone in between is no error worth a word.
        let _ = hub.set_deadzone(device, side, settings.deadzone(side));
    }
    // Only the look stick curves: walking stays as far as it is pushed.
    let _ = hub.set_stick_curve(device, Side::Right, settings.stick_curve());
}

fn read_keys(file: &Path) -> Vec<String> {
    std::fs::read_to_string(file)
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_owned)
        .collect()
}

/// A pad for the log: name, family, connection, origin and whether it has
/// what Melon needs.
fn describe(device: &Device) -> String {
    let missing = Requirement::FULL_3D.missing(device.controls);
    let fit = if device.meets(Requirement::FULL_3D) {
        "full controls".to_owned()
    } else {
        format!("lacks {missing:?}")
    };
    format!(
        "{} ({:?}, {:?}, {:?}, {:04x}:{:04x}, {fit})",
        device.name,
        device.family.unwrap_or(Family::Generic),
        device.connection,
        device.origin,
        device.vendor,
        device.product
    )
}

/// What a pad button does in a menu: the d-pad goes to the widget that way, the
/// face buttons press and go back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Nav {
    Arrow(Direction),
    Confirm,
    Back,
    /// A bumper: the tab after the selected one (`true`) or before it.
    Tab(bool),
}

/// A key a pad action stands for in an inventory.
#[derive(Debug, PartialEq, Eq)]
struct PadKey {
    bind: InputBind,
    /// Shift and Control, as the action means them.
    modifiers: (bool, bool),
    /// Whether letting go counts too (Enter held as a mouse button).
    held: bool,
}

/// `action`'s key in an inventory: Enter as the left button, with Control the right
/// one, with Shift a quick move; Tab between groups; the drop and offhand keys on the
/// focused slot.
fn overlay_key(action: PadAction, binds: &melon_settings::input::KeyBinds) -> Option<PadKey> {
    let key = |name: &str, modifiers, held| PadKey {
        bind: InputBind::new(name),
        modifiers,
        held,
    };
    Some(match action {
        PadAction::Pickup => key("key.keyboard.enter", (false, false), true),
        PadAction::PickupHalf => key("key.keyboard.enter", (false, true), true),
        PadAction::QuickMove => key("key.keyboard.enter", (true, false), true),
        PadAction::TabPrev => key("key.keyboard.tab", (true, false), false),
        PadAction::TabNext => key("key.keyboard.tab", (false, false), false),
        PadAction::DropItem => PadKey {
            bind: binds.get(Action::Drop).clone(),
            modifiers: (false, false),
            held: false,
        },
        PadAction::SwapSlotOffhand => PadKey {
            bind: binds.get(Action::SwapOffhand).clone(),
            modifiers: (false, false),
            held: false,
        },
        _ => return None,
    })
}

/// The d-pad as the arrow keys.
pub(super) fn dpad_arrow(button: Button) -> Option<Direction> {
    Some(match button {
        Button::DpadUp => Direction::Up,
        Button::DpadDown => Direction::Down,
        Button::DpadLeft => Direction::Left,
        Button::DpadRight => Direction::Right,
        _ => return None,
    })
}

/// The buttons that confirm and go back in menus: with buttons by label, A
/// confirms on every pad as `South`; by position, Nintendo's A sits `East`.
fn menu_buttons(family: Option<Family>, layout: ButtonLayout) -> (Button, Button) {
    if layout == ButtonLayout::ByPosition && family.is_some_and(Family::nintendo_layout) {
        (Button::East, Button::South)
    } else {
        (Button::South, Button::East)
    }
}

/// What `button` does in a menu, `confirm` and `back` being [`menu_buttons`].
fn nav(button: Button, (confirm, back): (Button, Button)) -> Option<Nav> {
    if let Some(dir) = dpad_arrow(button) {
        return Some(Nav::Arrow(dir));
    }
    if button == confirm {
        Some(Nav::Confirm)
    } else if button == back || button == PAUSE {
        Some(Nav::Back)
    } else if button == Button::LeftShoulder {
        Some(Nav::Tab(false))
    } else if button == Button::RightShoulder {
        Some(Nav::Tab(true))
    } else {
        None
    }
}

impl RunningState {
    /// Once a frame: the devices' news, buttons to menus and the world, and
    /// the sticks to the player.
    pub(super) fn poll_pads(&mut self, event_loop: &ActiveEventLoop) {
        if self.pads.applied != self.env.config.input.pad {
            let settings = self.env.config.input.pad.clone();
            let glyphs_changed = settings.glyphs != self.pads.applied.glyphs;
            self.pads.apply(&settings);
            if glyphs_changed {
                self.load_pad_glyphs();
            }
        }
        let Pads { hub, events, .. } = &mut self.pads;
        let Some(hub) = hub else { return };
        events.extend(hub.drain());
        let mut events = std::mem::take(&mut self.pads.events);
        for event in events.drain(..) {
            self.pad_event(event, event_loop);
        }
        self.pads.events = events;
        self.keyboard_sync();
        self.menu_trail(event_loop);
        self.menu_settle(event_loop);
        self.pad_frame(event_loop);
    }

    /// Loads the glyphs of the controllers connected, and of the set the
    /// player chose to see instead.
    pub(super) fn load_pad_glyphs(&mut self) {
        let mut sets: Vec<String> = self.pads.hub.as_ref().map_or_else(Vec::new, |hub| {
            hub.devices()
                .iter()
                .filter(|d| d.kind == Kind::Gamepad && d.mirror_of.is_none())
                .map(|d| glyph_set(d).to_owned())
                .collect()
        });
        let chosen = &self.env.config.input.pad.glyphs;
        if !chosen.is_empty() {
            sets.push(chosen.clone());
        }
        self.env
            .gui_assets
            .pad_glyphs
            .load(&mut self.renderer, &self.env.assets, &sets);
    }

    /// The sticks: walking and looking while playing, arrows and the wheel in a
    /// menu and in what is open over the world (the chat scrolls by it).
    fn pad_frame(&mut self, event_loop: &ActiveEventLoop) {
        let now = Instant::now();
        let dt = now
            .duration_since(self.pads.last_frame)
            .as_secs_f32()
            .min(0.1);
        self.pads.last_frame = now;
        let playing = self.playing() && !self.overlay_open();
        let Some(hub) = &self.pads.hub else { return };
        let state = hub.snapshot(SeatId::FIRST);
        // A stick past its dead zone is input too.
        if [Side::Left, Side::Right]
            .into_iter()
            .any(|side| state.stick(side).iter().any(|&v| v != 0.0))
        {
            pad_input(&mut self.input.last_input, &mut self.pads.told_active, now);
            self.pad_takes_over();
        }
        if self.pads.keyboard.is_some() {
            if let Some(dir) = self.pads.stick.update(state.stick(Side::Left), now) {
                self.keyboard_arrow(dir);
            }
            if self.screens.top().is_none() {
                self.overlay_wheel(state.stick(Side::Right), now);
            } else {
                self.pads.wheel.reset();
            }
        } else if self.screens.top().is_some() {
            let (left, right) = (state.stick(Side::Left), state.stick(Side::Right));
            self.menu_sticks(left, right, now, event_loop);
        } else if self.overlay_open() {
            self.overlay_stick(state.stick(Side::Left), now);
            self.overlay_wheel(state.stick(Side::Right), now);
        } else {
            self.pads.stick.reset();
            self.pads.wheel.reset();
        }
        let Some(hub) = &self.pads.hub else { return };
        let settings = &self.env.config.input.pad;
        let Some(world) = &mut self.world else {
            self.pads.health = None;
            return;
        };
        world.pad_frame(&state, playing, dt, now, settings);
        let health = world.health();
        let hurt = self.pads.health.map_or(0.0, |before| before - health);
        self.pads.health = Some(health);
        if hurt > 0.0 && settings.toggles.on(PadToggle::RumbleDamage) {
            // Half a heart is a tap, three hearts and more the full motor.
            let strength = (hurt / 6.0).clamp(0.25, 1.0);
            for device in hub.seat_devices(SeatId::FIRST) {
                // Pads without motors say so; nothing to tell the player.
                let _ = hub.rumble(device, strength, strength * 0.6, HURT_RUMBLE);
            }
        }
    }

    fn pad_event(&mut self, event: Event, event_loop: &ActiveEventLoop) {
        let Some(hub) = &self.pads.hub else { return };
        let asked = self
            .screens
            .top()
            .and_then(melon_gui::screen::Screen::asks_about_device);
        match event {
            Event::Added(id) => {
                if let Some(device) = hub.device(id).filter(|d| d.kind == Kind::Gamepad) {
                    melon_base::info!("Controller connected: {}", describe(&device));
                    configure(hub, id, &self.env.config.input.pad);
                    self.load_pad_glyphs();
                }
            }
            Event::Changed(id) => {
                if let Some(device) = hub.device(id).filter(|d| d.mirror_of.is_some()) {
                    melon_base::info!("{} only mirrors another controller: ignored", device.name);
                }
            }
            Event::Removed(id) => {
                melon_base::info!("Input device {} disconnected", id.get());
                self.load_pad_glyphs();
                if asked == Some(id.get()) {
                    self.close_top_screen();
                }
                // As on consoles: a pad lost mid-game pauses it.
                if self.pads.played.remove(&id) && self.playing() {
                    self.open_pause_menu();
                }
            }
            Event::UnclaimedActivity(id) => {
                let Some(device) = hub.device(id).filter(|d| d.kind == Kind::Gamepad) else {
                    return;
                };
                if asked.is_none() {
                    let set = glyph_set(&device).to_owned();
                    let screen = DeviceJoinScreen::new(id.get(), device.name, set);
                    let ctx = self.env.ctx(self.scale());
                    self.screens.push(Box::new(screen), &ctx);
                }
            }
            Event::Button {
                device,
                seat,
                button,
                down,
                ..
            } if seat.is_some() || asked == Some(device.get()) => {
                pad_input(
                    &mut self.input.last_input,
                    &mut self.pads.told_active,
                    Instant::now(),
                );
                if seat.is_some() {
                    self.pads.played.insert(device);
                    // The glyphs follow the controller in hand.
                    let chosen = &self.env.config.input.pad.glyphs;
                    let set = if chosen.is_empty() {
                        hub.device(device).map(|d| glyph_set(&d).to_owned())
                    } else {
                        Some(chosen.clone())
                    };
                    self.env.gui_assets.pad_glyphs.active = set;
                }
                let family = hub.device(device).and_then(|d| d.family);
                let buttons = menu_buttons(family, hub.button_layout());
                self.pads.menu_buttons = buttons;
                let menu = nav(button, buttons);
                self.pad_takes_over();
                self.pad_button(button, down, menu, event_loop);
            }
            Event::ExtraButton {
                seat: Some(_),
                index,
                down,
                ..
            } if self.screens.top().is_none() => {
                pad_input(
                    &mut self.input.last_input,
                    &mut self.pads.told_active,
                    Instant::now(),
                );
                self.world_button(PadBind::Extra(index), down, event_loop);
            }
            _ => {}
        }
    }

    /// The player's pad's button: to the button assignments waiting for one, the
    /// keyboard on screen, the top screen (as `menu`), or the world.
    fn pad_button(
        &mut self,
        button: Button,
        down: bool,
        menu: Option<Nav>,
        event_loop: &ActiveEventLoop,
    ) {
        if down
            && let Some(action) = melon_gui::input_state::pad_capture()
            && self.screens.top().is_some()
        {
            // The pause button for none.
            melon_gui::input_state::set_pad_capture(None);
            let bind = if button == PAUSE {
                PadBind::Unbound
            } else {
                PadBind::Button(button)
            };
            self.change_config(Box::new(move |config| {
                config.input.pad.binds.set(action, bind);
            }));
            return;
        }
        if let Some(keyboard) = &mut self.pads.keyboard
            && button == Button::LeftShoulder
        {
            keyboard.left_bumper = down;
        }
        if down && self.pads.keyboard.is_some() {
            self.keyboard_button(button, event_loop);
        } else if self.screens.top().is_some() {
            if down {
                self.menu_nav(menu, event_loop);
            }
        } else {
            self.world_button(PadBind::Button(button), down, event_loop);
        }
    }

    /// A pad control while no screen is open: pause, the open overlay, or
    /// the player's actions.
    fn world_button(&mut self, bind: PadBind, down: bool, event_loop: &ActiveEventLoop) {
        if self.world.is_none() {
            return;
        }
        if down && bind == PadBind::Button(PAUSE) {
            self.world_escape(event_loop);
            return;
        }
        if self.overlay_open() {
            self.overlay_button(bind, down, event_loop);
            return;
        }
        let now = Instant::now();
        let ui = self.env.world_context(self.scale());
        let Some(world) = &mut self.world else { return };
        let actions: Vec<_> = ui
            .config
            .input
            .pad
            .binds
            .actions_for(bind, PadContext::World)
            .collect();
        let mut results = Vec::new();
        for action in actions {
            results.push(world.pad_action(action, down, now, &ui));
        }
        for result in results {
            if !matches!(result, ScreenAction::None) {
                self.apply(result, event_loop);
            }
        }
    }

    /// A pad control in an open inventory: the keys of 26.4's slot navigation it
    /// stands for (`melon_gui::overlay` steers by them), the d-pad as arrows.
    fn overlay_button(&mut self, bind: PadBind, down: bool, event_loop: &ActiveEventLoop) {
        let config = &self.env.config;
        let actions: Vec<_> = config
            .input
            .pad
            .binds
            .actions_for(bind, PadContext::Inventory)
            .collect();
        if down && actions.contains(&PadAction::Close) {
            self.world_escape(event_loop);
            return;
        }
        let confirms = down && actions.contains(&PadAction::Pickup);
        let mut keys: Vec<_> = actions
            .into_iter()
            .filter_map(|action| overlay_key(action, &config.input.binds))
            .collect();
        if keys.is_empty()
            && let PadBind::Button(button) = bind
            && let Some(dir) = dpad_arrow(button)
        {
            keys.push(PadKey {
                bind: InputBind::new(dir.key_name()),
                modifiers: (false, false),
                held: false,
            });
        }
        let ui = self.env.world_context(self.scale());
        let Some(world) = &mut self.world else { return };
        let mut results = Vec::new();
        for key in keys.into_iter().filter(|key| down || key.held) {
            results.push(world.overlay_pad_key(&key.bind, down, key.modifiers, &ui));
        }
        for result in results {
            if !matches!(result, ScreenAction::None) {
                self.apply(result, event_loop);
            }
        }
        if confirms {
            self.keyboard_for_overlay();
        }
    }

    /// The left stick in an open inventory: arrows, repeating while held.
    fn overlay_stick(&mut self, stick: [f32; 2], now: Instant) {
        let Some(dir) = self.pads.stick.update(stick, now) else {
            return;
        };
        let ui = self.env.world_context(self.scale());
        let Some(world) = &mut self.world else { return };
        let bind = InputBind::new(dir.key_name());
        // Moving only; nothing for the app to do.
        let _ = world.overlay_pad_key(&bind, true, (false, false), &ui);
    }

    /// The right stick over an open overlay: the wheel, repeating while held.
    fn overlay_wheel(&mut self, stick: [f32; 2], now: Instant) {
        let Some(lines) = self.pads.wheel_lines(stick, now) else {
            return;
        };
        let ui = self.env.world_context(self.scale());
        // Without one the wheel turns the hotbar.
        if let Some(world) = self.world.as_mut().filter(|world| world.overlay_open()) {
            world.scroll(lines, &ui);
        }
    }

    /// A pad's menu button to the top screen.
    fn menu_nav(&mut self, nav: Option<Nav>, event_loop: &ActiveEventLoop) {
        if self.screens.top().is_none() {
            return;
        }
        match nav {
            Some(Nav::Arrow(dir)) => self.menu_arrow(dir, event_loop),
            Some(Nav::Confirm) => self.menu_confirm(event_loop),
            Some(Nav::Tab(next)) => self.menu_tab(next, event_loop),
            // Back lets go of a held slider first.
            Some(Nav::Back) if self.pads.menu.release() => {}
            Some(Nav::Back) if self.screens.top_closes_on_escape() => {
                self.escape_top_screen(event_loop);
            }
            Some(Nav::Back) | None => {}
        }
    }

    /// The controller question's answer: the pad is the player's.
    pub(super) fn claim_device(&mut self, device: u64, remember: bool) {
        self.close_top_screen();
        let Some(hub) = &mut self.pads.hub else {
            return;
        };
        let id = DeviceId::from_raw(device);
        if hub.claim(id, SeatId::FIRST, true) != Claim::Claimed {
            return;
        }
        if remember && let Some(device) = hub.device(id) {
            self.pads.remember(&device);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inventory_buttons_are_the_slot_keys() {
        let binds = melon_settings::input::KeyBinds::default();
        let key = |action| overlay_key(action, &binds).unwrap();
        let pickup = key(PadAction::Pickup);
        assert_eq!(pickup.bind.name(), "key.keyboard.enter");
        assert_eq!(pickup.modifiers, (false, false));
        assert!(pickup.held, "let go, the button goes up");
        assert_eq!(key(PadAction::PickupHalf).modifiers, (false, true));
        assert_eq!(key(PadAction::QuickMove).modifiers, (true, false));
        let back = key(PadAction::TabPrev);
        assert_eq!(
            (back.bind.name(), back.modifiers),
            ("key.keyboard.tab", (true, false))
        );
        assert_eq!(&key(PadAction::DropItem).bind, binds.get(Action::Drop));
        assert_eq!(
            &key(PadAction::SwapSlotOffhand).bind,
            binds.get(Action::SwapOffhand)
        );
        assert_eq!(overlay_key(PadAction::Close, &binds), None);
        assert_eq!(overlay_key(PadAction::Jump, &binds), None);
        assert_eq!(dpad_arrow(Button::DpadLeft), Some(Direction::Left));
        assert_eq!(dpad_arrow(Button::South), None);
    }

    #[test]
    fn the_confirm_button_follows_the_layout() {
        let does = |b, f, l| nav(b, menu_buttons(f, l));
        let enter = |b, f, l| does(b, f, l) == Some(Nav::Confirm);
        let back = |b, f, l| does(b, f, l) == Some(Nav::Back);
        let (label, position) = (ButtonLayout::ByLabel, ButtonLayout::ByPosition);
        assert!(enter(Button::South, Some(Family::Ps5), position));
        assert!(back(Button::East, Some(Family::XboxOne), position));
        // By label automatix already reports Nintendo's A as South.
        assert!(enter(Button::South, Some(Family::SwitchPro), label));
        assert!(enter(Button::East, Some(Family::SwitchPro), position));
        assert!(back(Button::South, Some(Family::SwitchPro), position));
        assert!(back(PAUSE, None, label));
        assert_eq!(
            does(Button::DpadUp, None, label),
            Some(Nav::Arrow(Direction::Up))
        );
        assert_eq!(
            does(Button::DpadRight, None, label),
            Some(Nav::Arrow(Direction::Right))
        );
        assert_eq!(
            does(Button::RightShoulder, None, label),
            Some(Nav::Tab(true))
        );
        assert!(does(Button::Guide, None, label).is_none());
    }

    #[test]
    fn remembered_keys_are_one_per_line() {
        let dir = std::env::temp_dir().join(format!("melon-pads-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join(REMEMBERED);
        std::fs::write(&file, "054c:0ce6:a0b1\n\n  057e:2009:x  \n").unwrap();
        assert_eq!(read_keys(&file), ["054c:0ce6:a0b1", "057e:2009:x"]);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(read_keys(&file), Vec::<String>::new());
    }
}
