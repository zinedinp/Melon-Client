//! `NowPlayingToast`: the song that plays, at the top left.

use super::{Toast, ToastContext, ToastDraw, ToastKind, Visibility};
use crate::text::font::Font;
use crate::text::{self, StyledText};
use melon_core::math::argb;
use melon_world::color_lerper;
use miraculix::cast::Cast;

/// `VISIBILITY_DURATION`.
const VISIBLE_MS: f64 = 5000.0;
const HEIGHT: i32 = 30;
/// `MUSIC_NOTES_SPACE`: where the text starts.
const TEXT_X: i32 = 30;
const PADDING: i32 = 7;
const NOTES_SIZE: f32 = 16.0;
const TEXT_COLOR: u32 = 0xFFD3_D3D3;
/// `MUSIC_COLOR_CHANGE_FREQUENCY_MS`, checked every frame while the toast shows.
const NOTE_MS: i64 = 25;
/// The pause menu changes the notes' colour once a tick.
const PAUSE_NOTE_MS: i64 = 49;

pub(super) struct NowPlayingToast {
    /// The song's name; nothing is drawn without one.
    song: Option<StyledText>,
    width: i32,
    /// `updateToast`: it was shown and has not slid out yet.
    showing: bool,
    wanted: Visibility,
    note_tick: i32,
    note_changed: i64,
}

impl NowPlayingToast {
    pub(super) fn new() -> Self {
        Self {
            song: None,
            width: TEXT_X + PADDING,
            showing: false,
            wanted: Visibility::Hide,
            note_tick: 0,
            note_changed: 0,
        }
    }

    pub(super) fn set_song(&mut self, song: Option<&str>) {
        if self.song.as_ref().map(StyledText::to_plain).as_deref() != song {
            self.song = song.map(StyledText::plain);
        }
    }

    /// `showToast`.
    pub(super) fn show(&mut self) {
        self.showing = true;
        self.wanted = Visibility::Show;
    }

    pub(super) fn hide(&mut self) {
        self.showing = false;
        self.wanted = Visibility::Hide;
    }

    /// `tickMusicNotes`.
    pub(super) fn tick_notes(&mut self, now: i64) {
        let every = if self.showing { NOTE_MS } else { PAUSE_NOTE_MS };
        if self.song.is_some() && now > self.note_changed + every {
            self.note_tick = self.note_tick.wrapping_add(1).max(0);
            self.note_changed = now;
        }
    }
}

impl Toast for NowPlayingToast {
    fn kind(&self) -> ToastKind {
        ToastKind::Notification
    }

    fn layout(&mut self, font: &Font) {
        let text = self.song.as_ref().map_or(0.0, |s| text::width(font, s));
        self.width = TEXT_X + text.ceil().saturating_as::<i32>() + PADDING;
    }

    fn width(&self) -> i32 {
        self.width
    }

    fn height(&self) -> i32 {
        HEIGHT
    }

    fn x(&self, _screen_width: f32, visible_portion: f32) -> f32 {
        let width = self.width.nearest_as::<f32>();
        width * visible_portion - width
    }

    fn y(&self, _first_slot: usize) -> f32 {
        0.0
    }

    fn update(&mut self, ctx: &ToastContext, fully_visible_for: i64) {
        if self.showing {
            let shown = fully_visible_for.nearest_as::<f64>();
            self.wanted = if shown < VISIBLE_MS * ctx.display_time {
                Visibility::Show
            } else {
                Visibility::Hide
            };
        }
    }

    fn wanted_visibility(&self) -> Visibility {
        self.wanted
    }

    fn on_finished(&mut self) {
        self.showing = false;
    }

    fn draw(&self, out: &mut ToastDraw, x: f32, y: f32, _fully_visible_for: i64) {
        let Some(song) = &self.song else {
            return;
        };
        let size = [self.width, HEIGHT].map(Cast::nearest_as::<f32>);
        let sprites = &out.gui.toasts;
        sprites.now_playing.draw(out.list, x, y, size[0], size[1]);
        let inset = PADDING.nearest_as::<f32>();
        let [red, green, blue] = color_lerper::music_note(self.note_tick);
        sprites.music_notes.draw_tinted(
            out.list,
            x + inset,
            y + inset,
            NOTES_SIZE,
            NOTES_SIZE,
            [red, green, blue, 1.0],
        );
        let [red, green, blue, _] = argb(TEXT_COLOR);
        let paint = text::TextPaint {
            shadow: true,
            ..super::text_paint(out.gui, [red, green, blue])
        };
        text::draw(
            out.list,
            &paint,
            song,
            x + TEXT_X.nearest_as::<f32>(),
            y + 11.0,
        );
    }
}
