//! Minimal client for Minecraft protocol 779 (MC 26.4.1), hand-rolled: the
//! login, the play session and what it hears, the server list ping and LAN
//! worlds; the [`dialog`]s servers describe; the integrated server
//! ([`singleplayer`]); and [`join`]ing either.

pub mod dialog;
pub mod friends;
pub mod join;
pub mod lan;
pub mod login;
pub mod play;
pub mod services;
pub mod singleplayer;
pub mod social;
pub mod status;

pub use login::{
    ClientInfo, Identity, JoinInfo, connect_and_join, join_lan_server, join_server, join_stream,
};
pub use melon_protocol::connection::Stream;
pub use play::{Session, Teleport, WorldEvent};

pub const PROTOCOL_VERSION: i32 = pumpkin_data::packet::CURRENT_MC_VERSION.protocol_version();
