//! What every Realms screen shares (see the [parent module](super) for the plan).
//!
//! - [`session`]: the account's shared client, data fetcher and availability check.
//! - [`screen`]: `RealmsScreen`'s constants and drawing helpers.
//! - [`text`]: what a Realms screen shows, a component or a service message.
//! - [`popup`]: `PopupScreen` and `RealmsPopups`.
//! - [`confirm`]: `RealmsConfirmScreen`; [`error`]: `RealmsGenericErrorScreen`.
//! - [`task`]: `LongRunningTask` and `RealmsLongRunningMcoTaskScreen`.
//! - [`texture`]: `RealmsTextureManager`; [`util`]: `RealmsUtil`;
//!   [`text_utils`]: `TextRenderingUtils`.
//! - [`slot_button`]: `RealmsWorldSlotButton`; [`header`]: `RealmsHeader`.
//! - [`list`]: an `ObjectSelectionList` whose rows have heights of their own.
//! - [`sprites`]: the sprites, uploaded with the GUI's.

pub mod confirm;
pub mod error;
pub mod header;
pub mod list;
pub mod popup;
pub mod screen;
pub mod session;
pub mod slot_button;
pub mod sprites;
pub mod task;
pub mod text;
pub mod text_utils;
pub mod texture;
pub mod util;

pub use screen::{FlowDone, Inbox};
