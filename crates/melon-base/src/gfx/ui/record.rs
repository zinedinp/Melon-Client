//! Recording the UI's calls into an open pass.

use majestix_core::backend::{Backend, Commands, InPass};
use majestix_core::desc::{Extent, IndexType, Rect};
use miraculix::cast::Cast;

use super::pipelines::UiPipelines;
use super::vertices::Bound;
use crate::gfx::TextureId;
use crate::gfx::quad::DrawCall;

/// What UI quads are drawn with, and into what size.
pub struct Target<'a, B: Backend> {
    pub pipelines: &'a UiPipelines<B>,
    /// The GUI uniform blocks' set of the frame being recorded.
    pub gui_set: &'a B::BindSet,
    /// The frame's vertices and the indices.
    pub vertices: Bound<B>,
    /// The size of what is drawn into, in pixels.
    pub extent: Extent,
}

/// Records `calls` into the open pass, in GUI coordinates spanning
/// `ui_size`; `set_of` gives a texture's set.
pub fn record<'s, B: Backend>(
    pass: &mut B::InPass<'_, '_>,
    target: &Target<'_, B>,
    ui_size: (f32, f32),
    calls: &[DrawCall],
    set_of: impl Fn(TextureId) -> &'s B::BindSet,
) where
    B::BindSet: 's,
{
    let Some(first) = calls.first() else {
        return;
    };
    let push = [ui_size.0, ui_size.1];
    let mut applied = (first.program, first.blend);
    let mut bound = target.pipelines.get(applied.0, applied.1);
    pass.bind_pipeline(bound);
    pass.push(0, &push);
    let buffers = &target.vertices;
    pass.bind_vertex_buffers(0, &[(buffers.vertices, buffers.offset)]);
    pass.bind_index_buffer(buffers.indices, 0, IndexType::U32);
    pass.bind_set(1, target.gui_set, &[]);

    let size = (target.extent.width, target.extent.height);
    let scale = (
        size.0.nearest_as::<f32>() / ui_size.0,
        size.1.nearest_as::<f32>() / ui_size.1,
    );
    let full = Rect {
        x: 0,
        y: 0,
        width: size.0,
        height: size.1,
    };
    let mut scissor = full;
    pass.set_scissor(&full);
    for call in calls {
        let wanted = call
            .scissor
            .map_or(full, |rect| scissor_pixels(rect, scale, size));
        if wanted != scissor {
            pass.set_scissor(&wanted);
            scissor = wanted;
        }
        if (call.program, call.blend) != applied {
            applied = (call.program, call.blend);
            let pipeline = target.pipelines.get(applied.0, applied.1);
            if pipeline != bound {
                pass.bind_pipeline(pipeline);
                pass.push(0, &push);
                bound = pipeline;
            }
        }
        pass.bind_set(0, set_of(call.texture), &[]);
        pass.draw_indexed(call.count, 1, call.first, 0, 0);
    }
}

/// The leading calls whose vertices all fit in the first `vertices`.
#[must_use]
pub fn fitting(calls: &[DrawCall], vertices: usize) -> &[DrawCall] {
    &calls[..calls.partition_point(|c| (c.first + c.count) as usize / 6 * 4 <= vertices)]
}

/// A GUI scissor `[x, y, w, h]` in pixels, cut to `size`: no negative
/// offsets.
fn scissor_pixels([x, y, w, h]: [f32; 4], scale: (f32, f32), size: (u32, u32)) -> Rect {
    let span = |start: f32, len: f32, scale: f32, max: u32| {
        let from = (start * scale).round().saturating_as::<i64>();
        let to = from.saturating_add((len * scale).round().max(0.0).saturating_as::<i64>());
        let (from, to) = (from.clamp(0, max.into()), to.clamp(0, max.into()));
        (from.wrapping_as::<i32>(), (to - from).wrapping_as::<u32>())
    };
    let (x, width) = span(x, w, scale.0, size.0);
    let (y, height) = span(y, h, scale.1, size.1);
    Rect {
        x,
        y,
        width,
        height,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gfx::quad::{BlendMode, Program};

    #[test]
    fn unbounded_scissors_fill_the_screen() {
        let full = Rect {
            x: 0,
            y: 0,
            width: 800,
            height: 600,
        };
        assert_eq!(
            scissor_pixels([0.0, 0.0, f32::INFINITY, f32::MAX], (2.0, 2.0), (800, 600)),
            full
        );
    }

    #[test]
    fn scissors_off_the_edge_keep_their_pixels_on_screen() {
        let size = (800, 600);
        let rect = |x, y, width, height| Rect {
            x,
            y,
            width,
            height,
        };
        assert_eq!(
            scissor_pixels([10.0, 20.0, 30.0, 40.0], (2.0, 2.0), size),
            rect(20, 40, 60, 80)
        );
        assert_eq!(
            scissor_pixels([-10.0, -5.0, 30.0, 40.0], (2.0, 2.0), size),
            rect(0, 0, 40, 70)
        );
        assert_eq!(
            scissor_pixels([390.0, 290.0, 30.0, 40.0], (2.0, 2.0), size),
            rect(780, 580, 20, 20)
        );
        assert_eq!(
            scissor_pixels([-50.0, 0.0, 20.0, -3.0], (2.0, 2.0), size),
            rect(0, 0, 0, 0)
        );
    }

    fn call(first: u32, count: u32) -> DrawCall {
        DrawCall {
            texture: TextureId(0),
            first,
            count,
            scissor: None,
            blend: BlendMode::Alpha,
            program: Program::Sprite,
        }
    }

    #[test]
    fn calls_past_the_buffer_are_dropped_whole() {
        let calls = [call(0, 6), call(6, 6), call(12, 6)];
        assert_eq!(fitting(&calls, 12).len(), 3);
        assert_eq!(fitting(&calls, 11).len(), 2);
        assert_eq!(fitting(&calls, 3).len(), 0);
    }
}
