//! Realms: a port of Minecraft 26.4's `com.mojang.realmsclient` service layer (everything but
//! the screens).
//!
//! - [`RealmsClient`] makes the calls (`client.RealmsClient`), with [`RealmsServiceError`] for
//!   what fails and [`dto`] for what goes over the wire.
//! - [`availability`] decides whether Realms can be used at all (`RealmsAvailability`).
//! - [`fetcher`] keeps the main screen's lists fresh without threads in the GUI
//!   (`DataFetcher`, `RealmsDataFetcher`): the screen polls its subscriptions each tick.
//! - [`task`] holds the retry loops of the long-running screen tasks (`LongRunningTask`).
//! - [`transfer`] downloads and uploads worlds (`FileDownload`, `RealmsWorldUpload`), reporting
//!   progress through shared atomics and stopping on a [`Cancellation`].
//! - [`ping`] times the regions for `sendPingResults` (`Ping`).
//!
//! Every network call blocks; the GUI runs them on its own threads.

pub mod availability;
pub mod cancel;
pub mod client;
pub mod dto;
pub mod error;
pub mod fetcher;
pub mod http;
mod json;
pub mod message;
pub mod news;
pub mod ping;
pub mod task;
pub mod token_cache;
pub mod transfer;
pub mod unit;
mod url;

#[cfg(test)]
mod testing;

pub use availability::{AvailabilityResult, AvailabilityType, RealmsAvailability};
pub use cancel::Cancellation;
pub use client::{
    ClientVersion, CompatibleVersionResponse, Environment, RealmsClient, RealmsSession,
};
pub use error::{RealmsError, RealmsServiceError};
pub use fetcher::{
    DataFetcher, RealmsDataFetcher, RepeatedDelayStrategy, ServerListData, Subscribed, Task,
};
pub use http::{HttpTransport, UreqTransport};
pub use message::RealmsMessage;
pub use news::{RealmsNewsManager, RealmsPersistence};
pub use unit::Unit;
