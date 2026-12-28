//! The world as the client knows it: chunks, blocks and their models, entities,
//! inventories, recipes, the player, and the meshes it all becomes, in the
//! formats the renderer draws ([`mesh`]); and its [`particle`]s.
//!
//! It draws nothing itself: the renderer reads what is here.

#[cfg(target_arch = "aarch64")]
pub mod aarch64;
pub mod atmosphere;
pub mod bed;
pub mod biome;
pub mod block;
pub mod block_entity;
pub mod block_models;
pub mod block_motion;
pub mod block_placement;
pub mod block_tint;
pub mod block_use;
pub mod border;
pub mod chunk;
pub mod clock;
pub mod clouds;
pub mod color_lerper;
pub mod colormap;
pub mod command_block;
pub mod creative_tabs;
pub mod culling;
pub mod data_api;
pub mod dimension;
pub mod end_flash;
pub mod entity;
pub mod fluid;
pub mod fog;
pub mod game_mode;
pub mod geometry;
pub mod glint;
pub mod head_profile;
pub mod hotbars;
pub mod inside_blocks;
pub mod inventory;
pub mod item_atlas;
pub mod item_model;
pub mod json_model;
pub mod level;
pub mod level_settings;
pub mod lightmap;
pub mod look;
pub mod map_color;
pub mod mesh;
pub mod mod_data;
pub mod model_part;
pub mod nibble_decode;
pub mod nibble_encode;
pub mod operator_block;
pub mod particle;
pub mod physics;
pub mod pick;
pub mod player;
pub mod projection;
pub mod recipes;
pub mod resource_cache;
pub mod scoreboard;
pub mod section;
pub mod section_decode;
pub mod shadow;
pub mod sign;
pub mod sky;
pub mod smooth_light;
pub mod sort_state;
pub mod spawner;
pub mod special_dates;
pub mod terrain;
pub mod texture_animation;
pub mod ticker;
pub mod translucent_quad;
pub mod transparency;
pub mod use_on;
pub mod waypoint;
pub mod weather;
#[cfg(target_arch = "x86_64")]
pub mod x86;

/// Exact float equality, as Java's `==`: `-0.0` equals `0.0`, NaN nothing.
pub(crate) fn same<T: PartialOrd + Copy>(a: T, b: T) -> bool {
    a.partial_cmp(&b) == Some(std::cmp::Ordering::Equal)
}
