//! GPU time per pass for F3 and the benchmark, from Direct3D's timestamps,
//! and the shading per pass from its pipeline statistics: what Vulkan's
//! timer measures, folded by the same [`Times`] and [`sum_by_pass`].

use std::cell::{Cell, RefCell};

use majestix_core::backend::Commands;
use majestix_dx12::{Device, Direct3D12, InPass, Recording, Statistics, Timestamps};
use melon_render::query::{PassStats, Timer, Times, sum_by_pass};
use miraculix::cast::Cast;

/// Timestamps one frame may write.
const MAX_MARKS: usize = 32;
/// Passes one frame may count.
const MAX_COUNTED: usize = 24;

/// One frame slot's queries and what they held when it was last recorded.
struct Slot {
    marks: Timestamps,
    written: Vec<&'static str>,
    counts: Statistics,
    counted: Vec<&'static str>,
}

/// Where a mark goes: Direct3D records the same in and outside a pass.
trait Marks: Commands<Direct3D12> {
    fn stamp(&mut self, times: &Timestamps, index: u32);
    fn begin_count(&mut self, counts: &Statistics, index: u32);
    fn end_count(&mut self, counts: &Statistics, index: u32);
}

impl Marks for Recording<'_> {
    fn stamp(&mut self, times: &Timestamps, index: u32) {
        self.timestamp(times, index);
    }

    fn begin_count(&mut self, counts: &Statistics, index: u32) {
        self.begin_statistics(counts, index);
    }

    fn end_count(&mut self, counts: &Statistics, index: u32) {
        self.end_statistics(counts, index);
    }
}

impl Marks for InPass<'_, '_> {
    fn stamp(&mut self, times: &Timestamps, index: u32) {
        self.timestamp(times, index);
    }

    fn begin_count(&mut self, counts: &Statistics, index: u32) {
        self.begin_statistics(counts, index);
    }

    fn end_count(&mut self, counts: &Statistics, index: u32) {
        self.end_statistics(counts, index);
    }
}

/// Direct3D's [`Timer`]: one set of queries per frame in flight.
pub struct DxTimer {
    slots: Vec<Slot>,
    /// The slot being recorded, and its labels so far.
    current: Cell<Option<usize>>,
    labels: RefCell<Vec<&'static str>>,
    counted: RefCell<Vec<&'static str>>,
    /// The slot counts this frame, a count is open, a pass's name is.
    counting: Cell<bool>,
    count_open: Cell<bool>,
    label_open: Cell<bool>,
    times: Times,
    last_stats: Vec<(&'static str, PassStats)>,
    stats_read: u64,
    count_every: u32,
    frames_begun: u64,
}

impl DxTimer {
    /// Queries for `frames` frames in flight on `device`; none where it
    /// tells no timestamp frequency.
    pub(crate) fn new(device: &Device, frames: usize) -> Self {
        let frequency = device.timestamp_frequency().ok().filter(|&f| f > 0);
        let make = || -> majestix_dx12::Result<Slot> {
            Ok(Slot {
                marks: Timestamps::new(device, MAX_MARKS.wrapping_as::<u32>())?,
                written: Vec::new(),
                counts: Statistics::new(device, MAX_COUNTED.wrapping_as::<u32>())?,
                counted: Vec::new(),
            })
        };
        let slots = (0..frames)
            .filter(|_| frequency.is_some())
            .map_while(|_| make().ok())
            .collect();
        let period = 1e9 / frequency.unwrap_or(1).nearest_as::<f64>();
        Self {
            slots,
            current: Cell::new(None),
            labels: RefCell::default(),
            counted: RefCell::default(),
            counting: Cell::new(false),
            count_open: Cell::new(false),
            label_open: Cell::new(false),
            times: Times::new(period, 64),
            last_stats: Vec::new(),
            stats_read: 0,
            count_every: 0,
            frames_begun: 0,
        }
    }

    /// Takes in what slot `slot` measured the last time.
    fn take_in(&mut self, slot: usize) {
        let s = &mut self.slots[slot];
        let written = std::mem::take(&mut s.written);
        if written.len() > 1
            && let Some(ticks) = s.marks.fetched()
        {
            self.times.take_in(&written, &ticks);
        }
        let counted = std::mem::take(&mut s.counted);
        if !counted.is_empty()
            && let Some(counts) = s.counts.fetched()
        {
            let triples: Vec<[u64; 3]> = counts
                .iter()
                .map(|c| [c.vertex_shaders, c.drawn, c.fragment_shaders])
                .collect();
            self.last_stats = sum_by_pass(&counted, &triples);
            self.stats_read += 1;
        }
    }

    /// A timestamp after what was recorded so far, named `label`.
    fn write(&self, cmd: &mut impl Marks, label: &'static str) {
        let Some(slot) = self.current.get() else {
            return;
        };
        let mut labels = self.labels.borrow_mut();
        if labels.len() < MAX_MARKS {
            cmd.stamp(&self.slots[slot].marks, labels.len().wrapping_as::<u32>());
            labels.push(label);
        }
    }

    /// Names the work from here on `label` for GPU profilers (PIX).
    fn name(&self, cmd: &mut impl Marks, label: &'static str) {
        self.close(cmd);
        cmd.begin_label(label);
        self.label_open.set(true);
    }

    /// Starts counting the shading of the pass `label`.
    fn count(&self, cmd: &mut impl Marks, label: &'static str) {
        self.name(cmd, label);
        let Some(slot) = self.current.get().filter(|_| self.counting.get()) else {
            return;
        };
        let mut counted = self.counted.borrow_mut();
        if counted.len() < MAX_COUNTED {
            cmd.begin_count(&self.slots[slot].counts, counted.len().wrapping_as::<u32>());
            counted.push(label);
            self.count_open.set(true);
        }
    }

    /// Ends the open count and name, if any.
    fn close(&self, cmd: &mut impl Marks) {
        if self.count_open.replace(false)
            && let Some(slot) = self.current.get()
        {
            let last = self.counted.borrow().len().wrapping_as::<u32>() - 1;
            cmd.end_count(&self.slots[slot].counts, last);
        }
        if self.label_open.replace(false) {
            cmd.end_label();
        }
    }
}

impl Timer<Direct3D12> for DxTimer {
    fn begin(&mut self, rec: &mut Recording<'_>, slot: usize) {
        self.count_open.set(false);
        self.label_open.set(false);
        self.labels.borrow_mut().clear();
        self.counted.borrow_mut().clear();
        if slot >= self.slots.len() {
            self.current.set(None);
            return;
        }
        self.take_in(slot);
        self.frames_begun += 1;
        self.counting.set(
            self.count_every > 0
                && self
                    .frames_begun
                    .is_multiple_of(u64::from(self.count_every)),
        );
        self.current.set(Some(slot));
        self.write(rec, "start");
    }

    fn mark(&self, rec: &mut Recording<'_>, label: &'static str) {
        self.close(rec);
        self.write(rec, label);
    }

    fn mark_in(&self, ip: &mut InPass<'_, '_>, label: &'static str) {
        self.close(ip);
        self.write(ip, label);
    }

    fn pass(&self, rec: &mut Recording<'_>, label: &'static str) {
        self.name(rec, label);
    }

    fn pass_in(&self, ip: &mut InPass<'_, '_>, label: &'static str) {
        self.name(ip, label);
    }

    fn counted_pass(&self, ip: &mut InPass<'_, '_>, label: &'static str) {
        self.count(ip, label);
    }

    fn close_pass(&self, rec: &mut Recording<'_>) {
        self.close(rec);
    }

    fn close_pass_in(&self, ip: &mut InPass<'_, '_>) {
        self.close(ip);
    }

    fn end(&mut self, rec: &mut Recording<'_>, slot: usize) {
        self.close(rec);
        if let Some(s) = self.slots.get_mut(slot) {
            s.written = std::mem::take(&mut *self.labels.borrow_mut());
            s.counted = std::mem::take(&mut *self.counted.borrow_mut());
            if !s.written.is_empty() {
                rec.fetch_timestamps(&s.marks, s.written.len().wrapping_as::<u32>());
            }
            if !s.counted.is_empty() {
                rec.fetch_statistics(&s.counts, s.counted.len().wrapping_as::<u32>());
            }
        }
        self.current.set(None);
    }

    fn last_frame(&self) -> (f32, &[(&'static str, f32)]) {
        self.times.last_frame()
    }

    fn last_stats(&self) -> (u64, &[(&'static str, PassStats)]) {
        (self.stats_read, &self.last_stats)
    }

    fn count_every(&mut self, every: u32) {
        self.count_every = every;
    }

    fn smoothed(&self) -> (f32, &[(&'static str, f32)]) {
        self.times.smoothed()
    }

    fn lines(&self) -> Vec<String> {
        if self.slots.is_empty() {
            return Vec::new();
        }
        self.times.lines()
    }

    fn destroy(&mut self) {
        self.slots.clear();
    }
}
