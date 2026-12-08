//! Memory running short while Melon runs. Frames that fail for lack of GPU
//! memory show in the window's title, and a toast says how long once they
//! draw again. Low system RAM makes the renderer give memory back and a
//! singleplayer world save, before a failed allocation ends the game.

use std::time::{Duration, Instant};

use melon_assets::i18n::Lang;
use melon_gui::text::StyledText;
use melon_gui::toast::{self, SystemToast, SystemToastId};
use winit::window::Window;

use super::RunningState;
use crate::game::InWorld;
use melon_net::singleplayer::server::IntegratedServer;

/// The window's title.
pub(super) const TITLE: &str = "Melon";
/// Frames failing this long show in the title and get a toast.
const SHOWN_AFTER: Duration = Duration::from_secs(2);
/// How often the free RAM is read.
const RAM_EVERY: Duration = Duration::from_secs(2);
/// The least time between two saves while RAM stays low.
const SAVE_EVERY: Duration = Duration::from_secs(300);
const MIB: u64 = 1 << 20;
/// Free RAM below this (or a 20th of all RAM, if more) is low.
const LOW_RAM: u64 = 512 * MIB;

/// Frames failing for lack of memory, and the free RAM.
#[derive(Default)]
pub(super) struct LowMemory {
    /// Since when frames fail for lack of memory.
    failing_since: Option<Instant>,
    /// The title says frames fail.
    titled: bool,
    /// The last read of the free RAM.
    ram_read: Option<Instant>,
    /// RAM was low at the last read.
    ram_low: bool,
    /// The last save for low RAM.
    saved: Option<Instant>,
}

/// What a frame's outcome changes.
#[derive(Debug, PartialEq, Eq)]
enum Failing {
    Same,
    /// Frames failed long enough to say so.
    Shown,
    /// Frames draw again after failing this long, said so.
    Ended(Duration),
}

impl LowMemory {
    /// After a frame that failed for lack of memory (`short`) or not.
    pub(super) fn frame(&mut self, now: Instant, short: bool, window: &Window, lang: &Lang) {
        match self.failing(now, short) {
            Failing::Same => {}
            Failing::Shown => {
                melon_base::warn!(
                    "Frames fail for lack of GPU memory; another program may be using it"
                );
                let title = lang.get("melon.lowMemory.gpu.title");
                window.set_title(&format!("{TITLE} - {title}"));
            }
            Failing::Ended(lasted) => {
                window.set_title(TITLE);
                let secs = lasted.as_secs().to_string();
                melon_base::info!("Frames draw again after {secs} s without GPU memory");
                show(
                    lang.get("melon.lowMemory.gpu"),
                    &lang.format("melon.lowMemory.gpu.detail", &[&secs]),
                );
            }
        }
    }

    fn failing(&mut self, now: Instant, short: bool) -> Failing {
        let Some(since) = self.failing_since else {
            if short {
                self.failing_since = Some(now);
            }
            return Failing::Same;
        };
        if !short {
            self.failing_since = None;
            return if std::mem::take(&mut self.titled) {
                Failing::Ended(now - since)
            } else {
                Failing::Same
            };
        }
        if self.titled || now - since < SHOWN_AFTER {
            return Failing::Same;
        }
        self.titled = true;
        Failing::Shown
    }

    /// Whether RAM just got low (`Some(true)`) or enough again (`Some(false)`).
    fn ram_changed(&mut self, available: u64, total: u64) -> Option<bool> {
        let low = LOW_RAM.max(total / 20);
        // Some room above the line, so a reading near it doesn't flap.
        let now_low = available < if self.ram_low { low + low / 2 } else { low };
        (now_low != self.ram_low).then(|| {
            self.ram_low = now_low;
            now_low
        })
    }

    fn save_due(&self, now: Instant) -> bool {
        self.ram_low && self.saved.is_none_or(|at| now - at >= SAVE_EVERY)
    }
}

impl RunningState {
    /// Every few seconds: the free RAM. Once it is low, the renderer gives
    /// memory back and a singleplayer world saves, again every few minutes.
    pub(super) fn watch_ram(&mut self, now: Instant) {
        let low = &mut self.low_memory;
        if low.ram_read.is_some_and(|at| now - at < RAM_EVERY) {
            return;
        }
        low.ram_read = Some(now);
        let Some(ram) = numerobis::ram::read() else {
            return;
        };
        // On Windows a full page file refuses allocations while RAM is free.
        let available = melon_base::sysinfo::commit_free()
            .map_or(ram.available, |commit| commit.min(ram.available));
        let (free, total) = (available / MIB, ram.total / MIB);
        let changed = low.ram_changed(available, ram.total);
        if changed == Some(false) {
            melon_base::info!("System RAM: {free} of {total} MiB free again");
        }
        let server = self.world.as_ref().and_then(InWorld::integrated_server);
        let saved = low.save_due(now) && server.is_some_and(IntegratedServer::save_all);
        if saved {
            low.saved = Some(now);
        }
        if changed != Some(true) {
            return;
        }
        melon_base::warn!(
            "System RAM low: {free} of {total} MiB free; giving GPU memory back{}",
            if saved { ", saving the world" } else { "" }
        );
        melon_base::gfx::pressure::report();
        let lang = &self.env.lang;
        let key = if saved {
            "melon.lowMemory.ram.saved"
        } else {
            "melon.lowMemory.ram.detail"
        };
        show(
            lang.get("melon.lowMemory.ram"),
            &lang.format(key, &[&free.to_string()]),
        );
    }
}

fn show(title: &str, message: &str) {
    toast::manager().add(SystemToast::new(
        SystemToastId::unique(),
        StyledText::plain(title),
        Some(StyledText::plain(message)),
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failing_frames_show_after_a_while_and_end_once() {
        let start = Instant::now();
        let mut low = LowMemory::default();
        assert_eq!(low.failing(start, true), Failing::Same);
        assert_eq!(
            low.failing(start + Duration::from_secs(1), true),
            Failing::Same
        );
        assert_eq!(low.failing(start + SHOWN_AFTER, true), Failing::Shown);
        assert_eq!(
            low.failing(start + Duration::from_secs(3), true),
            Failing::Same
        );
        let end = start + Duration::from_secs(5);
        assert_eq!(
            low.failing(end, false),
            Failing::Ended(Duration::from_secs(5))
        );
        assert_eq!(low.failing(end, false), Failing::Same);
    }

    #[test]
    fn a_short_failure_says_nothing() {
        let start = Instant::now();
        let mut low = LowMemory::default();
        assert_eq!(low.failing(start, true), Failing::Same);
        assert_eq!(
            low.failing(start + Duration::from_secs(1), false),
            Failing::Same
        );
    }

    #[test]
    fn low_ram_needs_more_room_to_end() {
        let total = 16 * 1024 * MIB;
        let line = total / 20;
        let mut low = LowMemory::default();
        assert_eq!(low.ram_changed(line + MIB, total), None);
        assert_eq!(low.ram_changed(line - MIB, total), Some(true));
        assert_eq!(
            low.ram_changed(line + MIB, total),
            None,
            "still low near the line"
        );
        assert_eq!(low.ram_changed(line * 2, total), Some(false));
    }

    #[test]
    fn small_machines_keep_the_floor() {
        let mut low = LowMemory::default();
        assert_eq!(low.ram_changed(400 * MIB, 4 * 1024 * MIB), Some(true));
    }

    #[test]
    fn saves_repeat_only_while_low() {
        let start = Instant::now();
        let mut low = LowMemory::default();
        assert!(!low.save_due(start));
        low.ram_low = true;
        assert!(low.save_due(start));
        low.saved = Some(start);
        assert!(!low.save_due(start + Duration::from_secs(60)));
        assert!(low.save_due(start + SAVE_EVERY));
    }
}
