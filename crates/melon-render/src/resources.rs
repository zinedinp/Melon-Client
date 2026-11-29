//! Textures, cube maps and meshes: uploading, updating and freeing them.

use super::{
    CubeMapId, IndexMeshId, LineMeshId, MeshId, ParticleMeshId, QuadMeshId, Renderer, texture,
    texture_update,
};
use image::RgbaImage;
use majestix_vk::Sampler;
use melon_base::gfx::TextureId;
use melon_world::mesh::LineSegment;
use melon_world::mesh::TerrainQuad;
use melon_world::mesh::WorldVertex;
use melon_world::particle::mesh::ParticleQuad;

/// Bytes of new textures queued for the next frame before they are
/// uploaded at once instead.
const UPLOAD_BUDGET: u64 = 64 << 20;

impl Renderer {
    pub fn white_texture(&self) -> TextureId {
        self.textures.white
    }

    /// The texture `identifier` (`namespace:path` under `textures/`) from the active packs, uploaded.
    pub fn asset_texture(
        &mut self,
        assets: &melon_assets::assets::Assets,
        identifier: &str,
    ) -> anyhow::Result<TextureId> {
        self.load_texture(&assets.image(identifier)?)
    }

    pub fn load_texture(&mut self, rgba: &RgbaImage) -> anyhow::Result<TextureId> {
        let made = self.uploader(self.textures.nearest_sampler).image_2d(rgba)?;
        Ok(self.put_new(made))
    }

    /// A texture sampled linearly (`blur: true` in its `.mcmeta`).
    pub fn load_texture_linear(&mut self, rgba: &RgbaImage) -> anyhow::Result<TextureId> {
        let made = self.uploader(self.textures.linear_sampler).image_2d(rgba)?;
        Ok(self.put_new(made))
    }

    /// A texture that repeats outside `0..1` (vanilla's `GL_REPEAT`).
    pub fn load_texture_tiled(&mut self, rgba: &RgbaImage) -> anyhow::Result<TextureId> {
        let made = self.uploader(self.textures.repeat_sampler).image_2d(rgba)?;
        Ok(self.put_new(made))
    }

    /// Linear and wrapping, for the enchanted glint (blurred and repeating).
    pub fn load_texture_linear_tiled(&mut self, rgba: &RgbaImage) -> anyhow::Result<TextureId> {
        let made = self
            .uploader(self.textures.linear_repeat_sampler)
            .image_2d(rgba)?;
        Ok(self.put_new(made))
    }

    /// The item glint the GUI shaders read at set 1 binding 3.
    pub fn bind_gui_glint(&mut self, glint: &RgbaImage) {
        if let Err(e) = self.gui_uniforms.bind_glint(&self.layer.queue, glint) {
            melon_base::warn!("GUI glint not bound: {e}");
        }
    }

    /// A texture with its smaller levels (`mips`, each half the size of the last).
    pub fn load_texture_mipmapped(
        &mut self,
        rgba: &RgbaImage,
        mips: &[RgbaImage],
    ) -> anyhow::Result<TextureId> {
        let made = self
            .uploader(self.textures.mipmap_sampler)
            .image_2d_mipmapped(rgba, mips)?;
        Ok(self.put_new(made))
    }

    /// Rewrites part of mip `level` of a texture with `pixels`, top-left at `(x, y)`.
    pub fn update_texture(
        &mut self,
        texture: TextureId,
        level: u32,
        x: u32,
        y: u32,
        pixels: RgbaImage,
    ) {
        if let Some(target) = self.textures.list.get(texture.0)
            && level < target.mip_levels
            && !target.shared
        {
            self.textures
                .pending_updates
                .push(texture_update::PendingUpdate {
                    image: target.image,
                    level,
                    x,
                    y,
                    pixels,
                });
        }
    }

    /// Queues `made`'s pixels and stores its texture.
    fn put_new(
        &mut self,
        (tex, init): (texture::Texture, texture_update::PendingInit),
    ) -> TextureId {
        self.queue_init(init);
        self.put_texture(tex)
    }

    /// Queues a new texture's pixels for the next frame. Past
    /// [`UPLOAD_BUDGET`] (a loading burst: the block atlas) everything
    /// queued goes up at once, waiting for that one submit, so the frame's
    /// staging buffer stays small.
    fn queue_init(&mut self, init: texture_update::PendingInit) {
        self.textures.pending_init_bytes += init.bytes();
        self.textures.pending_inits.push(init);
        if self.textures.pending_init_bytes <= UPLOAD_BUDGET {
            return;
        }
        let inits = std::mem::take(&mut self.textures.pending_inits);
        self.textures.pending_init_bytes = 0;
        let result = texture_update::submit_now(&self.layer.device, &self.layer.queue, &inits);
        if let Err(e) = result {
            melon_base::warn!("Texture upload failed: {e:#}");
        }
    }

    /// Stores a new texture.
    pub(super) fn put_texture(&mut self, tex: texture::Texture) -> TextureId {
        let id = if let Some(id) = self.textures.reuse.pop_front() {
            self.retire(id);
            id
        } else if let Some(id) = self.textures.free.pop() {
            id
        } else {
            self.textures.list.push(tex);
            TextureId(self.textures.list.len() - 1)
        };
        self.textures.list[id.0] = tex;
        if let Some(tracked) = &mut self.textures.tracked {
            tracked.push(id);
        }
        id
    }

    /// Puts the white texture in slot `id` and retires what was there:
    /// destroyed once the frames that drew it are done.
    fn retire(&mut self, id: TextureId) {
        self.retire_picture(id);
        let mut white = self.textures.list[self.textures.white.0];
        white.shared = true;
        let old = std::mem::replace(&mut self.textures.list[id.0], white);
        old.retire(&self.layer.device);
    }

    /// Frees a texture. Its id draws white until an upload takes the slot.
    pub fn free_texture(&mut self, id: TextureId) {
        if id == self.textures.white
            || self.textures.list.get(id.0).is_none_or(|t| t.shared)
            || self.textures.free.contains(&id)
        {
            return;
        }
        self.retire(id);
        self.textures.free.push(id);
    }

    /// The next uploads go into these slots, in order, replacing what they held.
    pub fn begin_texture_reuse(&mut self, ids: Vec<TextureId>) {
        self.textures.reuse = ids.into();
    }

    /// Stops reusing slots.
    pub fn end_texture_reuse(&mut self, free: bool) -> Vec<TextureId> {
        let left: Vec<TextureId> = std::mem::take(&mut self.textures.reuse).into();
        if free {
            for &id in &left {
                self.free_texture(id);
            }
            return Vec::new();
        }
        left
    }

    /// Records the ids of the uploads from now on, until [`Self::take_tracked`].
    pub fn track_textures(&mut self) {
        self.textures.tracked = Some(Vec::new());
        self.tracked_meshes = Some(Vec::new());
    }

    /// The textures and meshes uploaded since [`Self::track_textures`].
    pub fn take_tracked(&mut self) -> (Vec<TextureId>, Vec<MeshId>) {
        (
            self.textures.tracked.take().unwrap_or_default(),
            self.tracked_meshes.take().unwrap_or_default(),
        )
    }

    /// Frees a cube map. Its id must not be drawn again.
    pub fn free_cubemap(&mut self, id: CubeMapId) {
        if let Some(tex) = self.textures.cubemaps.get_mut(id.0) {
            let old = *tex;
            tex.shared = true;
            old.retire(&self.layer.device);
        }
    }

    /// Six equal-size faces in Vulkan order (+X, -X, +Y, -Y, +Z, -Z).
    pub fn load_cubemap(&mut self, faces: &[RgbaImage; 6]) -> anyhow::Result<CubeMapId> {
        let (tex, init) = self.uploader(self.textures.linear_sampler).cubemap(faces)?;
        self.queue_init(init);
        self.textures.cubemaps.push(tex);
        Ok(CubeMapId(self.textures.cubemaps.len() - 1))
    }

    /// Uploads a mesh (a list of quads, see [`WorldVertex`]).
    pub fn upload_mesh(&mut self, vertices: &[WorldVertex]) -> anyhow::Result<MeshId> {
        let id = self.meshes.upload(vertices)?;
        if let Some(tracked) = &mut self.tracked_meshes {
            tracked.push(MeshId(id));
        }
        Ok(MeshId(id))
    }

    /// Frees a mesh from [`upload_mesh`](Self::upload_mesh).
    pub fn free_mesh(&mut self, mesh: MeshId) {
        self.meshes.free(mesh.0);
    }

    /// Uploads a chunk's block faces; drawn like [`upload_mesh`](Self::upload_mesh)'s.
    pub fn upload_quads(&mut self, quads: &[TerrainQuad]) -> anyhow::Result<QuadMeshId> {
        let id = self.quad_meshes.upload(quads)?;
        if let Err(e) = self.quad_sets.sync(self.quad_meshes.handles()) {
            self.quad_meshes.free(id);
            return Err(e);
        }
        Ok(QuadMeshId(id))
    }

    /// Frees quads from [`upload_quads`](Self::upload_quads).
    pub fn free_quads(&mut self, quads: QuadMeshId) {
        self.quad_meshes.free(quads.0);
    }

    /// Uploads this frame's particle quads.
    pub fn upload_particles(&mut self, quads: &[ParticleQuad]) -> anyhow::Result<ParticleMeshId> {
        Ok(ParticleMeshId(self.particle_meshes.upload(quads)?))
    }

    /// Frees quads from [`upload_particles`](Self::upload_particles).
    pub fn free_particles(&mut self, quads: ParticleMeshId) {
        self.particle_meshes.free(quads.0);
    }

    /// Uploads lines and points for [`LineDraw`](crate::LineDraw)s.
    pub fn upload_lines(&mut self, lines: &[LineSegment]) -> anyhow::Result<LineMeshId> {
        Ok(LineMeshId(self.line_meshes.upload(lines)?))
    }

    /// Frees lines from [`upload_lines`](Self::upload_lines).
    pub fn free_lines(&mut self, lines: LineMeshId) {
        self.line_meshes.free(lines.0);
    }

    /// Uploads an index list ([`melon_world::mesh::quad_index_list`]) for a vertex mesh.
    pub fn upload_indices(&mut self, list: &[u32]) -> anyhow::Result<IndexMeshId> {
        Ok(IndexMeshId(self.index_lists.upload(list)?))
    }

    /// Frees an index list from [`upload_indices`](Self::upload_indices).
    pub fn free_indices(&mut self, list: IndexMeshId) {
        self.index_lists.free(list.0);
    }

    /// VRAM this process may still allocate, as of the last budget read
    /// (at most a second old): the largest device-local heap's budget less
    /// its usage. `None` without `VK_EXT_memory_budget`.
    pub fn available_vram(&self) -> Option<u64> {
        let heaps = self.layer.device.heaps();
        let vram = heaps
            .iter()
            .filter(|h| h.device_local)
            .max_by_key(|h| h.size)?;
        Some(vram.budget?.saturating_sub(vram.usage?))
    }

    /// Bytes of mesh memory allocated and in use.
    pub fn mesh_memory(&self) -> (u64, u64) {
        let (a, b) = self.meshes.usage();
        let (c, d) = self.quad_meshes.usage();
        let (e, f) = self.index_lists.usage();
        let (g, h) = self.particle_meshes.usage();
        let (i, j) = self.line_meshes.usage();
        let (k, l) = self.translucent_quads.usage();
        (a + c + e + g + i + k, b + d + f + h + j + l)
    }

    pub(super) fn uploader(&self, sampler: Sampler) -> texture::Uploader<'_> {
        texture::Uploader {
            device: &self.layer.device,
            layout: self.pipelines.layout,
            sampler,
        }
    }
}

impl Renderer {
    /// Draws each program's quads with its shader in `shaders` from now on.
    pub fn set_gui_shaders(
        &mut self,
        shaders: &[super::GuiShader],
    ) -> Vec<(melon_base::gfx::quad::Program, anyhow::Error)> {
        let mut failed = Vec::new();
        // What is replaced retires: frames in flight still draw with it.
        self.pipelines.ui.clear_pack(&self.layer.device);
        // SAFETY: the pack's shaders, compiled to SPIR-V for the UI's sets.
        unsafe {
            for shader in shaders {
                let bytes = |words: &[u32]| -> Vec<u8> {
                    words.iter().flat_map(|w| w.to_le_bytes()).collect()
                };
                let (vert, frag) = (bytes(&shader.vert), bytes(&shader.frag));
                let built = super::pipeline::ui::create_all(
                    &self.layer.device,
                    &self.passes.clear,
                    self.pipelines.layout,
                    self.gui_uniforms.set_layout(),
                    super::pipeline::ui::Shaders {
                        vert: &vert,
                        frag: &frag,
                        inputs: Some(&shader.inputs),
                    },
                );
                match built {
                    Ok(passes) => self.pipelines.ui.pack[shader.program.index()] = Some(passes),
                    Err(e) => failed.push((shader.program, e)),
                }
            }
        }
        failed
    }
}
