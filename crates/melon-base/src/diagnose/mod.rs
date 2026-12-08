//! Errors told to players: what went wrong, and the steps that fix it on their machine
//! ([`Environment`]). Matches only the messages drivers, loaders, winit, glibc and Java print;
//! an unknown environment gets the generic steps.

mod classify;
mod environment;
#[cfg(test)]
mod tests;
mod text;

pub use environment::{
    Adapter, Compositor, Device, DeviceKind, Distro, Environment, Family, GraphicsApi, Libc, Os,
    Overlay, Sandbox, Session, SessionKind,
};
pub use text::Text;

use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};

/// What went wrong, as players see it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem {
    NoVulkanLoader,
    NoVulkanDriver,
    DriverBroken,
    GpuUnsuitable,
    NoGraphicsApi,
    NoOpenGl,
    DeviceLost,
    OutOfVideoMemory,
    OutOfMemory,
    /// Ended by SIGKILL, mostly the OOM killer.
    Killed,
    NoDisplay,
    X11Unreachable,
    WaylandUnreachable,
    MissingLibrary,
    SystemTooOld,
    MuslSystem,
    DllMissing,
    DllMismatch,
    BadImage,
    CpuUnsupported,
    NativeCrash,
    Panic,
    JavaMissing,
    JavaTooOld,
    JavaHeapReserve,
    JavaOutOfMemory,
    JavaBadArguments,
    Offline,
    TlsIntercepted,
    ClockWrong,
    ServerError,
    Antivirus,
    DiskFull,
    SoftwareRenderer,
}

impl Problem {
    /// The stable id, the texts' key prefix.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::NoVulkanLoader => "no_vulkan_loader",
            Self::NoVulkanDriver => "no_vulkan_driver",
            Self::DriverBroken => "driver_broken",
            Self::GpuUnsuitable => "gpu_unsuitable",
            Self::NoGraphicsApi => "no_graphics_api",
            Self::NoOpenGl => "no_opengl",
            Self::DeviceLost => "device_lost",
            Self::OutOfVideoMemory => "out_of_video_memory",
            Self::OutOfMemory => "out_of_memory",
            Self::Killed => "killed",
            Self::NoDisplay => "no_display",
            Self::X11Unreachable => "x11_unreachable",
            Self::WaylandUnreachable => "wayland_unreachable",
            Self::MissingLibrary => "missing_library",
            Self::SystemTooOld => "system_too_old",
            Self::MuslSystem => "musl_system",
            Self::DllMissing => "dll_missing",
            Self::DllMismatch => "dll_mismatch",
            Self::BadImage => "bad_image",
            Self::CpuUnsupported => "cpu_unsupported",
            Self::NativeCrash => "native_crash",
            Self::Panic => "panic",
            Self::JavaMissing => "java_missing",
            Self::JavaTooOld => "java_too_old",
            Self::JavaHeapReserve => "java_heap_reserve",
            Self::JavaOutOfMemory => "java_out_of_memory",
            Self::JavaBadArguments => "java_bad_arguments",
            Self::Offline => "offline",
            Self::TlsIntercepted => "tls_intercepted",
            Self::ClockWrong => "clock_wrong",
            Self::ServerError => "server_error",
            Self::Antivirus => "antivirus",
            Self::DiskFull => "disk_full",
            Self::SoftwareRenderer => "software_renderer",
        }
    }
}

/// A text key with what fills its `%s`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    pub key: &'static str,
    pub args: Vec<String>,
}

impl Step {
    pub(crate) fn new(key: &'static str) -> Self {
        Self {
            key,
            args: Vec::new(),
        }
    }

    pub(crate) fn with(key: &'static str, arg: impl Into<String>) -> Self {
        Self {
            key,
            args: vec![arg.into()],
        }
    }
}

/// What went wrong and what to do about it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnosis {
    pub problem: Problem,
    /// What fills the explanation's `%s`.
    pub args: Vec<String>,
    /// The steps, likeliest fix first.
    pub steps: Vec<Step>,
    /// Where the details are, besides the game log.
    pub logs: Vec<Step>,
}

impl Diagnosis {
    pub(crate) const fn new(problem: Problem) -> Self {
        Self {
            problem,
            args: Vec::new(),
            steps: Vec::new(),
            logs: Vec::new(),
        }
    }

    pub(crate) fn arg(mut self, arg: impl Into<String>) -> Self {
        self.args.push(arg.into());
        self
    }

    pub(crate) fn step(&mut self, step: Step) {
        if !self.steps.contains(&step) {
            self.steps.push(step);
        }
    }

    pub(crate) fn key(&mut self, key: &'static str) {
        self.step(Step::new(key));
    }

    pub(crate) fn log(&mut self, key: &'static str) {
        self.logs.push(Step::new(key));
    }

    /// The texts in `language`; English where it has none.
    #[must_use]
    pub fn text(&self, language: crate::i18n::languages::Language) -> Text {
        text::render(self, language)
    }
}

impl fmt::Display for Diagnosis {
    /// English for logs: `diagnosis <id>: <title>`, then indented lines.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = self.text(crate::i18n::languages::Language::EnUs);
        write!(
            f,
            "diagnosis {}: {}\n  {}",
            self.problem.id(),
            text.title,
            text.what
        )?;
        for step in &text.steps {
            write!(f, "\n  try: {step}")?;
        }
        for log in &text.logs {
            write!(f, "\n  look: {log}")?;
        }
        Ok(())
    }
}

/// What a program's end looked like, for [`diagnose_output`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Exit {
    /// The exit code; Windows' NTSTATUS values as their `i32`.
    pub code: Option<i32>,
    /// The Unix signal that ended it.
    pub signal: Option<i32>,
}

/// The diagnosis for `error` and its causes, if one fits.
#[must_use]
pub fn diagnose(error: &anyhow::Error, env: &Environment) -> Option<Diagnosis> {
    classify::text(&format!("{error:#}"), env, classify::Scope::Error)
}

/// The diagnosis for an error message, if one fits.
#[must_use]
pub fn diagnose_text(text: &str, env: &Environment) -> Option<Diagnosis> {
    classify::text(text, env, classify::Scope::Error)
}

/// The diagnosis for a game's last `lines` (newest match wins, no network rules), else its `exit`.
#[must_use]
pub fn diagnose_output(lines: &[String], exit: Exit, env: &Environment) -> Option<Diagnosis> {
    let lines: Vec<&str> = lines
        .iter()
        .map(String::as_str)
        .filter(|line| !line.contains(LOG_TAG))
        .collect();
    classify::output(&lines, env).or_else(|| classify::exit(exit, env))
}

/// What is wrong with the machine before anything failed: a software renderer drawing.
#[must_use]
pub fn check(env: &Environment) -> Option<Diagnosis> {
    classify::check(env)
}

/// What this module's log lines carry, so [`diagnose_output`] skips them.
const LOG_TAG: &str = "] diagnose: ";

/// Whether [`fatal`] was called.
static FATAL: AtomicBool = AtomicBool::new(false);

/// Logs `error`'s diagnosis once and marks the run as [`failed`].
pub fn fatal(error: &anyhow::Error) {
    if FATAL.swap(true, Ordering::Relaxed) {
        return;
    }
    let env = Environment::current();
    let mut lines = vec![format!("environment: {}", env.summary())];
    if let Some(diagnosis) = diagnose(error, env) {
        lines.extend(diagnosis.to_string().lines().map(str::to_owned));
    }
    // Past the rate limit and the filter: once, and what the player needs.
    for line in lines {
        let line = format!("[WARN{LOG_TAG}{line}");
        eprintln!("{line}");
        crate::util::log::file_line(&line);
    }
}

/// Whether [`fatal`] was called: the program should exit with a failure.
#[must_use]
pub fn failed() -> bool {
    FATAL.load(Ordering::Relaxed)
}
