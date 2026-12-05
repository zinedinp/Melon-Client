//! `SystemToast`: a title and an optional message, for client events.

use std::sync::atomic::{AtomicU64, Ordering};

use miraculix::cast::Cast;

use super::{DEFAULT_WIDTH, Toast, ToastContext, ToastDraw, ToastKind, ToastManager, Visibility};
use crate::text::font::Font;
use crate::text::{self, StyledText};

/// `SystemToast.MAX_LINE_SIZE`.
const MAX_LINE_SIZE: f32 = 200.0;
/// `SystemToast.LINE_SPACING`.
const LINE_SPACING: i32 = 12;
/// `SystemToast.TEXT_X_START`.
const TEXT_X: f32 = 18.0;
/// The title's colour (`-256`).
const TITLE_COLOR: [f32; 3] = [1.0, 1.0, 0.0];

/// `SystemToast.SystemToastId`: which toast it is, for [`SystemToast::add_or_update`],
/// and how long it shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SystemToastId {
    NarratorToggle,
    WorldBackup,
    PackLoadFailure,
    WorldAccessFailure,
    PackCopyFailure,
    FileDropFailure,
    PeriodicNotification,
    LowDiskSpace,
    ChunkLoadFailure,
    ChunkSaveFailure,
    UnsecureServerWarning,
    FriendSystemNotification,
    /// `new SystemToastId()`: a caller's own, from [`Self::unique`].
    Custom(u64),
}

impl SystemToastId {
    /// `new SystemToastId()`: an id no other toast has, shown 5 seconds.
    #[must_use]
    pub fn unique() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Self::Custom(NEXT.fetch_add(1, Ordering::Relaxed))
    }

    /// `displayTime`, in milliseconds.
    #[must_use]
    pub fn display_time(self) -> u32 {
        match self {
            Self::LowDiskSpace | Self::UnsecureServerWarning => 10_000,
            _ => 5_000,
        }
    }
}

/// The title and message split into lines, and the width they make.
struct Layout {
    title: Vec<StyledText>,
    message: Vec<StyledText>,
    width: i32,
}

/// `SystemToast`.
pub struct SystemToast {
    id: SystemToastId,
    title: StyledText,
    message: Option<StyledText>,
    /// `None` until laid out, and again after [`Self::reset`].
    layout: Option<Layout>,
    /// Shown until the next layout after a reset.
    last_layout: Option<Layout>,
    last_changed: i64,
    changed: bool,
    force_hide: bool,
    wanted: Visibility,
}

impl SystemToast {
    #[must_use]
    pub fn new(id: SystemToastId, title: StyledText, message: Option<StyledText>) -> Self {
        Self {
            id,
            title,
            message,
            layout: None,
            last_layout: None,
            last_changed: 0,
            changed: false,
            force_hide: false,
            wanted: Visibility::Hide,
        }
    }

    #[must_use]
    pub fn id(&self) -> SystemToastId {
        self.id
    }

    /// `forceHide`: slides out at once.
    pub fn force_hide(&mut self) {
        self.force_hide = true;
    }

    /// `reset`: new text, shown for its full time again.
    pub fn reset(&mut self, title: StyledText, message: Option<StyledText>) {
        self.title = title;
        self.message = message;
        self.last_layout = self.layout.take().or_else(|| self.last_layout.take());
        self.changed = true;
    }

    /// `SystemToast.add`.
    pub fn add(
        toasts: &mut ToastManager,
        id: SystemToastId,
        title: StyledText,
        message: Option<StyledText>,
    ) {
        toasts.add(Self::new(id, title, message));
    }

    /// `addOrUpdate`: the toast with `id` gets the new text, else a new one is added.
    pub fn add_or_update(
        toasts: &mut ToastManager,
        id: SystemToastId,
        title: StyledText,
        message: Option<StyledText>,
    ) {
        match toasts.find_mut::<Self>(|toast| toast.id == id) {
            Some(toast) => toast.reset(title, message),
            None => Self::add(toasts, id, title, message),
        }
    }

    /// `SystemToast.forceHide`: the toast with `id`, if any, slides out.
    pub fn force_hide_id(toasts: &mut ToastManager, id: SystemToastId) {
        if let Some(toast) = toasts.find_mut::<Self>(|toast| toast.id == id) {
            toast.force_hide();
        }
    }

    fn current(&self) -> Option<&Layout> {
        self.layout.as_ref().or(self.last_layout.as_ref())
    }
}

/// `Font.split` at [`MAX_LINE_SIZE`].
fn split(font: &Font, text: &StyledText) -> Vec<StyledText> {
    text::wrap(font, text, MAX_LINE_SIZE)
}

/// `Font.width`: whole pixels, rounded up.
fn line_width(font: &Font, line: &StyledText) -> i32 {
    text::width(font, line).ceil().saturating_as::<i32>()
}

impl Toast for SystemToast {
    fn kind(&self) -> ToastKind {
        ToastKind::Notification
    }

    fn layout(&mut self, font: &Font) {
        if self.layout.is_some() {
            return;
        }
        let title = split(font, &self.title);
        let message = self
            .message
            .as_ref()
            .map_or_else(Vec::new, |message| split(font, message));
        // `recalculateWidth`.
        let widest = title
            .iter()
            .chain(&message)
            .map(|line| line_width(font, line))
            .max()
            .unwrap_or(200);
        self.layout = Some(Layout {
            title,
            message,
            width: DEFAULT_WIDTH.max(widest) + 30,
        });
        self.last_layout = None;
    }

    fn width(&self) -> i32 {
        self.current().map_or(DEFAULT_WIDTH, |layout| layout.width)
    }

    fn height(&self) -> i32 {
        let Some(layout) = self.current() else {
            return super::SLOT_HEIGHT;
        };
        let title = (layout.title.len().wrapping_as::<i32>() - 1) * LINE_SPACING;
        let message = layout.message.len().max(1).wrapping_as::<i32>() * LINE_SPACING;
        20 + title + message
    }

    fn update(&mut self, ctx: &ToastContext, fully_visible_for: i64) {
        if self.changed {
            self.last_changed = fully_visible_for;
            self.changed = false;
        }
        let display = f64::from(self.id.display_time()) * ctx.display_time;
        let since = (fully_visible_for - self.last_changed).nearest_as::<f64>();
        self.wanted = if !self.force_hide && since < display {
            Visibility::Show
        } else {
            Visibility::Hide
        };
    }

    fn wanted_visibility(&self) -> Visibility {
        self.wanted
    }

    fn draw(&self, out: &mut ToastDraw, x: f32, y: f32, _fully_visible_for: i64) {
        let Some(layout) = self.current() else {
            return;
        };
        let (width, height) = (
            self.width().nearest_as::<f32>(),
            self.height().nearest_as::<f32>(),
        );
        out.gui.toasts.system.draw(out.list, x, y, width, height);
        let mut lines = |lines: &[StyledText], top: i32, color: [f32; 3]| {
            for (i, line) in lines.iter().enumerate() {
                let line_y = top + i.wrapping_as::<i32>() * LINE_SPACING;
                let paint = super::text_paint(out.gui, color);
                text::draw(
                    out.list,
                    &paint,
                    line,
                    x + TEXT_X,
                    y + line_y.nearest_as::<f32>(),
                );
            }
        };
        if layout.message.is_empty() {
            lines(&layout.title, 12, TITLE_COLOR);
        } else {
            lines(&layout.title, 7, TITLE_COLOR);
            let top = 7 + layout.title.len().wrapping_as::<i32>() * LINE_SPACING;
            lines(&layout.message, top, [1.0; 3]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::toast::ToastManager;

    fn font() -> Font {
        Font::from_bitmaps(crate::text::font::GlyphMap::default(), Vec::new())
    }

    #[test]
    fn display_times_and_unique_ids() {
        assert_eq!(SystemToastId::UnsecureServerWarning.display_time(), 10_000);
        assert_eq!(SystemToastId::LowDiskSpace.display_time(), 10_000);
        assert_eq!(SystemToastId::WorldBackup.display_time(), 5_000);
        assert_ne!(SystemToastId::unique(), SystemToastId::unique());
    }

    #[test]
    fn height_counts_title_and_message_lines() {
        let font = font();
        let mut toast = SystemToast::new(
            SystemToastId::WorldBackup,
            StyledText::plain("Backed up"),
            Some(StyledText::plain("one\ntwo")),
        );
        toast.layout(&font);
        assert_eq!(toast.height(), 20 + 2 * 12);
        assert_eq!(toast.width(), 190);
        let mut alone = SystemToast::new(SystemToastId::WorldBackup, "Title".into(), None);
        alone.layout(&font);
        assert_eq!(alone.height(), 32);
    }

    #[test]
    fn shows_for_its_time_times_the_multiplier_and_again_after_a_reset() {
        let font = font();
        let ctx = ToastContext {
            font: &font,
            display_time: 2.0,
        };
        let mut toast = SystemToast::new(SystemToastId::WorldBackup, "a".into(), None);
        toast.update(&ctx, 9_999);
        assert_eq!(toast.wanted_visibility(), Visibility::Show);
        toast.update(&ctx, 10_000);
        assert_eq!(toast.wanted_visibility(), Visibility::Hide);

        let mut toasts = ToastManager::new();
        SystemToast::add_or_update(
            &mut toasts,
            SystemToastId::PackLoadFailure,
            "x".into(),
            None,
        );
        SystemToast::add_or_update(
            &mut toasts,
            SystemToastId::PackLoadFailure,
            "y".into(),
            None,
        );
        assert_eq!(toasts.queued.len(), 1, "the second updates the first");
        let toast = toasts
            .find_mut::<SystemToast>(|t| t.id() == SystemToastId::PackLoadFailure)
            .unwrap();
        toast.update(&ctx, 12_000);
        toast.update(&ctx, 21_999);
        assert_eq!(toast.wanted_visibility(), Visibility::Show);
        SystemToast::force_hide_id(&mut toasts, SystemToastId::PackLoadFailure);
        let toast = toasts.find_mut::<SystemToast>(|_| true).unwrap();
        toast.update(&ctx, 12_001);
        assert_eq!(toast.wanted_visibility(), Visibility::Hide);
    }
}
