//! What lives on the GPU across frames: mesh arenas, the quad table, the
//! compact translucent tables, textures and the per-frame globals; and
//! giving memory back when it runs short (`trim`).

pub(crate) mod compact;
pub(crate) mod globals;
pub(crate) mod mesh_arena;
pub(crate) mod quad_table;
pub(crate) mod resources;
pub(crate) mod trim;

/// What the renderer keeps on the GPU across frames.
pub(crate) struct Memory<B: majestix_core::backend::Backend> {
    /// Static cube for the sky pass, uploaded by the first frame.
    pub(crate) sky_cube: melon_base::gfx::uploads::Filled<crate::pipeline::sky::Vertex, B>,
    /// Entity, fluid and other vertex meshes, slices of a few device-local buffers.
    pub(crate) meshes: mesh_arena::MeshArena<melon_world::mesh::WorldVertex, B>,
    /// Terrain [`TerrainQuad`](melon_world::mesh::TerrainQuad) lists, the same way.
    pub(crate) quad_meshes: mesh_arena::MeshArena<melon_world::mesh::TerrainQuad, B>,
    /// The particles' [`ParticleQuad`](melon_world::particle::mesh::ParticleQuad)s, rebuilt every frame.
    pub(crate) particle_meshes: mesh_arena::MeshArena<melon_world::particle::mesh::ParticleQuad, B>,
    /// The block outline's and the gizmos' [`LineSegment`](melon_world::mesh::LineSegment)s.
    pub(crate) line_meshes: mesh_arena::MeshArena<melon_world::mesh::LineSegment, B>,
    /// The translucent terrain's index lists, sorted far to near (and the
    /// compact quads' orders).
    pub(crate) index_lists: mesh_arena::MeshArena<u32, B>,
    /// The translucent terrain's compact quads.
    pub(crate) translucent_quads:
        mesh_arena::MeshArena<melon_world::translucent_quad::TranslucentQuad, B>,
    /// What their draws bind; `None` without multi-draws, or when turned off.
    pub(crate) compact: Option<compact::Compact<B>>,
    /// Every baked block quad's corners, which terrain quads index.
    pub(crate) quad_table: quad_table::QuadTable<B>,
    pub(crate) textures: crate::Textures<B>,
    /// The ids of meshes uploaded since [`Renderer::track_textures`].
    pub(crate) tracked_meshes: Option<Vec<crate::MeshId>>,
    /// A set per terrain mesh buffer, binding it for the shader (set 4).
    pub(crate) quad_sets: quad_table::QuadSets<B>,
    /// The fog and the dimension's light, per frame in flight.
    pub(crate) globals: globals::GlobalBuffers<B>,
}
