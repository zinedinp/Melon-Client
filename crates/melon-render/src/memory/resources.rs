//! Textures, cube maps and meshes: uploading, updating and freeing them.

use crate::{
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

impl<P: crate::OnVulkan> Renderer<P> {
    pub fn white_texture(&self) -> TextureId {
        self.memory.textures.white
    }

    /// The texture `identifier` (`namespace:path` under `textures/`) from the active packs, uploaded.
    ///
    /// # Errors
    ///
    /// When no pack has the texture, it doesn't decode, or the upload fails.
    pub fn asset_texture(
        &mut self,
        assets: &melon_assets::assets::Assets,
        identifier: &str,
    ) -> anyhow::Result<TextureId> {
        self.load_texture(&assets.image(identifier)?)
    }

    /// Uploads `rgba` as a texture, sampled nearest and clamped.
    ///
    /// # Errors
    ///
    /// When the image can't be allocated or uploaded.
    pub fn load_texture(&mut self, rgba: &RgbaImage) -> anyhow::Result<TextureId> {
        let made = self
            .uploader(self.memory.textures.nearest_sampler)
            .image_2d(rgba)?;
        Ok(self.put_new(made))
    }

    /// A texture sampled linearly (`blur: true` in its `.mcmeta`).
    ///
    /// # Errors
    ///
    /// When the image can't be allocated or uploaded.
    pub fn load_texture_linear(&mut self, rgba: &RgbaImage) -> anyhow::Result<TextureId> {
        let made = self
            .uploader(self.memory.textures.linear_sampler)
            .image_2d(rgba)?;
        Ok(self.put_new(made))
    }

    /// A texture that repeats outside `0..1` (vanilla's `GL_REPEAT`).
    ///
    /// # Errors
    ///
    /// When the image can't be allocated or uploaded.
    pub fn load_texture_tiled(&mut self, rgba: &RgbaImage) -> anyhow::Result<TextureId> {
        let made = self
            .uploader(self.memory.textures.repeat_sampler)
            .image_2d(rgba)?;
        Ok(self.put_new(made))
    }

    /// Linear and wrapping, for the enchanted glint (blurred and repeating).
    ///
    /// # Errors
    ///
    /// When the image can't be allocated or uploaded.
    pub fn load_texture_linear_tiled(&mut self, rgba: &RgbaImage) -> anyhow::Result<TextureId> {
        let made = self
            .uploader(self.memory.textures.linear_repeat_sampler)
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
    ///
    /// # Errors
    ///
    /// When the image can't be allocated or uploaded.
    pub fn load_texture_mipmapped(
        &mut self,
        rgba: &RgbaImage,
        mips: &[RgbaImage],
    ) -> anyhow::Result<TextureId> {
        let made = self
            .uploader(self.memory.textures.mipmap_sampler)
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
        if let Some(target) = self.memory.textures.list.get(texture.0)
            && level < target.mip_levels
            && !target.shared
        {
            self.memory
                .textures
                .pending_updates
                .push(texture_update::PendingUpdate {
                    texture: target.texture,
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
        self.memory.textures.pending_init_bytes += init.bytes();
        self.memory.textures.pending_inits.push(init);
        if self.memory.textures.pending_init_bytes <= UPLOAD_BUDGET {
            return;
        }
        let inits = std::mem::take(&mut self.memory.textures.pending_inits);
        self.memory.textures.pending_init_bytes = 0;
        let result = texture_update::submit_now(&self.layer.device, &self.layer.queue, &inits);
        if let Err(e) = result {
            melon_base::warn!("Texture upload failed: {e:#}");
        }
    }

    /// Stores a new texture.
    pub(crate) fn put_texture(&mut self, tex: texture::Texture) -> TextureId {
        let id = if let Some(id) = self.memory.textures.reuse.pop_front() {
            self.retire(id);
            id
        } else if let Some(id) = self.memory.textures.free.pop() {
            id
        } else {
            self.memory.textures.list.push(tex);
            TextureId(self.memory.textures.list.len() - 1)
        };
        self.memory.textures.list[id.0] = tex;
        if let Some(tracked) = &mut self.memory.textures.tracked {
            tracked.push(id);
        }
        id
    }

    /// Puts the white texture in slot `id` and retires what was there:
    /// destroyed once the frames that drew it are done.
    fn retire(&mut self, id: TextureId) {
        self.retire_picture(id);
        let mut white = self.memory.textures.list[self.memory.textures.white.0];
        white.shared = true;
        let old = std::mem::replace(&mut self.memory.textures.list[id.0], white);
        old.retire(&self.layer.device);
    }

    /// Frees a texture. Its id draws white until an upload takes the slot.
    pub fn free_texture(&mut self, id: TextureId) {
        if id == self.memory.textures.white
            || self.memory.textures.list.get(id.0).is_none_or(|t| t.shared)
            || self.memory.textures.free.contains(&id)
        {
            return;
        }
        self.retire(id);
        self.memory.textures.free.push(id);
    }

    /// The next uploads go into these slots, in order, replacing what they held.
    pub fn begin_texture_reuse(&mut self, ids: Vec<TextureId>) {
        self.memory.textures.reuse = ids.into();
    }

    /// Stops reusing slots.
    pub fn end_texture_reuse(&mut self, free: bool) -> Vec<TextureId> {
        let left: Vec<TextureId> = std::mem::take(&mut self.memory.textures.reuse).into();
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
        self.memory.textures.tracked = Some(Vec::new());
        self.memory.tracked_meshes = Some(Vec::new());
    }

    /// The textures and meshes uploaded since [`Self::track_textures`].
    pub fn take_tracked(&mut self) -> (Vec<TextureId>, Vec<MeshId>) {
        (
            self.memory.textures.tracked.take().unwrap_or_default(),
            self.memory.tracked_meshes.take().unwrap_or_default(),
        )
    }

    /// Frees a cube map. Its id must not be drawn again.
    pub fn free_cubemap(&mut self, id: CubeMapId) {
        if let Some(tex) = self.memory.textures.cubemaps.get_mut(id.0) {
            let old = *tex;
            tex.shared = true;
            old.retire(&self.layer.device);
        }
    }

    /// Six equal-size faces in Vulkan order (+X, -X, +Y, -Y, +Z, -Z).
    ///
    /// # Errors
    ///
    /// When the faces differ in size, or the image can't be allocated or uploaded.
    pub fn load_cubemap(&mut self, faces: &[RgbaImage; 6]) -> anyhow::Result<CubeMapId> {
        let (tex, init) = self
            .uploader(self.memory.textures.linear_sampler)
            .cubemap(faces)?;
        self.queue_init(init);
        self.memory.textures.cubemaps.push(tex);
        Ok(CubeMapId(self.memory.textures.cubemaps.len() - 1))
    }

    /// Uploads a mesh (a list of quads, see [`WorldVertex`]).
    ///
    /// # Errors
    ///
    /// When the buffer can't be allocated.
    pub fn upload_mesh(&mut self, vertices: &[WorldVertex]) -> anyhow::Result<MeshId> {
        let id = self.memory.meshes.upload(vertices)?;
        if let Some(tracked) = &mut self.memory.tracked_meshes {
            tracked.push(MeshId(id));
        }
        Ok(MeshId(id))
    }

    /// Frees a mesh from [`upload_mesh`](Self::upload_mesh).
    pub fn free_mesh(&mut self, mesh: MeshId) {
        self.memory.meshes.free(mesh.0);
    }

    /// Uploads a chunk's block faces; drawn like [`upload_mesh`](Self::upload_mesh)'s.
    ///
    /// # Errors
    ///
    /// When the buffer can't be allocated.
    pub fn upload_quads(&mut self, quads: &[TerrainQuad]) -> anyhow::Result<QuadMeshId> {
        let id = self.memory.quad_meshes.upload(quads)?;
        if let Err(e) = self
            .memory
            .quad_sets
            .sync(self.memory.quad_meshes.handles())
        {
            self.memory.quad_meshes.free(id);
            return Err(e);
        }
        Ok(QuadMeshId(id))
    }

    /// Frees quads from [`upload_quads`](Self::upload_quads).
    pub fn free_quads(&mut self, quads: QuadMeshId) {
        self.memory.quad_meshes.free(quads.0);
    }

    /// Uploads this frame's particle quads.
    ///
    /// # Errors
    ///
    /// When the buffer can't be allocated.
    pub fn upload_particles(&mut self, quads: &[ParticleQuad]) -> anyhow::Result<ParticleMeshId> {
        Ok(ParticleMeshId(self.memory.particle_meshes.upload(quads)?))
    }

    /// Frees quads from [`upload_particles`](Self::upload_particles).
    pub fn free_particles(&mut self, quads: ParticleMeshId) {
        self.memory.particle_meshes.free(quads.0);
    }

    /// Uploads lines and points for [`LineDraw`](crate::LineDraw)s.
    ///
    /// # Errors
    ///
    /// When the buffer can't be allocated.
    pub fn upload_lines(&mut self, lines: &[LineSegment]) -> anyhow::Result<LineMeshId> {
        Ok(LineMeshId(self.memory.line_meshes.upload(lines)?))
    }

    /// Frees lines from [`upload_lines`](Self::upload_lines).
    pub fn free_lines(&mut self, lines: LineMeshId) {
        self.memory.line_meshes.free(lines.0);
    }

    /// Uploads an index list ([`melon_world::mesh::quad_index_list`]) for a vertex mesh.
    ///
    /// # Errors
    ///
    /// When the buffer can't be allocated.
    pub fn upload_indices(&mut self, list: &[u32]) -> anyhow::Result<IndexMeshId> {
        Ok(IndexMeshId(self.memory.index_lists.upload(list)?))
    }

    /// Frees an index list from [`upload_indices`](Self::upload_indices).
    pub fn free_indices(&mut self, list: IndexMeshId) {
        self.memory.index_lists.free(list.0);
    }

    /// The largest device-local heap's use and budget, as of the last
    /// read; `None` without `VK_EXT_memory_budget`.
    pub fn vram(&self) -> Option<(u64, u64)> {
        let heaps = self.layer.device.heaps();
        let vram = heaps
            .iter()
            .filter(|h| h.device_local)
            .max_by_key(|h| h.size)?;
        Some((vram.usage?, vram.budget?))
    }

    /// Bytes of mesh memory allocated and in use.
    pub fn mesh_memory(&self) -> (u64, u64) {
        let m = &self.memory;
        [
            m.meshes.usage(),
            m.quad_meshes.usage(),
            m.index_lists.usage(),
            m.particle_meshes.usage(),
            m.line_meshes.usage(),
            m.translucent_quads.usage(),
        ]
        .into_iter()
        .fold((0, 0), |(allocated, used), (a, u)| {
            (allocated + a, used + u)
        })
    }

    pub(crate) fn uploader(&self, sampler: Sampler) -> texture::Uploader<'_> {
        texture::Uploader {
            device: &self.layer.device,
            sampler,
            usage: majestix_core::desc::TextureUsage::NONE,
        }
    }
}

impl<P: crate::OnVulkan> Renderer<P> {
    /// Draws each program's quads with its shader in `shaders` from now on.
    pub fn set_gui_shaders(
        &mut self,
        shaders: &[crate::GuiShader],
    ) -> Vec<(melon_base::gfx::quad::Program, anyhow::Error)> {
        let mut failed = Vec::new();
        // What is replaced retires: frames in flight still draw with it.
        self.pipelines.ui.clear_pack(&self.layer.device);
        let (color, depth) = (self.swapchain.format, self.swapchain.depth_format);
        for shader in shaders {
            let built = crate::pipeline::formats(color, Some(depth)).and_then(|formats| {
                let shaders = crate::pipeline::ui::Shaders {
                    vert: &shader.vert,
                    frag: &shader.frag,
                    inputs: Some(&shader.inputs),
                };
                crate::pipeline::ui::create_all(&self.layer.device, formats, shaders)
            });
            match built {
                Ok(passes) => self.pipelines.ui.pack[shader.program.index()] = Some(passes),
                Err(e) => failed.push((shader.program, e)),
            }
        }
        failed
    }
}
