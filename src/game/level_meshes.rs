//! The level's terrain on the GPU (vanilla `LevelRenderer`'s section meshes).

use std::collections::{HashSet, VecDeque};

use glam::{DVec3, IVec3, Vec3};

use crate::game::cull_pool::CullPool;
use crate::render::ActiveRenderer;
use melon_core::math::{ChunkMap, SECTION_SIZE, radix, section_coord};
use melon_render::{
    ChunkDraw, IndexMeshId, MeshId, QuadMeshId, SectionCull, SectionDraw, SectionRecord,
    ShadowDraw, TerrainMesh, TranslucentId,
};
use melon_world::block::direction::Direction;
use melon_world::block_entity::BlockEntities;
use melon_world::block_models::BlockModels;
use melon_world::culling::Culler;
use melon_world::culling::occlusion::SectionPos;
use melon_world::dimension::Height;
use melon_world::level::{FinishedMesh, Level};
use melon_world::mesh::TerrainQuad;
use melon_world::mesh::WorldVertex;
use melon_world::terrain::{self, LayerMesh, PackBlocks, SectionMesh, SortState, TranslucentMesh};
use melon_world::translucent_quad::TranslucentQuad;
use miraculix::cast::Cast;

/// How many mesh bytes go to the GPU per frame at most.
const UPLOAD_BUDGET: usize = 16 << 20;
/// `Octree.isClose`'s 32 blocks.
const NEARBY_SECTIONS: i32 = 2;
/// Translucent quads sorted again per frame at most, nearest sections first.
const RESORT_BUDGET: usize = 32 << 10;
/// Sections per column the `u32` masks hold; ones above are not drawn (a level over 512 blocks tall).
const MASK_SECTIONS: usize = u32::BITS as usize;

/// Where section meshes go.
trait MeshSink {
    fn quads(&mut self, quads: &[TerrainQuad]) -> anyhow::Result<QuadMeshId>;
    fn vertices(&mut self, vertices: &[WorldVertex]) -> anyhow::Result<MeshId>;
    fn indices(&mut self, list: &[u32]) -> anyhow::Result<IndexMeshId>;
    /// Compact translucent quads ([`ActiveRenderer::upload_translucent`]).
    fn translucent(&mut self, quads: &[TranslucentQuad]) -> anyhow::Result<TranslucentId>;
    /// Frees a mesh, both lists of a sorted one.
    fn free(&mut self, mesh: TerrainMesh);
    fn free_indices(&mut self, list: IndexMeshId);
    /// The quad block `quads` lies in ([`ActiveRenderer::quad_block`]).
    fn quad_block(&self, quads: QuadMeshId) -> u16;
    /// Keeps a section's record for the GPU's expansion ([`ActiveRenderer::set_section_record`]).
    fn record(&mut self, slot: u32, record: &SectionRecord);
}

impl MeshSink for ActiveRenderer {
    fn quads(&mut self, quads: &[TerrainQuad]) -> anyhow::Result<QuadMeshId> {
        self.upload_quads(quads)
    }

    fn vertices(&mut self, vertices: &[WorldVertex]) -> anyhow::Result<MeshId> {
        self.upload_mesh(vertices)
    }

    fn indices(&mut self, list: &[u32]) -> anyhow::Result<IndexMeshId> {
        self.upload_indices(list)
    }

    fn translucent(&mut self, quads: &[TranslucentQuad]) -> anyhow::Result<TranslucentId> {
        self.upload_translucent(quads)
    }

    fn free(&mut self, mesh: TerrainMesh) {
        match mesh {
            TerrainMesh::Quads(id) => self.free_quads(id),
            TerrainMesh::Vertices(id) => self.free_mesh(id),
            TerrainMesh::Sorted { vertices, indices } => {
                self.free_mesh(vertices);
                self.free_indices(indices);
            }
            TerrainMesh::Compact { quads, order } => {
                self.free_translucent(quads);
                self.free_indices(order);
            }
        }
    }

    fn free_indices(&mut self, list: IndexMeshId) {
        ActiveRenderer::free_indices(self, list);
    }

    fn quad_block(&self, quads: QuadMeshId) -> u16 {
        ActiveRenderer::quad_block(self, quads).unwrap_or(0)
    }

    fn record(&mut self, slot: u32, record: &SectionRecord) {
        self.set_section_record(slot, record);
    }
}

/// Hands out fresh ids and keeps nothing.
struct Headless<F>(F);

impl<F: FnMut() -> usize> MeshSink for Headless<F> {
    fn quads(&mut self, _: &[TerrainQuad]) -> anyhow::Result<QuadMeshId> {
        Ok(QuadMeshId((self.0)()))
    }

    fn vertices(&mut self, _: &[WorldVertex]) -> anyhow::Result<MeshId> {
        Ok(MeshId((self.0)()))
    }

    fn indices(&mut self, _: &[u32]) -> anyhow::Result<IndexMeshId> {
        Ok(IndexMeshId((self.0)()))
    }

    fn translucent(&mut self, _: &[TranslucentQuad]) -> anyhow::Result<TranslucentId> {
        Ok(TranslucentId((self.0)()))
    }

    fn free(&mut self, _: TerrainMesh) {}

    fn free_indices(&mut self, _: IndexMeshId) {}

    fn quad_block(&self, _: QuadMeshId) -> u16 {
        0
    }

    fn record(&mut self, _: u32, _: &SectionRecord) {}
}

/// A section's solid or cutout quads on the GPU, by facing group.
struct QuadLayer {
    mesh: QuadMeshId,
    /// Where each facing group ends; they follow one another from 0, and a
    /// section has fewer than `u16::MAX` quads (six faces of 4096 blocks).
    ends: [u16; terrain::FACINGS],
    /// The quad block `mesh` lies in.
    block: u16,
}

impl QuadLayer {
    fn ends(&self) -> [u32; terrain::FACINGS] {
        self.ends.map(u32::from)
    }
}

/// Where a section's translucent faces are on the GPU.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TranslucentGpu {
    Vertices(MeshId),
    /// Compact quads ([`ActiveRenderer::compact_translucent`]), their list an order.
    Compact(TranslucentId),
}

/// A section's translucent faces on the GPU, and their centroids to sort
/// them again by.
struct Translucent {
    /// Uploaded once; a sort uploads only the index list (or order).
    mesh: TranslucentGpu,
    indices: IndexMeshId,
    order: SortState,
    /// `TranslucencyPointOfView`.
    view: IVec3,
    /// The camera's block when they were sorted.
    block: IVec3,
}

impl Translucent {
    /// Its meshes as the renderer names them.
    fn terrain_mesh(&self) -> TerrainMesh {
        match self.mesh {
            TranslucentGpu::Vertices(vertices) => TerrainMesh::Sorted {
                vertices,
                indices: self.indices,
            },
            TranslucentGpu::Compact(quads) => TerrainMesh::Compact {
                quads,
                order: self.indices,
            },
        }
    }

    /// Sorts the faces far to near from `eye` into `list`, an index list
    /// or an order as the mesh takes it.
    fn sort(&mut self, eye: glam::Vec3, list: &mut Vec<u32>) {
        match self.mesh {
            TranslucentGpu::Vertices(_) => self.order.sort(eye, list),
            TranslucentGpu::Compact(_) => self.order.sort_order(eye, list),
        }
    }
}

/// One section's meshes; `None` for a layer with nothing to draw. Every
/// section up to a column's top has one, so it stays small: the translucent
/// faces, which few sections have, are boxed.
#[derive(Default)]
struct SectionMeshes {
    solid: Option<QuadLayer>,
    cutout: Option<QuadLayer>,
    /// Lava vertices and their count.
    lava: Option<(MeshId, u32)>,
    translucent: Option<Box<Translucent>>,
}

impl SectionMeshes {
    /// Uploads every layer; on a failure frees what went up.
    fn upload(
        pos: SectionPos,
        built: SectionMesh,
        sink: &mut impl MeshSink,
    ) -> anyhow::Result<Self> {
        let mut out = Self::default();
        let result = out.fill(pos, built, sink);
        match result {
            Ok(()) => Ok(out),
            Err(e) => {
                out.free(sink);
                Err(e)
            }
        }
    }

    fn fill(
        &mut self,
        pos: SectionPos,
        built: SectionMesh,
        sink: &mut impl MeshSink,
    ) -> anyhow::Result<()> {
        let quads = |layer: LayerMesh, sink: &mut _| -> anyhow::Result<Option<QuadLayer>> {
            if layer.items.is_empty() {
                return Ok(None);
            }
            let mesh = MeshSink::quads(sink, &layer.items)?;
            Ok(Some(QuadLayer {
                mesh,
                ends: layer.groups.map(|group| {
                    u16::try_from(group.end)
                        .expect("fewer quads than six faces of a section's blocks")
                }),
                block: MeshSink::quad_block(sink, mesh),
            }))
        };
        self.solid = quads(built.solid, sink)?;
        self.cutout = quads(built.cutout, sink)?;
        if !built.lava.items.is_empty() {
            self.lava = Some((
                sink.vertices(&built.lava.items)?,
                built.lava.items.len().wrapping_as::<u32>(),
            ));
        }
        let mut faces = built.translucent;
        if !faces.is_empty() {
            if faces.indices.is_empty() {
                faces.sort(faces.order.sorted_from);
            }
            let TranslucentMesh {
                vertices,
                quads,
                indices,
                order,
            } = faces;
            let eye = order.sorted_from.as_dvec3() + terrain::section_corner(pos, built.base_y);
            let indices_id = sink.indices(&indices)?;
            let uploaded = if quads.is_empty() {
                sink.vertices(&vertices).map(TranslucentGpu::Vertices)
            } else {
                sink.translucent(&quads).map(TranslucentGpu::Compact)
            };
            // The faces and the list are on the GPU now: only the centroids stay.
            drop((vertices, quads, indices));
            let indices = indices_id;
            let mesh = match uploaded {
                Ok(mesh) => mesh,
                Err(e) => {
                    sink.free_indices(indices);
                    return Err(e);
                }
            };
            self.translucent = Some(Box::new(Translucent {
                mesh,
                indices,
                view: point_of_view(section_of_eye(eye, built.base_y), pos),
                block: eye.floor().as_ivec3(),
                order,
            }));
        }
        Ok(())
    }

    fn is_empty(&self) -> bool {
        self.solid.is_none()
            && self.cutout.is_none()
            && self.lava.is_none()
            && self.translucent.is_none()
    }

    fn free(self, sink: &mut impl MeshSink) {
        for layer in [self.solid, self.cutout].into_iter().flatten() {
            sink.free(TerrainMesh::Quads(layer.mesh));
        }
        if let Some((mesh, _)) = self.lava {
            sink.free(TerrainMesh::Vertices(mesh));
        }
        if let Some(translucent) = self.translucent {
            sink.free(translucent.terrain_mesh());
        }
    }
}

/// A section layer's quads as the culling pass reads them: the mesh and
/// where each facing group ends (they follow one another from 0).
#[derive(Clone, Copy)]
struct QuadRuns {
    mesh: u32,
    /// As [`QuadLayer::ends`] keeps them: half the bytes of `u32`s.
    ends: [u16; terrain::FACINGS],
    /// The quad block the mesh lies in.
    block: u16,
}

/// No mesh: the layer has nothing to draw.
const NO_MESH: u32 = u32::MAX;
/// In [`SectionDraws::translucent`]'s count: the mesh is compact quads.
const COMPACT: u32 = 1 << 31;

impl QuadRuns {
    const NONE: Self = Self {
        mesh: NO_MESH,
        ends: [0; terrain::FACINGS],
        block: 0,
    };

    fn of(layer: Option<&QuadLayer>) -> Self {
        layer.map_or(Self::NONE, |layer| Self {
            mesh: mesh_index(layer.mesh.0),
            ends: layer.ends,
            block: layer.block,
        })
    }

    fn ends(&self) -> [u32; terrain::FACINGS] {
        self.ends.map(u32::from)
    }
}

/// What drawing a section's solid and cutout quads reads of its
/// [`SectionMeshes`], in one cache line beside its neighbours: the culling
/// pass reads one line per section it draws. The rarer lava and translucent
/// faces are in [`ExtraDraws`].
#[derive(Clone, Copy)]
#[repr(align(64))]
struct SectionDraws {
    solid: QuadRuns,
    cutout: QuadRuns,
    /// Its occlusion culling slot ([`SectionCull::slot`]) while it has solid
    /// or cutout quads, [`NO_MESH`] otherwise.
    slot: u32,
    /// Whether its [`ExtraDraws`] has lava or translucent faces.
    extra: bool,
}

const _: () = assert!(size_of::<SectionDraws>() == 64);

impl Default for SectionDraws {
    fn default() -> Self {
        Self {
            solid: QuadRuns::NONE,
            cutout: QuadRuns::NONE,
            slot: NO_MESH,
            extra: false,
        }
    }
}

/// A section's lava and translucent faces, beside [`SectionDraws`] in a
/// block of their own: read only where [`SectionDraws::extra`] says so.
#[derive(Clone, Copy)]
struct ExtraDraws {
    /// Mesh and vertex count, [`NO_MESH`] for none.
    lava: (u32, u32),
    /// Mesh, index list and vertex count, [`NO_MESH`] for none; the count
    /// with [`COMPACT`] set for compact quads.
    translucent: (u32, u32, u32),
}

impl Default for ExtraDraws {
    fn default() -> Self {
        Self {
            lava: (NO_MESH, 0),
            translucent: (NO_MESH, NO_MESH, 0),
        }
    }
}

impl SectionDraws {
    fn of(meshes: &SectionMeshes) -> (Self, ExtraDraws) {
        let extra = ExtraDraws {
            lava: meshes
                .lava
                .map_or((NO_MESH, 0), |(mesh, count)| (mesh_index(mesh.0), count)),
            translucent: meshes
                .translucent
                .as_ref()
                .map_or((NO_MESH, NO_MESH, 0), |t| {
                    let vertices = t.order.quad_count().wrapping_as::<u32>() * 4;
                    let (mesh, count) = match t.mesh {
                        TranslucentGpu::Vertices(mesh) => (mesh.0, vertices),
                        TranslucentGpu::Compact(quads) => (quads.0, vertices | COMPACT),
                    };
                    (mesh_index(mesh), mesh_index(t.indices.0), count)
                }),
        };
        let draws = Self {
            solid: QuadRuns::of(meshes.solid.as_ref()),
            cutout: QuadRuns::of(meshes.cutout.as_ref()),
            slot: NO_MESH,
            extra: extra.lava.0 != NO_MESH || extra.translucent.0 != NO_MESH,
        };
        (draws, extra)
    }

    fn has_quads(&self) -> bool {
        self.solid.mesh != NO_MESH || self.cutout.mesh != NO_MESH
    }
}

/// Hands out [`SectionCull::slot`]s, the freed ones first. A slot handed
/// out again keeps its last section's visibility: that only decides which
/// culling phase draws the section first, never whether it is drawn.
#[derive(Default)]
struct Slots {
    /// One past the highest slot handed out.
    next: u32,
    free: Vec<u32>,
}

impl Slots {
    fn take(&mut self) -> u32 {
        self.free.pop().unwrap_or_else(|| {
            self.next += 1;
            self.next - 1
        })
    }

    fn give_back(&mut self, slot: u32) {
        if slot != NO_MESH {
            self.free.push(slot);
        }
    }
}

/// A mesh id as [`SectionDraws`] keeps it.
fn mesh_index(id: usize) -> u32 {
    debug_assert!(id < NO_MESH as usize);
    id.wrapping_as::<u32>()
}

/// The columns in one dense list, found by position through `index`: the
/// culling pass walks the list instead of a hash map's buckets. Their
/// [`SectionDraws`] lie in one block in the list's order, `stride` per
/// column, so that walk reads them front to back; their [`ExtraDraws`]
/// likewise, in a block of their own.
struct Columns {
    index: ChunkMap<u32>,
    keys: Vec<(i32, i32)>,
    list: Vec<Column>,
    draws: Vec<SectionDraws>,
    extras: Vec<ExtraDraws>,
    /// Sections per column: the level's, at most [`MASK_SECTIONS`].
    stride: usize,
}

impl Default for Columns {
    fn default() -> Self {
        Self {
            index: ChunkMap::default(),
            keys: Vec::new(),
            list: Vec::new(),
            draws: Vec::new(),
            extras: Vec::new(),
            stride: sections_of(Height::OVERWORLD),
        }
    }
}

/// Sections a column of `height` has room for in [`Columns::draws`].
fn sections_of(height: Height) -> usize {
    usize::try_from(height.height)
        .map_or(1, |blocks| {
            blocks.div_ceil(SECTION_SIZE.wrapping_as::<usize>())
        })
        .clamp(1, MASK_SECTIONS)
}

/// `old`, `old_stride` per column, with `stride` per column: cut off or
/// filled up with `T::default()`.
fn restride<T: Copy + Default>(
    old: &[T],
    old_stride: usize,
    stride: usize,
    columns: usize,
) -> Vec<T> {
    let mut out = Vec::with_capacity(columns * stride);
    for column in old.chunks(old_stride) {
        let kept = &column[..stride.min(column.len())];
        out.extend_from_slice(kept);
        out.resize(out.len() + stride - kept.len(), T::default());
    }
    out
}

impl Columns {
    #[cfg(test)]
    fn draws_mut(&mut self, key: (i32, i32)) -> Option<&mut [SectionDraws]> {
        let i = *self.index.get(&key)? as usize;
        Some(&mut self.draws[i * self.stride..(i + 1) * self.stride])
    }

    fn extras_mut(&mut self, key: (i32, i32)) -> Option<&mut [ExtraDraws]> {
        let i = *self.index.get(&key)? as usize;
        Some(&mut self.extras[i * self.stride..(i + 1) * self.stride])
    }

    /// The draws' room per column. Shrunk, the sections above lose their draws; only a
    /// level of another height does that, and it clears the meshes first.
    fn set_stride(&mut self, stride: usize) {
        if stride == self.stride {
            return;
        }
        let columns = self.list.len();
        self.draws = restride(&self.draws, self.stride, stride, columns);
        self.extras = restride(&self.extras, self.stride, stride, columns);
        self.stride = stride;
    }

    /// Each column's position, filled sections and draws, in the list's order.
    fn culled(&self) -> impl Iterator<Item = Culled<'_>> {
        culled(
            &self.keys,
            &self.list,
            (&self.draws, &self.extras),
            self.stride,
        )
    }

    /// [`Self::culled`] in runs of `per_run` columns, each with its first column's place.
    fn runs(
        &self,
        per_run: usize,
    ) -> impl Iterator<Item = (usize, impl Iterator<Item = Culled<'_>>)> {
        let stride = self.stride;
        let draws = self.draws.chunks(per_run * stride);
        let extras = self.extras.chunks(per_run * stride);
        self.keys
            .chunks(per_run)
            .zip(self.list.chunks(per_run))
            .zip(draws.zip(extras))
            .enumerate()
            .map(move |(run, ((keys, list), draws))| {
                (run * per_run, culled(keys, list, draws, stride))
            })
    }

    fn get(&self, key: (i32, i32)) -> Option<&Column> {
        self.index.get(&key).map(|&i| &self.list[i as usize])
    }

    fn get_mut(&mut self, key: (i32, i32)) -> Option<&mut Column> {
        self.index.get(&key).map(|&i| &mut self.list[i as usize])
    }

    fn entry(&mut self, key: (i32, i32)) -> (&mut Column, &mut [SectionDraws], &mut [ExtraDraws]) {
        let stride = self.stride;
        let i = *self.index.entry(key).or_insert_with(|| {
            self.keys.push(key);
            self.list.push(Column::default());
            self.draws
                .resize(self.draws.len() + stride, SectionDraws::default());
            self.extras
                .resize(self.extras.len() + stride, ExtraDraws::default());
            (self.list.len() - 1).wrapping_as::<u32>()
        }) as usize;
        let sections = i * stride..(i + 1) * stride;
        (
            &mut self.list[i],
            &mut self.draws[sections.clone()],
            &mut self.extras[sections],
        )
    }

    /// Takes column `key` out, handing `each` its draws first.
    fn remove(&mut self, key: (i32, i32), each: impl FnMut(&SectionDraws)) -> Option<Column> {
        let i = self.index.remove(&key)? as usize;
        let stride = self.stride;
        self.draws[i * stride..(i + 1) * stride]
            .iter()
            .for_each(each);
        // The last column's draws move into its place, as `swap_remove` moves the column.
        let last = self.list.len() - 1;
        if i != last {
            self.draws
                .copy_within(last * stride..(last + 1) * stride, i * stride);
            self.extras
                .copy_within(last * stride..(last + 1) * stride, i * stride);
        }
        self.draws.truncate(last * stride);
        self.extras.truncate(last * stride);
        let column = self.list.swap_remove(i);
        self.keys.swap_remove(i);
        if let Some(&moved) = self.keys.get(i) {
            self.index.insert(moved, i.wrapping_as::<u32>());
        }
        Some(column)
    }

    fn drain(&mut self) -> impl Iterator<Item = Column> + '_ {
        self.index.clear();
        self.keys.clear();
        self.draws.clear();
        self.extras.clear();
        self.list.drain(..)
    }

    fn iter(&self) -> impl Iterator<Item = ((i32, i32), &Column)> {
        self.keys.iter().copied().zip(&self.list)
    }

    /// Column `key`, looked for at `place` in the list first: a culled
    /// column's place saves the hash lookup while no column came or went
    /// since. Every frame, for every translucent section the last one drew.
    fn at(&self, key: (i32, i32), place: u32) -> Option<&Column> {
        let place = place as usize;
        if self.keys.get(place) == Some(&key) {
            return Some(&self.list[place]);
        }
        self.get(key)
    }
}

impl std::ops::Index<&(i32, i32)> for Columns {
    type Output = Column;
    fn index(&self, key: &(i32, i32)) -> &Column {
        self.get(*key).expect("no such column")
    }
}

/// A column as the culling pass reads it: position, filled sections, draws
/// and extra draws.
type Culled<'a> = ((i32, i32), u32, &'a [SectionDraws], &'a [ExtraDraws]);

/// Columns' positions, filled sections and draws, `stride` draws per column.
fn culled<'a>(
    keys: &'a [(i32, i32)],
    list: &'a [Column],
    (draws, extras): (&'a [SectionDraws], &'a [ExtraDraws]),
    stride: usize,
) -> impl Iterator<Item = Culled<'a>> {
    keys.iter()
        .copied()
        .zip(list)
        .zip(draws.chunks(stride).zip(extras.chunks(stride)))
        .map(|((key, column), (draws, extras))| (key, column.filled, draws, extras))
}

/// A chunk column's sections; their [`SectionDraws::of`] are in [`Columns::draws`].
#[derive(Default)]
struct Column {
    /// By section, bottom to top.
    sections: Vec<SectionMeshes>,
    /// Bit `y` set for each section with anything to draw.
    filled: u32,
    /// Bit `y` set for each section a mesh came for, empty or not.
    compiled: u32,
}

/// The section `eye` is in, `y` counted from the world's bottom `min_y`.
fn section_of_eye(eye: DVec3, min_y: i32) -> IVec3 {
    let block = eye.floor().as_ivec3();
    IVec3::new(
        section_coord(block.x),
        section_coord(block.y - min_y),
        section_coord(block.z),
    )
}

/// `TranslucencyPointOfView`.
fn point_of_view(camera: IVec3, (x, y, z): SectionPos) -> IVec3 {
    (camera - IVec3::new(x, y, z)).clamp(IVec3::NEG_ONE, IVec3::ONE)
}

/// This frame's section draws, per layer.
#[derive(Default)]
pub struct VisibleChunks {
    pub solid: Vec<ChunkDraw>,
    pub cutout: Vec<ChunkDraw>,
    pub translucent: Vec<ChunkDraw>,
    /// The solid and cutout quads for the GPU to expand, near to far,
    /// in place of `solid`'s and `cutout`'s quad meshes.
    pub sections: Vec<SectionDraw>,
    pub count: SectionCount,
    /// One past the highest [`SectionCull::slot`] in use.
    pub slots: u32,
}

pub struct LevelMeshes {
    /// The world's bottom, where section 0 starts.
    min_y: i32,
    columns: Columns,
    /// Built meshes over the upload budget, uploaded in order on the next frames.
    waiting: VecDeque<FinishedMesh>,
    /// Per run of columns, its draws with their distance, sorted before
    /// they go out; one run when culling on one thread.
    parts: Vec<CulledColumns>,
    merge: MergeDraws,
    cull_pool: CullPool,
    /// Last frame's draw lists, handed back by [`Self::recycle`] to be reused.
    spare_solid: Vec<ChunkDraw>,
    spare_cutout: Vec<ChunkDraw>,
    spare_translucent: Vec<ChunkDraw>,
    spare_sections: Vec<SectionDraw>,
    /// The shadow pass's lists, likewise.
    spare_shadow: ShadowDraw,
    /// The sections with translucent faces the last frame drew, each with
    /// its column's place in [`Columns::list`] then ([`Columns::at`]).
    seen_translucent: Vec<(SectionPos, u32)>,
    /// The sections' occlusion culling slots.
    slots: Slots,
    /// The index list a resort makes, reused.
    sort_list: Vec<u32>,
}

impl Default for LevelMeshes {
    fn default() -> Self {
        Self {
            min_y: Height::OVERWORLD.min_y,
            columns: Columns::default(),
            waiting: VecDeque::new(),
            parts: vec![CulledColumns::default()],
            merge: MergeDraws::default(),
            cull_pool: CullPool::new(),
            spare_solid: Vec::new(),
            spare_cutout: Vec::new(),
            spare_translucent: Vec::new(),
            spare_sections: Vec::new(),
            spare_shadow: ShadowDraw::default(),
            seen_translucent: Vec::new(),
            slots: Slots::default(),
            sort_list: Vec::new(),
        }
    }
}

impl LevelMeshes {
    /// The level's bottom (where its first section starts) and height.
    pub fn set_height(&mut self, height: Height) {
        self.min_y = height.min_y;
        self.columns.set_stride(sections_of(height));
        let drawn = MASK_SECTIONS.wrapping_as::<i32>() * SECTION_SIZE;
        if height.height > drawn {
            melon_base::warn!(
                "The level is {} blocks tall; blocks above its lowest {drawn} are not drawn",
                height.height
            );
        }
    }

    /// Uploads finished meshes in place of the sections' old ones.
    pub fn upload(&mut self, renderer: &mut ActiveRenderer, finished: Vec<FinishedMesh>) {
        self.upload_to(renderer, finished);
    }

    fn upload_to(&mut self, sink: &mut impl MeshSink, finished: Vec<FinishedMesh>) {
        if !finished.is_empty() && !self.waiting.is_empty() {
            let newer: melon_core::math::SectionSet =
                finished.iter().map(|mesh| mesh.pos).collect();
            self.waiting.retain(|waiting| !newer.contains(&waiting.pos));
        }
        for mesh in finished {
            if mesh.sync {
                self.install(sink, mesh);
            } else {
                self.waiting.push_back(mesh);
            }
        }
        let mut bytes = 0;
        while bytes < UPLOAD_BUDGET {
            let Some(mesh) = self.waiting.pop_front() else {
                break;
            };
            bytes += mesh.mesh.bytes();
            self.install(sink, mesh);
        }
    }

    /// Bit `y` set for each section of chunk `(x, z)` with anything to draw.
    #[must_use]
    pub fn filled_sections(&self, column: (i32, i32)) -> u32 {
        self.columns.get(column).map_or(0, |column| column.filled)
    }

    /// Whether a mesh was ever built for the section, drawn or not.
    #[must_use]
    pub fn section_compiled(&self, (x, y, z): SectionPos) -> bool {
        usize::try_from(y)
            .ok()
            .filter(|&y| y < MASK_SECTIONS)
            .is_some_and(|y| {
                self.columns
                    .get((x, z))
                    .is_some_and(|column| column.compiled & (1 << y) != 0)
            })
    }

    /// Whether the section has anything to draw
    /// (`SectionMesh.hasRenderableLayers`).
    #[must_use]
    pub fn section_filled(&self, (x, y, z): SectionPos) -> bool {
        usize::try_from(y)
            .ok()
            .filter(|&y| y < MASK_SECTIONS)
            .is_some_and(|y| {
                self.columns
                    .get((x, z))
                    .is_some_and(|column| column.filled & (1 << y) != 0)
            })
    }

    /// Each chunk column with something to draw and which of its sections
    /// do (bit per section): what [`Self::visible_sections`] culls, a
    /// column's box first, then its sections.
    pub fn filled_columns(&self) -> impl Iterator<Item = ((i32, i32), u32)> + '_ {
        self.columns
            .iter()
            .filter(|(_, c)| c.filled != 0)
            .map(|(pos, c)| (pos, c.filled))
    }

    /// Puts a built section in place of its old meshes.
    fn install(&mut self, sink: &mut impl MeshSink, finished: FinishedMesh) {
        let FinishedMesh { pos, mesh, .. } = finished;
        let Ok(y) = usize::try_from(pos.1) else {
            return;
        };
        if y >= self.columns.stride {
            return;
        }
        let meshes = match SectionMeshes::upload(pos, mesh, sink) {
            Ok(meshes) => meshes,
            Err(e) => {
                melon_base::warn!("Section mesh not uploaded: {e:#}");
                SectionMeshes::default()
            }
        };
        let (column, column_draws, column_extras) = self.columns.entry((pos.0, pos.2));
        if column.sections.len() <= y {
            // Exactly as many as the column has so far: it grows a section
            // at a time while it meshes, then stays.
            column.sections.reserve_exact(y + 1 - column.sections.len());
            column.sections.resize_with(y + 1, SectionMeshes::default);
        }
        let old_slot = column_draws[y].slot;
        let (mut draws, extra) = SectionDraws::of(&meshes);
        if draws.has_quads() {
            draws.slot = if old_slot == NO_MESH {
                self.slots.take()
            } else {
                old_slot
            };
            let layer = |layer: &Option<QuadLayer>| layer.as_ref().map(|l| (l.mesh, l.ends()));
            sink.record(
                draws.slot,
                &SectionRecord {
                    origin: IVec3::new(pos.0 * SECTION_SIZE, self.min_y, pos.2 * SECTION_SIZE),
                    bottom: y.wrapping_as::<i32>() * SECTION_SIZE,
                    layers: [layer(&meshes.solid), layer(&meshes.cutout)],
                },
            );
        } else {
            self.slots.give_back(old_slot);
        }
        column_draws[y] = draws;
        column_extras[y] = extra;
        column.compiled |= 1 << y;
        if meshes.is_empty() {
            column.filled &= !(1 << y);
        } else {
            column.filled |= 1 << y;
        }
        std::mem::replace(&mut column.sections[y], meshes).free(sink);
    }

    /// Takes a section's meshes without a GPU, `ids` handing out an id for each.
    pub fn insert_headless(&mut self, mesh: FinishedMesh, ids: impl FnMut() -> usize) {
        self.install(&mut Headless(ids), mesh);
    }

    /// A chunk was unloaded or replaced: its meshes go.
    pub fn remove(&mut self, renderer: &mut ActiveRenderer, key: (i32, i32)) {
        self.waiting
            .retain(|waiting| (waiting.pos.0, waiting.pos.2) != key);
        let slots = &mut self.slots;
        if let Some(column) = self
            .columns
            .remove(key, |draws| slots.give_back(draws.slot))
        {
            for section in column.sections {
                section.free(renderer);
            }
        }
    }

    /// Frees every mesh. Call when leaving the world.
    pub fn clear(&mut self, renderer: &mut ActiveRenderer) {
        self.waiting.clear();
        self.seen_translucent.clear();
        self.slots = Slots::default();
        for column in self.columns.drain() {
            for section in column.sections {
                section.free(renderer);
            }
        }
    }

    /// Sorts the translucent faces of sections the camera now sees from elsewhere.
    pub fn resort(&mut self, renderer: &mut ActiveRenderer, eye: DVec3) {
        self.resort_with(renderer, eye);
    }

    fn resort_with(&mut self, sink: &mut impl MeshSink, eye: DVec3) {
        let block = eye.floor().as_ivec3();
        let seen = std::mem::take(&mut self.seen_translucent);
        let camera = section_of_eye(eye, self.min_y);
        let mut due = Vec::new();
        let mut queued = HashSet::new();
        for &(pos, place) in &seen {
            if self.due_to_resort(pos, place, eye, camera, block, true) {
                queued.insert(pos);
                let offset = IVec3::new(pos.0, pos.1, pos.2) - camera;
                let nearby = offset.abs().max_element() <= NEARBY_SECTIONS;
                due.push((offset.length_squared(), pos, nearby));
            }
        }
        for dx in -NEARBY_SECTIONS..=NEARBY_SECTIONS {
            for dy in -NEARBY_SECTIONS..=NEARBY_SECTIONS {
                for dz in -NEARBY_SECTIONS..=NEARBY_SECTIONS {
                    let pos = (camera.x + dx, camera.y + dy, camera.z + dz);
                    if queued.contains(&pos) {
                        continue;
                    }
                    if self.due_to_resort(pos, u32::MAX, eye, camera, block, false) {
                        queued.insert(pos);
                        due.push((IVec3::new(dx, dy, dz).length_squared(), pos, true));
                    }
                }
            }
        }
        due.sort_unstable_by_key(|&(distance, ..)| distance);
        let mut quads = 0;
        for (_, pos, nearby) in due {
            if nearby || quads < RESORT_BUDGET {
                quads += self.resort_section(sink, pos, eye, camera);
            }
        }
        self.seen_translucent = seen;
    }

    /// Vanilla's block and point-of-view tests when `from_seen`, plus a face
    /// check. `place`: where its column was in the list, if known.
    fn due_to_resort(
        &self,
        pos: SectionPos,
        place: u32,
        eye: DVec3,
        camera: IVec3,
        block: IVec3,
        from_seen: bool,
    ) -> bool {
        let Some(translucent) = self
            .columns
            .at((pos.0, pos.2), place)
            .and_then(|column| column.sections.get(pos.1.wrapping_as::<usize>()))
            .and_then(|section| section.translucent.as_deref())
        else {
            return false;
        };
        if translucent
            .order
            .camera_crossed_a_face(terrain::sort_eye(eye, pos, self.min_y))
        {
            return true;
        }
        if !from_seen {
            return false;
        }
        let view = point_of_view(camera, pos);
        let offset = IVec3::new(pos.0, pos.1, pos.2) - camera;
        let nearby = offset.abs().max_element() <= NEARBY_SECTIONS;
        let moved = block.cmpne(translucent.block);
        let lined_up = (0..3).any(|axis| moved.test(axis) && view[axis] == 0);
        view != translucent.view || (moved.any() && nearby) || lined_up
    }

    fn translucent_mut(&mut self, (x, y, z): SectionPos) -> Option<&mut Translucent> {
        self.columns
            .get_mut((x, z))
            .and_then(|column| column.sections.get_mut(y.wrapping_as::<usize>()))
            .and_then(|section| section.translucent.as_deref_mut())
    }

    /// Sorts one section's translucent faces from `eye` and uploads their
    /// index list; how many quads that sorted.
    fn resort_section(
        &mut self,
        sink: &mut impl MeshSink,
        pos: SectionPos,
        eye: DVec3,
        camera: IVec3,
    ) -> usize {
        let min_y = self.min_y;
        let mut list = std::mem::take(&mut self.sort_list);
        let Some(translucent) = self.translucent_mut(pos) else {
            self.sort_list = list;
            return 0;
        };
        translucent.sort(terrain::sort_eye(eye, pos, min_y), &mut list);
        translucent.view = point_of_view(camera, pos);
        translucent.block = eye.floor().as_ivec3();
        let uploaded = sink.indices(&list);
        self.sort_list = list;
        let Some(translucent) = self.translucent_mut(pos) else {
            return 0;
        };
        match uploaded {
            Ok(indices) => {
                sink.free_indices(std::mem::replace(&mut translucent.indices, indices));
            }
            Err(e) => melon_base::warn!("Translucent mesh not resorted: {e:#}"),
        }
        let (quads, indices) = (
            translucent.order.quad_count(),
            mesh_index(translucent.indices.0),
        );
        if let Some(extra) = self
            .columns
            .extras_mut((pos.0, pos.2))
            .and_then(|extras| extras.get_mut(pos.1.wrapping_as::<usize>()))
        {
            extra.translucent.1 = indices;
        }
        quads
    }

    /// The parts of meshes `culler` lets through, near to far per layer;
    /// past `PARALLEL_CULL_COLUMNS` the columns are split across
    /// `CullPool`'s threads and merged in the order one thread finds them.
    /// With `expand`, the solid and cutout quads go to
    /// [`VisibleChunks::sections`] for the GPU to expand
    /// ([`ActiveRenderer::expands_terrain`]).
    pub fn visible_sections(&mut self, culler: &Culler, expand: bool) -> VisibleChunks {
        let eye = culler.eye();
        let mut visible = VisibleChunks {
            solid: std::mem::take(&mut self.spare_solid),
            cutout: std::mem::take(&mut self.spare_cutout),
            translucent: std::mem::take(&mut self.spare_translucent),
            sections: std::mem::take(&mut self.spare_sections),
            count: SectionCount::default(),
            slots: self.slots.next,
        };
        visible.solid.clear();
        visible.cutout.clear();
        visible.translucent.clear();
        visible.sections.clear();
        self.seen_translucent.clear();
        let min_y = self.min_y;
        let vertical = |group: usize| {
            (0..32).fold(0u32, |mask, y| {
                mask | u32::from(faces_camera(group, DVec3::ZERO, y, eye, min_y)) << y
            })
        };
        let frame = CullFrame {
            culler,
            cull: culler.section_cull(),
            eye,
            min_y,
            up: vertical(Direction::Up.index()),
            down: vertical(Direction::Down.index()),
            expand,
            all_faces: false,
        };
        let columns = &self.columns;
        let helpers = cull_helpers(&mut self.cull_pool, columns.list.len());
        if helpers == 0 {
            let part = &mut self.parts[0];
            cull_columns(columns.culled(), 0, &frame, part);
            visible.count.total = part.total;
            visible.count.drawn = part.drawn;
            let (vertices, draws) = part.counts();
            visible.count.vertices += vertices;
            visible.count.draws += draws;
            self.seen_translucent.append(&mut part.seen_translucent);
            part.solid.drain_sorted_into(&mut visible.solid);
            part.cutout.drain_sorted_into(&mut visible.cutout);
            part.translucent.drain_sorted_into(&mut visible.translucent);
            part.sections.drain_sorted_into(&mut visible.sections);
            part.total = 0;
            part.drawn = 0;
            return visible;
        }
        // Columns in runs of one size, taken in turn by the helpers and this
        // thread; each run's draws are its own until they are merged in run
        // order, so the lists come out as the loop above makes them.
        let runs = (helpers + 1) * CULL_RUNS_PER_THREAD;
        let per_run = columns.list.len().div_ceil(runs);
        self.parts.resize_with(runs, CulledColumns::default);
        {
            let work = std::sync::Mutex::new(columns.runs(per_run).zip(self.parts.iter_mut()));
            let take = || {
                loop {
                    let next = work
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .next();
                    let Some(((first, run), part)) = next else {
                        break;
                    };
                    cull_columns(run, first, &frame, part);
                }
            };
            self.cull_pool.run(&take);
        }
        let parts = &mut self.parts[..];
        for part in parts.iter_mut() {
            visible.count.total += part.total;
            visible.count.drawn += part.drawn;
            let (vertices, draws) = part.counts();
            visible.count.vertices += vertices;
            visible.count.draws += draws;
            self.seen_translucent.append(&mut part.seen_translucent);
            part.total = 0;
            part.drawn = 0;
        }
        let merge = &mut self.merge;
        merge.drain_sorted_into(parts, |part| &mut part.solid, &mut visible.solid);
        merge.drain_sorted_into(parts, |part| &mut part.cutout, &mut visible.cutout);
        merge.drain_sorted_into(
            parts,
            |part| &mut part.translucent,
            &mut visible.translucent,
        );
        merge.drain_sorted_into(parts, |part| &mut part.sections, &mut visible.sections);
        visible
    }

    /// Gets the culling's helpers onto a core ahead of [`Self::visible_sections`]: waking one
    /// takes tens of µs.
    pub fn wake_cull_helpers(&mut self) {
        if cull_helpers(&mut self.cull_pool, self.columns.list.len()) > 0 {
            self.cull_pool.wake();
        }
    }

    /// The sections `culler` (a shader pack's shadow camera's) lets
    /// through, every face of them and one draw per run: what the shadow
    /// pass draws. On this thread; the order is the eye's, near to far.
    pub fn shadow_sections(&mut self, culler: &Culler) -> ShadowDraw {
        let mut out = std::mem::take(&mut self.spare_shadow);
        out.chunks.clear();
        out.cutout.clear();
        out.translucent.clear();
        out.entities.clear();
        let frame = CullFrame {
            culler,
            cull: culler.section_cull(),
            eye: culler.eye(),
            min_y: self.min_y,
            up: u32::MAX,
            down: u32::MAX,
            expand: false,
            all_faces: true,
        };
        let columns = &self.columns;
        let part = &mut self.parts[0];
        cull_columns(columns.culled(), 0, &frame, part);
        part.total = 0;
        part.drawn = 0;
        part.seen_translucent.clear();
        part.solid.drain_sorted_into(&mut out.chunks);
        part.cutout.drain_sorted_into(&mut out.cutout);
        part.translucent.drain_sorted_into(&mut out.translucent);
        out
    }

    /// Takes back the lists [`Self::shadow_sections`] handed out.
    pub fn recycle_shadow(&mut self, shadow: ShadowDraw) {
        self.spare_shadow = shadow;
    }

    /// Takes back the draw lists [`Self::visible_sections`] handed out, to reuse them.
    pub fn recycle(
        &mut self,
        (solid, cutout, translucent): (Vec<ChunkDraw>, Vec<ChunkDraw>, Vec<ChunkDraw>),
        sections: Vec<SectionDraw>,
    ) {
        self.spare_solid = solid;
        self.spare_cutout = cutout;
        self.spare_translucent = translucent;
        self.spare_sections = sections;
    }
}

/// Column runs per culling thread: more runs than threads, so a thread
/// that drew a light run takes another while the others finish.
const CULL_RUNS_PER_THREAD: usize = 4;
/// Fewer columns than this are culled on the frame's thread alone: waking
/// the helpers would cost more than they save.
const PARALLEL_CULL_COLUMNS: usize = 1024;

/// Helpers to cull `columns` with: none below [`PARALLEL_CULL_COLUMNS`].
fn cull_helpers(pool: &mut CullPool, columns: usize) -> usize {
    if columns < PARALLEL_CULL_COLUMNS {
        0
    } else {
        pool.helpers()
    }
}

/// What every thread of one frame's section culling reads.
struct CullFrame<'a> {
    culler: &'a Culler<'a>,
    cull: melon_world::culling::section_cull::SectionCull,
    eye: DVec3,
    min_y: i32,
    /// Bit per section height: whether its up (down) faces can face the eye.
    up: u32,
    down: u32,
    /// Whether the quads go out as [`SectionDraw`]s.
    expand: bool,
    /// Every face drawn, whichever way it faces (the shadow pass).
    all_faces: bool,
}

/// One run of columns' share of [`LevelMeshes::visible_sections`].
#[derive(Default)]
struct CulledColumns {
    solid: SortedDraws<ChunkDraw>,
    cutout: SortedDraws<ChunkDraw>,
    translucent: SortedDraws<ChunkDraw>,
    sections: SortedDraws<SectionDraw>,
    seen_translucent: Vec<(SectionPos, u32)>,
    /// Filled sections, and those drawn, for F3.
    total: usize,
    drawn: usize,
}

impl CulledColumns {
    /// The vertices and draws of every list, for F3.
    fn counts(&self) -> (usize, usize) {
        let lists = [
            self.solid.counts(),
            self.cutout.counts(),
            self.translucent.counts(),
            self.sections.counts(),
        ];
        lists.iter().fold((0, 0), |(v, d), &(vertices, draws)| {
            (v + vertices, d + draws)
        })
    }
}

/// The draws of `columns` that `frame` lets through, into `out`.
fn cull_columns<'c>(
    columns: impl Iterator<Item = Culled<'c>>,
    first: usize,
    frame: &CullFrame<'_>,
    out: &mut CulledColumns,
) {
    let min_y = frame.min_y;
    for (place, ((cx, cz), filled, draws, extras)) in (first..).zip(columns) {
        if filled == 0 {
            continue;
        }
        out.total += filled.count_ones() as usize;
        let in_view = frame
            .culler
            .reached_of((cx, cz), frame.cull.column((cx, cz)) & filled);
        if in_view == 0 {
            continue;
        }
        let (x, z) = (f64::from(cx * SECTION_SIZE), f64::from(cz * SECTION_SIZE));
        let origin = DVec3::new(x, 0.0, z);
        // Bit per facing group: whether some face of it can face the eye.
        let sides = if frame.all_faces {
            (1 << terrain::FACINGS) - 1
        } else {
            (0..terrain::FACINGS).fold(0u32, |mask, group| {
                mask | u32::from(faces_camera(group, origin, 0, frame.eye, min_y)) << group
            })
        };
        let mut rest = in_view;
        while rest != 0 {
            let y = rest.trailing_zeros();
            rest &= rest - 1;
            let Some(section) = draws.get(y as usize) else {
                continue;
            };
            let extra = section.extra.then(|| &extras[y as usize]);
            push_section(out, frame, (section, extra), ((cx, cz), y, place), sides);
        }
    }
}

/// Section `y` of column `(cx, cz)`'s draws (at `place` in the list), its
/// faces in `sides` facing the eye: the solid and cutout quads, the lava
/// and the translucent.
#[inline]
fn push_section(
    out: &mut CulledColumns,
    frame: &CullFrame<'_>,
    (section, extra): (&SectionDraws, Option<&ExtraDraws>),
    ((cx, cz), y, place): ((i32, i32), u32, usize),
    sides: u32,
) {
    let min_y = frame.min_y;
    let (x, z) = (f64::from(cx * SECTION_SIZE), f64::from(cz * SECTION_SIZE));
    let bottom = |y: u32| f64::from(min_y + y.wrapping_as::<i32>() * SECTION_SIZE);
    let vertical = 1 << Direction::Up.index() | 1 << Direction::Down.index();
    let corner = (cx * SECTION_SIZE, cz * SECTION_SIZE);
    let quads_origin = IVec3::new(corner.0, min_y, corner.1);
    // Lava and translucent vertices count from the section's corner.
    let vertices_origin = IVec3::new(
        corner.0,
        min_y + y.wrapping_as::<i32>() * SECTION_SIZE,
        corner.1,
    );
    out.drawn += 1;
    let center = DVec3::new(x + 8.0, bottom(y) + 8.0, z + 8.0);
    let distance = center.distance_squared(frame.eye).nearest_as::<f32>();
    let shown = sides & !vertical
        | (frame.up >> y & 1) << Direction::Up.index()
        | (frame.down >> y & 1) << Direction::Down.index();
    for (cutout, layer, list) in [
        (false, &section.solid, &mut out.solid),
        (true, &section.cutout, &mut out.cutout),
    ] {
        if layer.mesh == NO_MESH {
            continue;
        }
        if frame.expand {
            let (draws, quads) = melon_render::cull::expand::layer_draws(&layer.ends(), shown);
            if draws > 0 {
                let draw = SectionDraw::new(
                    section.slot,
                    cutout,
                    shown,
                    layer.block,
                    draws.wrapping_as::<u16>(),
                );
                let counts = (quads as usize * 4, draws as usize);
                out.sections.push(distance, draw, counts);
            }
            continue;
        }
        let mesh = TerrainMesh::Quads(QuadMeshId(layer.mesh as usize));
        let cull = Some(SectionCull {
            slot: section.slot,
            bottom: y.wrapping_as::<i32>() * SECTION_SIZE,
        });
        melon_render::cull::expand::layer_runs(&layer.ends(), shown, |first, end| {
            let draw = ChunkDraw {
                mesh,
                origin: quads_origin,
                range: (first..end).into(),
                cull,
            };
            list.push(distance, draw, (draw.vertex_count(), 1));
        });
    }
    let Some(extra) = extra else {
        return;
    };
    let (lava, count) = extra.lava;
    if lava != NO_MESH {
        let draw = ChunkDraw {
            mesh: TerrainMesh::Vertices(MeshId(lava as usize)),
            origin: vertices_origin,
            range: (0..count).into(),
            cull: None,
        };
        out.solid.push(distance, draw, (draw.vertex_count(), 1));
    }
    let (mesh, indices, count) = extra.translucent;
    if mesh != NO_MESH {
        out.seen_translucent
            .push(((cx, y.wrapping_as::<i32>(), cz), place.wrapping_as::<u32>()));
        let (mesh, range) = if count & COMPACT == 0 {
            let vertices = MeshId(mesh as usize);
            let indices = IndexMeshId(indices as usize);
            (TerrainMesh::Sorted { vertices, indices }, 0..count)
        } else {
            let quads = TranslucentId(mesh as usize);
            let order = IndexMeshId(indices as usize);
            (
                TerrainMesh::Compact { quads, order },
                0..(count & !COMPACT) / 4,
            )
        };
        let draw = ChunkDraw {
            mesh,
            origin: vertices_origin,
            range: range.into(),
            cull: None,
        };
        out.translucent
            .push_far_first(distance, draw, (draw.vertex_count(), 1));
    }
}

/// Sorts several [`SortedDraws`] into one list, as if one had taken all
/// their draws in turn: the run index in each key counts on across them.
#[derive(Default)]
struct MergeDraws {
    keys: Vec<u64>,
    scratch: Vec<u64>,
    /// Per run, its part and its draws there.
    runs: Vec<(u32, u32, u32)>,
}

impl MergeDraws {
    /// Appends the draws of `layer` of every part to `out` in key order and empties them.
    fn drain_sorted_into<T: Copy>(
        &mut self,
        parts: &mut [CulledColumns],
        layer: impl Fn(&mut CulledColumns) -> &mut SortedDraws<T>,
        out: &mut Vec<T>,
    ) {
        self.keys.clear();
        self.runs.clear();
        let mut total = 0;
        for (index, part) in parts.iter_mut().enumerate() {
            let sorted = layer(part);
            total += sorted.draws.len();
            let first = self.runs.len() as u64;
            for (run, &start) in sorted.starts.iter().enumerate() {
                let end = sorted
                    .starts
                    .get(run + 1)
                    .map_or(sorted.draws.len().wrapping_as::<u32>(), |&end| end);
                self.runs.push((index.wrapping_as::<u32>(), start, end));
            }
            self.keys.extend(
                sorted
                    .keys
                    .iter()
                    .map(|&key| (key & !0xFFFF_FFFF) | ((key & 0xFFFF_FFFF) + first)),
            );
        }
        radix::sort(&mut self.keys, &mut self.scratch);
        out.reserve(total);
        for &key in &self.keys {
            let (part, start, end) = self.runs[(key & 0xFFFF_FFFF) as usize];
            out.extend_from_slice(
                &layer(&mut parts[part as usize]).draws[start as usize..end as usize],
            );
        }
        for part in parts {
            layer(part).clear();
        }
    }
}

/// One layer's draws in the order culling found them, sorted by distance
/// as a stable sort would. Draws pushed one after another at the same
/// distance (a section's) are one run with one sort key ([`draw_key`]):
/// sorting the runs' 8-byte keys and copying each run whole moves far fewer
/// bytes than sorting the draws, and reads them in order.
struct SortedDraws<T> {
    draws: Vec<T>,
    /// Per run, its key; the low half counts the runs.
    keys: Vec<u64>,
    /// Per run, where its draws start.
    starts: Vec<u32>,
    /// The draws' vertices and draw calls, for F3.
    vertices: usize,
    calls: usize,
    /// [`radix::sort`]'s second buffer.
    scratch: Vec<u64>,
}

impl<T> Default for SortedDraws<T> {
    fn default() -> Self {
        Self {
            draws: Vec::new(),
            keys: Vec::new(),
            starts: Vec::new(),
            vertices: 0,
            calls: 0,
            scratch: Vec::new(),
        }
    }
}

impl<T: Copy> SortedDraws<T> {
    /// Adds `draw`, `distance` (squared) from the eye, near ones first;
    /// it shades `counts.0` vertices in `counts.1` draw calls.
    fn push(&mut self, distance: f32, draw: T, counts: (usize, usize)) {
        self.push_keyed(draw_key(distance, self.keys.len()), draw, counts);
    }

    /// Adds `draw`, far ones first: translucent faces blend back to front.
    fn push_far_first(&mut self, distance: f32, draw: T, counts: (usize, usize)) {
        self.push_keyed(draw_key(distance, self.keys.len()) ^ !0 << 32, draw, counts);
    }

    /// Adds `draw` to the last run if `key` sorts it with it, else to a new run.
    fn push_keyed(&mut self, key: u64, draw: T, (vertices, calls): (usize, usize)) {
        if self.keys.last().is_none_or(|&last| last >> 32 != key >> 32) {
            self.keys.push(key);
            self.starts.push(self.draws.len().wrapping_as::<u32>());
        }
        self.vertices += vertices;
        self.calls += calls;
        self.draws.push(draw);
    }

    /// The vertices and draw calls pushed since the last clear.
    fn counts(&self) -> (usize, usize) {
        (self.vertices, self.calls)
    }

    fn clear(&mut self) {
        self.draws.clear();
        self.keys.clear();
        self.starts.clear();
        self.vertices = 0;
        self.calls = 0;
    }

    /// Appends the draws to `out` in key order and empties `self`.
    fn drain_sorted_into(&mut self, out: &mut Vec<T>) {
        radix::sort(&mut self.keys, &mut self.scratch);
        out.reserve(self.draws.len());
        for &key in &self.keys {
            let run = (key & 0xFFFF_FFFF) as usize;
            let start = self.starts[run] as usize;
            let end = self
                .starts
                .get(run + 1)
                .map_or(self.draws.len(), |&end| end as usize);
            out.extend_from_slice(&self.draws[start..end]);
        }
        self.clear();
    }
}

/// A draw's place in the near-to-far order, as one integer: the squared
/// distance's bits on top (a non-negative float orders like its bits),
/// then where the draw was found, which also tells the draw apart.
fn draw_key(distance: f32, index: usize) -> u64 {
    u64::from(distance.max(0.0).to_bits()) << 32 | index as u64 & 0xFFFF_FFFF
}

/// What the culling let through this frame, for F3's `C:` and `V:` lines.
#[derive(Clone, Copy, Default)]
pub struct SectionCount {
    pub drawn: usize,
    pub total: usize,
    /// Terrain vertices and draw calls this frame, all layers.
    pub vertices: usize,
    pub draws: usize,
}

/// Whether some face of facing group `group` in section `y` of the chunk at `origin` can face
/// `eye`: whether `eye` lies past the plane along the group's normal through the section's
/// corner nearest it. The diagonals' box is a block wider: a plant's offset moves it out of
/// its block.
fn faces_camera(group: usize, origin: DVec3, y: usize, eye: DVec3, min_y: i32) -> bool {
    let Some(&[x, y_step, z]) = terrain::GROUP_NORMALS.get(group) else {
        return true;
    };
    let margin = if group < Direction::ALL.len() {
        0.0
    } else {
        1.0
    };
    let size = f64::from(SECTION_SIZE);
    let min = DVec3::new(
        origin.x,
        f64::from(min_y + y.wrapping_as::<i32>() * SECTION_SIZE),
        origin.z,
    ) - margin;
    let max = min + (size + 2.0 * margin);
    let normal = DVec3::new(f64::from(x), f64::from(y_step), f64::from(z));
    let nearest = (normal * min).min(normal * max);
    normal.dot(eye) > nearest.x + nearest.y + nearest.z
}

/// A vertex list on the GPU, uploaded again only when it changed.
#[derive(Default)]
struct ChangingMesh {
    mesh: Option<MeshId>,
    /// What `mesh` holds.
    uploaded: Vec<WorldVertex>,
    /// The latest build, kept between builds for its allocation.
    building: Vec<WorldVertex>,
}

impl ChangingMesh {
    /// Builds the vertices with `build` and uploads them if they differ from the last.
    fn update(
        &mut self,
        renderer: &mut ActiveRenderer,
        build: impl FnOnce(&mut Vec<WorldVertex>),
    ) -> Option<MeshId> {
        self.building.clear();
        build(&mut self.building);
        if self.building != self.uploaded {
            std::mem::swap(&mut self.building, &mut self.uploaded);
            if let Some(old) = self.mesh.take() {
                renderer.free_mesh(old);
            }
            if !self.uploaded.is_empty() {
                match renderer.upload_mesh(&self.uploaded) {
                    Ok(mesh) => self.mesh = Some(mesh),
                    Err(e) => {
                        melon_base::warn!("Block entity mesh failed: {e:#}");
                        self.uploaded.clear();
                    }
                }
            }
        }
        self.mesh
    }

    fn clear(&mut self, renderer: &mut ActiveRenderer) {
        if let Some(mesh) = self.mesh.take() {
            renderer.free_mesh(mesh);
        }
        self.uploaded.clear();
    }
}

/// A block entity mesh and the block its vertices are relative to, if there is one.
pub type BlockEntityMesh = Option<(MeshId, IVec3)>;

/// How far the camera moves before the still block entities are gathered again.
const STILL_STEP: f32 = 8.0;

/// The block entities' geometry (chests, bells, books...), in two meshes.
#[derive(Default)]
pub struct BlockEntityMeshes {
    still: ChangingMesh,
    /// The level's and the animations' revision and the camera position the still mesh was
    /// built for.
    still_for: Option<(u64, u64, DVec3)>,
    /// The block `still`'s vertices are relative to.
    still_origin: IVec3,
    /// What a shader pack asks of block states (their ids, in the vertices).
    pack_blocks: Option<std::sync::Arc<PackBlocks>>,
    moving: ChangingMesh,
    /// The moving ones only a shader pack's shadow camera sees.
    shadow: ChangingMesh,
}

/// Makes `vertices` relative to the block `origin`, so they are drawn without float error far
/// out.
fn shift(vertices: &mut [WorldVertex], origin: IVec3) {
    let origin = origin.as_vec3();
    for vertex in vertices {
        vertex.pos = (Vec3::from_array(vertex.pos) - origin).to_array();
    }
}

impl BlockEntityMeshes {
    /// This frame's meshes, rebuilt as needed, each with the block its vertices are relative
    /// to: the camera's two, and with a shader pack's `shadow` culler the
    /// shadow pass's own ([`Self::update_shadow`]).
    pub fn update(
        &mut self,
        renderer: &mut ActiveRenderer,
        (block_entities, level, models): (&BlockEntities, &Level, &BlockModels),
        (culler, shadow): (&Culler, Option<&Culler>),
        partial: f32,
    ) -> ([BlockEntityMesh; 2], BlockEntityMesh) {
        let eye = culler.eye();
        let origin = eye.floor().as_ivec3();
        let revisions = (level.revision(), block_entities.still_revision());
        let stale = self.still_for.is_none_or(|(level_rev, anim_rev, center)| {
            (level_rev, anim_rev) != revisions
                || center.distance_squared(eye).nearest_as::<f32>() > STILL_STEP.powi(2)
        });
        let pack = self.pack_blocks.as_deref();
        if stale {
            self.still.update(renderer, |out| {
                block_entities.build_still(level, models, (eye, pack), out);
                shift(out, origin);
            });
            self.still_for = Some((revisions.0, revisions.1, eye));
            self.still_origin = origin;
        }
        let moving = self.moving.update(renderer, |out| {
            block_entities.build_moving(level, models, culler, (eye, pack), partial, out);
            shift(out, origin);
        });
        let camera = [
            self.still.mesh.map(|mesh| (mesh, self.still_origin)),
            moving.map(|mesh| (mesh, origin)),
        ];
        let cullers = shadow.map(|shadow| (shadow, culler));
        let shadow =
            self.update_shadow(renderer, (block_entities, level, models), cullers, partial);
        (camera, shadow)
    }

    /// The moving block entities a shader pack's `shadow` camera sees and
    /// `camera` culled (the still mesh holds them all), relative to the
    /// eye's block; `None` without a shadow pass that draws block entities
    /// (`shadowBlockEntities`), or without any.
    fn update_shadow(
        &mut self,
        renderer: &mut ActiveRenderer,
        (block_entities, level, models): (&BlockEntities, &Level, &BlockModels),
        cullers: Option<(&Culler, &Culler)>,
        partial: f32,
    ) -> BlockEntityMesh {
        let drawn = renderer
            .pack_switches()
            .is_some_and(|s| s.on(melon_shaderpack::ir::Switch::ShadowBlockEntities));
        let Some((shadow, camera)) = cullers.filter(|_| drawn) else {
            self.shadow.clear(renderer);
            return None;
        };
        let pack = self.pack_blocks.as_deref();
        let eye = camera.eye();
        let origin = eye.floor().as_ivec3();
        let mesh = self.shadow.update(renderer, |out| {
            block_entities.build_moving_shadow(
                level,
                models,
                (shadow, camera),
                (eye, pack),
                partial,
                out,
            );
            shift(out, origin);
        });
        mesh.map(|mesh| (mesh, origin))
    }

    /// What a shader pack asks of block states (`None`: no pack); a new
    /// one builds the still mesh again.
    pub fn set_pack_blocks(&mut self, ids: Option<std::sync::Arc<PackBlocks>>) {
        let same = match (&self.pack_blocks, &ids) {
            (Some(a), Some(b)) => std::sync::Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if !same {
            self.pack_blocks = ids;
            self.still_for = None;
        }
    }

    /// Frees the meshes. Call when leaving the world.
    pub fn clear(&mut self, renderer: &mut ActiveRenderer) {
        self.still.clear(renderer);
        self.still_for = None;
        self.moving.clear(renderer);
        self.shadow.clear(renderer);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use melon_core::util::random::xorshift::XorShift;
    use std::ops::Range;

    #[test]
    fn draw_keys_order_like_distance_then_index() {
        let mut rng = XorShift(0x0bad_5eed_1234_5678);
        let mut random = move || rng.next_u64();
        let draws: Vec<(f32, usize)> = (0..400)
            .map(|index| ((random() % 50).nearest_as::<f32>() * 37.25, index))
            .collect();
        for a in &draws {
            for b in &draws {
                let by_compare = a.0.total_cmp(&b.0).then(a.1.cmp(&b.1));
                assert_eq!(draw_key(a.0, a.1).cmp(&draw_key(b.0, b.1)), by_compare);
                let far_first = b.0.total_cmp(&a.0).then(a.1.cmp(&b.1));
                let far = |d: &(f32, usize)| draw_key(d.0, d.1) ^ !0 << 32;
                assert_eq!(far(a).cmp(&far(b)), far_first);
            }
        }
    }

    /// Times [`LevelMeshes::visible_sections`] at render distance 32: 65 x 65
    /// columns of ten filled sections, every facing group of the solid and
    /// cutout layers holding quads, the camera looking along a row. Run with
    /// `cargo test --profile fast --lib visible_sections_at_rd32 -- --ignored --nocapture`.
    #[test]
    #[ignore = "a timing run, by hand"]
    fn visible_sections_at_rd32() {
        use melon_world::culling::frustum::Frustum;
        use melon_world::culling::{CullSettings, Culler};
        let layer = || LayerMesh {
            items: vec![TerrainQuad([0; 5]); 70],
            groups: std::array::from_fn(|g| {
                g.wrapping_as::<u32>() * 10..g.wrapping_as::<u32>() * 10 + 10
            }),
        };
        let mut meshes = LevelMeshes::default();
        meshes.set_height(Height::OVERWORLD);
        let mut next = 0;
        for x in -32..=32 {
            for z in -32..=32 {
                for y in 4..14 {
                    let mesh = SectionMesh {
                        solid: layer(),
                        cutout: layer(),
                        ..SectionMesh::default()
                    };
                    let finished = FinishedMesh {
                        pos: (x, y, z),
                        mesh,
                        sync: true,
                    };
                    meshes.insert_headless(finished, || {
                        next += 1;
                        next
                    });
                }
            }
        }
        let eye = DVec3::new(0.5, 80.0, 0.5);
        // Turns +x to the view's -z: looking along the row.
        let view = glam::Mat4::from_rotation_y(std::f32::consts::FRAC_PI_2);
        let frustum = Frustum::from_view_projection(
            melon_world::projection::world_projection(70.0, 16.0 / 9.0, 512.0) * view,
        );
        let culler = Culler::new(frustum, None, eye, (-64, 24), CullSettings::default());
        for (helpers, expand) in [(0, false), (3, false), (0, true), (3, true)] {
            meshes.cull_pool = CullPool::with_helpers(helpers);
            let rounds = 300;
            let mut draws = (0, 0, 0);
            let started = std::time::Instant::now();
            for _ in 0..rounds {
                let visible = meshes.visible_sections(&culler, expand);
                draws = (
                    visible.count.draws,
                    visible.count.drawn,
                    visible.count.total,
                );
                meshes.recycle(
                    (visible.solid, visible.cutout, visible.translucent),
                    visible.sections,
                );
            }
            let each = started.elapsed() / rounds;
            eprintln!(
                "visible_sections, {helpers} helpers, expand {expand}: {each:?} per frame, (draws, sections drawn, of) {draws:?}"
            );
        }
    }

    /// Columns around the origin, `radius` in each direction, their sections
    /// solid, cutout or translucent by a seeded draw; mesh ids count up.
    fn random_columns(meshes: &mut LevelMeshes, radius: i32, seed: u64) {
        meshes.set_height(Height::OVERWORLD);
        let mut rng = XorShift(seed);
        let mut next = 0;
        let eye = DVec3::new(0.5, 80.0, 0.5);
        for x in -radius..=radius {
            for z in -radius..=radius {
                for y in 2..16 {
                    let roll = rng.next_u64();
                    if roll.is_multiple_of(4) {
                        continue;
                    }
                    let groups = |shift: u64| -> [Range<u32>; terrain::FACINGS] {
                        std::array::from_fn(|g| {
                            let n = (roll >> (shift + g as u64)).wrapping_as::<u32>() & 1;
                            g.wrapping_as::<u32>() * 2..g.wrapping_as::<u32>() * 2 + n
                        })
                    };
                    let layer = |shift: u64| LayerMesh {
                        items: vec![TerrainQuad([0; 5]); 2 * terrain::FACINGS],
                        groups: groups(shift),
                    };
                    let finished = if roll.is_multiple_of(7) {
                        two_quads((x, y, z), 0.25, 0.75, eye)
                    } else {
                        FinishedMesh {
                            pos: (x, y, z),
                            mesh: SectionMesh {
                                solid: layer(8),
                                cutout: if roll.is_multiple_of(3) {
                                    layer(24)
                                } else {
                                    LayerMesh::default()
                                },
                                ..SectionMesh::default()
                            },
                            sync: true,
                        }
                    };
                    meshes.insert_headless(finished, || {
                        next += 1;
                        next
                    });
                }
            }
        }
    }

    /// A removed column hands over its draws, and the last column's draws move
    /// into its place with it; another height keeps what fits.
    #[test]
    fn columns_keep_each_draws_with_its_column() {
        let mut columns = Columns::default();
        for (i, key) in [(0, 0), (1, 0), (2, 0)].into_iter().enumerate() {
            let (_, draws, extras) = columns.entry(key);
            draws[3].slot = i.wrapping_as::<u32>();
            extras[3].lava.0 = i.wrapping_as::<u32>();
        }
        let mut given = Vec::new();
        columns.remove((0, 0), |draws| given.push(draws.slot));
        assert!(given.contains(&0));
        assert_eq!(columns.draws.len(), 2 * columns.stride);
        assert_eq!(columns.draws_mut((1, 0)).map(|d| d[3].slot), Some(1));
        assert_eq!(columns.draws_mut((2, 0)).map(|d| d[3].slot), Some(2));
        assert_eq!(columns.extras_mut((2, 0)).map(|d| d[3].lava.0), Some(2));
        let culled: Vec<_> = columns
            .culled()
            .map(|(key, _, draws, extras)| (key, draws[3].slot, extras[3].lava.0))
            .collect();
        assert_eq!(culled, [((2, 0), 2, 2), ((1, 0), 1, 1)]);
        columns.set_stride(4);
        assert_eq!(columns.draws.len(), 8);
        assert_eq!(columns.draws_mut((1, 0)).map(|d| d[3].slot), Some(1));
        assert_eq!(columns.extras_mut((1, 0)).map(|d| d[3].lava.0), Some(1));
        columns.set_stride(2);
        assert_eq!(columns.draws_mut((2, 0)).map(|d| d.len()), Some(2));
    }

    /// Culling across threads gives the lists culling on one thread gives,
    /// in the same order: equal distances included, which ties break by
    /// where the draws were found.
    #[test]
    fn parallel_culling_draws_what_one_thread_draws() {
        use melon_world::culling::frustum::Frustum;
        use melon_world::culling::{CullSettings, Culler};
        let mut one = LevelMeshes {
            cull_pool: CullPool::with_helpers(0),
            ..LevelMeshes::default()
        };
        let mut many = LevelMeshes {
            cull_pool: CullPool::with_helpers(3),
            ..LevelMeshes::default()
        };
        // 41 x 41 columns: past `PARALLEL_CULL_COLUMNS`.
        random_columns(&mut one, 20, 0x5eed_0001);
        random_columns(&mut many, 20, 0x5eed_0001);
        let eye = DVec3::new(0.5, 80.0, 0.5);
        for turn in 0..8 {
            let view = glam::Mat4::from_rotation_y(turn.nearest_as::<f32>() * 1.3);
            let frustum = Frustum::from_view_projection(
                melon_world::projection::world_projection(70.0, 16.0 / 9.0, 512.0) * view,
            );
            let culler = Culler::new(frustum, None, eye, (-64, 24), CullSettings::default());
            let expand = turn % 2 == 1;
            let a = one.visible_sections(&culler, expand);
            let b = many.visible_sections(&culler, expand);
            assert!(many.cull_pool.started(), "culled on helpers");
            assert_ne!(a.translucent, [] as [melon_render::ChunkDraw; 0]);
            // No lava here: expanded, nothing is left in the chunk lists.
            assert_eq!(a.solid.is_empty(), expand);
            assert_eq!(a.cutout.is_empty(), expand);
            assert_eq!(a.sections.is_empty(), !expand);
            assert_eq!(a.solid, b.solid);
            assert_eq!(a.cutout, b.cutout);
            assert_eq!(a.translucent, b.translucent);
            assert_eq!(a.sections, b.sections);
            assert_eq!(
                (
                    a.count.total,
                    a.count.drawn,
                    a.count.vertices,
                    a.count.draws
                ),
                (
                    b.count.total,
                    b.count.drawn,
                    b.count.vertices,
                    b.count.draws
                )
            );
            assert_eq!(one.seen_translucent, many.seen_translucent);
            one.recycle((a.solid, a.cutout, a.translucent), a.sections);
            many.recycle((b.solid, b.cutout, b.translucent), b.sections);
        }
    }

    /// The layers handed to the GPU expand into the quad ranges the chunk
    /// draws name, layer by layer in the same order, with the same counts.
    #[test]
    fn expanded_sections_draw_what_the_chunk_draws_draw() {
        /// Per layer, in order: each section's slot and the quad ranges drawn.
        type Layers = [Vec<(u32, Vec<(u32, u32)>)>; 2];
        use melon_world::culling::frustum::Frustum;
        use melon_world::culling::{CullSettings, Culler};
        let mut meshes = LevelMeshes {
            cull_pool: CullPool::with_helpers(0),
            ..LevelMeshes::default()
        };
        random_columns(&mut meshes, 12, 0x5eed_0002);
        let by_slot: std::collections::HashMap<u32, SectionDraws> = meshes
            .columns
            .draws
            .iter()
            .copied()
            .filter(|draws| draws.slot != NO_MESH)
            .map(|draws| (draws.slot, draws))
            .collect();
        // Above, inside and below the sections, so up, down and both show.
        for (turn, height) in [(0.0, 200.0), (1.7, 90.0), (3.1, -40.0), (4.4, 75.5)] {
            let eye = DVec3::new(3.25, height, -7.5);
            let view = glam::Mat4::from_rotation_y(turn);
            let frustum = Frustum::from_view_projection(
                melon_world::projection::world_projection(70.0, 16.0 / 9.0, 512.0) * view,
            );
            let culler = Culler::new(frustum, None, eye, (-64, 24), CullSettings::default());
            let chunks = meshes.visible_sections(&culler, false);
            let expanded = meshes.visible_sections(&culler, true);
            let mut from_chunks = Layers::default();
            for (layer, list) in [&chunks.solid, &chunks.cutout].into_iter().enumerate() {
                for draw in list
                    .iter()
                    .filter_map(|d| d.cull.map(|c| (c.slot, d.range)))
                {
                    let out = &mut from_chunks[layer];
                    match out.last_mut() {
                        Some((slot, ranges)) if *slot == draw.0 => {
                            ranges.push((draw.1.start, draw.1.end));
                        }
                        _ => out.push((draw.0, vec![(draw.1.start, draw.1.end)])),
                    }
                }
            }
            let mut from_sections = Layers::default();
            for section in &expanded.sections {
                let draws = &by_slot[&section.slot()];
                let layer = if section.cutout() {
                    &draws.cutout
                } else {
                    &draws.solid
                };
                assert_eq!(section.block, layer.block);
                let mut ranges = Vec::new();
                melon_render::cull::expand::layer_runs(&layer.ends(), section.shown(), |a, b| {
                    ranges.push((a, b));
                });
                assert_eq!(usize::from(section.draws), ranges.len());
                from_sections[usize::from(section.cutout())].push((section.slot(), ranges));
            }
            assert!(!from_chunks[0].is_empty() && !from_chunks[1].is_empty());
            assert_eq!(from_chunks, from_sections);
            assert_eq!(chunks.count.vertices, expanded.count.vertices);
            assert_eq!(chunks.count.draws, expanded.count.draws);
            assert_eq!(chunks.translucent, expanded.translucent);
            meshes.recycle(
                (chunks.solid, chunks.cutout, chunks.translucent),
                chunks.sections,
            );
        }
    }

    #[test]
    fn sorted_draws_come_out_like_a_stable_sort_by_distance() {
        let draw = |id: usize| ChunkDraw {
            mesh: TerrainMesh::Quads(QuadMeshId(id)),
            origin: IVec3::new(id.wrapping_as::<i32>(), 0, 0),
            range: (0..id.wrapping_as::<u32>()).into(),
            cull: None,
        };
        // Runs of one distance in a row too, as a section's draws come.
        let distances = [9.0, 1.0, 1.0, 4.0, 1.0, 0.0, 9.0, 9.0, 9.0, 2.5, 1.0];
        let mut near = SortedDraws::default();
        let mut far = SortedDraws::default();
        for (id, &distance) in distances.iter().enumerate() {
            near.push(distance, draw(id), (0, 1));
            far.push_far_first(distance, draw(id), (0, 1));
        }
        let mut by_sort: Vec<(f32, usize)> = distances.iter().copied().zip(0..).collect();
        by_sort.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut out = Vec::new();
        near.drain_sorted_into(&mut out);
        let expected: Vec<ChunkDraw> = by_sort.iter().map(|&(_, id)| draw(id)).collect();
        assert_eq!(out, expected);
        by_sort.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut out = Vec::new();
        far.drain_sorted_into(&mut out);
        let expected: Vec<ChunkDraw> = by_sort.iter().map(|&(_, id)| draw(id)).collect();
        assert_eq!(out, expected);
        assert!(near.draws.is_empty() && near.keys.is_empty());
    }

    /// A section at `pos` with two flat translucent quads, at heights `low` and `high`.
    fn two_quads(pos: SectionPos, low: f32, high: f32, eye: DVec3) -> FinishedMesh {
        let quad = |y: f32| {
            [[0.0, y, 0.0], [0.0, y, 1.0], [1.0, y, 1.0], [1.0, y, 0.0]]
                .map(|p| WorldVertex::new(p, [0.0, 0.0], [1.0; 3]))
        };
        let mut faces = TranslucentMesh::new([quad(low), quad(high)].concat());
        faces.sort(terrain::sort_eye(eye, pos, Height::OVERWORLD.min_y));
        FinishedMesh {
            pos,
            mesh: SectionMesh {
                base_y: Height::OVERWORLD.min_y,
                translucent: faces,
                ..SectionMesh::default()
            },
            sync: true,
        }
    }

    /// The heights of a section's translucent quads, in drawing order.
    fn heights(meshes: &LevelMeshes, pos: SectionPos) -> Vec<f32> {
        let translucent = meshes.columns[&(pos.0, pos.2)].sections[pos.1.wrapping_as::<usize>()]
            .translucent
            .as_ref()
            .unwrap();
        // The last sort again, from the same eye: the same order.
        let mut order = translucent.order.clone();
        let mut list = Vec::new();
        order.sort(order.sorted_from, &mut list);
        let quads = order.quad_count().wrapping_as::<u32>();
        melon_world::mesh::quads_of_index_list(&list, quads * 4)
            .into_iter()
            .map(|q| order.centroid(q as usize).y)
            .collect()
    }

    #[test]
    fn the_point_of_view_is_clamped_to_the_neighbours() {
        assert_eq!(
            point_of_view(IVec3::new(5, 4, -3), (0, 4, 0)),
            IVec3::new(1, 0, -1)
        );
        assert_eq!(
            section_of_eye(DVec3::new(-0.5, -64.0, 15.9), Height::OVERWORLD.min_y),
            IVec3::new(-1, 0, 0)
        );
    }

    #[test]
    fn translucent_faces_are_sorted_again_as_the_camera_moves() {
        let mut next = 0;
        let mut sink = Headless(|| {
            next += 1;
            next
        });
        let pos = (0, 4, 0);
        let above = DVec3::new(0.5, 40.0, 0.5);
        let mut meshes = LevelMeshes::default();
        meshes.upload_to(&mut sink, vec![two_quads(pos, 2.0, 12.0, above)]);
        assert_eq!(heights(&meshes, pos), [2.0, 12.0]);
        meshes.seen_translucent = vec![(pos, u32::MAX)];
        meshes.resort_with(&mut sink, above);
        meshes.resort_with(&mut sink, DVec3::new(0.5, -30.0, 0.5));
        assert_eq!(heights(&meshes, pos), [12.0, 2.0]);
    }

    /// Faces count from their section's corner (y 32 here), as vanilla's
    /// do: from y 36 the quad at 12 (44 in the world) is the far one.
    #[test]
    fn faces_are_sorted_from_their_sections_corner() {
        let mut next = 0;
        let mut sink = Headless(|| {
            next += 1;
            next
        });
        let pos = (0, 6, 0);
        let above = DVec3::new(0.5, 60.0, 0.5);
        let mut meshes = LevelMeshes::default();
        meshes.upload_to(&mut sink, vec![two_quads(pos, 2.0, 12.0, above)]);
        assert_eq!(heights(&meshes, pos), [2.0, 12.0]);
        meshes.seen_translucent = vec![(pos, u32::MAX)];
        meshes.resort_with(&mut sink, DVec3::new(0.5, 36.0, 0.5));
        assert_eq!(heights(&meshes, pos), [12.0, 2.0]);
    }

    #[test]
    fn an_unchanged_view_is_not_sorted_again() {
        let mut next = 0;
        let mut sink = Headless(|| {
            next += 1;
            next
        });
        let pos = (40, 4, 40);
        let eye = DVec3::new(0.5, 40.0, 0.5);
        let mut meshes = LevelMeshes::default();
        meshes.upload_to(&mut sink, vec![two_quads(pos, 2.0, 12.0, eye)]);
        meshes.seen_translucent = vec![(pos, u32::MAX)];
        let mesh = |meshes: &LevelMeshes| {
            meshes.columns[&(40, 40)].sections[4]
                .translucent
                .as_ref()
                .unwrap()
                .mesh
        };
        let before = mesh(&meshes);
        meshes.resort_with(&mut sink, eye);
        meshes.resort_with(&mut sink, eye + DVec3::X);
        assert_eq!(mesh(&meshes), before);
    }

    #[test]
    fn diving_within_a_section_sorts_far_sections_again() {
        let mut next = 0;
        let mut sink = Headless(|| {
            next += 1;
            next
        });
        let pos = (10, 4, 0);
        let above = DVec3::new(0.5, 13.5, 8.5);
        let mut meshes = LevelMeshes::default();
        meshes.upload_to(&mut sink, vec![two_quads(pos, 2.0, 12.0, above)]);
        meshes.seen_translucent = vec![(pos, u32::MAX)];
        meshes.resort_with(&mut sink, above);
        assert_eq!(heights(&meshes, pos), [2.0, 12.0]);
        meshes.resort_with(&mut sink, DVec3::new(0.5, 6.5, 8.5));
        assert_eq!(heights(&meshes, pos), [12.0, 2.0]);
    }

    #[test]
    fn a_mesh_sorted_before_the_camera_moved_is_sorted_again() {
        let mut next = 0;
        let mut sink = Headless(|| {
            next += 1;
            next
        });
        let pos = (10, 4, 0);
        let below = DVec3::new(0.5, 6.5, 8.5);
        let mut meshes = LevelMeshes::default();
        meshes.resort_with(&mut sink, below);
        meshes.upload_to(
            &mut sink,
            vec![two_quads(pos, 2.0, 12.0, DVec3::new(0.5, 13.5, 8.5))],
        );
        meshes.seen_translucent = vec![(pos, u32::MAX)];
        meshes.resort_with(&mut sink, below);
        assert_eq!(heights(&meshes, pos), [12.0, 2.0]);
    }

    #[test]
    fn diving_past_the_water_plane_in_the_same_block_sorts_again() {
        let mut next = 0;
        let mut sink = Headless(|| {
            next += 1;
            next
        });
        let pos = (0, 4, 0);
        let above = DVec3::new(0.5, 8.95, 0.5);
        let mut meshes = LevelMeshes::default();
        meshes.upload_to(&mut sink, vec![two_quads(pos, 8.888_889, 9.0, above)]);
        meshes.seen_translucent = vec![(pos, u32::MAX)];
        meshes.resort_with(&mut sink, above);
        assert_eq!(heights(&meshes, pos), [8.888_889, 9.0]);
        meshes.resort_with(&mut sink, DVec3::new(0.5, 8.5, 0.5));
        assert_eq!(heights(&meshes, pos), [9.0, 8.888_889]);
    }

    #[test]
    fn looking_up_after_a_dive_sorts_ice_that_was_not_seen() {
        let mut next = 0;
        let mut sink = Headless(|| {
            next += 1;
            next
        });
        let pos = (0, 4, 0);
        let above = DVec3::new(0.5, 8.95, 0.5);
        let mut meshes = LevelMeshes::default();
        meshes.upload_to(&mut sink, vec![two_quads(pos, 8.888_889, 9.0, above)]);
        assert_eq!(heights(&meshes, pos), [8.888_889, 9.0]);
        meshes.resort_with(&mut sink, DVec3::new(0.5, 8.5, 0.5));
        assert_eq!(heights(&meshes, pos), [9.0, 8.888_889]);
    }

    #[test]
    fn a_newer_mesh_replaces_the_one_waiting() {
        let mut sink = Headless(|| 0);
        let mut meshes = LevelMeshes::default();
        let eye = DVec3::ZERO;
        let mut waiting = two_quads((0, 4, 0), 2.0, 12.0, eye);
        waiting.sync = false;
        meshes.waiting.push_back(waiting);
        let newer = FinishedMesh {
            sync: false,
            ..two_quads((0, 4, 0), 3.0, 13.0, eye)
        };
        meshes.upload_to(&mut sink, vec![newer]);
        assert!(meshes.waiting.is_empty());
        assert!(heights(&meshes, (0, 4, 0)).contains(&3.0));
    }

    #[test]
    fn faces_are_seen_only_from_their_front_side() {
        let origin = DVec3::new(16.0, 0.0, 32.0);
        let up = Direction::Up.index();
        let down = Direction::Down.index();
        let east = Direction::East.index();
        assert!(faces_camera(
            up,
            origin,
            5,
            DVec3::new(20.0, 40.0, 40.0),
            Height::OVERWORLD.min_y
        ));
        assert!(!faces_camera(
            up,
            origin,
            5,
            DVec3::new(20.0, 10.0, 40.0),
            Height::OVERWORLD.min_y
        ));
        assert!(faces_camera(
            down,
            origin,
            5,
            DVec3::new(20.0, 10.0, 40.0),
            Height::OVERWORLD.min_y
        ));
        assert!(faces_camera(
            up,
            origin,
            5,
            DVec3::new(20.0, 20.0, 40.0),
            Height::OVERWORLD.min_y
        ));
        assert!(faces_camera(
            down,
            origin,
            5,
            DVec3::new(20.0, 20.0, 40.0),
            Height::OVERWORLD.min_y
        ));
        assert!(!faces_camera(
            east,
            origin,
            5,
            DVec3::new(10.0, 20.0, 40.0),
            Height::OVERWORLD.min_y
        ));
        assert!(faces_camera(
            terrain::SLANTED,
            origin,
            5,
            DVec3::ZERO,
            Height::OVERWORLD.min_y
        ));
    }
}
