//! What the renderer takes from the level: new meshes and the occlusion walk.

use std::sync::Arc;

use glam::DVec3;

use super::{FinishedMesh, Level, MeshStats};
use crate::block_models::BlockModels;
use crate::culling::occlusion::{
    self, Column, OcclusionMask, SectionGrid, SectionPos, SectionState,
};
use crate::culling::visgraph::VisibilitySet;
use crate::fluid::FluidSprites;
use miraculix::cast::Cast;

impl Level {
    /// Builds the sections the Chunk Builder wants now and takes what the workers finished.
    pub fn mesh_pending(
        &mut self,
        models: &Arc<BlockModels>,
        fluids: FluidSprites,
        camera: DVec3,
    ) -> Vec<FinishedMesh> {
        let built = self.meshing.run(
            &self.chunks,
            (models, fluids),
            camera,
            self.height,
            self.cardinal,
            &self.tints,
        );
        let mut finished = Vec::with_capacity(built.len());
        for built in built {
            let (x, s, z) = built.pos;
            let Some(slot) = self
                .chunks
                .get_mut(&(x, z))
                .and_then(|loaded| loaded.visibility.get_mut(s.wrapping_as::<usize>()))
            else {
                continue;
            };
            *slot = built.mesh.visibility;
            self.revision += 1;
            finished.push(FinishedMesh {
                pos: built.pos,
                mesh: built.mesh,
                sync: built.sync,
            });
        }
        finished
    }

    /// For F3.
    #[must_use]
    pub fn mesh_stats(&self) -> MeshStats {
        self.meshing.stats()
    }

    /// For F3's chunk section status: a section of chunk `(x, z)` waits
    /// for a new mesh.
    #[must_use]
    pub fn column_pending(&self, column: (i32, i32)) -> bool {
        self.meshing.column_pending(column, self.height().1)
    }

    /// Changes whenever what the occlusion walk sees could have changed.
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The occlusion walk ([`occlusion::walk`]) from section `camera` out to the view distance.
    #[must_use]
    pub fn occlusion_job(
        &self,
        camera: SectionPos,
        view_distance: i32,
        eye: Option<occlusion::Eye>,
    ) -> occlusion::WalkJob {
        let (_, height) = self.height();
        let grid = SectionGrid::new(
            (camera.0, camera.2),
            view_distance,
            height,
            |x, z| match self.chunks.get(&(x, z)) {
                None => Column::Missing,
                Some(loaded) => Column::Sets(&loaded.visibility),
            },
        );
        occlusion::WalkJob::new(camera, height, view_distance, eye, grid)
    }

    /// [`Self::occlusion_job`], run here and now.
    #[must_use]
    pub fn occlusion_walk(
        &self,
        camera: SectionPos,
        view_distance: i32,
        eye: Option<occlusion::Eye>,
    ) -> OcclusionMask {
        self.occlusion_job(camera, view_distance, eye).run()
    }

    #[must_use]
    pub fn section_state(&self, (x, y, z): SectionPos) -> SectionState {
        let Some(loaded) = self.chunks.get(&(x, z)) else {
            return SectionState::Missing;
        };
        let visibility = loaded
            .visibility
            .get(y.wrapping_as::<usize>())
            .copied()
            .unwrap_or(VisibilitySet::ALL);
        SectionState::Loaded(visibility)
    }
}
