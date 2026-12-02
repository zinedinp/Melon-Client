//! Recording a frame's draws into its command buffer: the 3D scene, then
//! the UI.

pub(crate) mod scene;
mod ui;

use std::cell::Cell;

use ash::vk;
use glam::Vec4;
use majestix_vk::Buffer;

use crate::Renderer;
use crate::pipeline::world::PushBlock;
use miraculix::cast::Cast;

/// What the command buffer being recorded has bound and pushed, so draws
/// skip what is already there. Forgetting too much only costs a rebind.
pub(crate) struct Recording {
    /// The vertex buffer at binding 0.
    pub vertex_buffer: Cell<Option<Buffer>>,
    /// The terrain shader's quad buffer (set 4).
    pub quads: Cell<Option<Buffer>>,
    /// The world push constants last sent since the pipeline was bound.
    pub push: Cell<Option<PushBlock>>,
    pub offset: Cell<Option<Vec4>>,
    /// How the fog finds distances (`FogInput` bytes), the same way.
    pub view: Cell<Option<PushBlock<4>>>,
    /// Whether this frame culls the terrain's multi-draws (see `occlusion.rs`).
    pub occluding: Cell<bool>,
    /// What of vanilla's world this frame draws.
    pub features: Cell<crate::frame::world::WorldFeatures>,
    /// The layout of the pipeline last bound, which draws push and bind
    /// with: whichever pipeline drew a category, vanilla's or a pack's.
    pub layout: Cell<Option<majestix_vk::PipelineLayout>>,
    /// The layer being drawn: a shader pack's pipelines go by it.
    pub layer: Cell<crate::RenderLayer>,
    /// The vertex mesh drawn's first vertex, which a pack's model prelude
    /// reads its quad's corners from.
    pub base: Cell<u32>,
    /// Block entities are drawn: a pack draws them through `gbuffers_block`.
    pub block_entities: Cell<bool>,
    /// What a pack's `renderStage` reads for the draws bound now.
    pub stage: Cell<i32>,
}

impl Recording {
    pub(crate) fn new() -> Self {
        Self {
            vertex_buffer: Cell::new(None),
            quads: Cell::new(None),
            push: Cell::new(None),
            offset: Cell::new(None),
            view: Cell::new(None),
            occluding: Cell::new(false),
            features: Cell::new(crate::frame::world::vanilla_features()),
            layout: Cell::new(None),
            layer: Cell::new(crate::RenderLayer::Terrain),
            base: Cell::new(0),
            block_entities: Cell::new(false),
            stage: Cell::new(0),
        }
    }

    /// A pipeline was bound: every push constant must be sent again.
    pub(crate) fn forget_pushes(&self) {
        self.push.set(None);
        self.offset.set(None);
        self.view.set(None);
    }

    /// A pass began: nothing is bound or pushed.
    pub(crate) fn forget_all(&self) {
        self.vertex_buffer.set(None);
        self.quads.set(None);
        self.forget_pushes();
    }
}

impl<P: crate::OnVulkan> Renderer<P> {
    /// The bound pipeline's layout (the world pipeline's before any).
    pub(crate) fn bound_layout(&self) -> majestix_vk::PipelineLayout {
        self.recording
            .layout
            .get()
            .unwrap_or(self.pipelines.world.layout)
    }

    /// The viewport and scissor over the whole swapchain image, which every
    /// pass over the scene draws with.
    pub(crate) fn set_full_view(&self, ip: &mut majestix_vk::InPass<'_, '_>) {
        Self::set_view(ip, self.swapchain.extent);
    }

    /// The viewport and scissor over all of an `extent` target.
    pub(crate) fn set_view(ip: &mut majestix_vk::InPass<'_, '_>, extent: vk::Extent2D) {
        ip.set_viewport(
            0,
            &[vk::Viewport {
                x: 0.0,
                y: 0.0,
                width: extent.width.nearest_as::<f32>(),
                height: extent.height.nearest_as::<f32>(),
                min_depth: 0.0,
                max_depth: 1.0,
            }],
        );
        ip.set_scissor(
            0,
            &[vk::Rect2D {
                offset: vk::Offset2D::default(),
                extent,
            }],
        );
    }
}
