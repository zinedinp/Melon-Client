//! The window's keys and mouse.

use std::time::Instant;

use winit::dpi::PhysicalPosition;
use winit::event::{
    DeviceEvent, ElementState, Ime, KeyEvent, MouseButton, MouseScrollDelta, WindowEvent,
};
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::{Key, KeyCode, ModifiersState, NamedKey, NativeKey, PhysicalKey};
use winit::window::{CursorGrabMode, CursorIcon, Window};

use super::RunningState;
use melon_base::platform::clipboard_text;
use melon_core::bits::Bits;
use melon_gui::overlay::container_input::MouseButtonKind;
use melon_gui::screen::{CursorKind, TextEvent};
use melon_settings::input::{Action, InputBind, InputToggle};
use melon_settings::options::Toggle;
use miraculix::cast::Cast;

melon_core::bits! {
    /// [`InputState`]'s on/off fields.
    pub(super) enum InputFlag {
        /// Whether the window has the keyboard: the cursor is only grabbed then.
        Focused,
        /// Hidden by other windows or minimized.
        Occluded,
        /// Whether the cursor is grabbed for looking around.
        Grabbed,
        /// Whether the cursor was last asked to be grabbed, so a failing grab isn't retried every
        /// frame.
        GrabWanted,
        /// The cursor was let go and sent to the centre, but is still locked.
        ReleasePending,
        /// Whether the window takes composed text (an input method editor is on).
        ImeAllowed,
        /// The cursor is hidden because a controller leads, not because it is grabbed.
        HiddenForPad,
    }
}

/// What the window last said about input, and the cursor grab.
pub(super) struct InputState {
    /// The pointer in physical pixels: the mouse, or where a controller put it.
    cursor: PhysicalPosition<f64>,
    /// The mouse in physical pixels, wherever the pointer is.
    mouse: PhysicalPosition<f64>,
    /// Where the mouse was when a controller took the pointer over; `None` while
    /// the mouse leads.
    pad_anchor: Option<PhysicalPosition<f64>>,
    /// The [`InputFlag`]s that are on.
    pub(super) flags: Bits<InputFlag>,
    /// `Minecraft.lastActiveTime`: when the window last had the focus.
    last_active: Instant,
    /// Shift, Control and friends.
    modifiers: ModifiersState,
    /// The last key, click, scroll or mouse move, for the AFK framerate.
    pub last_input: Instant,
    /// Where the input method's candidate window was last put, in physical pixels.
    ime_area: Option<(i32, i32)>,
}

impl InputState {
    pub(super) fn new() -> Self {
        Self {
            cursor: PhysicalPosition::new(0.0, 0.0),
            mouse: PhysicalPosition::new(0.0, 0.0),
            pad_anchor: None,
            flags: Bits::of(&[InputFlag::Focused]),
            last_active: Instant::now(),
            modifiers: ModifiersState::empty(),
            last_input: Instant::now(),

            ime_area: None,
        }
    }

    /// Whether a controller leads: the pointer is where it put it, the cursor hidden.
    pub(super) fn pad_leads(&self) -> bool {
        self.pad_anchor.is_some()
    }

    /// A controller was used: it leads until the mouse moves away or clicks.
    pub(super) fn pad_used(&mut self) {
        if self.pad_anchor.is_none() {
            self.pad_anchor = Some(self.mouse);
        }
    }

    /// The controller's pointer, in physical pixels.
    pub(super) fn set_pad_pointer(&mut self, at: (f64, f64)) {
        self.cursor = PhysicalPosition::new(at.0, at.1);
    }

    /// The mouse moved to `at`: whether it leads (the pointer follows it), which it
    /// does again once it is [`PAD_ANCHOR`] from where the controller took over.
    fn mouse_moved(&mut self, at: PhysicalPosition<f64>) -> bool {
        self.mouse = at;
        if let Some(anchor) = self.pad_anchor {
            if (at.x - anchor.x).hypot(at.y - anchor.y) < PAD_ANCHOR {
                return false;
            }
            self.pad_anchor = None;
        }
        self.cursor = at;
        true
    }

    /// A mouse button or the wheel: the mouse leads again from where it is. Whether
    /// the pointer went back there.
    fn mouse_used(&mut self) -> bool {
        let led = self.pad_anchor.take().is_some();
        if led {
            self.cursor = self.mouse;
        }
        led
    }

    /// Hides the cursor while a controller leads and shows it once the mouse does;
    /// a grabbed cursor is hidden by its grab.
    fn sync_hidden(&mut self, window: &Window) {
        let hide = self.pad_leads() && !self.flags.on(InputFlag::Grabbed);
        if hide != self.flags.on(InputFlag::HiddenForPad) {
            self.flags.set(InputFlag::HiddenForPad, hide);
            if !self.flags.on(InputFlag::Grabbed) {
                window.set_cursor_visible(!hide);
            }
        }
    }

    /// Grabs or frees the cursor, asked once per change so a refused grab isn't retried.
    pub(super) fn want_grab(&mut self, window: &Window, want: bool) -> bool {
        if self.flags.on(InputFlag::ReleasePending) && !want {
            self.release_cursor(window);
            self.center_cursor(window);
        }
        if want == self.flags.on(InputFlag::GrabWanted) {
            return false;
        }
        self.flags.set(InputFlag::GrabWanted, want);
        if want {
            self.flags.set(InputFlag::ReleasePending, false);
            self.flags.set(InputFlag::Grabbed, grab_cursor(window));
            // The grab set the cursor's visibility.
            self.flags.set(InputFlag::HiddenForPad, false);
            return false;
        }
        if !self.flags.on(InputFlag::Grabbed) {
            self.release_cursor(window);
            return false;
        }
        self.flags.set(InputFlag::Grabbed, false);
        self.center_cursor(window);
        self.flags.set(InputFlag::ReleasePending, true);
        true
    }

    /// `MouseHandler.releaseMouse`.
    fn center_cursor(&mut self, window: &Window) {
        let size = window.inner_size();
        let center =
            PhysicalPosition::new(f64::from(size.width) / 2.0, f64::from(size.height) / 2.0);
        let _ = window.set_cursor_position(center);
        self.cursor = center;
        self.mouse = center;
        if self.pad_anchor.is_some() {
            self.pad_anchor = Some(center);
        }
    }

    pub(super) fn release_cursor(&mut self, window: &Window) {
        self.flags.set(InputFlag::Grabbed, false);
        self.flags.set(InputFlag::GrabWanted, false);
        self.flags.set(InputFlag::ReleasePending, false);
        let _ = window.set_cursor_grab(CursorGrabMode::None);
        window.set_cursor_visible(true);
        self.flags.set(InputFlag::HiddenForPad, false);
    }
}

/// How far the mouse must move, in physical pixels, to take the pointer back from a
/// controller: a nudged desk doesn't.
const PAD_ANCHOR: f64 = 12.0;

/// Best-effort pointer lock.
fn grab_cursor(window: &Window) -> bool {
    let grabbed = window
        .set_cursor_grab(CursorGrabMode::Locked)
        .or_else(|_| window.set_cursor_grab(CursorGrabMode::Confined))
        .is_ok();
    window.set_cursor_visible(!grabbed);
    if !grabbed {
        melon_base::warn!("Cursor not grabbed: mouse look may be limited");
    }
    grabbed
}

/// What a key typed, as text events; shortcuts want Ctrl alone (`InputWithModifiers`).
pub fn text_events(event: &KeyEvent, shift: bool, control: bool, alt: bool) -> Vec<TextEvent> {
    let word = control;
    let shortcut = match (&event.logical_key, event.physical_key) {
        (Key::Character(c), _) if c.len() == 1 && c.is_ascii() => {
            c.chars().next().map(|c| c.to_ascii_lowercase())
        }
        (_, PhysicalKey::Code(KeyCode::KeyA)) => Some('a'),
        (_, PhysicalKey::Code(KeyCode::KeyC)) => Some('c'),
        (_, PhysicalKey::Code(KeyCode::KeyV)) => Some('v'),
        (_, PhysicalKey::Code(KeyCode::KeyX)) => Some('x'),
        _ => None,
    };
    let named = match &event.logical_key {
        Key::Named(NamedKey::Backspace) => Some(TextEvent::Backspace { word }),
        Key::Named(NamedKey::Delete) => Some(TextEvent::Delete { word }),
        Key::Named(NamedKey::ArrowLeft) => Some(TextEvent::Left { shift, word }),
        Key::Named(NamedKey::ArrowRight) => Some(TextEvent::Right { shift, word }),
        Key::Named(NamedKey::ArrowUp) => Some(TextEvent::Up),
        Key::Named(NamedKey::ArrowDown) => Some(TextEvent::Down),
        Key::Named(NamedKey::PageUp) => Some(TextEvent::PageUp),
        Key::Named(NamedKey::PageDown) => Some(TextEvent::PageDown),
        Key::Named(NamedKey::Home) => Some(TextEvent::Home { shift }),
        Key::Named(NamedKey::End) => Some(TextEvent::End { shift }),
        Key::Named(NamedKey::Enter) => Some(TextEvent::Enter),
        Key::Named(NamedKey::Tab) => Some(TextEvent::Tab { shift }),
        Key::Named(NamedKey::Insert) if !control && !shift => Some(TextEvent::Insert),
        _ if control && !shift && !alt => match shortcut {
            Some('a') => Some(TextEvent::SelectAll),
            Some('c') => Some(TextEvent::Copy),
            Some('x') => Some(TextEvent::Cut),
            Some('v') => clipboard_text().map(TextEvent::Paste),
            _ => None,
        },
        _ => None,
    };
    if let Some(named) = named {
        return vec![named];
    }
    if control {
        return Vec::new();
    }
    event
        .text
        .as_ref()
        .map_or_default(|text| text.chars().map(TextEvent::Char).collect())
}

impl RunningState {
    /// In a world with no screen over it, input goes to the world.
    pub(super) fn playing(&self) -> bool {
        self.world.is_some() && !self.paused()
    }

    /// The pointer in GUI pixels.
    pub(super) fn gui_cursor(&self) -> (f32, f32) {
        self.scale()
            .to_virtual((self.input.cursor.x, self.input.cursor.y))
    }

    /// Grabs the cursor while playing with no screen or overlay, and frees it otherwise.
    pub(super) fn sync_cursor(&mut self) {
        if self.world.is_none() || self.bench.is_some() {
            return;
        }
        let want =
            self.input.flags.on(InputFlag::Focused) && !self.paused() && !self.overlay_open();
        if self.input.want_grab(&self.window, want) {
            self.cursor_moved();
        }
    }

    /// The cursor hidden while a controller leads in a menu or an inventory.
    pub(super) fn sync_cursor_hidden(&mut self) {
        self.input.sync_hidden(&self.window);
        melon_gui::input_state::set_pad_leads(self.input.pad_leads());
    }

    /// `AbstractWidget.handleCursor`.
    fn update_os_cursor(&self) {
        let overlay = || self.world.as_ref()?.overlay_cursor();
        let Some(cursor) = self.screens.cursor().or_else(overlay) else {
            return;
        };
        self.window.set_cursor(match cursor {
            CursorKind::Default => CursorIcon::Default,
            CursorKind::Pointer => CursorIcon::Pointer,
            CursorKind::Text => CursorIcon::Text,
            CursorKind::ResizeNs => CursorIcon::NsResize,
            CursorKind::ResizeEw => CursorIcon::EwResize,
        });
    }

    /// An event handled since `started`, for F3's time between frames.
    pub(super) fn count_event(&mut self, started: Instant) {
        if let Some(world) = &mut self.world {
            world.profiler.event(started.elapsed());
        }
    }

    /// Mouse motion while the cursor is grabbed: the player looks around.
    pub(super) fn device_event(&mut self, event: DeviceEvent) {
        if !self.input.flags.on(InputFlag::Grabbed) || self.bench.is_some() {
            return;
        }
        if let (Some(world), DeviceEvent::MouseMotion { delta: (dx, dy) }) =
            (&mut self.world, event)
        {
            let input = &self.env.config.input;
            world.look(
                dx.nearest_as::<f32>(),
                dy.nearest_as::<f32>(),
                input.sensitivity,
                input.toggles.on(InputToggle::InvertY),
            );
            self.input.last_input = Instant::now();
        }
    }

    /// Every window event but closing, resizing and redrawing.
    pub(super) fn input_event(&mut self, event: WindowEvent, event_loop: &ActiveEventLoop) {
        if self.bench.is_some() {
            return;
        }
        if matches!(
            event,
            WindowEvent::KeyboardInput { .. }
                | WindowEvent::MouseInput { .. }
                | WindowEvent::MouseWheel { .. }
                | WindowEvent::CursorMoved { .. }
        ) {
            self.input.last_input = Instant::now();
            // Keyboard and mouse in hand: their glyphs, not a pad's. A mouse merely
            // nudged while a controller leads is not in hand.
            if !matches!(event, WindowEvent::CursorMoved { .. }) {
                self.env.gui_assets.pad_glyphs.active = None;
            }
        }
        match event {
            WindowEvent::Focused(focused) => {
                self.input.flags.set(InputFlag::Focused, focused);
                if let Some(bench) = &mut self.bench {
                    bench.focus(focused);
                }
            }
            WindowEvent::Occluded(occluded) => self.input.flags.set(InputFlag::Occluded, occluded),
            WindowEvent::ModifiersChanged(modifiers) => {
                self.input.modifiers = modifiers.state();
                melon_gui::input_state::set_shift(self.input.modifiers.shift_key());
                melon_gui::input_state::set_alt(self.input.modifiers.alt_key());
                melon_gui::input_state::set_control(if cfg!(target_os = "macos") {
                    self.input.modifiers.super_key()
                } else {
                    self.input.modifiers.control_key()
                });
                self.env.modifiers = melon_gui::screen::Modifiers {
                    shift: self.input.modifiers.shift_key(),
                    alt: self.input.modifiers.alt_key(),
                    control: self.input.modifiers.control_key(),
                };
            }
            WindowEvent::CursorMoved { position, .. } => {
                if self.input.mouse_moved(position) {
                    self.env.gui_assets.pad_glyphs.active = None;
                    self.cursor_moved();
                }
            }
            WindowEvent::MouseInput {
                state: button_state,
                button,
                ..
            } => {
                if self.input.mouse_used() {
                    self.cursor_moved();
                }
                self.mouse_input(button, button_state == ElementState::Pressed, event_loop);
            }
            WindowEvent::MouseWheel { delta, .. } => {
                if self.input.mouse_used() {
                    self.cursor_moved();
                }
                let lines = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(pos) => (pos.y / 20.0).nearest_as::<f32>(),
                };
                self.mouse_wheel(lines);
            }
            WindowEvent::KeyboardInput { event, .. } => self.keyboard(&event, event_loop),
            WindowEvent::Ime(Ime::Commit(text)) => self.ime_commit(&text, event_loop),
            WindowEvent::Ime(Ime::Preedit(text, _)) => {
                self.typed(vec![TextEvent::Preedit(text)], event_loop);
            }
            WindowEvent::Ime(Ime::Disabled) => {
                self.typed(vec![TextEvent::Preedit(String::new())], event_loop);
            }
            WindowEvent::DroppedFile(path) => {
                let ctx = self.env.ctx(self.scale());
                if let Some(screen) = self.screens.top_mut() {
                    let action = screen.on_files_dropped(vec![path], &ctx);
                    self.apply(action, event_loop);
                }
            }
            _ => {}
        }
    }

    /// Escape on a screen that closes on it: its own answer, else close.
    pub(super) fn escape_top_screen(&mut self, event_loop: &ActiveEventLoop) {
        let ctx = self.env.ctx(self.scale());
        match self.screens.top_mut().and_then(|s| s.on_escape(&ctx)) {
            Some(action) => self.apply(action, event_loop),
            None => self.close_top_screen(),
        }
    }

    /// The pointer is somewhere else: the world's overlay or the top screen hovers
    /// there.
    pub(super) fn cursor_moved(&mut self) {
        let (x, y) = self.gui_cursor();
        if self.playing() {
            let ui = self.env.world_context(self.scale());
            if let Some(world) = &mut self.world {
                world.mouse_moved(x, y, &ui);
            }
            self.update_os_cursor();
            return;
        }
        if let Some(screen) = self.screens.top_mut() {
            screen.on_mouse_move(x, y);
        }
        self.update_os_cursor();
    }

    fn mouse_input(&mut self, button: MouseButton, pressed: bool, event_loop: &ActiveEventLoop) {
        if button == MouseButton::Left {
            melon_gui::input_state::set_left_held(pressed);
        }
        if self.playing() {
            let kind = match button {
                MouseButton::Left => MouseButtonKind::Left,
                MouseButton::Right => MouseButtonKind::Right,
                MouseButton::Middle => MouseButtonKind::Middle,
                _ => return,
            };
            let ui = self.env.world_context(self.scale());
            let Some(world) = &mut self.world else {
                return;
            };
            let bind = InputBind::from_mouse(button);
            let action = world.mouse_button(kind, pressed, bind.as_ref(), &ui);
            self.apply(action, event_loop);
            return;
        }
        if pressed && self.screens.capturing_bind() {
            if let Some(bind) = InputBind::from_mouse(button) {
                let scale = self.scale();
                let action = self
                    .screens
                    .top_mut()
                    .map_or(melon_gui::screen::ScreenAction::None, |screen| {
                        screen.on_bind(bind, &self.env.ctx(scale))
                    });
                self.apply(action, event_loop);
            }
            return;
        }
        if !matches!(button, MouseButton::Left | MouseButton::Right) {
            return;
        }
        let (x, y) = self.gui_cursor();
        let scale = self.scale();
        let Some(screen) = self.screens.top_mut() else {
            return;
        };
        if !pressed {
            if button == MouseButton::Left {
                screen.on_mouse_up(x, y, &self.env.ctx(scale));
            }
            return;
        }
        let action = screen.on_click(x, y, &self.env.ctx(scale));
        self.apply(action, event_loop);
    }

    fn mouse_wheel(&mut self, lines: f32) {
        if self.playing() {
            let ui = self.env.world_context(self.scale());
            if let Some(world) = &mut self.world {
                world.scroll(lines, &ui);
            }
            return;
        }
        if let Some(screen) = self.screens.top_mut() {
            screen.on_scroll(lines);
        }
    }

    /// Hands a key to the world (when no screen pauses it) and acts on what it asks for.
    fn world_key(
        &mut self,
        key: &Key,
        bind: Option<&InputBind>,
        pressed: bool,
        text: &[TextEvent],
        event_loop: &ActiveEventLoop,
    ) {
        let ui = self.env.world_context(self.scale());
        let Some(world) = &mut self.world else {
            return;
        };
        let action = world.key(key, bind, pressed, text, &ui);
        self.apply(action, event_loop);
    }

    /// Lets the window take composed text where text can be typed (a screen or the chat).
    pub(super) fn sync_ime(&mut self) {
        let want = !self.playing();
        if want != self.input.flags.on(InputFlag::ImeAllowed) {
            self.input.flags.set(InputFlag::ImeAllowed, want);
            self.window.set_ime_allowed(want);
        }
    }

    /// `Ime::Commit`.
    fn ime_commit(&mut self, text: &str, event_loop: &ActiveEventLoop) {
        let mut events = vec![TextEvent::Preedit(String::new())];
        events.extend(
            text.chars()
                .filter(|c| !c.is_control())
                .map(TextEvent::Char),
        );
        self.typed(events, event_loop);
    }

    /// What an input method or a controller's keyboard typed, to the world's overlay
    /// (the chat) or the top screen.
    pub(super) fn typed(&mut self, events: Vec<TextEvent>, event_loop: &ActiveEventLoop) {
        if self.world.is_some() && !self.paused() {
            self.world_key(
                &Key::Unidentified(NativeKey::Unidentified),
                None,
                true,
                &events,
                event_loop,
            );
            return;
        }
        let scale = self.scale();
        for text_event in events {
            let Some(screen) = self.screens.top_mut() else {
                return;
            };
            let action = screen.on_text_event(text_event, &self.env.ctx(scale));
            if !matches!(action, melon_gui::screen::ScreenAction::None) {
                self.apply(action, event_loop);
                return;
            }
        }
    }

    /// After the frame.
    pub(super) fn sync_ime_area(&mut self) {
        let Some((x, y, height)) = melon_gui::ime::take_cursor() else {
            return;
        };
        if !self.input.flags.on(InputFlag::ImeAllowed) {
            return;
        }
        let scale = self.scale();
        let (px, py) = scale.to_physical((x, y));
        let (_, below) = scale.to_physical((0.0, y + height));
        let at = (px.saturating_as::<i32>(), py.saturating_as::<i32>());
        if self.input.ime_area != Some(at) {
            self.input.ime_area = Some(at);
            self.window.set_ime_cursor_area(
                PhysicalPosition::new(px, py),
                winit::dpi::PhysicalSize::new(1.0, (below - py).max(1.0)),
            );
        }
    }

    /// `Minecraft.pauseIfInactive`: half a second without the focus pauses a
    /// world that nothing else covers.
    pub(super) fn pause_if_inactive(&mut self) {
        let now = Instant::now();
        if self.input.flags.on(InputFlag::Focused)
            || !self.env.config.toggles.on(Toggle::PauseOnLostFocus)
        {
            self.input.last_active = now;
            return;
        }
        if self.world.is_some()
            && self.screens.top().is_none()
            && !self.overlay_open()
            && now.duration_since(self.input.last_active) > std::time::Duration::from_millis(500)
        {
            self.open_pause_menu();
        }
    }

    /// Whether `bind` takes a screenshot.
    fn is_screenshot_key(&self, bind: &InputBind) -> bool {
        self.is_action_key(bind, Action::Screenshot)
    }

    /// Whether `bind` is one of `action`'s keys.
    fn is_action_key(&self, bind: &InputBind, action: Action) -> bool {
        self.env
            .config
            .input
            .binds
            .actions_for(bind)
            .any(|bound| bound == action)
    }

    /// Gives `bind` to the screen binding a key.
    fn bind_captured(&mut self, bind: InputBind, event_loop: &ActiveEventLoop) {
        let scale = self.scale();
        let action = self
            .screens
            .top_mut()
            .map_or(melon_gui::screen::ScreenAction::None, |screen| {
                screen.on_bind(bind, &self.env.ctx(scale))
            });
        self.apply(action, event_loop);
    }

    /// Escape in a world: to the paused screens, else to the world (closing
    /// what it has open), else the pause menu.
    pub(super) fn world_escape(&mut self, event_loop: &ActiveEventLoop) {
        if self.paused() {
            if self.screens.capturing_bind() {
                self.bind_captured(InputBind::unknown(), event_loop);
            } else if self.screens.top_closes_on_escape() {
                self.escape_top_screen(event_loop);
            }
        } else {
            let ui = self.env.world_context(self.scale());
            let taken = self.world.as_mut().is_some_and(|world| world.escape(&ui));
            if !taken {
                self.open_pause_menu();
            }
        }
    }

    fn keyboard(&mut self, event: &KeyEvent, event_loop: &ActiveEventLoop) {
        let pressed = event.state == ElementState::Pressed;
        if pressed && !event.repeat && matches!(event.logical_key, Key::Named(NamedKey::F11)) {
            self.toggle_fullscreen();
            return;
        }
        let escape = matches!(event.logical_key, Key::Named(NamedKey::Escape));
        let bind = match event.physical_key {
            PhysicalKey::Code(code) => InputBind::from_key_code(code),
            PhysicalKey::Unidentified(_) => None,
        };
        // `Minecraft.handleGlobalKeyPress`: a screenshot from anywhere, but
        // not while a key is being bound.
        if pressed
            && !event.repeat
            && !self.screens.capturing_bind()
            && bind
                .as_ref()
                .is_some_and(|bind| self.is_screenshot_key(bind))
        {
            self.screenshots.request();
            return;
        }
        // Its friends key, unless a screen captures what is typed.
        if pressed
            && !event.repeat
            && !self.screens.capturing_bind()
            && bind
                .as_ref()
                .is_some_and(|bind| self.is_action_key(bind, Action::Friends))
            && self.toggle_friends(event_loop)
        {
            return;
        }
        let text = if pressed {
            text_events(
                event,
                self.input.modifiers.shift_key(),
                self.input.modifiers.control_key(),
                self.input.modifiers.alt_key(),
            )
        } else {
            Vec::new()
        };
        if self.world.is_some() {
            if pressed && escape {
                self.world_escape(event_loop);
                return;
            }
            if !self.paused() {
                self.world_key(
                    &event.logical_key,
                    bind.as_ref(),
                    pressed,
                    &text,
                    event_loop,
                );
                return;
            }
            if !pressed {
                self.world_key(&event.logical_key, bind.as_ref(), false, &[], event_loop);
            }
        }
        if !pressed {
            return;
        }
        if self.screens.capturing_bind() {
            let captured = if escape {
                InputBind::unknown()
            } else {
                bind.unwrap_or_else(InputBind::unknown)
            };
            self.bind_captured(captured, event_loop);
            return;
        }
        if escape && self.screens.top_closes_on_escape() {
            self.escape_top_screen(event_loop);
            return;
        }
        let scale = self.scale();
        if let Some(bind) = &bind {
            let ctx = self.env.ctx(scale);
            let taken = self
                .screens
                .top_mut()
                .and_then(|screen| screen.on_key(bind, &ctx));
            if let Some(action) = taken {
                self.apply(action, event_loop);
                return;
            }
        }
        for text_event in text {
            let Some(screen) = self.screens.top_mut() else {
                return;
            };
            let action = screen.on_text_event(text_event, &self.env.ctx(scale));
            if !matches!(action, melon_gui::screen::ScreenAction::None) {
                self.apply(action, event_loop);
                return;
            }
        }
    }
}
