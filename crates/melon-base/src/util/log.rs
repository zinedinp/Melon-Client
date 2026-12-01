//! [`warn!`](crate::warn) and [`info!`](crate::info): stderr lines tagged
//! with their module, filtered by `MELON_LOG` and limited per call site.
//!
//! `MELON_LOG` holds comma-separated module prefixes (`game::level_meshes`,
//! `renderer`); a `-` before one silences it, and the longest match wins.
//! Everything is on by default: `MELON_LOG=-gui::text` hides the font's
//! lines, `MELON_LOG=-,network` shows only the network's.
//!
//! After [`to_file`] every line also goes to `game.log`, on the disk
//! before the next is written: what led up to a crash that takes the
//! system down (a GPU hang's bluescreen) is still there after it.

use std::fmt;
use std::io::Write as _;
use std::path::Path;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::Instant;

/// Lines a call site may write per [`WINDOW_SECS`]; the rest are counted.
const BURST: u32 = 5;
const WINDOW_SECS: u64 = 10;

#[derive(Clone, Copy)]
pub enum Level {
    Warn,
    Info,
}

impl fmt::Display for Level {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Warn => "WARN",
            Self::Info => "INFO",
        })
    }
}

/// One call site's rate limit.
pub struct Site {
    window: AtomicU64,
    written: AtomicU32,
    suppressed: AtomicU32,
}

impl Default for Site {
    fn default() -> Self {
        Self::new()
    }
}

impl Site {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            window: AtomicU64::new(0),
            written: AtomicU32::new(0),
            suppressed: AtomicU32::new(0),
        }
    }

    /// Writes `message` unless `MELON_LOG` silences `module` or this site
    /// wrote [`BURST`] lines in the current window already.
    pub fn write(&self, level: Level, module: &str, message: fmt::Arguments<'_>) {
        let module = module
            .strip_prefix("melon::")
            .or_else(|| module.strip_prefix("melon_base::"))
            .unwrap_or(module);
        if !enabled(filter(), module) {
            return;
        }
        let window = start().elapsed().as_secs() / WINDOW_SECS;
        if self.window.swap(window, Ordering::Relaxed) != window {
            self.written.store(0, Ordering::Relaxed);
            let suppressed = self.suppressed.swap(0, Ordering::Relaxed);
            if suppressed > 0 {
                let line = format!("[{level}] {module}: ({suppressed} similar lines left out)");
                eprintln!("{line}");
                file_line(&line);
            }
        }
        if self.written.fetch_add(1, Ordering::Relaxed) < BURST {
            let line = format!("[{level}] {module}: {message}");
            eprintln!("{line}");
            file_line(&line);
        } else {
            self.suppressed.fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// The log file's writer thread, once [`to_file`] started it.
fn sink() -> &'static Mutex<Option<Sender<String>>> {
    static SINK: Mutex<Option<Sender<String>>> = Mutex::new(None);
    &SINK
}

/// Writes every line from now on to `dir/game.log` too (the launcher's
/// `latest.log` copies stderr unsynced); the last run's
/// becomes `game-previous.log`. A thread writes them, each batch synced to the
/// disk.
///
/// # Errors
///
/// The folder or the file can't be made.
pub fn to_file(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let latest = dir.join("game.log");
    if latest.exists() {
        std::fs::rename(&latest, dir.join("game-previous.log"))?;
    }
    let mut file = std::fs::File::create(&latest)?;
    let (send, receive) = mpsc::channel::<String>();
    std::thread::Builder::new()
        .name("log file".into())
        .spawn(move || {
            while let Ok(first) = receive.recv() {
                let mut batch = first;
                while let Ok(next) = receive.try_recv() {
                    batch.push_str(&next);
                }
                if file.write_all(batch.as_bytes()).is_err() || file.sync_data().is_err() {
                    return;
                }
            }
        })?;
    *sink().lock().unwrap_or_else(PoisonError::into_inner) = Some(send);
    let started = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    file_line(&format!(
        "[INFO] log: Melon {} started (unix time {started})",
        env!("CARGO_PKG_VERSION")
    ));
    Ok(())
}

/// `line` in the log file only, behind the seconds since the start.
pub fn file_line(line: &str) {
    let guard = sink().lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(send) = guard.as_ref() {
        let at = start().elapsed().as_secs_f64();
        // The thread is gone only when the disk refused a write.
        let _ = send.send(format!("[{at:9.3}] {line}\n"));
    }
}

/// Puts a panic's message and place in the log file too (stderr keeps
/// the default hook's).
pub fn log_panics() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        file_line(&format!(
            "[PANIC] thread '{}': {info}",
            thread.name().unwrap_or("unnamed")
        ));
        default(info);
    }));
}

/// When the first line was written: the windows count from there.
fn start() -> Instant {
    static START: OnceLock<Instant> = OnceLock::new();
    *START.get_or_init(Instant::now)
}

/// `MELON_LOG`, parsed once: (prefix, on).
fn filter() -> &'static [(String, bool)] {
    static FILTER: OnceLock<Vec<(String, bool)>> = OnceLock::new();
    FILTER.get_or_init(|| parse(&std::env::var("MELON_LOG").unwrap_or_default()))
}

fn parse(setting: &str) -> Vec<(String, bool)> {
    setting
        .split(',')
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
        .map(|entry| match entry.strip_prefix('-') {
            Some(prefix) => (prefix.to_owned(), false),
            None => (entry.to_owned(), true),
        })
        .collect()
}

/// The longest prefix of `module` in `filter` decides; on without one.
fn enabled(filter: &[(String, bool)], module: &str) -> bool {
    filter
        .iter()
        .filter(|(prefix, _)| {
            module
                .strip_prefix(prefix.as_str())
                .is_some_and(|rest| rest.is_empty() || rest.starts_with("::") || prefix.is_empty())
        })
        .max_by_key(|(prefix, _)| prefix.len())
        .is_none_or(|(_, on)| *on)
}

/// A problem worth a line on stderr; see [`crate::util::log`].
#[macro_export]
macro_rules! warn {
    ($($arg:tt)+) => {{
        static SITE: $crate::util::log::Site = $crate::util::log::Site::new();
        SITE.write($crate::util::log::Level::Warn, module_path!(), format_args!($($arg)+));
    }};
}

/// What the game is doing, as a line on stderr; see [`crate::util::log`].
#[macro_export]
macro_rules! info {
    ($($arg:tt)+) => {{
        static SITE: $crate::util::log::Site = $crate::util::log::Site::new();
        SITE.write($crate::util::log::Level::Info, module_path!(), format_args!($($arg)+));
    }};
}

#[cfg(test)]
mod tests {
    use super::{enabled, parse};

    #[test]
    fn the_longest_prefix_decides() {
        let filter = parse("-gui::text, gui::text::font::load");
        assert!(enabled(&filter, "game::level_meshes"));
        assert!(!enabled(&filter, "gui::text"));
        assert!(!enabled(&filter, "gui::text::font"));
        assert!(enabled(&filter, "gui::text::font::load"));
        assert!(enabled(&filter, "gui::textures"));
    }

    /// The only test that starts the file: it is global.
    #[test]
    fn lines_reach_the_file_and_the_last_run_is_kept() {
        let dir = std::env::temp_dir().join(format!("melon-log-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("game.log"), "the crashed run\n").unwrap();
        super::to_file(&dir).unwrap();
        super::file_line("[INFO] test: a line");
        let path = dir.join("game.log");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let text = loop {
            let text = std::fs::read_to_string(&path).unwrap_or_default();
            if text.contains("a line") || std::time::Instant::now() > deadline {
                break text;
            }
            std::thread::yield_now();
        };
        assert!(text.contains("] [INFO] test: a line\n"), "{text}");
        assert_eq!(
            std::fs::read_to_string(dir.join("game-previous.log")).unwrap(),
            "the crashed run\n"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_bare_minus_silences_the_rest() {
        let filter = parse("-,network");
        assert!(!enabled(&filter, "renderer"));
        assert!(enabled(&filter, "network::play"));
        assert!(enabled(&parse(""), "renderer"));
    }
}
