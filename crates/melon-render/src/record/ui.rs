//! Recording the UI quads over the scene.

use crate::{Frame, Renderer};
use majestix_core::backend::{Barrier, Recording as RecordingOf};
use majestix_core::desc::Access;
use melon_base::gfx::quad::DrawCall;
use melon_base::gfx::ui;

impl<P: crate::Platform> Renderer<P> {
    /// UI quads, in GUI coordinates: `calls` of `frame.ui`.
    pub(crate) fn record_ui(
        &self,
        ip: &mut crate::PassOf<'_, '_, P>,
        frame: &Frame<'_>,
        calls: &[DrawCall],
    ) {
        let target = ui::Target::<crate::Be<P>> {
            pipelines: &self.pipelines.ui,
            gui_set: self.gui_uniforms.set(self.frames.current),
            vertices: self.ui_vertices.bound(self.frames.current),
            extent: self.swapchain.extent,
        };
        ui::record(ip, &target, frame.ui_size, calls, |texture| {
            &self.memory.textures.list[texture.0].set
        });
    }

    /// The output's UI layer: `calls` into an image of their own, cleared
    /// transparent, which the output pass lays over the scene.
    pub(crate) fn record_ui_layer(
        &self,
        rec: &mut crate::RecOf<'_, P>,
        frame: &Frame<'_>,
        calls: &[DrawCall],
    ) {
        let Some((ui, target)) = &self.swapchain.ui_layer else {
            return;
        };
        let ui = *ui;
        // Last frame's output pass sampled it; what it held goes, as does
        // the depth the scene left.
        let into: Vec<Barrier<P::B>> = std::iter::once(Barrier::discard(
            ui,
            Access::COLOR_WRITE | Access::SAMPLED_READ,
            Access::COLOR_WRITE,
        ))
        .chain(self.swapchain.depth.map(|depth| {
            Barrier::discard(
                depth,
                Access::DEPTH_WRITE | Access::SAMPLED_READ,
                Access::DEPTH_WRITE,
            )
        }))
        .collect();
        RecordingOf::barrier(rec, &into);
        let start = crate::PassStart::Clear;
        let mut in_pass = crate::pass::scene::begin::<P::B>(rec, target, start, [0.0; 4]);
        self.set_full_view(&mut in_pass);
        self.record_ui(&mut in_pass, frame, calls);
        drop(in_pass);
        // The output pass reads it, as a colour target still.
        let drawn = Barrier::texture(ui, Access::COLOR_WRITE, Access::COLOR_WRITE);
        RecordingOf::barrier(rec, &[drawn]);
    }
}
