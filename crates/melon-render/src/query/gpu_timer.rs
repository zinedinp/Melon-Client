//! GPU time per pass for F3, from timestamp queries.

use ash::vk;
use majestix_vk::{Commands, InPass, QueryPool, Recording};
use miraculix::cast::Cast;
use std::cell::{Cell, RefCell};

/// Timestamps one frame may write.
const MAX_MARKS: u32 = 24;
/// Pipeline statistics queries one frame may use: one per counted pass.
const MAX_COUNTED: u32 = 24;
/// What each counted pass records, in the order the results come in
/// (by bit: vertex shader 2, clipping primitives 6, fragment shader 7).
const COUNTED: vk::QueryPipelineStatisticFlags = vk::QueryPipelineStatisticFlags::from_raw(
    vk::QueryPipelineStatisticFlags::VERTEX_SHADER_INVOCATIONS.as_raw()
        | vk::QueryPipelineStatisticFlags::CLIPPING_PRIMITIVES.as_raw()
        | vk::QueryPipelineStatisticFlags::FRAGMENT_SHADER_INVOCATIONS.as_raw(),
);

/// How much shading one pass did in a frame, from a pipeline statistics
/// query: what the GPU's shader cores were given, not how long it took.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PassStats {
    /// Vertex shader invocations (after the post-transform cache).
    pub vertices: u64,
    /// Primitives that came out of clipping, so reached the rasterizer.
    pub primitives: u64,
    /// Fragment shader invocations: fragments early depth testing did not
    /// reject. Divided by the screen's pixels, the pass's overdraw.
    pub fragments: u64,
}

impl std::ops::AddAssign for PassStats {
    fn add_assign(&mut self, other: Self) {
        self.vertices += other.vertices;
        self.primitives += other.primitives;
        self.fragments += other.fragments;
    }
}
/// How much each frame moves the average: about the last 30 frames count.
const SMOOTHING: f32 = 1.0 / 30.0;

/// Timestamps turned into milliseconds per pass.
struct Times {
    /// Nanoseconds per timestamp tick.
    period_ns: f64,
    /// The bits a timestamp holds (`timestampValidBits`).
    valid_mask: u64,
    /// Smoothed milliseconds per label, in the order first seen.
    phases: Vec<(&'static str, f32)>,
    total_ms: f32,
    /// The newest frame read back, unsmoothed, for the benchmark.
    last: Vec<(&'static str, f32)>,
    last_total_ms: f32,
}

pub(crate) struct GpuTimer {
    /// What the pools are read back through.
    layer: majestix_vk::Device,
    /// One per frame in flight; empty when the queue can't time.
    pools: Vec<QueryPool>,
    /// What each slot's pool holds from its last frame, in order.
    written: Vec<Vec<&'static str>>,
    /// The frame being recorded: its pool and labels so far.
    pool: Cell<Option<QueryPool>>,
    labels: RefCell<Vec<&'static str>>,
    times: Times,
    /// Whether each pass is named in the command buffer for GPU profilers
    /// (Nsight Graphics, `RenderDoc`), see [`Self::pass`]: `VK_EXT_debug_utils` is on.
    pass_labels: bool,
    /// Whether a pass label is open in the frame being recorded.
    label_open: Cell<bool>,
    /// Pipeline statistics, one pool per frame in flight; empty without
    /// `pipelineStatisticsQuery`. Like the timestamps: what each slot's pool
    /// holds, the frame's pool and passes so far, and whether one is open.
    count_pools: Vec<QueryPool>,
    counted_written: Vec<Vec<&'static str>>,
    count_pool: Cell<Option<QueryPool>>,
    counted: RefCell<Vec<&'static str>>,
    count_open: Cell<bool>,
    /// The newest frame's statistics per pass, for the benchmark.
    last_stats: Vec<(&'static str, PassStats)>,
    /// How many times `last_stats` was read back.
    stats_read: u64,
    /// Every how many frames the shading is counted; 0: never. Reading the
    /// statistics back costs some drivers half a millisecond (Intel Arc).
    count_every: u32,
    frames_begun: u64,
}

impl GpuTimer {
    /// `valid_bits` is the queue family's `timestampValidBits`; 0 means no timer.
    pub(crate) fn new(
        layer: &majestix_vk::Device,
        limits: &vk::PhysicalDeviceLimits,
        valid_bits: u32,
        frames: usize,
        statistics: bool,
    ) -> Self {
        let supported = valid_bits > 0 && limits.timestamp_compute_and_graphics == vk::TRUE;
        let pools = if supported {
            (0..frames)
                .map_while(|_| {
                    layer
                        .create_query_pool(vk::QueryType::TIMESTAMP, MAX_MARKS)
                        .ok()
                })
                .collect()
        } else {
            Vec::new()
        };
        let count_pools: Vec<QueryPool> = if statistics {
            (0..frames)
                .map_while(|_| layer.create_statistics_pool(COUNTED, MAX_COUNTED).ok())
                .collect()
        } else {
            Vec::new()
        };
        Self {
            layer: layer.clone(),
            written: vec![Vec::new(); pools.len()],
            pools,
            pool: Cell::new(None),
            labels: RefCell::default(),
            times: Times {
                period_ns: f64::from(limits.timestamp_period),
                valid_mask: if valid_bits >= 64 {
                    u64::MAX
                } else {
                    (1u64 << valid_bits) - 1
                },
                phases: Vec::new(),
                total_ms: 0.0,
                last: Vec::new(),
                last_total_ms: 0.0,
            },
            pass_labels: layer.debug_utils(),
            label_open: Cell::new(false),
            counted_written: vec![Vec::new(); count_pools.len()],
            count_pools,
            count_pool: Cell::new(None),
            counted: RefCell::default(),
            count_open: Cell::new(false),
            last_stats: Vec::new(),
            stats_read: 0,
            count_every: 0,
            frames_begun: 0,
        }
    }

    /// Retires the pools.
    pub(crate) fn destroy(&mut self) {
        for pool in self.pools.drain(..).chain(self.count_pools.drain(..)) {
            self.layer.retire(pool);
        }
    }

    /// Starts frame slot `slot` on `rec`, outside any pass.
    pub(crate) fn begin(&mut self, rec: &mut Recording<'_>, slot: usize) {
        self.label_open.set(false);
        self.count_open.set(false);
        self.begin_counting(rec, slot);
        self.labels.borrow_mut().clear();
        let Some(&pool) = self.pools.get(slot) else {
            return;
        };
        let written = std::mem::take(&mut self.written[slot]);
        if written.len() > 1
            && let Ok(Some(ticks)) =
                self.layer
                    .query_results(pool, 0, written.len().wrapping_as::<u32>())
        {
            self.times.take_in(&written, &ticks);
        }
        rec.reset_query_pool(pool, 0, MAX_MARKS);
        self.pool.set(Some(pool));
        self.write(rec, vk::PipelineStageFlags::TOP_OF_PIPE, "start");
    }

    /// Reads back what slot `slot` counted the last time, then readies its
    /// pool for this frame if it is one of the counted.
    fn begin_counting(&mut self, rec: &mut Recording<'_>, slot: usize) {
        self.counted.borrow_mut().clear();
        let Some(&pool) = self.count_pools.get(slot) else {
            return;
        };
        let written = std::mem::take(&mut self.counted_written[slot]);
        if !written.is_empty()
            && let Ok(Some(results)) =
                self.layer
                    .query_results(pool, 0, written.len().wrapping_as::<u32>())
        {
            self.last_stats = sum_by_pass(&written, results.as_chunks::<3>().0);
            self.stats_read += 1;
        }
        self.frames_begun += 1;
        let counts = self.count_every > 0
            && self
                .frames_begun
                .is_multiple_of(u64::from(self.count_every));
        if !counts {
            self.count_pool.set(None);
            return;
        }
        rec.reset_query_pool(pool, 0, MAX_COUNTED);
        self.count_pool.set(Some(pool));
    }

    /// Ends the GPU work named `label`, which ran since the last mark.
    pub(crate) fn mark(&self, cmd: &mut Commands<'_>, label: &'static str) {
        self.close_pass(cmd);
        self.write(cmd, vk::PipelineStageFlags::BOTTOM_OF_PIPE, label);
    }

    /// Opens a debug label `label` for the work recorded from here on, up to
    /// the next [`Self::mark`] (or the next `pass`, or the frame's end). GPU
    /// profilers show the pass under that name; without a profiler attached
    /// the driver ignores it. Opened in a pass, it closes in that pass;
    /// opened outside, outside one.
    pub(crate) fn pass(&self, cmd: &mut Commands<'_>, label: &'static str) {
        if !self.pass_labels {
            return;
        }
        self.close_pass(cmd);
        cmd.begin_label(label, [0.0; 4]);
        self.label_open.set(true);
    }

    /// [`Self::pass`], and counts the pass's shading as well (see
    /// [`PassStats`]) up to the next [`Self::mark`] or `pass`, in this pass:
    /// a pipeline statistics query ends in the subpass it began in.
    pub(crate) fn counted_pass(&self, ip: &mut InPass<'_, '_>, label: &'static str) {
        self.pass(ip, label);
        let Some(pool) = self.count_pool.get() else {
            return;
        };
        let mut counted = self.counted.borrow_mut();
        if counted.len() >= MAX_COUNTED as usize {
            return;
        }
        ip.begin_query(pool, counted.len().wrapping_as::<u32>(), false);
        counted.push(label);
        self.count_open.set(true);
    }

    /// Closes the open pass label and pipeline statistics query, if any.
    pub(crate) fn close_pass(&self, cmd: &mut Commands<'_>) {
        if self.count_open.replace(false)
            && let Some(pool) = self.count_pool.get()
        {
            let index = self.counted.borrow().len().wrapping_as::<u32>() - 1;
            cmd.end_query(pool, index);
        }
        if self.label_open.replace(false) {
            cmd.end_label();
        }
    }

    /// Ends the frame's recording; its times are read when its slot comes round again.
    pub(crate) fn end(&mut self, cmd: &mut Commands<'_>, slot: usize) {
        self.close_pass(cmd);
        if let Some(written) = self.written.get_mut(slot) {
            *written = std::mem::take(&mut *self.labels.borrow_mut());
        }
        self.pool.set(None);
        if let Some(written) = self.counted_written.get_mut(slot) {
            *written = std::mem::take(&mut *self.counted.borrow_mut());
        }
        self.count_pool.set(None);
    }

    fn write(&self, cmd: &mut Commands<'_>, stage: vk::PipelineStageFlags, label: &'static str) {
        let Some(pool) = self.pool.get() else {
            return;
        };
        let mut labels = self.labels.borrow_mut();
        if labels.len() >= MAX_MARKS as usize {
            return;
        }
        cmd.write_timestamp(stage, pool, labels.len().wrapping_as::<u32>());
        labels.push(label);
    }

    /// The newest frame the GPU finished: its time and each pass's.
    pub(crate) fn last_frame(&self) -> (f32, &[(&'static str, f32)]) {
        (self.times.last_total_ms, &self.times.last)
    }

    /// The newest counted frame's shading per pass, and how many were read
    /// so far (a new count means a new frame).
    pub(crate) fn last_stats(&self) -> (u64, &[(&'static str, PassStats)]) {
        (self.stats_read, &self.last_stats)
    }

    /// Counts the shading of every `every`th frame; 0 stops it.
    pub(crate) fn count_every(&mut self, every: u32) {
        self.count_every = every;
    }

    /// The frame's GPU time and each pass's, smoothed, in the order first seen.
    pub(crate) fn smoothed(&self) -> (f32, &[(&'static str, f32)]) {
        (self.times.total_ms, &self.times.phases)
    }

    /// F3's lines: the frame's GPU time, then each pass with its share.
    pub(crate) fn lines(&self) -> Vec<String> {
        if self.pools.is_empty() {
            return Vec::new();
        }
        self.times.lines()
    }
}

impl Times {
    /// Folds one frame's timestamps into the averages.
    fn take_in(&mut self, labels: &[&'static str], ticks: &[u64]) {
        let ms = |from: u64, to: u64| {
            let delta = to.wrapping_sub(from) & self.valid_mask;
            (delta.nearest_as::<f64>() * self.period_ns / 1_000_000.0).nearest_as::<f32>()
        };
        let mut frame: Vec<(&'static str, f32)> = Vec::new();
        for (pair, &label) in ticks.windows(2).zip(&labels[1..]) {
            let spent = ms(pair[0], pair[1]);
            match frame.iter_mut().find(|(name, _)| *name == label) {
                Some((_, sum)) => *sum += spent,
                None => frame.push((label, spent)),
            }
        }
        for (name, average) in &mut self.phases {
            let spent = frame
                .iter()
                .find(|(n, _)| n == name)
                .map_or(0.0, |&(_, ms)| ms);
            *average += (spent - *average) * SMOOTHING;
        }
        for &(name, spent) in &frame {
            if !self.phases.iter().any(|(n, _)| *n == name) {
                self.phases.push((name, spent));
            }
        }
        let total = ms(ticks[0], ticks[ticks.len() - 1]);
        self.total_ms += (total - self.total_ms) * SMOOTHING;
        self.last = frame;
        self.last_total_ms = total;
    }

    /// The frame's GPU time, then each pass with its share.
    fn lines(&self) -> Vec<String> {
        let mut lines = vec![format!("Frame: {:.2} ms (GPU)", self.total_ms)];
        let total = self.total_ms.max(f32::EPSILON);
        lines.extend(
            self.phases
                .iter()
                .map(|(name, ms)| format!("  {name}: {ms:.2} ms ({:.0}%)", ms / total * 100.0)),
        );
        lines
    }
}

/// One frame's pipeline statistics, `[vertex, primitive, fragment]` per
/// query in `results`, summed per pass name in the order first seen.
fn sum_by_pass(labels: &[&'static str], results: &[[u64; 3]]) -> Vec<(&'static str, PassStats)> {
    let mut frame: Vec<(&'static str, PassStats)> = Vec::new();
    for (&label, &[vertices, primitives, fragments]) in labels.iter().zip(results) {
        let stats = PassStats {
            vertices,
            primitives,
            fragments,
        };
        match frame.iter_mut().find(|(name, _)| *name == label) {
            Some((_, sum)) => *sum += stats,
            None => frame.push((label, stats)),
        }
    }
    frame
}

#[cfg(test)]
mod tests {
    use super::*;

    fn timer() -> Times {
        Times {
            period_ns: 1.0,
            valid_mask: u64::MAX,
            phases: Vec::new(),
            total_ms: 0.0,
            last: Vec::new(),
            last_total_ms: 0.0,
        }
    }

    #[test]
    fn statistics_add_up_per_pass_in_first_seen_order() {
        let stats = sum_by_pass(
            &["solid", "cutout", "solid"],
            &[[4, 2, 100], [8, 4, 50], [1, 1, 10]],
        );
        assert_eq!(
            stats,
            vec![
                (
                    "solid",
                    PassStats {
                        vertices: 5,
                        primitives: 3,
                        fragments: 110
                    }
                ),
                (
                    "cutout",
                    PassStats {
                        vertices: 8,
                        primitives: 4,
                        fragments: 50
                    }
                ),
            ]
        );
    }

    #[test]
    fn each_label_gets_the_time_since_the_mark_before() {
        let mut timer = timer();
        let labels = ["start", "upload", "solid", "ui"];
        let ticks = [10_000_000, 11_000_000, 14_000_000, 16_000_000];
        timer.take_in(&labels, &ticks);
        assert_eq!(
            timer.phases,
            vec![("upload", 1.0), ("solid", 3.0), ("ui", 2.0)]
        );
        assert!((timer.total_ms - 6.0 * SMOOTHING).abs() < 1e-6);
    }

    #[test]
    fn a_wrapped_counter_still_measures_forward() {
        let mut timer = timer();
        timer.valid_mask = (1 << 36) - 1;
        timer.take_in(&["start", "solid"], &[(1 << 36) - 500, 1_500]);
        assert!((timer.phases[0].1 - 0.002).abs() < 1e-6);
    }

    #[test]
    fn a_pass_missing_this_frame_fades_out() {
        let mut timer = timer();
        timer.take_in(&["start", "solid"], &[0, 1_000_000]);
        timer.take_in(&["start", "ui"], &[0, 1_000_000]);
        assert!((timer.phases[0].1 - (1.0 - SMOOTHING)).abs() < 1e-6);
        assert_eq!(timer.phases[1], ("ui", 1.0));
    }
}
