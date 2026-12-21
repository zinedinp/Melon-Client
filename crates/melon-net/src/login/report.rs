//! Vanilla `ClientCommonPacketListenerImpl.storeDisconnectionReport`: a failed connection's
//! `CrashReport` in `debug/disconnect-<time>-client.txt`, with the Rust error chain where
//! vanilla prints a Java stack trace.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use chrono::{DateTime, Local};
use miraculix::cast::Cast;

use crate::singleplayer::datetime::filename_stamp;

/// `Minecraft.gameDirectory`, once [`write_to`] named it.
static GAME_DIR: OnceLock<PathBuf> = OnceLock::new();

/// `ReportType.NETWORK_PROTOCOL_ERROR.header`.
const HEADER: &str = "Minecraft Network Protocol Error Report";
/// `ReportType.NETWORK_PROTOCOL_ERROR.nuggets`.
const NUGGETS: [&str; 19] = [
    "0xBADF00D",
    "+'${`%&NO CARRIER",
    "Please insert The Internet CD #4",
    "Sabotage!",
    "Are you sure you are not moving wrongly?",
    "This time is not my fault, I promise!",
    "All lines are down!",
    "Maybe a shark bit some cable",
    "404",
    "I'm sorry, I don't speak that language",
    "What we've got here is failure to communicate",
    "It's the tubes, they're clogged!",
    "Abort, Retry, Ignore?",
    "Could be worse, I guess",
    "Wait, was the last bit one or zero?",
    "Too many suspicious packets",
    "Don't worry, I'll be fine",
    "Maybe this time it will work!",
    "I heard pigeons are more reliable",
];

/// `ConnectionProtocol`, as the report's `Connection` details name it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Phase {
    Configuration,
    Play,
}

impl Phase {
    /// `ConnectionProtocol.id`.
    const fn id(self) -> &'static str {
        match self {
            Self::Configuration => "configuration",
            Self::Play => "play",
        }
    }
}

/// Makes `game_dir` (vanilla's `Minecraft.gameDirectory`) the home of the disconnection reports.
pub fn write_to(game_dir: &Path) {
    let _ = GAME_DIR.set(game_dir.to_path_buf());
}

/// `storeDisconnectionReport`: the file written, if one was.
pub(crate) fn store(
    error: &anyhow::Error,
    phase: Phase,
    bug_report_link: Option<&str>,
) -> Option<PathBuf> {
    let dir = GAME_DIR.get()?.join("debug");
    let now = Local::now();
    let file = dir.join(file_name(now));
    let text = friendly_report(error, phase, bug_report_link, now);
    match std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&file, text)) {
        Ok(()) => Some(file),
        Err(e) => {
            melon_base::warn!("Could not save crash report to {}: {e}", file.display());
            None
        }
    }
}

fn file_name(now: DateTime<Local>) -> String {
    format!("disconnect-{}-client.txt", filename_stamp(now))
}

/// `CrashReport.getFriendlyReport(NETWORK_PROTOCOL_ERROR, extraComments)` of
/// `CrashReport.forThrowable(cause, "Packet handling error")`.
fn friendly_report(
    error: &anyhow::Error,
    phase: Phase,
    bug_report_link: Option<&str>,
    now: DateTime<Local>,
) -> String {
    let nugget = NUGGETS
        .get(now.timestamp_subsec_nanos().wrapping_as::<usize>() % NUGGETS.len())
        .copied()
        .unwrap_or_default();
    let mut out = format!("---- {HEADER} ----\n// {nugget}\n");
    if let Some(link) = bug_report_link {
        let _ = writeln!(out, "// Server bug reporting link: {link}");
    }
    let _ = write!(
        out,
        "\nTime: {}\nDescription: Packet handling error\n\n",
        now.format("%Y-%m-%d %H:%M:%S")
    );
    out.push_str(&exception_message(error));
    out.push_str(
        "\n\nA detailed walkthrough of the error, its code path and all known details is as follows:\n",
    );
    out.push_str(&"-".repeat(87));
    out.push_str("\n\n");
    out.push_str(&category(
        "Connection",
        &[
            ("Protocol", phase.id().to_owned()),
            ("Flow", "CLIENTBOUND".to_owned()),
        ],
    ));
    out.push_str("\n\n");
    let cpus =
        std::thread::available_parallelism().map_or_else(|e| e.to_string(), |n| n.to_string());
    out.push_str(&category(
        "System Details",
        &[
            ("Minecraft Version", melon_base::home::VERSION.to_owned()),
            ("Minecraft Version ID", melon_base::home::VERSION.to_owned()),
            ("Melon Version", env!("CARGO_PKG_VERSION").to_owned()),
            (
                "Operating System",
                format!("{} ({})", std::env::consts::OS, std::env::consts::ARCH),
            ),
            ("CPUs", cpus),
        ],
    ));
    out
}

/// `Throwable.printStackTrace`: the error, then each cause.
fn exception_message(error: &anyhow::Error) -> String {
    let mut out = error.to_string();
    for cause in error.chain().skip(1) {
        let _ = write!(out, "\nCaused by: {cause}");
    }
    let backtrace = error.backtrace();
    if matches!(
        backtrace.status(),
        std::backtrace::BacktraceStatus::Captured
    ) {
        let _ = write!(out, "\n{backtrace}");
    }
    out
}

/// `CrashReportCategory.getDetails`.
fn category(title: &str, entries: &[(&str, String)]) -> String {
    let mut out = format!("-- {title} --\nDetails:");
    for (key, value) in entries {
        let _ = write!(out, "\n\t{key}: {value}");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn the_report_is_named_and_laid_out_like_vanillas() {
        let at = Local.with_ymd_and_hms(2026, 12, 21, 9, 5, 7).unwrap();
        assert_eq!(file_name(at), "disconnect-2026-12-21_09.05.07-client.txt");
        let error =
            anyhow::anyhow!("tried to read 4 bytes but only 1 remain").context("entity data");
        let text = friendly_report(&error, Phase::Play, Some("https://bugs.example.com"), at);
        let mut lines = text.lines();
        assert_eq!(
            lines.next(),
            Some("---- Minecraft Network Protocol Error Report ----")
        );
        assert!(lines.next().is_some_and(|nugget| nugget.starts_with("// ")));
        assert_eq!(
            lines.next(),
            Some("// Server bug reporting link: https://bugs.example.com")
        );
        assert!(
            text.contains("\nTime: 2026-12-21 09:05:07\nDescription: Packet handling error\n\n")
        );
        assert!(text.contains("entity data\nCaused by: tried to read 4 bytes but only 1 remain"));
        assert!(text.contains("-- Connection --\nDetails:\n\tProtocol: play\n\tFlow: CLIENTBOUND"));
        assert!(text.contains("\n\n-- System Details --\nDetails:\n\tMinecraft Version: "));
    }
}
