//! GPU time per pass for F3 and the benchmark, from GL's timestamp queries
//! (`glQueryCounter`, core since 3.3), and the shading per pass from its
//! pipeline statistics queries (core since 4.6), both through majestix-gl's
//! queries: what Vulkan's timer measures, folded by the same [`Times`] and
//! [`sum_by_pass`].

use std::cell::{Cell, RefCell};

use majestix_gl::{Commands, Counter, Device, InPass, OpenGl, Query, Recording};
use melon_render::query::{PassStats, Timer, Times, sum_by_pass};

/// Timestamps one frame may write.
const MAX_MARKS: usize = 32;
/// Passes one frame may count.
const MAX_COUNTED: usize = 24;
/// What each counted pass records, in [`PassStats`]' order.
const COUNTED: [Counter; 3] = [
    Counter::VertexShaderInvocations,
    Counter::ClippingOutputPrimitives,
    Counter::FragmentShaderInvocations,
];

/// One frame slot's queries and what they held when it was last recorded.
struct Slot {
    marks: Vec<Query>,
    written: Vec<&'static str>,
    /// Three per counted pass, in [`COUNTED`]'s order.
    counts: Vec<Query>,
    counted: Vec<&'static str>,
}

/// GL's [`Timer`]: one set of queries per frame in flight.
pub struct GlTimer {
    device: Device,
    slots: Vec<Slot>,
    /// The slot being recorded, and its labels so far.
    current: Cell<Option<usize>>,
    labels: RefCell<Vec<&'static str>>,
    counted: RefCell<Vec<&'static str>>,
    /// The slot counts this frame, and a count is open.
    counting: Cell<bool>,
    count_open: Cell<bool>,
    times: Times,
    last_stats: Vec<(&'static str, PassStats)>,
    stats_read: u64,
    /// Pipeline statistics queries exist (GL 4.6, or the ARB extension).
    statistics: bool,
    count_every: u32,
    frames_begun: u64,
}

impl GlTimer {
    /// Queries for `frames` frames in flight on `device`; none when its
    /// context can't write timestamps.
    pub(crate) fn new(device: &Device, frames: usize) -> Self {
        let statistics = COUNTED.iter().all(|&c| device.counts(c));
        let make = |n: usize| -> Option<Vec<Query>> {
            (0..n).map(|_| device.create_query().ok()).collect()
        };
        let slots = (0..frames)
            .filter(|_| device.timestamps())
            .map_while(|_| {
                Some(Slot {
                    marks: make(MAX_MARKS)?,
                    written: Vec::new(),
                    counts: if statistics {
                        make(MAX_COUNTED * COUNTED.len())?
                    } else {
                        Vec::new()
                    },
                    counted: Vec::new(),
                })
            })
            .collect();
        Self {
            device: device.clone(),
            slots,
            current: Cell::new(None),
            labels: RefCell::default(),
            counted: RefCell::default(),
            counting: Cell::new(false),
            count_open: Cell::new(false),
            // GL's timestamps are nanoseconds, all 64 bits of them.
            times: Times::new(1.0, 64),
            last_stats: Vec::new(),
            stats_read: 0,
            statistics,
            count_every: 0,
            frames_begun: 0,
        }
    }

    /// `queries`' results, unless the last isn't in yet (the frame they
    /// belong to finished, so that only happens on a driver that lags).
    fn results(&self, queries: &[Query]) -> Option<Vec<u64>> {
        self.device.query_results(queries)
    }

    /// Reads back what slot `slot` measured the last time and starts it
    /// again.
    fn begin_slot(&mut self, cmd: &mut Commands<'_>, slot: usize) {
        self.count_open.set(false);
        self.labels.borrow_mut().clear();
        self.counted.borrow_mut().clear();
        let Some(s) = self.slots.get(slot) else {
            self.current.set(None);
            return;
        };
        let written = &s.written;
        if written.len() > 1
            && let Some(ticks) = self.results(&s.marks[..written.len()])
        {
            let written = written.clone();
            self.times.take_in(&written, &ticks);
        }
        let s = &self.slots[slot];
        if !s.counted.is_empty()
            && let Some(results) = self.results(&s.counts[..s.counted.len() * COUNTED.len()])
        {
            let triples: Vec<[u64; 3]> = results.as_chunks::<3>().0.to_vec();
            self.last_stats = sum_by_pass(&s.counted.clone(), &triples);
            self.stats_read += 1;
        }
        self.frames_begun += 1;
        self.counting.set(
            self.statistics
                && self.count_every > 0
                && self
                    .frames_begun
                    .is_multiple_of(u64::from(self.count_every)),
        );
        self.current.set(Some(slot));
        self.write(cmd, "start");
    }

    /// A timestamp after what was issued so far, named `label`.
    fn write(&self, cmd: &mut Commands<'_>, label: &'static str) {
        let Some(slot) = self.current.get() else {
            return;
        };
        let mut labels = self.labels.borrow_mut();
        let Some(&query) = self.slots[slot].marks.get(labels.len()) else {
            return;
        };
        cmd.write_timestamp(query);
        labels.push(label);
    }

    /// Starts counting the shading of the pass `label`.
    fn count(&self, cmd: &mut Commands<'_>, label: &'static str) {
        self.close(cmd);
        let Some(slot) = self.current.get().filter(|_| self.counting.get()) else {
            return;
        };
        let mut counted = self.counted.borrow_mut();
        if counted.len() >= MAX_COUNTED {
            return;
        }
        let first = counted.len() * COUNTED.len();
        for (&counter, &query) in COUNTED.iter().zip(&self.slots[slot].counts[first..]) {
            cmd.begin_query(counter, query);
        }
        counted.push(label);
        self.count_open.set(true);
    }

    /// Ends the open count, if any.
    fn close(&self, cmd: &mut Commands<'_>) {
        if self.count_open.replace(false) {
            for counter in COUNTED {
                cmd.end_query(counter);
            }
        }
    }

    /// Ends the frame: slot `slot` holds what was written.
    fn end_slot(&mut self, cmd: &mut Commands<'_>, slot: usize) {
        self.close(cmd);
        if let Some(s) = self.slots.get_mut(slot) {
            s.written = std::mem::take(&mut *self.labels.borrow_mut());
            s.counted = std::mem::take(&mut *self.counted.borrow_mut());
        }
        self.current.set(None);
    }
}

impl Timer<OpenGl> for GlTimer {
    fn begin(&mut self, rec: &mut Recording<'_>, slot: usize) {
        self.begin_slot(rec, slot);
    }

    fn mark(&self, rec: &mut Recording<'_>, label: &'static str) {
        self.close(rec);
        self.write(rec, label);
    }

    fn mark_in(&self, ip: &mut InPass<'_, '_>, label: &'static str) {
        self.close(ip);
        self.write(ip, label);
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
        self.end_slot(rec, slot);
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
        for slot in self.slots.drain(..) {
            for query in slot.marks.into_iter().chain(slot.counts) {
                self.device.retire(query);
            }
        }
    }
}
