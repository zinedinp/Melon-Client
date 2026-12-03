//! Input devices through automatix: pads found and logged, a new pad's
//! first press asks whose it is, and the player's pads steer the menus.
//! Playing with a pad comes next (TODO.md, Controllers & split screen).

use std::path::{Path, PathBuf};

use automatix::{
    Automatix, Button, Claim, Delivery, Device, DeviceId, Event, Family, Kind, Mode, Requirement,
    SeatId, VirtualPolicy,
};
use melon_gui::screen::TextEvent;
use melon_gui::screens::menu::device_join::DeviceJoinScreen;
use winit::event::{DeviceEvent, WindowEvent};
use winit::event_loop::ActiveEventLoop;

use super::RunningState;

/// The devices that are the player's without asking, one key per line.
const REMEMBERED: &str = "melon-controllers.txt";

/// The input hub and what the client keeps around it.
pub(super) struct Pads {
    hub: Option<Automatix>,
    file: PathBuf,
    /// The frame's events, kept to reuse the buffer.
    events: Vec<Event>,
}

impl Pads {
    /// Starts the hub once for the game: its own thread reads the pads, the
    /// frame takes their events.
    pub(super) fn start(game_dir: &Path) -> Self {
        let file = game_dir.join(REMEMBERED);
        let mut builder = Automatix::builder()
            .mode(Mode::Single)
            .delivery(Delivery::Thread { waker: None })
            .virtual_policy(VirtualPolicy::Allow);
        for key in read_keys(&file) {
            builder = builder.remember(key, SeatId::FIRST);
        }
        let hub = builder
            .build()
            .inspect_err(|e| melon_base::warn!("No controllers: {e}"))
            .ok();
        Self {
            hub,
            file,
            events: Vec::new(),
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

/// The menu key a pad button stands for: the d-pad moves the focus, the
/// face buttons press and go back (Nintendo's A sits east).
enum Nav {
    Text(TextEvent),
    Back,
}

fn nav(button: Button, family: Option<Family>) -> Option<Nav> {
    let nintendo = family.is_some_and(Family::nintendo_layout);
    let (confirm, back) = if nintendo {
        (Button::East, Button::South)
    } else {
        (Button::South, Button::East)
    };
    match button {
        Button::DpadDown | Button::DpadRight => Some(Nav::Text(TextEvent::Tab { shift: false })),
        Button::DpadUp | Button::DpadLeft => Some(Nav::Text(TextEvent::Tab { shift: true })),
        b if b == confirm => Some(Nav::Text(TextEvent::Enter)),
        b if b == back => Some(Nav::Back),
        _ => None,
    }
}

impl RunningState {
    /// Once a frame: the devices' news, and pads steering the menus.
    pub(super) fn poll_pads(&mut self, event_loop: &ActiveEventLoop) {
        let Pads { hub, events, .. } = &mut self.pads;
        let Some(hub) = hub else { return };
        events.extend(hub.drain());
        let mut events = std::mem::take(&mut self.pads.events);
        for event in events.drain(..) {
            self.pad_event(event, event_loop);
        }
        self.pads.events = events;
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
                }
            }
            Event::Changed(id) => {
                if let Some(device) = hub.device(id).filter(|d| d.mirror_of.is_some()) {
                    melon_base::info!("{} only mirrors another controller: ignored", device.name);
                }
            }
            Event::Removed(id) => {
                melon_base::info!("Input device {} disconnected", id.get());
                if asked == Some(id.get()) {
                    self.close_top_screen();
                }
            }
            Event::UnclaimedActivity(id) => {
                let Some(device) = hub.device(id).filter(|d| d.kind == Kind::Gamepad) else {
                    return;
                };
                if asked.is_none() {
                    let screen = DeviceJoinScreen::new(id.get(), device.name);
                    let ctx = self.env.ctx(self.scale());
                    self.screens.push(Box::new(screen), &ctx);
                }
            }
            Event::Button {
                device,
                seat,
                button,
                down: true,
                ..
            } if seat.is_some() || asked == Some(device.get()) => {
                let family = hub.device(device).and_then(|d| d.family);
                self.menu_nav(nav(button, family), event_loop);
            }
            _ => {}
        }
    }

    /// A pad's menu key to the top screen.
    fn menu_nav(&mut self, nav: Option<Nav>, event_loop: &ActiveEventLoop) {
        if self.screens.top().is_none() {
            return;
        }
        match nav {
            Some(Nav::Text(text)) => {
                let ctx = self.env.ctx(self.scale());
                let action = self
                    .screens
                    .top_mut()
                    .map_or(melon_gui::screen::ScreenAction::None, |s| {
                        s.on_text_event(text, &ctx)
                    });
                self.apply(action, event_loop);
            }
            Some(Nav::Back) if self.screens.top_closes_on_escape() => {
                self.escape_top_screen(event_loop);
            }
            _ => {}
        }
    }

    /// The controller question's answer: the pad is the player's.
    pub(super) fn claim_device(&mut self, device: u64, remember: bool) {
        self.close_top_screen();
        let Some(hub) = &mut self.pads.hub else { return };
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
    fn the_confirm_button_follows_the_layout() {
        let enter = |b, f| matches!(nav(b, f), Some(Nav::Text(TextEvent::Enter)));
        let back = |b, f| matches!(nav(b, f), Some(Nav::Back));
        assert!(enter(Button::South, Some(Family::Ps5)));
        assert!(back(Button::East, Some(Family::XboxOne)));
        assert!(enter(Button::East, Some(Family::SwitchPro)));
        assert!(back(Button::South, Some(Family::SwitchPro)));
        assert!(matches!(
            nav(Button::DpadUp, None),
            Some(Nav::Text(TextEvent::Tab { shift: true }))
        ));
        assert!(nav(Button::Guide, None).is_none());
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
