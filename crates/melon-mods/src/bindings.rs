//! GENERATED at build time by `wasmtime::component::bindgen!` from
//! `wit/client/` (itself generated from pumpkin-mod): edit the WIT there.

wasmtime::component::bindgen!({
    path: [
        "wit/client/config",
        "wit/client/mods",
        "wit/client/items",
        "wit/client/gui",
        "wit/client/player",
        "wit/client/recipes",
        "wit/client/world-generation",
        "wit/client/loot",
        "wit/client/trading",
        "wit/client/module",
    ],
    world: "mod-client:module/module",
    exports: { default: async | store | trappable },
    additional_derives: [PartialEq],
});

pub(crate) use mod_client::config::config;
pub(crate) use mod_client::gui::{key_mappings, menu, panel, text, text_field, types};
pub(crate) use mod_client::items::{catalog, icons, stack};
pub(crate) use mod_client::loot::loot_tables;
pub(crate) use mod_client::mods::data;
pub(crate) use mod_client::module::events;
pub(crate) use mod_client::player::{actions, inventory};
pub(crate) use mod_client::recipes::{item_uses, registry};
pub(crate) use mod_client::trading::trades;
pub(crate) use mod_client::world_generation::ore_generation;
