//! Game data for client mods, laid out like the `mod-client` WIT tree:
//! where ores generate, what loot tables drop, what villagers trade, what
//! items do outside recipes. Each list is worked out from `pumpkin_data`
//! once, on first use.

pub mod loot;
pub mod recipes;
pub mod trading;
pub mod world_generation;
