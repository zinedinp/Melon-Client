//! Chunks the level's tests share.

use std::sync::Arc;

use crate::chunk::{Chunk, Section};
use crate::dimension::Height;

/// A nether column: 16 sections from Y 0, lit by block light only.
pub(super) fn nether_chunk(x: i32, z: i32) -> Chunk {
    let height = Height::NETHER;
    let sections: Vec<Arc<Section>> = (0..height.sections())
        .map(|_| Arc::new(Section::empty()))
        .collect();
    Chunk::from_shared(
        x,
        z,
        height,
        sections,
        vec![0; height.sections()],
        crate::biome::ChunkBiomes::uniform(0, height.sections()),
        crate::chunk::ChunkScan::default(),
    )
}
