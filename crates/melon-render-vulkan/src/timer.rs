//! GPU time per pass for F3, from timestamp queries, and the shading per
//! pass from pipeline statistics queries.

use ash::vk;
use majestix_vk::{Commands, InPass, QueryPool, Recording};
use melon_render::query::{PassStats, Times, sum_by_pass};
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

pub struct GpuTimer {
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
            times: Times::new(f64::from(limits.timestamp_period), valid_bits),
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
        self.times.last_frame()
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
        self.times.smoothed()
    }

    /// F3's lines: the frame's GPU time, then each pass with its share.
    pub(crate) fn lines(&self) -> Vec<String> {
        if self.pools.is_empty() {
            return Vec::new();
        }
        self.times.lines()
    }
}

impl melon_render::query::Timer<majestix_vk::Vulkan> for GpuTimer {
    fn begin(&mut self, rec: &mut Recording<'_>, slot: usize) {
        Self::begin(self, rec, slot);
    }

    fn mark(&self, rec: &mut Recording<'_>, label: &'static str) {
        Self::mark(self, rec, label);
    }

    fn mark_in(&self, ip: &mut InPass<'_, '_>, label: &'static str) {
        Self::mark(self, ip, label);
    }

    fn pass(&self, rec: &mut Recording<'_>, label: &'static str) {
        Self::pass(self, rec, label);
    }

    fn pass_in(&self, ip: &mut InPass<'_, '_>, label: &'static str) {
        Self::pass(self, ip, label);
    }

    fn counted_pass(&self, ip: &mut InPass<'_, '_>, label: &'static str) {
        Self::counted_pass(self, ip, label);
    }

    fn close_pass(&self, rec: &mut Recording<'_>) {
        Self::close_pass(self, rec);
    }

    fn close_pass_in(&self, ip: &mut InPass<'_, '_>) {
        Self::close_pass(self, ip);
    }

    fn end(&mut self, rec: &mut Recording<'_>, slot: usize) {
        Self::end(self, rec, slot);
    }

    fn last_frame(&self) -> (f32, &[(&'static str, f32)]) {
        Self::last_frame(self)
    }

    fn last_stats(&self) -> (u64, &[(&'static str, PassStats)]) {
        Self::last_stats(self)
    }

    fn count_every(&mut self, every: u32) {
        Self::count_every(self, every);
    }

    fn smoothed(&self) -> (f32, &[(&'static str, f32)]) {
        Self::smoothed(self)
    }

    fn lines(&self) -> Vec<String> {
        Self::lines(self)
    }

    fn destroy(&mut self) {
        Self::destroy(self);
    }
}
