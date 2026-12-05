//! GPU time per pass, smoothed for F3, and shading counted per pass: what
//! a platform's timer reads back, folded the same way on every API.

use miraculix::cast::Cast;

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
pub struct Times {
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

impl Times {
    /// Nothing measured yet; a tick is `period_ns` nanoseconds, of which
    /// the counter holds `valid_bits` bits.
    #[must_use]
    pub fn new(period_ns: f64, valid_bits: u32) -> Self {
        Self {
            period_ns,
            valid_mask: if valid_bits >= 64 {
                u64::MAX
            } else {
                (1u64 << valid_bits) - 1
            },
            phases: Vec::new(),
            total_ms: 0.0,
            last: Vec::new(),
            last_total_ms: 0.0,
        }
    }

    /// Folds one frame's timestamps, `ticks` at `labels`, into the averages.
    pub fn take_in(&mut self, labels: &[&'static str], ticks: &[u64]) {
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
    #[must_use]
    pub fn lines(&self) -> Vec<String> {
        let mut lines = vec![format!("Frame: {:.2} ms (GPU)", self.total_ms)];
        let total = self.total_ms.max(f32::EPSILON);
        lines.extend(
            self.phases
                .iter()
                .map(|(name, ms)| format!("  {name}: {ms:.2} ms ({:.0}%)", ms / total * 100.0)),
        );
        lines
    }

    /// The newest frame folded in: its time and each pass's, unsmoothed.
    #[must_use]
    pub fn last_frame(&self) -> (f32, &[(&'static str, f32)]) {
        (self.last_total_ms, &self.last)
    }

    /// The frame's time and each pass's, smoothed, in the order first seen.
    #[must_use]
    pub fn smoothed(&self) -> (f32, &[(&'static str, f32)]) {
        (self.total_ms, &self.phases)
    }
}

/// One frame's pipeline statistics, `[vertex, primitive, fragment]` per
/// query in `results`, summed per pass name in the order first seen.
#[must_use]
pub fn sum_by_pass(
    labels: &[&'static str],
    results: &[[u64; 3]],
) -> Vec<(&'static str, PassStats)> {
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
        Times::new(1.0, 64)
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
