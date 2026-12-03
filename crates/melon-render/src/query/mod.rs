//! What the GPU measures: time and shading per pass, through the
//! platform's [`Timer`] (Vulkan's queries; none on GL yet).

mod times;

pub use times::{PassStats, Times, sum_by_pass};

use majestix_core::backend::Backend;

/// The platform's timestamps and pipeline statistics, marked through the
/// frame. What it provides measures nothing.
pub trait Timer<B: Backend> {
    /// Starts frame slot `slot` on `rec`, outside any pass.
    fn begin(&mut self, _rec: &mut B::Recording<'_>, _slot: usize) {}

    /// Ends the GPU work named `label`, which ran since the last mark;
    /// outside a pass.
    fn mark(&self, _rec: &mut B::Recording<'_>, _label: &'static str) {}

    /// [`mark`](Self::mark) in a pass.
    fn mark_in(&self, _ip: &mut B::InPass<'_, '_>, _label: &'static str) {}

    /// Names the work recorded from here on `label` for GPU profilers, up
    /// to the next mark or pass; outside a pass, it closes outside one.
    fn pass(&self, _rec: &mut B::Recording<'_>, _label: &'static str) {}

    /// [`pass`](Self::pass) in a pass, which it closes in.
    fn pass_in(&self, _ip: &mut B::InPass<'_, '_>, _label: &'static str) {}

    /// [`pass_in`](Self::pass_in), and counts the pass's shading up to the
    /// next mark or pass, in this pass.
    fn counted_pass(&self, _ip: &mut B::InPass<'_, '_>, _label: &'static str) {}

    /// Closes the open pass name and count, outside a pass.
    fn close_pass(&self, _rec: &mut B::Recording<'_>) {}

    /// [`close_pass`](Self::close_pass) in a pass.
    fn close_pass_in(&self, _ip: &mut B::InPass<'_, '_>) {}

    /// Ends the frame's recording; its times are read when slot `slot`
    /// comes round again.
    fn end(&mut self, _rec: &mut B::Recording<'_>, _slot: usize) {}

    /// The newest frame the GPU finished: its time and each pass's.
    fn last_frame(&self) -> (f32, &[(&'static str, f32)]) {
        (0.0, &[])
    }

    /// The newest counted frame's shading per pass, and how many were read
    /// so far (a new count means a new frame).
    fn last_stats(&self) -> (u64, &[(&'static str, PassStats)]) {
        (0, &[])
    }

    /// Counts the shading of every `every`th frame; 0 stops it.
    fn count_every(&mut self, _every: u32) {}

    /// The frame's GPU time and each pass's, smoothed.
    fn smoothed(&self) -> (f32, &[(&'static str, f32)]) {
        (0.0, &[])
    }

    /// F3's lines: the frame's GPU time, then each pass with its share;
    /// none without timings.
    fn lines(&self) -> Vec<String> {
        Vec::new()
    }

    /// Gives up what it made; the device was waited idle.
    fn destroy(&mut self) {}
}

/// No timings.
pub struct Untimed;

impl<B: Backend> Timer<B> for Untimed {}
