//! Recording the UI quads over the scene.

use crate::{Frame, Renderer, frame, pipeline};
use ash::vk;
use melon_base::gfx::quad::DrawCall;

impl Renderer {
    /// UI quads, in GUI coordinates: `calls` of `frame.ui`.
    pub(crate) unsafe fn record_ui(
        &self,
        cmd: vk::CommandBuffer,
        frame: &Frame<'_>,
        calls: &[DrawCall],
        full_scissor: vk::Rect2D,
    ) {
        let target = pipeline::ui::Target {
            device: &self.device,
            cmd,
            pipelines: &self.pipelines.ui,
            gui_set: self.gui_uniforms.set(self.frames.current),
            vertices: self.ui_vertices.bound(self.frames.current),
            extent: self.swapchain.extent,
        };
        // SAFETY: the command buffer is recording, and what it uses lives until the frame's fence.
        unsafe {
            pipeline::ui::record(&target, frame.ui_size, calls, full_scissor, |texture| {
                self.textures.list[texture.0].descriptor_set()
            })
        };
    }

    /// The HDR output's UI layer: `calls` into an image of their own,
    /// cleared transparent, which the output pass lays over the scene.
    pub(crate) unsafe fn record_ui_layer(
        &self,
        rec: &mut majestix_vk::Recording<'_>,
        frame: &Frame<'_>,
        calls: &[DrawCall],
    ) {
        use melon_base::gfx::pass;
        let (Some(target), Some(targets)) = (&self.swapchain.ui_target, &self.output.targets)
        else {
            return;
        };
        let ui = targets.ui;
        let depth = self.swapchain.depth.0.map(|(image, _)| image);
        let extent = self.swapchain.extent;
        let whole = vk::Rect2D {
            offset: vk::Offset2D::default(),
            extent,
        };
        let clear = [
            vk::ClearValue {
                color: vk::ClearColorValue { float32: [0.0; 4] },
            },
            vk::ClearValue {
                depth_stencil: vk::ClearDepthStencilValue {
                    depth: frame::DEPTH_CLEAR,
                    stencil: 0,
                },
            },
        ];
        let undefined = vk::ImageLayout::UNDEFINED;
        let into: Vec<_> = std::iter::once(pass::color_in(ui, undefined))
            .chain(depth.map(|d| pass::depth_in(d, undefined)))
            .collect();
        rec.barrier(&majestix_vk::Barriers {
            images: &into,
            ..majestix_vk::Barriers::default()
        });
        let cmd = rec.raw();
        let in_pass = rec.begin_pass(target, &clear);
        // SAFETY: the command buffer is recording, and what it uses lives until the frame's fence.
        unsafe {
            self.device.cmd_set_viewport(
                cmd,
                0,
                &[vk::Viewport {
                    x: 0.0,
                    y: 0.0,
                    width: extent.width as f32,
                    height: extent.height as f32,
                    min_depth: 0.0,
                    max_depth: 1.0,
                }],
            );
            self.device.cmd_set_scissor(cmd, 0, &[whole]);
            self.record_ui(cmd, frame, calls, whole);
        }
        drop(in_pass);
        // The output pass reads it.
        rec.barrier(&majestix_vk::Barriers {
            images: &[pass::color_out(
                ui,
                vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
                pass::AFTER,
            )],
            ..majestix_vk::Barriers::default()
        });
    }
}
