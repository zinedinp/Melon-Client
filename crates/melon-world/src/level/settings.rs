//! The video options and resources the meshes are built with.

use super::Level;
use crate::block_tint::TintSettings;

impl Level {
    /// Meshes every section again: the resource packs changed.
    pub fn remesh_all(&mut self) {
        self.meshing.remesh_all();
    }

    /// The "Smooth Lighting" option; changing it remeshes everything.
    pub fn set_smooth_lighting(&mut self, on: bool) {
        self.meshing.set_smooth_lighting(on);
    }

    /// The "See-Through Leaves" option; changing it remeshes everything.
    pub fn set_cutout_leaves(&mut self, on: bool) {
        self.meshing.set_cutout_leaves(on);
    }

    /// Translucent faces as the renderer's compact quads; changing it remeshes everything.
    /// What a shader pack asks of the meshes (`None`: no pack).
    pub fn set_pack_blocks(&mut self, blocks: Option<std::sync::Arc<crate::terrain::PackBlocks>>) {
        self.meshing.set_pack_blocks(blocks);
    }

    pub fn set_compact_translucent(&mut self, on: bool) {
        self.meshing.set_compact_translucent(on);
    }

    /// The "Chunk Builder" option.
    pub fn set_chunk_builder(&mut self, builder: ChunkBuilder) {
        self.meshing.set_chunk_builder(builder);
    }

    /// Colormaps, the biome registry and `Options.biomeBlendRadius`.
    pub fn set_tints(&mut self, tints: TintSettings) {
        self.meshing.set_biome_blend(tints.blend);
        self.tints = tints;
    }

    /// The biome colour `kind` faces get at a block, as the terrain's mesher picks it.
    #[must_use]
    pub fn tint_at(&self, kind: crate::block_tint::TintKind, pos: [i32; 3]) -> [u8; 3] {
        self.tints
            .sampler(|qx, qy, qz| self.biome_at(qx * 4, qy * 4, qz * 4).unwrap_or(0))
            .color(kind, pos)
    }

    /// The `BiomeManager` seed of a new level, before its chunks arrive.
    pub fn set_zoom_seed(&mut self, seed: i64) {
        self.tints.set_zoom_seed(seed);
    }

    /// `Options.biomeBlendRadius` only: remeshes when it changes.
    pub fn set_biome_blend(&mut self, radius: u8) {
        self.tints.blend = radius;
        self.meshing.set_biome_blend(radius);
    }
}

/// `PrioritizeChunkUpdates`, the "Chunk Builder".
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChunkBuilder {
    /// Threaded: never waited for.
    #[default]
    None = 0,
    /// Semi Blocking: the player's own edits.
    PlayerAffected = 1,
    /// Fully Blocking: also every change near the camera.
    Nearby = 2,
}

impl ChunkBuilder {
    /// `LEGACY_CODEC`'s `ByIdMap.continuous(..., WRAP)`.
    #[must_use]
    pub fn from_id(id: i64) -> Self {
        match id.rem_euclid(3) {
            1 => Self::PlayerAffected,
            2 => Self::Nearby,
            _ => Self::None,
        }
    }

    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Self::None => "options.prioritizeChunkUpdates.none",
            Self::PlayerAffected => "options.prioritizeChunkUpdates.byPlayer",
            Self::Nearby => "options.prioritizeChunkUpdates.nearby",
        }
    }

    #[must_use]
    pub fn tooltip(self) -> &'static str {
        match self {
            Self::None => "options.prioritizeChunkUpdates.none.tooltip",
            Self::PlayerAffected => "options.prioritizeChunkUpdates.byPlayer.tooltip",
            Self::Nearby => "options.prioritizeChunkUpdates.nearby.tooltip",
        }
    }
}

impl melon_core::cycle::Cycle for ChunkBuilder {
    const ALL: &'static [Self] = &[Self::None, Self::PlayerAffected, Self::Nearby];
}
