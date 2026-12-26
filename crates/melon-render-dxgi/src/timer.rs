//! GPU time per pass for F3 and the benchmark, from Direct3D's timestamps,
//! and the shading per pass from its pipeline statistics: what Vulkan's
//! timer measures, folded by the same [`Times`] and [`sum_by_pass`].

use std::cell::{Cell, RefCell};

use majestix_core::backend::Backend;
use melon_render::query::{PassStats, Timer, Times, sum_by_pass};
use miraculix::cast::Cast;

use crate::{Device, Direct3D, Mark};

type Recording<'a, D> = <<D as Direct3D>::B as Backend>::Recording<'a>;
type InPass<'r, 'a, D> = <<D as Direct3D>::B as Backend>::InPass<'r, 'a>;

/// Timestamps one frame may write.
const MAX_MARKS: usize = 32;
/// Passes one frame may count.
const MAX_COUNTED: usize = 24;

/// One frame slot's queries and what they held when it was last recorded.
struct Slot<D: Direct3D> {
    marks: D::Timestamps,
    written: Vec<&'static str>,
    counts: D::Statistics,
    counted: Vec<&'static str>,
}

/// Where a mark goes: a recording or a pass of it.
type Put<'p, D> = &'p mut dyn FnMut(Mark<'_, D>);

/// Direct3D's [`Timer`]: one set of queries per frame in flight.
pub struct DxTimer<D: Direct3D> {
    slots: Vec<Slot<D>>,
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

impl<D: Direct3D> DxTimer<D> {
    /// Queries for `frames` frames in flight on `device`; none where it
    /// tells no times.
    #[must_use]
    pub fn new(device: &Device<D>, frames: usize) -> Self {
        let period = D::period(device);
        let make = || {
            Some(Slot {
                marks: D::timestamps(device, MAX_MARKS.wrapping_as::<u32>())?,
                written: Vec::new(),
                counts: D::statistics(device, MAX_COUNTED.wrapping_as::<u32>())?,
                counted: Vec::new(),
            })
        };
        let slots = (0..frames)
            .filter(|_| period.is_some())
            .map_while(|_| make())
            .collect();
        Self {
            slots,
            current: Cell::new(None),
            labels: RefCell::default(),
            counted: RefCell::default(),
            counting: Cell::new(false),
            count_open: Cell::new(false),
            label_open: Cell::new(false),
            times: Times::new(period.unwrap_or(1.0), 64),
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
            && let Some(ticks) = D::ticks(&s.marks)
        {
            self.times.take_in(&written, &ticks);
        }
        let counted = std::mem::take(&mut s.counted);
        if !counted.is_empty()
            && let Some(triples) = D::counts(&s.counts)
        {
            self.last_stats = sum_by_pass(&counted, &triples);
            self.stats_read += 1;
        }
    }

    /// A timestamp after what was recorded so far, named `label`.
    fn write(&self, put: Put<'_, D>, label: &'static str) {
        let Some(slot) = self.current.get() else {
            return;
        };
        let mut labels = self.labels.borrow_mut();
        if labels.len() < MAX_MARKS {
            let index = labels.len().wrapping_as::<u32>();
            put(Mark::Time(&self.slots[slot].marks, index));
            labels.push(label);
        }
    }

    /// Names the work from here on `label` for GPU profilers (PIX).
    fn name(&self, put: Put<'_, D>, label: &'static str) {
        self.close(put);
        put(Mark::Label(label));
        self.label_open.set(true);
    }

    /// Starts counting the shading of the pass `label`.
    fn count(&self, put: Put<'_, D>, label: &'static str) {
        self.name(put, label);
        let Some(slot) = self.current.get().filter(|_| self.counting.get()) else {
            return;
        };
        let mut counted = self.counted.borrow_mut();
        if counted.len() < MAX_COUNTED {
            let index = counted.len().wrapping_as::<u32>();
            put(Mark::Count(&self.slots[slot].counts, index));
            counted.push(label);
            self.count_open.set(true);
        }
    }

    /// Ends the open count and name, if any.
    fn close(&self, put: Put<'_, D>) {
        if self.count_open.replace(false)
            && let Some(slot) = self.current.get()
        {
            let last = self.counted.borrow().len().wrapping_as::<u32>() - 1;
            put(Mark::EndCount(&self.slots[slot].counts, last));
        }
        if self.label_open.replace(false) {
            put(Mark::EndLabel);
        }
    }
}

impl<D: Direct3D> Timer<D::B> for DxTimer<D> {
    fn begin(&mut self, rec: &mut Recording<'_, D>, slot: usize) {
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
        self.write(&mut |m| D::mark(rec, m), "start");
    }

    fn mark(&self, rec: &mut Recording<'_, D>, label: &'static str) {
        let put: Put<'_, D> = &mut |m| D::mark(rec, m);
        self.close(put);
        self.write(put, label);
    }

    fn mark_in(&self, ip: &mut InPass<'_, '_, D>, label: &'static str) {
        let put: Put<'_, D> = &mut |m| D::mark_in(ip, m);
        self.close(put);
        self.write(put, label);
    }

    fn pass(&self, rec: &mut Recording<'_, D>, label: &'static str) {
        self.name(&mut |m| D::mark(rec, m), label);
    }

    fn pass_in(&self, ip: &mut InPass<'_, '_, D>, label: &'static str) {
        self.name(&mut |m| D::mark_in(ip, m), label);
    }

    fn counted_pass(&self, ip: &mut InPass<'_, '_, D>, label: &'static str) {
        self.count(&mut |m| D::mark_in(ip, m), label);
    }

    fn close_pass(&self, rec: &mut Recording<'_, D>) {
        self.close(&mut |m| D::mark(rec, m));
    }

    fn close_pass_in(&self, ip: &mut InPass<'_, '_, D>) {
        self.close(&mut |m| D::mark_in(ip, m));
    }

    fn end(&mut self, rec: &mut Recording<'_, D>, slot: usize) {
        self.close(&mut |m| D::mark(rec, m));
        if let Some(s) = self.slots.get_mut(slot) {
            s.written = std::mem::take(&mut *self.labels.borrow_mut());
            s.counted = std::mem::take(&mut *self.counted.borrow_mut());
            if !s.written.is_empty() {
                D::fetch_times(rec, &s.marks, s.written.len().wrapping_as::<u32>());
            }
            if !s.counted.is_empty() {
                D::fetch_counts(rec, &s.counts, s.counted.len().wrapping_as::<u32>());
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
