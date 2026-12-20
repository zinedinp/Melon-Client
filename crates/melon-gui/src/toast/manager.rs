//! `ToastManager`: the queue, the slots and the slide.

use super::now_playing::NowPlayingToast;
use super::{Toast, ToastContext, ToastDraw, Visibility};
use melon_audio::music::MusicToast;
use melon_settings::options::ToastSetting;
use melon_world::item_model::StackKey;
use miraculix::cast::Cast;
use std::any::Any;
use std::collections::VecDeque;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Instant;

/// `ToastManager.SLOT_COUNT`.
pub(super) const SLOT_COUNT: usize = 5;
/// `ToastInstance.SLIDE_ANIMATION_DURATION_MS`.
const SLIDE_MS: i64 = 600;

/// A toast in the [`ToastManager`], to reach it again with [`ToastManager::get_mut`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ToastId(u64);

/// `ToastManager.ToastInstance`: a toast in its slots, sliding.
pub(super) struct Instance<T: Toast + ?Sized = dyn Toast> {
    pub(super) id: ToastId,
    pub(super) toast: Box<T>,
    pub(super) first_slot: usize,
    pub(super) slot_count: usize,
    /// `animationStartTime`; `None` before the first update.
    pub(super) animation_start: Option<i64>,
    pub(super) became_fully_visible_at: i64,
    pub(super) visibility: Visibility,
    pub(super) fully_visible_for: i64,
    pub(super) visible_portion: f32,
    pub(super) finished: bool,
}

impl<T: Toast + ?Sized> Instance<T> {
    pub(super) fn new(id: ToastId, toast: Box<T>, first_slot: usize, slot_count: usize) -> Self {
        Self {
            id,
            toast,
            first_slot,
            slot_count,
            animation_start: None,
            became_fully_visible_at: -1,
            visibility: Visibility::Hide,
            fully_visible_for: 0,
            visible_portion: 0.0,
            finished: false,
        }
    }

    /// `resetToast`.
    fn reset(&mut self) {
        self.animation_start = None;
        self.became_fully_visible_at = -1;
        self.visibility = Visibility::Hide;
        self.fully_visible_for = 0;
        self.visible_portion = 0.0;
        self.finished = false;
    }

    /// `ToastInstance.extractRenderState`.
    fn draw(&self, out: &mut ToastDraw, screen_width: f32) {
        if !self.finished {
            let x = self.toast.x(screen_width, self.visible_portion);
            let y = self.toast.y(self.first_slot);
            self.toast.draw(out, x, y, self.fully_visible_for);
        }
    }

    /// `calculateVisiblePortion`.
    pub(super) fn visible_portion_at(&self, start: i64, now: i64) -> f32 {
        let elapsed = (now - start).nearest_as::<f32>();
        let progress = (elapsed / SLIDE_MS.nearest_as::<f32>()).clamp(0.0, 1.0);
        let progress = progress * progress;
        match self.visibility {
            Visibility::Hide => 1.0 - progress,
            Visibility::Show => progress,
        }
    }

    /// `ToastInstance.update`; `allowed` false slides it out (the "Toasts" option).
    pub(super) fn update(&mut self, now: i64, ctx: &ToastContext, allowed: bool) {
        let mut start = if let Some(start) = self.animation_start {
            start
        } else {
            self.visibility = Visibility::Show;
            now
        };
        if self.visibility == Visibility::Show && now - start <= SLIDE_MS {
            self.became_fully_visible_at = now;
        }
        self.fully_visible_for = now - self.became_fully_visible_at;
        self.visible_portion = self.visible_portion_at(start, now);
        self.toast.update(ctx, self.fully_visible_for);
        let wanted = if allowed {
            self.toast.wanted_visibility()
        } else {
            Visibility::Hide
        };
        if wanted != self.visibility {
            let back = ((1.0 - self.visible_portion) * SLIDE_MS.nearest_as::<f32>()).trunc();
            start = now - back.saturating_as::<i64>();
            self.visibility = wanted;
        }
        self.animation_start = Some(start);
        let was_finished = self.finished;
        self.finished = self.visibility == Visibility::Hide && now - start > SLIDE_MS;
        if self.finished && !was_finished {
            self.toast.on_finished();
        }
    }
}

/// `ToastManager`: the queue, the five slots and the toasts sliding in them.
pub struct ToastManager {
    pub(super) visible: Vec<Instance>,
    pub(super) occupied: [bool; SLOT_COUNT],
    pub(super) queued: VecDeque<(ToastId, Box<dyn Toast>)>,
    pub(super) next_id: u64,
    /// What [`Self::update`]'s times count from.
    pub(super) epoch: Option<Instant>,
    pub(super) setting: ToastSetting,
    /// Outside the slots, at the top left.
    pub(super) now_playing: Option<Instance<NowPlayingToast>>,
    music_toast: MusicToast,
}

impl Default for ToastManager {
    fn default() -> Self {
        Self::new()
    }
}

/// The game's toasts.
static MANAGER: Mutex<ToastManager> = Mutex::new(ToastManager::new());

/// `Minecraft.gui.toastManager()`: the game's toasts, locked until the guard drops.
pub fn manager() -> MutexGuard<'static, ToastManager> {
    MANAGER.lock().unwrap_or_else(PoisonError::into_inner)
}

impl ToastManager {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            visible: Vec::new(),
            occupied: [false; SLOT_COUNT],
            queued: VecDeque::new(),
            next_id: 0,
            epoch: None,
            setting: ToastSetting::Restricted,
            now_playing: None,
            music_toast: MusicToast::Never,
        }
    }

    /// `addToast`: queued until it fits. One the "Toasts" option hides is dropped.
    pub fn add(&mut self, toast: impl Toast) -> ToastId {
        let id = ToastId(self.next_id);
        self.next_id += 1;
        if toast.kind().allowed(self.setting) {
            self.queued.push_back((id, Box::new(toast)));
        }
        id
    }

    /// The toast added as `id`, while it is queued or showing.
    pub fn get_mut<T: Toast>(&mut self, id: ToastId) -> Option<&mut T> {
        let visible = self.visible.iter_mut().map(|i| (i.id, &mut i.toast));
        let queued = self.queued.iter_mut().map(|(id, toast)| (*id, toast));
        visible
            .chain(queued)
            .find(|(own, _)| *own == id)
            .and_then(|(_, toast)| (toast.as_mut() as &mut dyn Any).downcast_mut::<T>())
    }

    /// `getToast`: the first `T` showing, else queued, that `matches`.
    pub fn find_mut<T: Toast>(&mut self, mut matches: impl FnMut(&T) -> bool) -> Option<&mut T> {
        let visible = self.visible.iter_mut().map(|i| &mut i.toast);
        let queued = self.queued.iter_mut().map(|(_, toast)| toast);
        visible
            .chain(queued)
            .filter_map(|toast| (toast.as_mut() as &mut dyn Any).downcast_mut::<T>())
            .find(|toast| matches(toast))
    }

    /// `clear`: every toast gone at once (on leaving a world).
    pub fn clear(&mut self) {
        self.occupied = [false; SLOT_COUNT];
        self.visible.clear();
        self.queued.clear();
    }

    /// The "Toasts" option: the queued ones it hides are dropped, the showing ones slide out.
    pub fn set_setting(&mut self, setting: ToastSetting) {
        if self.setting == setting {
            return;
        }
        self.setting = setting;
        self.queued
            .retain(|(_, toast)| toast.kind().allowed(setting));
    }

    fn now_playing(&mut self) -> &mut Instance<NowPlayingToast> {
        self.now_playing.get_or_insert_with(|| {
            Instance::new(ToastId(u64::MAX), Box::new(NowPlayingToast::new()), 0, 0)
        })
    }

    /// The name of the song that plays, for the toast and the pause menu.
    pub fn set_song(&mut self, song: Option<&str>) {
        self.now_playing().toast.set_song(song);
    }

    /// `showNowPlayingToast`.
    pub fn show_now_playing(&mut self) {
        let now_playing = self.now_playing();
        now_playing.reset();
        now_playing.toast.show();
    }

    /// `setMusicToastDisplayState`; `audible` when the music is not muted.
    pub fn set_music_toast(&mut self, state: MusicToast, audible: bool) {
        if self.music_toast == state {
            return;
        }
        self.music_toast = state;
        if state == MusicToast::PauseAndToast && audible {
            self.show_now_playing();
        } else {
            self.now_playing().toast.hide();
        }
    }

    /// `NowPlayingToast.extractToast`, in the pause menu.
    pub fn draw_pause_song(&self, out: &mut ToastDraw) {
        if self.music_toast != MusicToast::Never
            && let Some(now_playing) = &self.now_playing
        {
            now_playing.toast.draw(out, 0.0, 0.0, 0);
        }
    }

    /// `freeSlotCount`.
    pub(super) fn free_slot_count(&self) -> usize {
        self.occupied.iter().filter(|&&taken| !taken).count()
    }

    /// `findFreeSlotsIndex`: the first `count` free slots in a row.
    pub(super) fn find_free_slots(&self, count: usize) -> Option<usize> {
        if self.free_slot_count() < count {
            return None;
        }
        let mut run = 0;
        for (i, &taken) in self.occupied.iter().enumerate() {
            if taken {
                run = 0;
            } else {
                run += 1;
                if run == count {
                    return Some(i + 1 - run);
                }
            }
        }
        None
    }

    pub(super) fn mark(&mut self, first: usize, count: usize, taken: bool) {
        let end = (first + count).min(SLOT_COUNT);
        for slot in self.occupied.iter_mut().take(end).skip(first) {
            *slot = taken;
        }
    }

    /// `ToastManager.update`, once a frame: slides, ends and starts toasts.
    /// `play` hears the sounds: one in or out sound, and each new toast's own.
    pub fn update(&mut self, now: Instant, ctx: &ToastContext, play: &mut dyn FnMut(&'static str)) {
        let epoch = *self.epoch.get_or_insert(now);
        let now = now
            .saturating_duration_since(epoch)
            .as_millis()
            .saturating_as::<i64>();
        let setting = self.setting;
        if let Some(now_playing) = &mut self.now_playing {
            now_playing.toast.tick_notes(now);
            now_playing.toast.layout(ctx.font);
            let allowed = now_playing.toast.kind().allowed(setting);
            now_playing.update(now, ctx, allowed);
        }
        let mut sound_played = false;
        let mut freed = Vec::new();
        self.visible.retain_mut(|instance| {
            let before = instance.visibility;
            instance.toast.layout(ctx.font);
            instance.update(now, ctx, instance.toast.kind().allowed(setting));
            if instance.visibility != before && !sound_played {
                sound_played = true;
                play(instance.visibility.sound());
            }
            if instance.finished {
                freed.push((instance.first_slot, instance.slot_count));
            }
            !instance.finished
        });
        for (first, count) in freed {
            self.mark(first, count, false);
        }
        if self.queued.is_empty() || self.free_slot_count() == 0 {
            return;
        }
        let mut played: Vec<&'static str> = Vec::new();
        let mut waiting = VecDeque::with_capacity(self.queued.len());
        while let Some((id, mut toast)) = self.queued.pop_front() {
            toast.layout(ctx.font);
            let count = toast.slot_count();
            let Some(first) = self.find_free_slots(count) else {
                waiting.push_back((id, toast));
                continue;
            };
            self.mark(first, count, true);
            if let Some(sound) = toast.sound()
                && !played.contains(&sound)
            {
                played.push(sound);
                play(sound);
            }
            self.visible.push(Instance::new(id, toast, first, count));
        }
        self.queued = waiting;
    }

    /// `extractRenderState` on a `screen_width` GUI; the song only outside the `pause_menu`,
    /// which shows it itself.
    pub fn draw(&self, out: &mut ToastDraw, screen_width: f32, pause_menu: bool) {
        for instance in &self.visible {
            instance.draw(out, screen_width);
        }
        if self.music_toast == MusicToast::PauseAndToast
            && !pause_menu
            && let Some(now_playing) = &self.now_playing
        {
            now_playing.draw(out, screen_width);
        }
    }

    /// The items the toasts draw, for baking their icons.
    pub fn visit_stacks(&self, visit: &mut dyn FnMut(&dyn StackKey) -> bool) {
        for instance in &self.visible {
            instance.toast.visit_stacks(visit);
        }
    }
}
