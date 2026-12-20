//! Vanilla's toasts (`client/gui/components/toasts`): the notifications that
//! slide in at the top right, over the HUD and the screens.
//!
//! One [`ToastManager`] runs for the whole game, as `Minecraft.gui.toastManager()`:
//! reach it with [`manager`]. Toast types are anything implementing [`Toast`].

mod draw;
pub mod friend;
mod manager;
mod now_playing;
pub mod recipe;
mod sprites;
pub mod system;
#[cfg(test)]
mod tests;
mod traits;
pub mod tutorial;

pub use draw::{ToastContext, ToastDraw, text_paint};
pub use friend::FriendToast;
pub use manager::{ToastId, ToastManager, manager};
pub use recipe::RecipeToast;
pub use sprites::ToastSprites;
pub use system::{SystemToast, SystemToastId};
pub use traits::{Toast, ToastKind, Visibility};
pub use tutorial::{TutorialIcon, TutorialToast};

/// `Toast.DEFAULT_WIDTH`.
pub const DEFAULT_WIDTH: i32 = 160;
/// `Toast.SLOT_HEIGHT`.
pub const SLOT_HEIGHT: i32 = 32;
