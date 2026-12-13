//! Vanilla `com.mojang.realmsclient.gui.screens.configuration`: the Configure World screen of a
//! realm's owner and the screens it opens.
//!
//! - [`screen`]: `RealmsConfigureWorldScreen`, its four tabs over Play and Back.
//! - [`worlds`], [`players`], [`subscription`], [`settings`]: `RealmsWorldsTab`,
//!   `RealmsPlayersTab`, `RealmsSubscriptionTab`, `RealmsSettingsTab`
//!   (`RealmsConfigurationTab`'s `updateData` / `onSelected` / `onDeselected` are the screen's).
//! - `RealmsSlotOptionsScreen` in [`slot_options`], `RealmsInviteScreen` in [`invite`].
//! - [`invite_codes`], [`edit_invite_code`], [`expiration`]: `RealmsInviteCodesScreen`,
//!   `RealmsEditInviteCodeScreen`, `InviteCodeExpiration`.
//! - `RealmsPreferredRegionSelectionScreen` in [`region`].
//! - [`model`]: what the screen decides without drawing: the messages the screens over it leave,
//!   `saveSlotSettings` and `saveSettings`.
//!
//! Backups (`RealmsBackupScreen`), the reset world screens and the minigame and slot switches
//! are opened through [`hooks`](super::hooks).

pub mod edit_invite_code;
pub mod expiration;
pub mod invite;
pub mod invite_codes;
pub mod model;
pub mod players;
pub mod region;
pub mod screen;
pub mod settings;
pub mod slot_options;
pub mod subscription;
pub mod worlds;

pub use screen::RealmsConfigureWorldScreen;
