//! The host side of `wit/client/`, one file per area as the WIT tree has it.
//! Calls run on the `mods` thread and only read snapshots or queue work.

pub(crate) mod channels;
pub(crate) mod config;
pub(crate) mod data;
pub(crate) mod gui;
pub(crate) mod items;
pub(crate) mod mods_data;
pub(crate) mod player;
pub(crate) mod recipes;

impl crate::bindings::events::Host for crate::runtime::state::HostState {}
