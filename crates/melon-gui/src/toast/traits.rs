//! `Toast`: what a toast type implements, and how it shows.

use super::{DEFAULT_WIDTH, SLOT_HEIGHT, ToastContext, ToastDraw};
use crate::text::font::Font;
use melon_settings::options::ToastSetting;
use melon_world::item_model::StackKey;
use miraculix::cast::Cast;
use std::any::Any;

/// `Toast.Visibility`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Visibility {
    Show,
    Hide,
}

impl Visibility {
    /// `SoundEvents.UI_TOAST_IN` / `UI_TOAST_OUT`.
    #[must_use]
    pub fn sound(self) -> &'static str {
        match self {
            Self::Show => "ui.toast.in",
            Self::Hide => "ui.toast.out",
        }
    }
}

/// What a toast is, for the "Toasts" option (Melon's own).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastKind {
    /// System messages, advancements, friends: all but the two below.
    Notification,
    /// [`RecipeToast`](super::RecipeToast).
    Recipe,
    /// [`TutorialToast`](super::TutorialToast): the tutorial hints.
    Tutorial,
}

impl ToastKind {
    /// Whether `setting` lets this kind show.
    #[must_use]
    pub fn allowed(self, setting: ToastSetting) -> bool {
        match setting {
            ToastSetting::Off => false,
            ToastSetting::Restricted => self == Self::Notification,
            ToastSetting::All => true,
        }
    }
}

/// `Toast`: one notification. Implement it for a toast type of your own and
/// hand it to [`ToastManager::add`](super::ToastManager::add). Don't lock
/// [`manager`](super::manager) from these methods.
pub trait Toast: Any + Send {
    /// Which "Toasts" option values let it show.
    fn kind(&self) -> ToastKind;

    /// `Toast.update`: `fully_visible_for` is milliseconds since it slid fully in.
    fn update(&mut self, ctx: &ToastContext, fully_visible_for: i64);

    /// `Toast.getWantedVisibility`, after [`Self::update`].
    fn wanted_visibility(&self) -> Visibility;

    /// `Toast.extractRenderState` with its top left at `(x, y)`.
    fn draw(&self, out: &mut ToastDraw, x: f32, y: f32, fully_visible_for: i64);

    /// Lays its text out; called before [`Self::width`] and [`Self::height`] are read.
    fn layout(&mut self, _font: &Font) {}

    /// `Toast.width`.
    fn width(&self) -> i32 {
        DEFAULT_WIDTH
    }

    /// `Toast.height`.
    fn height(&self) -> i32 {
        SLOT_HEIGHT
    }

    /// `Toast.getSoundEvent`: played once when it starts showing.
    fn sound(&self) -> Option<&'static str> {
        None
    }

    /// `Toast.onFinishedRendering`.
    fn on_finished(&mut self) {}

    /// `Toast.xPos`.
    fn x(&self, screen_width: f32, visible_portion: f32) -> f32 {
        screen_width - self.width().nearest_as::<f32>() * visible_portion
    }

    /// `Toast.yPos`: the slot times its own height, as vanilla.
    fn y(&self, first_slot: usize) -> f32 {
        first_slot.nearest_as::<f32>() * self.height().nearest_as::<f32>()
    }

    /// `Toast.occcupiedSlotCount`.
    fn slot_count(&self) -> usize {
        self.height()
            .max(0)
            .unsigned_abs()
            .div_ceil(SLOT_HEIGHT.unsigned_abs())
            .wrapping_as::<usize>()
    }

    /// Hands the items it draws to `visit`, so their icons get baked.
    fn visit_stacks(&self, _visit: &mut dyn FnMut(&dyn StackKey) -> bool) {}
}
