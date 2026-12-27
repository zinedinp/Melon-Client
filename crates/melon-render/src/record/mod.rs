//! Recording a frame's draws into its command buffer: the 3D scene, then
//! the UI.

pub(crate) mod scene;
mod ui;

use std::cell::Cell;

use glam::Vec4;
use majestix_core::backend::Commands;
use majestix_core::desc::{Extent, Rect, Viewport};

use crate::Renderer;
use crate::pipeline::world::PushBlock;

/// What the command buffer being recorded has bound and pushed, so draws
/// skip what is already there. Forgetting too much only costs a rebind.
pub(crate) struct Recording<B: majestix_core::backend::Backend> {
    /// The vertex buffer at binding 0.
    pub vertex_buffer: Cell<Option<B::Buffer>>,
    /// The terrain shader's quad buffer (set 4).
    pub quads: Cell<Option<B::Buffer>>,
    /// The world push constants last sent since the pipeline was bound.
    pub push: Cell<Option<PushBlock>>,
    pub offset: Cell<Option<Vec4>>,
    /// How the fog finds distances (`FogInput` bytes), the same way.
    pub view: Cell<Option<PushBlock<4>>>,
    /// Whether this frame culls the terrain's multi-draws (see `occlusion.rs`).
    pub occluding: Cell<bool>,
    /// The world is being drawn into the anti-aliasing's image (`aa`), not
    /// the frame's main one.
    pub aa: Cell<bool>,
    /// A pass over the anti-aliasing's multisampled image is open: draws
    /// take the pipelines made for its samples (`Renderer::pipes`).
    pub multisampled: std::rc::Rc<Cell<bool>>,
    /// How far this frame's world projection is moved, in pixels of the
    /// scene; `None` unless temporal anti-aliasing draws.
    pub jitter: Cell<Option<[f32; 2]>>,
    /// What of vanilla's world this frame draws.
    pub features: Cell<crate::frame::world::WorldFeatures>,
    /// The layer being drawn: a shader pack's pipelines go by it.
    pub layer: Cell<crate::RenderLayer>,
    /// The vertex mesh drawn's first vertex, which a pack's model prelude
    /// reads its quad's corners from.
    pub base: Cell<u32>,
    /// Block entities are drawn: a pack draws them through `gbuffers_block`.
    pub block_entities: Cell<bool>,
    /// What a pack's `renderStage` reads for the draws bound now.
    pub stage: Cell<i32>,
    /// How the layers Improved Transparency takes are drawn.
    pub oit: Cell<OitDraw>,
}

/// How draws go around Improved Transparency's stages (`pass::oit`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OitDraw {
    /// Every draw as vanilla's sorted blending.
    Off,
    /// In the scene's pass before the stages: what they don't draw.
    Around,
    /// In one of them: what it draws, through its pipelines.
    Stage(crate::pipeline::oit::OitStage),
}

impl<B: majestix_core::backend::Backend> Recording<B> {
    pub(crate) fn new() -> Self {
        Self {
            vertex_buffer: Cell::new(None),
            quads: Cell::new(None),
            push: Cell::new(None),
            offset: Cell::new(None),
            view: Cell::new(None),
            occluding: Cell::new(false),
            aa: Cell::new(false),
            multisampled: std::rc::Rc::new(Cell::new(false)),
            jitter: Cell::new(None),
            features: Cell::new(crate::frame::world::vanilla_features()),
            layer: Cell::new(crate::RenderLayer::Terrain),
            base: Cell::new(0),
            block_entities: Cell::new(false),
            stage: Cell::new(0),
            oit: Cell::new(OitDraw::Off),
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

impl<P: crate::Platform> Renderer<P> {
    /// The viewport and scissor over the whole of what is drawn into: the
    /// world's image while it is drawn, else the swapchain's.
    pub(crate) fn set_full_view(&self, ip: &mut crate::PassOf<'_, '_, P>) {
        Self::set_view(ip, self.world_extent());
    }

    /// The viewport and scissor over all of an `extent` target.
    pub(crate) fn set_view(ip: &mut crate::PassOf<'_, '_, P>, extent: Extent) {
        let (width, height) = (extent.width, extent.height);
        Commands::set_viewport(ip, &Viewport::whole(width, height));
        Commands::set_scissor(
            ip,
            &Rect {
                x: 0,
                y: 0,
                width,
                height,
            },
        );
    }
}
