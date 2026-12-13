//! GPU time per pass for F3 and the benchmark, from GL's timestamp queries
//! (`glQueryCounter`, core since 3.3), and the shading per pass from its
//! pipeline statistics queries (core since 4.6): what Vulkan's timer
//! measures, folded by the same [`Times`] and [`sum_by_pass`].
//!
//! majestix-gl runs each command as it is recorded, so a query issued
//! between two commands through the context's own functions lands between
//! them on the GPU. Queries bind nothing, so the device's view of GL's
//! state stays right.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use majestix_gl::glow::{self, HasContext as _};
use majestix_gl::{InPass, OpenGl, Recording};
use melon_render::query::{PassStats, Times, Timer, sum_by_pass};

/// Timestamps one frame may write.
const MAX_MARKS: usize = 32;
/// Passes one frame may count.
const MAX_COUNTED: usize = 24;
/// What each counted pass records, in [`PassStats`]' order.
const COUNTED: [u32; 3] = [
    glow::VERTEX_SHADER_INVOCATIONS,
    glow::CLIPPING_OUTPUT_PRIMITIVES,
    glow::FRAGMENT_SHADER_INVOCATIONS,
];

/// One frame slot's queries and what they held when it was last recorded.
struct Slot {
    marks: Vec<glow::NativeQuery>,
    written: Vec<&'static str>,
    /// Three per counted pass, in [`COUNTED`]'s order.
    counts: Vec<glow::NativeQuery>,
    counted: Vec<&'static str>,
}

/// GL's [`Timer`]: one set of queries per frame in flight.
pub struct GlTimer {
    gl: Rc<glow::Context>,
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
    /// Queries for `frames` frames in flight on `gl`'s context; none when
    /// the context can't make them.
    pub(crate) fn new(gl: Rc<glow::Context>, frames: usize) -> Self {
        let version = gl.version();
        let statistics = (version.major, version.minor) >= (4, 6)
            || gl
                .supported_extensions()
                .contains("GL_ARB_pipeline_statistics_query");
        let make = |n: usize| -> Option<Vec<glow::NativeQuery>> {
            // SAFETY: the context is current on this thread (the renderer's).
            (0..n).map(|_| unsafe { gl.create_query() }.ok()).collect()
        };
        let slots = (0..frames)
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
            gl,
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
    fn results(&self, queries: &[glow::NativeQuery]) -> Option<Vec<u64>> {
        let &last = queries.last()?;
        // SAFETY: the context is current; the queries are this timer's.
        unsafe {
            if self
                .gl
                .get_query_parameter_u32(last, glow::QUERY_RESULT_AVAILABLE)
                == 0
            {
                return None;
            }
            Some(
                queries
                    .iter()
                    .map(|&q| self.gl.get_query_parameter_u64(q, glow::QUERY_RESULT))
                    .collect(),
            )
        }
    }

    /// Reads back what slot `slot` measured the last time and starts it
    /// again.
    fn begin_slot(&mut self, slot: usize) {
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
        self.write("start");
    }

    /// A timestamp after what was issued so far, named `label`.
    fn write(&self, label: &'static str) {
        let Some(slot) = self.current.get() else {
            return;
        };
        let mut labels = self.labels.borrow_mut();
        let Some(&query) = self.slots[slot].marks.get(labels.len()) else {
            return;
        };
        // SAFETY: the context is current; the query is this timer's.
        unsafe { self.gl.query_counter(query, glow::TIMESTAMP) };
        labels.push(label);
    }

    /// Starts counting the shading of the pass `label`.
    fn count(&self, label: &'static str) {
        self.close();
        let Some(slot) = self.current.get().filter(|_| self.counting.get()) else {
            return;
        };
        let mut counted = self.counted.borrow_mut();
        if counted.len() >= MAX_COUNTED {
            return;
        }
        let first = counted.len() * COUNTED.len();
        for (&target, &query) in COUNTED.iter().zip(&self.slots[slot].counts[first..]) {
            // SAFETY: the context is current; no query of `target` is open.
            unsafe { self.gl.begin_query(target, query) };
        }
        counted.push(label);
        self.count_open.set(true);
    }

    /// Ends the open count, if any.
    fn close(&self) {
        if self.count_open.replace(false) {
            for target in COUNTED {
                // SAFETY: the context is current; `count` began it.
                unsafe { self.gl.end_query(target) };
            }
        }
    }

    /// Ends the frame: slot `slot` holds what was written.
    fn end_slot(&mut self, slot: usize) {
        self.close();
        if let Some(s) = self.slots.get_mut(slot) {
            s.written = std::mem::take(&mut *self.labels.borrow_mut());
            s.counted = std::mem::take(&mut *self.counted.borrow_mut());
        }
        self.current.set(None);
    }
}

impl Timer<OpenGl> for GlTimer {
    fn begin(&mut self, _: &mut Recording<'_>, slot: usize) {
        self.begin_slot(slot);
    }

    fn mark(&self, _: &mut Recording<'_>, label: &'static str) {
        self.close();
        self.write(label);
    }

    fn mark_in(&self, _: &mut InPass<'_, '_>, label: &'static str) {
        self.close();
        self.write(label);
    }

    fn counted_pass(&self, _: &mut InPass<'_, '_>, label: &'static str) {
        self.count(label);
    }

    fn close_pass(&self, _: &mut Recording<'_>) {
        self.close();
    }

    fn close_pass_in(&self, _: &mut InPass<'_, '_>) {
        self.close();
    }

    fn end(&mut self, _: &mut Recording<'_>, slot: usize) {
        self.end_slot(slot);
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
                // SAFETY: the context is current; the device was waited idle.
                unsafe { self.gl.delete_query(query) };
            }
        }
    }
}
