//! The log file's heartbeat: every [`EVERY`] a line with the frame rate,
//! the slowest frame and the memory, so a crash that takes the system
//! down leaves the state just before it (`logs/game.log`).

use std::fmt::Write as _;
use std::time::{Duration, Instant};

/// How often the line is written.
const EVERY: Duration = Duration::from_secs(5);

const MIB: u64 = 1 << 20;

/// The frames since the last line.
pub(super) struct Heartbeat {
    since: Instant,
    frames: u32,
    slowest: Duration,
}

impl Default for Heartbeat {
    fn default() -> Self {
        Self {
            since: Instant::now(),
            frames: 0,
            slowest: Duration::ZERO,
        }
    }
}

impl Heartbeat {
    /// Counts a frame that took `dt`; when a line is due, `describe` adds
    /// the state to it and it goes to the log file.
    pub(super) fn frame(&mut self, now: Instant, dt: Duration, describe: impl FnOnce(&mut String)) {
        self.frames += 1;
        self.slowest = self.slowest.max(dt);
        let span = now.duration_since(self.since);
        if span < EVERY {
            return;
        }
        let fps = f64::from(self.frames) / span.as_secs_f64();
        let mut line = format!(
            "[INFO] heartbeat: {fps:.0} fps, slowest {:.1} ms",
            self.slowest.as_secs_f64() * 1000.0
        );
        describe(&mut line);
        melon_base::util::log::file_line(&line);
        *self = Self {
            since: now,
            ..Self::default()
        };
    }
}

/// The memory and what runs, after the frame rate.
pub(super) fn describe(
    line: &mut String,
    (allocated, used): (u64, u64),
    vram: Option<(u64, u64)>,
    ram: Option<numerobis::ram::Ram>,
    (pack, in_world): (&str, bool),
) {
    let _ = write!(line, ", meshes {}/{} MiB", used / MIB, allocated / MIB);
    if let Some((usage, budget)) = vram {
        let _ = write!(line, ", VRAM {}/{} MiB", usage / MIB, budget / MIB);
    }
    if let Some(ram) = ram {
        let _ = write!(
            line,
            ", RAM free {}/{} MiB",
            ram.available / MIB,
            ram.total / MIB
        );
    }
    let _ = write!(line, ", pack {pack}, in world {in_world}");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_due_after_the_interval() {
        let start = Instant::now();
        let mut beat = Heartbeat {
            since: start,
            ..Heartbeat::default()
        };
        let mut written = 0;
        beat.frame(
            start + Duration::from_secs(1),
            Duration::from_millis(16),
            |_| {
                written += 1;
            },
        );
        assert_eq!(written, 0);
        let mut line = String::new();
        beat.frame(start + EVERY, Duration::from_millis(40), |l| {
            written += 1;
            line = l.clone();
        });
        assert_eq!(written, 1);
        assert!(
            line.contains("0 fps") && line.contains("slowest 40.0 ms"),
            "{line}"
        );
        assert_eq!(beat.frames, 0, "counts again from there");
    }

    #[test]
    fn the_state_follows_the_rate() {
        let mut line = String::new();
        describe(
            &mut line,
            (512 * MIB, 300 * MIB),
            Some((9000 * MIB, 11000 * MIB)),
            Some(numerobis::ram::Ram {
                total: 16000 * MIB,
                available: 4000 * MIB,
            }),
            ("pack.zip", true),
        );
        assert_eq!(
            line,
            ", meshes 300/512 MiB, VRAM 9000/11000 MiB, RAM free 4000/16000 MiB, pack pack.zip, in world true"
        );
    }
}
