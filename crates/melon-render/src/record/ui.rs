//! Recording the UI quads over the scene.

use crate::{Frame, Renderer};
use ash::vk;
use majestix_vk::InPass;
use melon_base::gfx::quad::DrawCall;
use melon_base::gfx::ui;

impl<P: crate::OnVulkan> Renderer<P> {
    /// UI quads, in GUI coordinates: `calls` of `frame.ui`.
    pub(crate) fn record_ui(
        &self,
        ip: &mut InPass<'_, '_>,
        frame: &Frame<'_>,
        calls: &[DrawCall],
    ) {
        let target = ui::Target::<majestix_vk::Vulkan> {
            pipelines: &self.pipelines.ui,
            gui_set: self.gui_uniforms.set(self.frames.current),
            vertices: self.ui_vertices.bound(self.frames.current),
            extent: self.swapchain.extent,
        };
        ui::record(ip, &target, frame.ui_size, calls, |texture| {
            &self.memory.textures.list[texture.0].set
        });
    }

    /// The HDR output's UI layer: `calls` into an image of their own,
    /// cleared transparent, which the output pass lays over the scene.
    pub(crate) fn record_ui_layer(
        &self,
        rec: &mut majestix_vk::Recording<'_>,
        frame: &Frame<'_>,
        calls: &[DrawCall],
    ) {
        use melon_base::gfx::vulkan::pass;
        let (Some(target), Some(targets)) = (&self.swapchain.ui_target, &self.hdr.output.targets)
        else {
            return;
        };
        let ui = targets.ui;
        let depth = self.swapchain.depth.map(|depth| depth.image());
        let undefined = vk::ImageLayout::UNDEFINED;
        let into: Vec<_> = std::iter::once(pass::color_in(ui, undefined))
            .chain(depth.map(|d| pass::depth_in(d, undefined)))
            .collect();
        rec.barrier(&majestix_vk::Barriers {
            images: &into,
            ..majestix_vk::Barriers::default()
        });
        let start = crate::PassStart::Clear;
        let mut in_pass = crate::pass::scene::begin(rec, target, start, [0.0; 4]);
        self.set_full_view(&mut in_pass);
        self.record_ui(&mut in_pass, frame, calls);
        drop(in_pass);
        // The output pass reads it.
        rec.barrier(&majestix_vk::Barriers {
            images: &[pass::color_out(
                ui,
                pass::ATTACHMENT,
                pass::AFTER,
            )],
            ..majestix_vk::Barriers::default()
        });
    }
}
