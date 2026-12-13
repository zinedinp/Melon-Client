//! Minecraft 26.4's Realms screens (`com.mojang.realmsclient.gui`, `net.minecraft.realms`) over
//! the service layer in [`melon_services::realms`].
//!
//! The folder, one place per feature:
//!
//! - [`common`]: what every Realms screen shares. The session (the account's
//!   [`RealmsClient`](melon_services::realms::RealmsClient) and
//!   [`RealmsDataFetcher`](melon_services::realms::RealmsDataFetcher), vanilla's game-lived
//!   `RealmsClient.getOrCreate` and `Minecraft.realmsDataFetcher()`), the `RealmsScreen`
//!   helpers, `PopupScreen` and `RealmsPopups`, `RealmsConfirmScreen`,
//!   `RealmsGenericErrorScreen`, the `LongRunningTask` screens, `RealmsTextureManager`,
//!   `RealmsUtil`, `TextRenderingUtils`, `RealmsWorldSlotButton`, `RealmsHeader`, and a list
//!   with rows of their own heights.
//! - [`hooks`]: where this part hands over to the screens other parts port (the Configure World
//!   screen, the reset-world flow behind `RealmsCreateWorldFlow`, the broken world screen).
//!   Each hook opens a placeholder until its screen exists.
//! - The main flow: [`main_screen`] (`RealmsMainScreen`), [`availability`]
//!   (`RealmsClientOutdatedScreen`, `RealmsParentalConsentScreen`, the availability check's
//!   error screens), [`notifications`] (`RealmsNotificationsScreen`, the title screen's icons),
//!   [`pending_invites`], [`join_code`] (`AbstractRealmsCodeScreen`,
//!   `RealmsJoinRealmWithCodeScreen`), [`terms`], [`create_realm`] (`RealmsCreateRealmScreen`,
//!   `RealmCreationTask`), [`pdp`] (`RealmsPdpScreen`), [`server_tasks`] (`OpenServerTask`,
//!   `CloseServerTask`) and [`connect`] (`GetServerDetailsTask`, `ConnectTask`,
//!   `RealmsLongRunningMcoConnectTaskScreen`, the Realm's resource pack).
//! - [`configure`]: `RealmsConfigureWorldScreen`, its tabs (worlds, players, subscription,
//!   settings), slot options, invites, invite codes and the region selection, opened through
//!   [`hooks`].
//! - [`world`]: a slot's worlds (backups, reset world, templates, upload, download, broken
//!   world), opened through [`hooks`].
//!
//! How screens talk here: Melon's screens form a stack, and only the top one is ticked and
//! polled. Network calls run on worker threads ([`common::util::supply_async`],
//! [`common::task`]); their answers come back on channels the screen polls. A screen that must
//! act on the one below it (a popup's Continue, a finished flow) leaves a message in a shared
//! [`common::Inbox`] or fires a [`common::FlowDone`], which the screen below reads when it is
//! the top again.

pub mod availability;
pub mod common;
pub mod configure;
pub mod connect;
pub mod create_realm;
pub mod hooks;
pub mod join_code;
pub mod main_screen;
pub mod notifications;
pub mod pdp;
pub mod pending_invites;
pub mod server_tasks;
pub mod terms;
pub mod world;
