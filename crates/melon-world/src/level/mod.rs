//! The chunks of a joined world (vanilla `ClientChunkCache`) and their meshes.

mod chunks;
mod edit;
mod light;
mod light_shape;
mod mesh_queue;
mod mesher;
mod query;
mod render;
mod settings;
#[cfg(test)]
mod test_util;

use crate::block_tint::TintSettings;
use crate::culling::occlusion::SectionPos;
use crate::dimension::Height;
use crate::terrain::SectionMesh;
use chunks::LoadedChunk;
use edit::sections_around;
use melon_core::math::ChunkMap;
use mesh_queue::MeshQueue;
pub use settings::ChunkBuilder;

/// A section's new terrain, for the game to upload in place of the old.
pub struct FinishedMesh {
    pub pos: SectionPos,
    pub mesh: SectionMesh,
    /// Built for the coming frame (the Chunk Builder's).
    pub sync: bool,
}

pub struct Level {
    chunks: ChunkMap<LoadedChunk>,
    /// The chunks that have had block entities or heads since they were
    /// loaded: what [`Self::block_entities`] and [`Self::heads`] walk,
    /// every frame, instead of every loaded chunk.
    furnished: Vec<(i32, i32)>,
    /// What needs meshing, and the workers meshing it.
    meshing: MeshQueue,
    /// Bumped whenever a mesh or a chunk changes, so the occlusion walk knows to run again.
    revision: u64,
    /// The dimension the chunks are of.
    height: Height,
    has_skylight: bool,
    /// How the dimension shades faces by direction, relative to the default.
    cardinal: [f32; 6],
    /// Biome colours and the blend radius, for the mesh workers.
    tints: TintSettings,
    /// `Level.getGameTime`, which the block entities made now remember.
    game_time: i64,
}

impl Default for Level {
    /// An overworld level with nothing in it.
    fn default() -> Self {
        Self {
            chunks: ChunkMap::default(),
            furnished: Vec::new(),
            meshing: MeshQueue::default(),
            revision: 0,
            height: Height::OVERWORLD,
            has_skylight: true,
            cardinal: [1.0; 6],
            tints: TintSettings::plains(),
            game_time: 0,
        }
    }
}

/// What F3 shows of the meshing (vanilla's `pC`/`pU`).
#[derive(Clone, Copy, Default)]
pub struct MeshStats {
    /// Sections waiting for a mesh whose chunk has its neighbours.
    pub waiting: usize,
    /// Section mesh jobs on the worker threads.
    pub in_flight: usize,
}

/// The chunks around `(x, z)`: the four sides, then the corners.
const AROUND: [(i32, i32); 8] = [
    (0, -1),
    (0, 1),
    (-1, 0),
    (1, 0),
    (-1, -1),
    (1, -1),
    (-1, 1),
    (1, 1),
];
