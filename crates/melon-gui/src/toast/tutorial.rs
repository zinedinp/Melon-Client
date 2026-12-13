//! `TutorialToast`: a hint with an icon and, for some, a progress bar.

use miraculix::cast::Cast;

use super::{DEFAULT_WIDTH, Toast, ToastContext, ToastDraw, ToastKind, Visibility, text_paint};
use crate::text::font::Font;
use crate::text::{self, StyledText};

/// `TutorialToast.PROGRESS_BAR_WIDTH`.
const PROGRESS_BAR_WIDTH: f32 = 154.0;
/// `TutorialToast.PROGRESS_BAR_X`.
const PROGRESS_BAR_X: f32 = 3.0;
/// `TutorialToast.PADDING_TOP`.
const PADDING_TOP: i32 = 7;
/// `TutorialToast.PADDING_BOTTOM`.
const PADDING_BOTTOM: i32 = 3;
/// `TutorialToast.LINE_SPACING`.
const LINE_SPACING: i32 = 11;
/// `TutorialToast.TEXT_LEFT`.
const TEXT_LEFT: f32 = 30.0;
/// `TutorialToast.TEXT_WIDTH`.
const TEXT_WIDTH: f32 = 126.0;
/// The title's colour (`-11534256`).
const TITLE_COLOR: [f32; 3] = [80.0 / 255.0, 0.0, 80.0 / 255.0];

/// `TutorialToast.Icons`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TutorialIcon {
    MovementKeys,
    Mouse,
    Tree,
    RecipeBook,
    WoodenPlanks,
    /// 26.4's `SOCIAL_INTERACTIONS`: `PauseScreen.OTHER_PLAYERS_SPRITE`.
    SocialInteractions,
    RightClick,
}

impl TutorialIcon {
    pub const ALL: [Self; 7] = [
        Self::MovementKeys,
        Self::Mouse,
        Self::Tree,
        Self::RecipeBook,
        Self::WoodenPlanks,
        Self::SocialInteractions,
        Self::RightClick,
    ];

    /// The sprite under `gui/sprites/`.
    #[must_use]
    pub fn sprite(self) -> &'static str {
        match self {
            Self::MovementKeys => "toast/movement_keys",
            Self::Mouse => "toast/mouse",
            Self::Tree => "toast/tree",
            Self::RecipeBook => "toast/recipe_book",
            Self::WoodenPlanks => "toast/wooden_planks",
            Self::SocialInteractions => "pause_menu/other_players",
            Self::RightClick => "toast/right_click",
        }
    }

    #[must_use]
    pub fn old_sprite(self) -> Option<&'static str> {
        (self == Self::SocialInteractions).then_some("toast/social_interactions")
    }

    fn index(self) -> usize {
        Self::ALL.iter().position(|&i| i == self).unwrap_or(0)
    }
}

/// `TutorialToast`.
pub struct TutorialToast {
    icon: TutorialIcon,
    title: StyledText,
    message: Option<StyledText>,
    /// `lines`, laid out on the first update.
    lines: Option<Vec<StyledText>>,
    visibility: Visibility,
    last_smoothing_time: i64,
    smoothed_progress: f32,
    progress: f32,
    progressable: bool,
    /// Hides itself after this long, with the bar filling; `0` stays.
    time_to_display: i64,
}

impl TutorialToast {
    #[must_use]
    pub fn new(
        icon: TutorialIcon,
        title: StyledText,
        message: Option<StyledText>,
        progressable: bool,
    ) -> Self {
        Self {
            icon,
            title,
            message,
            lines: None,
            visibility: Visibility::Show,
            last_smoothing_time: 0,
            smoothed_progress: 0.0,
            progress: 0.0,
            progressable,
            time_to_display: 0,
        }
    }

    /// The constructor with `timeToDisplayMs`.
    #[must_use]
    pub fn timed(mut self, time_to_display_ms: u32) -> Self {
        self.time_to_display = i64::from(time_to_display_ms);
        self
    }

    #[must_use]
    pub fn icon(&self) -> TutorialIcon {
        self.icon
    }

    /// `hide`.
    pub fn hide(&mut self) {
        self.visibility = Visibility::Hide;
    }

    /// `updateProgress`.
    pub fn update_progress(&mut self, progress: f32) {
        self.progress = progress;
    }

    fn line_count(&self) -> usize {
        self.lines.as_ref().map_or(0, Vec::len)
    }

    /// `contentHeight`.
    fn content_height(&self) -> i32 {
        self.line_count().max(2).wrapping_as::<i32>() * LINE_SPACING
    }
}

/// `Mth.clampedLerp`.
fn clamped_lerp(factor: f32, from: f32, to: f32) -> f32 {
    if factor < 0.0 {
        from
    } else if factor > 1.0 {
        to
    } else {
        from + factor * (to - from)
    }
}

impl Toast for TutorialToast {
    fn kind(&self) -> ToastKind {
        ToastKind::Tutorial
    }

    fn layout(&mut self, font: &Font) {
        if self.lines.is_some() {
            return;
        }
        let title = self.title.clone().with_default_color(TITLE_COLOR);
        let mut lines = text::wrap(font, &title, TEXT_WIDTH);
        if let Some(message) = &self.message {
            lines.extend(text::wrap(font, message, TEXT_WIDTH));
        }
        self.lines = Some(lines);
    }

    fn height(&self) -> i32 {
        PADDING_TOP + self.content_height() + PADDING_BOTTOM
    }

    fn update(&mut self, _ctx: &ToastContext, fully_visible_for: i64) {
        if self.time_to_display > 0 {
            let progress =
                fully_visible_for.nearest_as::<f32>() / self.time_to_display.nearest_as::<f32>();
            self.progress = progress.min(1.0);
            self.smoothed_progress = self.progress;
            self.last_smoothing_time = fully_visible_for;
            if fully_visible_for > self.time_to_display {
                self.hide();
            }
        } else if self.progressable {
            let factor = (fully_visible_for - self.last_smoothing_time).nearest_as::<f32>() / 100.0;
            self.smoothed_progress = clamped_lerp(factor, self.smoothed_progress, self.progress);
            self.last_smoothing_time = fully_visible_for;
        }
    }

    fn wanted_visibility(&self) -> Visibility {
        self.visibility
    }

    fn draw(&self, out: &mut ToastDraw, x: f32, y: f32, _fully_visible_for: i64) {
        let height = self.height();
        let sprites = &out.gui.toasts;
        let (w, h) = (
            DEFAULT_WIDTH.nearest_as::<f32>(),
            height.nearest_as::<f32>(),
        );
        sprites.tutorial.draw(out.list, x, y, w, h);
        sprites.icons[self.icon.index()].draw(out.list, x + 6.0, y + 6.0, 20.0, 20.0);
        let lines = self.lines.as_deref().unwrap_or_default();
        let text_height = lines.len().wrapping_as::<i32>() * LINE_SPACING;
        let top = PADDING_TOP + (self.content_height() - text_height) / 2;
        let paint = text_paint(out.gui, [0.0; 3]);
        for (i, line) in lines.iter().enumerate() {
            let line_y = top + i.wrapping_as::<i32>() * LINE_SPACING;
            text::draw(
                out.list,
                &paint,
                line,
                x + TEXT_LEFT,
                y + line_y.nearest_as::<f32>(),
            );
        }
        if self.progressable {
            let bar_y = y + (height - 4).nearest_as::<f32>();
            let right = PROGRESS_BAR_X + PROGRESS_BAR_WIDTH;
            out.fill(
                [x + PROGRESS_BAR_X, bar_y, x + right, bar_y + 1.0],
                0xFFFF_FFFF,
            );
            let color = if self.progress >= self.smoothed_progress {
                0xFF00_5500
            } else {
                0xFF55_0000
            };
            let filled = (PROGRESS_BAR_X + PROGRESS_BAR_WIDTH * self.smoothed_progress).trunc();
            out.fill([x + PROGRESS_BAR_X, bar_y, x + filled, bar_y + 1.0], color);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_timed_toast_fills_its_bar_and_hides() {
        let font = Font::from_bitmaps(crate::text::font::GlyphMap::default(), Vec::new());
        let ctx = ToastContext {
            font: &font,
            display_time: 1.0,
        };
        let mut toast = TutorialToast::new(TutorialIcon::Mouse, "a".into(), None, true).timed(8000);
        toast.layout(&font);
        assert_eq!(toast.height(), 7 + 22 + 3);
        toast.update(&ctx, 4000);
        assert!((toast.smoothed_progress - 0.5).abs() < 1e-6);
        assert_eq!(toast.wanted_visibility(), Visibility::Show);
        toast.update(&ctx, 8001);
        assert_eq!(toast.wanted_visibility(), Visibility::Hide);
    }

    #[test]
    fn progress_is_smoothed_over_100_ms() {
        let font = Font::from_bitmaps(crate::text::font::GlyphMap::default(), Vec::new());
        let ctx = ToastContext {
            font: &font,
            display_time: 1.0,
        };
        let mut toast = TutorialToast::new(TutorialIcon::Tree, "a".into(), None, true);
        toast.update_progress(1.0);
        toast.update(&ctx, 50);
        assert!((toast.smoothed_progress - 0.5).abs() < 1e-6);
        toast.update(&ctx, 200);
        assert!((toast.smoothed_progress - 1.0).abs() < 1e-6);
    }
}
