use super::manager::SLOT_COUNT;
use super::*;
use crate::text::font::Font;
use melon_audio::music::MusicToast;
use melon_settings::options::ToastSetting;
use std::time::Duration;
use std::time::Instant;

/// A toast of a fixed size that shows until hidden.
struct Plain {
    height: i32,
    kind: ToastKind,
    wanted: Visibility,
    sound: Option<&'static str>,
}

impl Plain {
    fn new(height: i32) -> Self {
        Self {
            height,
            kind: ToastKind::Notification,
            wanted: Visibility::Show,
            sound: None,
        }
    }
}

impl Toast for Plain {
    fn kind(&self) -> ToastKind {
        self.kind
    }
    fn update(&mut self, _ctx: &ToastContext, _fully_visible_for: i64) {}
    fn wanted_visibility(&self) -> Visibility {
        self.wanted
    }
    fn draw(&self, _out: &mut ToastDraw, _x: f32, _y: f32, _fully_visible_for: i64) {}
    fn height(&self) -> i32 {
        self.height
    }
    fn sound(&self) -> Option<&'static str> {
        self.sound
    }
}

fn font() -> Font {
    Font::from_bitmaps(crate::text::font::GlyphMap::default(), Vec::new())
}

struct Clock {
    start: Instant,
    font: Font,
    sounds: Vec<&'static str>,
}

impl Clock {
    fn new() -> Self {
        Self {
            start: Instant::now(),
            font: font(),
            sounds: Vec::new(),
        }
    }

    fn at(&mut self, toasts: &mut ToastManager, ms: u64) {
        let ctx = ToastContext {
            font: &self.font,
            display_time: 1.0,
        };
        let sounds = &mut self.sounds;
        toasts.update(self.start + Duration::from_millis(ms), &ctx, &mut |s| {
            sounds.push(s);
        });
    }
}

fn slots(toasts: &ToastManager) -> Vec<(usize, usize)> {
    toasts
        .visible
        .iter()
        .map(|i| (i.first_slot, i.slot_count))
        .collect()
}

#[test]
fn five_slots_then_a_queue() {
    let mut toasts = ToastManager::new();
    let mut clock = Clock::new();
    for _ in 0..7 {
        toasts.add(Plain::new(32));
    }
    clock.at(&mut toasts, 0);
    assert_eq!(slots(&toasts), [(0, 1), (1, 1), (2, 1), (3, 1), (4, 1)]);
    assert_eq!(toasts.queued.len(), 2);
    assert_eq!(toasts.free_slot_count(), 0);
}

#[test]
fn a_tall_toast_takes_the_first_free_run_and_others_pass_it() {
    let mut toasts = ToastManager::new();
    let mut clock = Clock::new();
    let first = toasts.add(Plain::new(32));
    toasts.add(Plain::new(32));
    toasts.add(Plain::new(32));
    toasts.add(Plain::new(32));
    clock.at(&mut toasts, 0);
    // Slot 4 is free: a three-slot toast waits, a one-slot one goes past.
    toasts.add(Plain::new(80));
    toasts.add(Plain::new(20));
    clock.at(&mut toasts, 10);
    assert_eq!(slots(&toasts).last(), Some(&(4, 1)));
    assert_eq!(toasts.queued.len(), 1);
    // The first one leaves: still no three free in a row.
    toasts.get_mut::<Plain>(first).unwrap().wanted = Visibility::Hide;
    clock.at(&mut toasts, 1000);
    clock.at(&mut toasts, 1601);
    assert_eq!(toasts.find_free_slots(1), Some(0));
    assert_eq!(toasts.queued.len(), 1);
}

#[test]
fn slides_in_over_600_ms_squared_and_out_from_where_it_is() {
    let mut toasts = ToastManager::new();
    let mut clock = Clock::new();
    let id = toasts.add(Plain::new(32));
    clock.at(&mut toasts, 0);
    clock.at(&mut toasts, 0);
    assert!(toasts.visible[0].visible_portion.abs() < 1e-6);
    clock.at(&mut toasts, 300);
    assert!((toasts.visible[0].visible_portion - 0.25).abs() < 1e-6);
    assert_eq!(toasts.visible[0].fully_visible_for, 0);
    clock.at(&mut toasts, 1000);
    assert!((toasts.visible[0].visible_portion - 1.0).abs() < 1e-6);
    // Fully in since the last update within the slide (300 ms).
    assert_eq!(toasts.visible[0].fully_visible_for, 700);
    assert_eq!(clock.sounds, ["ui.toast.in"]);

    toasts.get_mut::<Plain>(id).unwrap().wanted = Visibility::Hide;
    clock.at(&mut toasts, 2000);
    assert_eq!(clock.sounds, ["ui.toast.in", "ui.toast.out"]);
    clock.at(&mut toasts, 2300);
    assert!((toasts.visible[0].visible_portion - 0.75).abs() < 1e-6);
    clock.at(&mut toasts, 2600);
    assert_eq!(toasts.visible.len(), 1, "gone only after the slide");
    clock.at(&mut toasts, 2601);
    assert!(toasts.visible.is_empty());
    assert_eq!(toasts.free_slot_count(), SLOT_COUNT);
}

#[test]
fn hiding_mid_slide_turns_back_from_the_same_place() {
    let mut toasts = ToastManager::new();
    let mut clock = Clock::new();
    let id = toasts.add(Plain::new(32));
    clock.at(&mut toasts, 0);
    clock.at(&mut toasts, 0);
    clock.at(&mut toasts, 300);
    toasts.get_mut::<Plain>(id).unwrap().wanted = Visibility::Hide;
    clock.at(&mut toasts, 300);
    // A quarter in: 450 ms of the slide out are left.
    assert_eq!(toasts.visible[0].animation_start, Some(-150));
    clock.at(&mut toasts, 751);
    assert!(toasts.visible.is_empty());
}

#[test]
fn one_sound_per_update_and_each_toast_sound_once() {
    let mut toasts = ToastManager::new();
    let mut clock = Clock::new();
    for _ in 0..3 {
        let mut toast = Plain::new(32);
        toast.sound = Some("ui.toast.challenge_complete");
        toasts.add(toast);
    }
    clock.at(&mut toasts, 0);
    assert_eq!(clock.sounds, ["ui.toast.challenge_complete"]);
    clock.at(&mut toasts, 10);
    assert_eq!(clock.sounds, ["ui.toast.challenge_complete", "ui.toast.in"]);
}

#[test]
fn the_setting_filters_kinds() {
    use ToastKind::{Notification, Recipe, Tutorial};
    for kind in [Notification, Recipe, Tutorial] {
        assert!(!kind.allowed(ToastSetting::Off));
        assert!(kind.allowed(ToastSetting::All));
    }
    assert!(Notification.allowed(ToastSetting::Restricted));
    assert!(!Recipe.allowed(ToastSetting::Restricted));
    assert!(!Tutorial.allowed(ToastSetting::Restricted));

    let mut toasts = ToastManager::new();
    let mut clock = Clock::new();
    let mut hint = Plain::new(32);
    hint.kind = Tutorial;
    let hint = toasts.add(hint);
    assert!(
        toasts.get_mut::<Plain>(hint).is_none(),
        "restricted drops it"
    );
    toasts.set_setting(ToastSetting::All);
    let mut hint = Plain::new(32);
    hint.kind = Tutorial;
    toasts.add(hint);
    toasts.add(Plain::new(32));
    clock.at(&mut toasts, 0);
    clock.at(&mut toasts, 1000);
    assert_eq!(toasts.visible.len(), 2);
    // Off: what shows slides out.
    toasts.set_setting(ToastSetting::Off);
    clock.at(&mut toasts, 2000);
    clock.at(&mut toasts, 2601);
    assert!(toasts.visible.is_empty());
    toasts.add(Plain::new(32));
    assert!(toasts.queued.is_empty());
}

#[test]
fn the_song_slides_in_from_the_left_for_five_seconds_without_a_sound() {
    let mut toasts = ToastManager::new();
    let mut clock = Clock::new();
    let finished = |toasts: &ToastManager| toasts.now_playing.as_ref().unwrap().finished;
    toasts.set_song(Some("C418 - Mutation"));
    toasts.set_music_toast(MusicToast::PauseAndToast, true);
    for ms in (0..5500).step_by(50) {
        clock.at(&mut toasts, ms);
        assert!(!finished(&toasts), "{ms}");
    }
    let song = toasts.now_playing.as_ref().unwrap();
    assert!(song.toast.x(400.0, song.visible_portion).abs() < 1e-6);
    for ms in (5500..6500).step_by(50) {
        clock.at(&mut toasts, ms);
    }
    assert!(finished(&toasts));
    toasts.show_now_playing();
    clock.at(&mut toasts, 7000);
    assert!(!finished(&toasts));
    assert_eq!(clock.sounds, [""; 0]);
}
