//! GENERATED at build time from `wit/client/` (itself generated from
//! pumpkin-mod): edit the WIT there.

wasmtime::component::bindgen!({
    path: "wit/client",
    world: "mod-client:module/module",
    exports: { default: async | store | trappable },
    additional_derives: [PartialEq],
});

/// The same world for native modules, called on the `mods` thread one call at
/// a time; their imports reach [`HostState`](crate::runtime::state::HostState)
/// as a Wasm module's do.
pub(crate) mod native {
    pumpkin_mod_native::bindgen!({
        path: "wit/client",
        world: "mod-client:module/module",
        store_data: crate::runtime::state::HostState,
    });
}

pub(crate) use mod_client::channels::{channels, types as channel_types};
pub(crate) use mod_client::config::config;
pub(crate) use mod_client::gui::{clipboard, key_mappings, menu, panel, text, text_field, types};
pub(crate) use mod_client::items::{catalog, icons, stack};
pub(crate) use mod_client::loot::loot_tables;
pub(crate) use mod_client::mods::data;
pub(crate) use mod_client::module::events;
pub(crate) use mod_client::player::{actions, inventory};
pub(crate) use mod_client::recipes::{item_uses, registry};
pub(crate) use mod_client::trading::trades;
pub(crate) use mod_client::world_generation::ore_generation;
