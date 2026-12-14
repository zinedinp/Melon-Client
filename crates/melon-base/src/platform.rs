//! Small OS services shared by both binaries.

use miraculix::cast::Cast;
#[cfg(target_os = "linux")]
use std::io::ErrorKind;
#[cfg(target_os = "linux")]
use std::process::Command;
#[cfg(target_os = "linux")]
use std::process::Output;

/// The Win32 file and folder dialogs, shown on the calling thread.
#[cfg(windows)]
mod win_dialogs {
    use miraculix::cast::Cast;
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use std::path::PathBuf;
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::System::Com::{
        COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoTaskMemFree,
        CoUninitialize,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::Controls::Dialogs::{
        GetOpenFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_HIDEREADONLY, OFN_NOCHANGEDIR,
        OFN_PATHMUSTEXIST, OPENFILENAMEW,
    };
    use windows_sys::Win32::UI::Shell::{
        BIF_NEWDIALOGSTYLE, BIF_RETURNONLYFSDIRS, BROWSEINFOW, GPFIDL_DEFAULT, SHBrowseForFolderW,
        SHGetPathFromIDListEx,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowThreadProcessId,
    };

    /// Room for long paths.
    const PATH_UNITS: usize = 32_768;
    /// `MAX_PATH`, what the folder dialog's display name needs.
    const NAME_UNITS: usize = 260;

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    /// The path up to the first nul; none when empty.
    fn path(buf: &[u16]) -> Option<PathBuf> {
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        (end > 0).then(|| OsString::from_wide(&buf[..end]).into())
    }

    /// The window in front if it is this process's: the dialog opens over it.
    fn owner() -> HWND {
        let mut process = 0;
        // SAFETY: plain queries; a null window names no process.
        unsafe {
            let window = GetForegroundWindow();
            GetWindowThreadProcessId(window, &raw mut process);
            if process == GetCurrentProcessId() {
                window
            } else {
                std::ptr::null_mut()
            }
        }
    }

    /// COM on this thread while a dialog is open; the folder dialog needs it.
    struct Com(bool);

    impl Com {
        fn init() -> Self {
            let mode = (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).wrapping_as::<u32>();
            // SAFETY: balanced by `drop` when it succeeded.
            Self(unsafe { CoInitializeEx(std::ptr::null(), mode) } >= 0)
        }
    }

    impl Drop for Com {
        fn drop(&mut self) {
            if self.0 {
                // SAFETY: once for the successful `CoInitializeEx` on this thread.
                unsafe { CoUninitialize() };
            }
        }
    }

    pub(super) fn file(title: &str, extension: &str) -> Option<PathBuf> {
        let _com = Com::init();
        let filter: Vec<u16> = format!("{extension} (*.{extension})\0*.{extension}\0\0")
            .encode_utf16()
            .collect();
        let title = wide(title);
        let mut file = vec![0u16; PATH_UNITS];
        let mut dialog = OPENFILENAMEW {
            lStructSize: size_of::<OPENFILENAMEW>().wrapping_as::<u32>(),
            hwndOwner: owner(),
            lpstrFilter: filter.as_ptr(),
            lpstrFile: file.as_mut_ptr(),
            nMaxFile: file.len().wrapping_as::<u32>(),
            lpstrTitle: title.as_ptr(),
            // Without NOCHANGEDIR the dialog moves the process's working directory.
            Flags: OFN_EXPLORER
                | OFN_FILEMUSTEXIST
                | OFN_PATHMUSTEXIST
                | OFN_HIDEREADONLY
                | OFN_NOCHANGEDIR,
            ..Default::default()
        };
        // SAFETY: every buffer outlives the call; `nMaxFile` is the file buffer's length.
        let picked = unsafe { GetOpenFileNameW(&raw mut dialog) } != 0;
        picked.then(|| path(&file)).flatten()
    }

    pub(super) fn folder(title: &str) -> Option<PathBuf> {
        let _com = Com::init();
        let title = wide(title);
        let mut name = vec![0u16; NAME_UNITS];
        let info = BROWSEINFOW {
            hwndOwner: owner(),
            pszDisplayName: name.as_mut_ptr(),
            lpszTitle: title.as_ptr(),
            ulFlags: BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE,
            ..Default::default()
        };
        // SAFETY: the buffers outlive the call; the display name holds `MAX_PATH` units.
        let list = unsafe { SHBrowseForFolderW(&raw const info) };
        if list.is_null() {
            return None;
        }
        let mut buf = vec![0u16; PATH_UNITS];
        // SAFETY: `list` is the dialog's and freed once; the buffer's length is passed.
        let read = unsafe {
            let read = SHGetPathFromIDListEx(
                list,
                buf.as_mut_ptr(),
                buf.len().wrapping_as::<u32>(),
                GPFIDL_DEFAULT,
            );
            CoTaskMemFree(list.cast_const().cast());
            read
        };
        if read == 0 { None } else { path(&buf) }
    }
}

/// A double-quoted `AppleScript` string: quotes and backslashes escaped.
#[cfg(any(target_os = "macos", test))]
fn applescript_string(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        if matches!(c, '"' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    out
}

/// Native file dialog (zenity / kdialog / osascript / Win32). No Python, no Java.
#[must_use]
pub fn pick_file(title: &str, extension: &str) -> Option<std::path::PathBuf> {
    #[cfg(windows)]
    let path = win_dialogs::file(title, extension)?;
    #[cfg(not(windows))]
    let path = std::path::PathBuf::from(dialog_answer({
        #[cfg(target_os = "linux")]
        {
            let filter = format!("*.{extension}");
            let zenity_filter = format!("{} | *.{}", extension.to_ascii_uppercase(), extension);
            let start = dialog_start_dir();
            let mut kdialog = Command::new("kdialog");
            kdialog.args(["--title", title, "--getopenfilename", &start, &filter]);
            let mut zenity = Command::new("zenity");
            zenity.args([
                "--file-selection",
                "--title",
                title,
                "--file-filter",
                &zenity_filter,
            ]);
            linux_dialog(kdialog, zenity)
        }
        #[cfg(target_os = "macos")]
        {
            std::process::Command::new("osascript")
                .args([
                    "-e",
                    &format!(
                        "POSIX path of (choose file of type {{{}}} with prompt {})",
                        applescript_string(extension),
                        applescript_string(title),
                    ),
                ])
                .output()
                .ok()
                .filter(|o| o.status.success())
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            Option::<std::process::Output>::None
        }
    })?);
    path.is_file().then_some(path)
}

/// Native folder dialog (zenity / kdialog / osascript / Win32).
#[must_use]
pub fn pick_folder(title: &str) -> Option<std::path::PathBuf> {
    #[cfg(windows)]
    let path = win_dialogs::folder(title)?;
    #[cfg(not(windows))]
    let path = std::path::PathBuf::from(dialog_answer({
        #[cfg(target_os = "linux")]
        {
            let start = dialog_start_dir();
            let mut kdialog = Command::new("kdialog");
            kdialog.args(["--title", title, "--getexistingdirectory", &start]);
            let mut zenity = Command::new("zenity");
            zenity.args(["--file-selection", "--directory", "--title", title]);
            linux_dialog(kdialog, zenity)
        }
        #[cfg(target_os = "macos")]
        {
            std::process::Command::new("osascript")
                .args([
                    "-e",
                    &format!(
                        "POSIX path of (choose folder with prompt {})",
                        applescript_string(title)
                    ),
                ])
                .output()
                .ok()
                .filter(|o| o.status.success())
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            Option::<std::process::Output>::None
        }
    })?);
    let _ = std::fs::create_dir_all(&path);
    path.is_dir().then_some(path)
}

/// The path a dialog tool printed; none when it printed nothing.
#[cfg(not(windows))]
fn dialog_answer(output: Option<std::process::Output>) -> Option<String> {
    let path = String::from_utf8_lossy(&output?.stdout).trim().to_owned();
    (!path.is_empty()).then_some(path)
}

#[cfg(target_os = "linux")]
fn dialog_start_dir() -> String {
    std::env::var("HOME").unwrap_or_else(|_| ".".into())
}

/// KDE/Plasma uses kdialog first so the native file picker opens once.
#[cfg(target_os = "linux")]
fn linux_dialog(kdialog: Command, zenity: Command) -> Option<Output> {
    if linux_is_kde() {
        run_or_fallback(kdialog, zenity)
    } else {
        run_or_fallback(zenity, kdialog)
    }
}

#[cfg(target_os = "linux")]
fn linux_is_kde() -> bool {
    std::env::var("XDG_CURRENT_DESKTOP")
        .unwrap_or_default()
        .to_ascii_uppercase()
        .split(':')
        .any(|d| d == "KDE")
        || std::env::var("DESKTOP_SESSION")
            .unwrap_or_default()
            .to_ascii_lowercase()
            .contains("plasma")
}

/// Missing binary → try `fallback`. The tool ran (ok or cancel) → stop.
#[cfg(target_os = "linux")]
fn run_or_fallback(mut preferred: Command, mut fallback: Command) -> Option<Output> {
    match preferred.output() {
        Ok(out) => out.status.success().then_some(out),
        Err(e) if e.kind() == ErrorKind::NotFound => match fallback.output() {
            Ok(out) => out.status.success().then_some(out),
            Err(_) => None,
        },
        Err(_) => None,
    }
}

/// `Util.getPlatform().openUri`.
pub fn open_url(url: &str) {
    if let Err(e) = open::that(url) {
        crate::warn!("Could not open {url}: {e:#}");
    }
}

/// Makes `path` if it is missing, then opens it in the file manager.
pub fn open_dir(path: &std::path::Path) {
    if let Err(e) = std::fs::create_dir_all(path) {
        crate::warn!("Could not create {}: {e}", path.display());
        return;
    }
    if let Err(e) = open::that(path) {
        crate::warn!("Could not open {}: {e}", path.display());
    }
}

/// Input the OS doesn't see as the user's, like a controller's, counted as
/// such: the screen stays on and the machine awake. Only Windows so far.
pub fn user_active() {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Power::{
            ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, SetThreadExecutionState,
        };
        // SAFETY: plain call; without `ES_CONTINUOUS` it only restarts the idle timers.
        unsafe { SetThreadExecutionState(ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED) };
    }
}

/// One clipboard for the process: on X11 and Wayland copied text lives only
/// as long as the `Clipboard` that set it (unless a clipboard manager takes it).
fn with_clipboard<R>(f: impl FnOnce(&mut arboard::Clipboard) -> R) -> Result<R, arboard::Error> {
    static CLIPBOARD: std::sync::Mutex<Option<arboard::Clipboard>> = std::sync::Mutex::new(None);
    let mut slot = CLIPBOARD
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let clipboard = match &mut *slot {
        Some(clipboard) => clipboard,
        empty => empty.insert(arboard::Clipboard::new()?),
    };
    Ok(f(clipboard))
}

/// `KeyboardHandler.setClipboard`.
pub fn copy_to_clipboard(text: &str) {
    if let Err(e) = with_clipboard(|clipboard| clipboard.set_text(text.to_owned())) {
        crate::warn!("Clipboard unavailable: {e}");
    }
}

/// `KeyboardHandler.getClipboard`: `None` when empty or unavailable.
#[must_use]
pub fn clipboard_text() -> Option<String> {
    with_clipboard(|clipboard| clipboard.get_text().ok())
        .ok()
        .flatten()
}

/// The processor's marketing name (`GLX._getCpuInfo()`).
#[must_use]
pub fn cpu_name() -> Option<String> {
    #[cfg(target_os = "linux")]
    if let Some(name) = std::fs::read_to_string("/proc/cpuinfo")
        .ok()
        .and_then(|info| {
            info.lines()
                .find(|line| line.starts_with("model name"))
                .and_then(|line| line.split_once(':'))
                .map(|(_, name)| name.trim().to_owned())
        })
    {
        return Some(name);
    }
    cpuid_name()
}

/// The brand string CPUID leaves `0x8000_0002..=4` hold.
#[cfg(target_arch = "x86_64")]
fn cpuid_name() -> Option<String> {
    use std::arch::x86_64::__cpuid;
    if __cpuid(0x8000_0000).eax < 0x8000_0004 {
        return None;
    }
    let mut bytes = Vec::with_capacity(48);
    for leaf in 0x8000_0002..=0x8000_0004 {
        let r = __cpuid(leaf);
        for reg in [r.eax, r.ebx, r.ecx, r.edx] {
            bytes.extend_from_slice(&reg.to_le_bytes());
        }
    }
    let text = String::from_utf8_lossy(&bytes);
    let name = text.trim_matches(|c: char| c == '\0' || c.is_whitespace());
    (!name.is_empty()).then(|| name.split_whitespace().collect::<Vec<_>>().join(" "))
}

#[cfg(not(target_arch = "x86_64"))]
fn cpuid_name() -> Option<String> {
    None
}

/// This process's `PROCESS_MEMORY_COUNTERS`.
#[cfg(windows)]
mod win_memory {
    use miraculix::cast::Cast;
    use windows_sys::Win32::System::ProcessStatus::{
        K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    /// This process's counters.
    pub(super) fn counters() -> Option<PROCESS_MEMORY_COUNTERS> {
        let mut c = PROCESS_MEMORY_COUNTERS {
            cb: size_of::<PROCESS_MEMORY_COUNTERS>().wrapping_as::<u32>(),
            ..Default::default()
        };
        // SAFETY: `c` is a zeroed `PROCESS_MEMORY_COUNTERS` with its size in `cb`.
        let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &raw mut c, c.cb) };
        (ok != 0).then_some(c)
    }
}

/// The calling thread's name as ASCII bytes (others as `?`) into `buf`, and
/// their count; 0 where the name can't be read. Never allocates on Linux and
/// macOS, so the global allocator can call it.
pub(crate) fn current_thread_name_ascii(buf: &mut [u8; 64]) -> usize {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        use std::ffi::c_int;
        /// `PR_GET_NAME` in `linux/prctl.h`: 16 bytes, NUL-terminated.
        const PR_GET_NAME: c_int = 16;
        unsafe extern "C" {
            fn prctl(option: c_int, ...) -> c_int;
        }
        // SAFETY: `PR_GET_NAME` writes at most 16 bytes into `buf`.
        if unsafe { prctl(PR_GET_NAME, buf.as_mut_ptr()) } != 0 {
            return 0;
        }
        buf.iter().take(16).position(|&b| b == 0).unwrap_or(16)
    }
    #[cfg(target_os = "macos")]
    {
        unsafe extern "C" {
            fn pthread_self() -> usize;
            fn pthread_getname_np(thread: usize, name: *mut u8, len: usize) -> std::ffi::c_int;
        }
        // SAFETY: the calling thread and a buffer of the length given.
        if unsafe { pthread_getname_np(pthread_self(), buf.as_mut_ptr(), buf.len()) } != 0 {
            return 0;
        }
        buf.iter().position(|&b| b == 0).unwrap_or(buf.len())
    }
    #[cfg(windows)]
    {
        win_threads::current_name_ascii(buf)
    }
    #[cfg(not(any(
        target_os = "linux",
        target_os = "android",
        target_os = "macos",
        windows
    )))]
    {
        let _ = buf;
        0
    }
}

/// Resident set size of this process.
#[must_use]
pub fn resident_set_bytes() -> Option<u64> {
    // `VmRSS`: `statm` counts pages, which are 16 or 64 KiB on some ARM kernels.
    #[cfg(target_os = "linux")]
    {
        memory_details().map(|details| details.resident)
    }
    #[cfg(windows)]
    {
        win_memory::counters().map(|c| c.WorkingSetSize as u64)
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    None
}

/// `DebugEntryDetailedMemory`'s Rust side: where the process's memory is,
/// in bytes. Linux reads `/proc/self/status`; Windows has no split between
/// anonymous and mapped memory, so those stay `None`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MemoryDetails {
    /// In RAM now (`VmRSS` / working set).
    pub resident: u64,
    /// The most ever in RAM (`VmHWM` / peak working set).
    pub peak_resident: u64,
    /// Private memory committed (`VmData` / pagefile usage): the heap's share.
    pub committed: u64,
    /// Address space reserved (`VmSize`).
    pub reserved: Option<u64>,
    /// In RAM: anonymous (heap, stacks) and backed by files (code, mapped).
    pub anonymous: Option<u64>,
    pub file: Option<u64>,
    pub swapped: Option<u64>,
}

#[must_use]
pub fn memory_details() -> Option<MemoryDetails> {
    #[cfg(target_os = "linux")]
    {
        let status = std::fs::read_to_string("/proc/self/status").ok()?;
        parse_proc_status(&status)
    }
    #[cfg(windows)]
    {
        win_memory::counters().map(|c| MemoryDetails {
            resident: c.WorkingSetSize as u64,
            peak_resident: c.PeakWorkingSetSize as u64,
            committed: c.PagefileUsage as u64,
            ..MemoryDetails::default()
        })
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    None
}

/// The process's page faults so far.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PageFaults {
    /// Every fault, soft and hard.
    pub all: u64,
    /// The faults that read from disk; Windows counts them only among `all`.
    pub hard: Option<u64>,
}

/// Linux reads `/proc/self/stat`, Windows the process's memory counters.
#[must_use]
pub fn page_faults() -> Option<PageFaults> {
    #[cfg(target_os = "linux")]
    {
        parse_proc_stat_faults(&std::fs::read_to_string("/proc/self/stat").ok()?)
    }
    #[cfg(windows)]
    {
        win_memory::counters().map(|c| PageFaults {
            all: u64::from(c.PageFaultCount),
            hard: None,
        })
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    None
}

/// `minflt` and `majflt` of a `/proc/<pid>/stat` line: fields 10 and 12, counted after the
/// name in brackets, which may hold spaces.
#[cfg(any(target_os = "linux", test))]
fn parse_proc_stat_faults(stat: &str) -> Option<PageFaults> {
    let mut fields = stat.get(stat.rfind(')')? + 1..)?.split_whitespace();
    let minor: u64 = fields.nth(7)?.parse().ok()?;
    let major: u64 = fields.nth(1)?.parse().ok()?;
    Some(PageFaults {
        all: minor + major,
        hard: Some(major),
    })
}

/// `/proc/self/status`'s memory lines, in kB there.
#[cfg(any(target_os = "linux", test))]
fn parse_proc_status(status: &str) -> Option<MemoryDetails> {
    let field = |name: &str| {
        status.lines().find_map(|line| {
            let rest = line.strip_prefix(name)?.strip_prefix(':')?;
            let kb: u64 = rest.trim().trim_end_matches("kB").trim().parse().ok()?;
            Some(kb * 1024)
        })
    };
    let file = match (field("RssFile"), field("RssShmem")) {
        (Some(f), s) => Some(f + s.unwrap_or(0)),
        (None, s) => s,
    };
    Some(MemoryDetails {
        resident: field("VmRSS")?,
        peak_resident: field("VmHWM").unwrap_or(0),
        committed: field("VmData").unwrap_or(0),
        reserved: field("VmSize"),
        anonymous: field("RssAnon"),
        file,
        swapped: field("VmSwap"),
    })
}

#[cfg(test)]
mod memory_tests {
    #[test]
    fn proc_status_reads_in_bytes() {
        let status = "Name:\tmelon\nVmSize:\t  2048 kB\nVmHWM:\t   300 kB\nVmRSS:\t   200 kB\nVmData:\t  1000 kB\nRssAnon:\t  150 kB\nRssFile:\t  40 kB\nRssShmem:\t  10 kB\nVmSwap:\t  0 kB\n";
        let m = super::parse_proc_status(status).unwrap();
        assert_eq!(m.resident, 200 * 1024);
        assert_eq!(m.peak_resident, 300 * 1024);
        assert_eq!(m.committed, 1000 * 1024);
        assert_eq!(m.reserved, Some(2048 * 1024));
        assert_eq!(m.anonymous, Some(150 * 1024));
        assert_eq!(m.file, Some(50 * 1024));
        assert_eq!(m.swapped, Some(0));
    }

    #[test]
    fn proc_stat_faults_skip_a_name_with_spaces() {
        let stat = "42 (log file) S 1 42 42 0 -1 4194560 1200 0 34 0 9 3 0 0 20 0 7 0 100 0 0";
        let f = super::parse_proc_stat_faults(stat).unwrap();
        assert_eq!(f.all, 1234);
        assert_eq!(f.hard, Some(34));
    }
}

#[cfg(test)]
mod stack_tests {
    #[test]
    fn the_dropped_stack_is_the_one_cargo_sets() {
        let config = include_str!("../../../.cargo/config.toml");
        let line = format!("RUST_MIN_STACK = \"{}\"", super::CARGO_STACK);
        assert!(config.contains(&line));
    }
}

/// The program's name for the desktop: the `.desktop` file, the app id.
#[cfg(target_os = "linux")]
const APP_ID: &str = "melon";

/// Creates a window in the middle of its monitor.
///
/// # Errors
///
/// When the window can't be created.
pub fn create_centered_window(
    event_loop: &winit::event_loop::ActiveEventLoop,
    attributes: winit::window::WindowAttributes,
) -> Result<winit::window::Window, winit::error::OsError> {
    let attributes = attributes.with_window_icon(window_icon());
    // winit sets only `ICON_SMALL` from that; the taskbar shows `ICON_BIG`.
    #[cfg(windows)]
    let attributes = {
        use winit::platform::windows::WindowAttributesExtWindows;
        attributes.with_taskbar_icon(window_icon())
    };
    // TODO(macos): winit ignores window icons there, so the Dock shows none.
    // Ship an `.app` bundle with an `.icns`, or set
    // `NSApplication.applicationIconImage` at startup (`objc2-app-kit`).
    #[cfg(target_os = "linux")]
    let attributes = {
        use winit::platform::wayland::WindowAttributesExtWayland;
        use winit::platform::x11::WindowAttributesExtX11;
        WindowAttributesExtX11::with_name(
            WindowAttributesExtWayland::with_name(attributes, APP_ID, APP_ID),
            APP_ID,
            APP_ID,
        )
    };
    let window = event_loop.create_window(attributes.with_visible(false))?;
    let monitor = window
        .current_monitor()
        .or_else(|| event_loop.primary_monitor());
    if let Some(monitor) = monitor {
        let (origin, area, size) = (monitor.position(), monitor.size(), window.outer_size());
        let centre = |origin: i32, area: u32, size: u32| {
            origin
                + (i64::from(area) - i64::from(size))
                    .max(0)
                    .wrapping_as::<i32>()
                    / 2
        };
        window.set_outer_position(winit::dpi::PhysicalPosition::new(
            centre(origin.x, area.width, size.width),
            centre(origin.y, area.height, size.height),
        ));
    }
    window.set_visible(true);
    Ok(window)
}

/// How far [`lower_thread_priority`] lowers a thread: nice 10 of 19.
#[cfg(target_os = "linux")]
const BACKGROUND_NICE: i32 = 10;

/// `RUST_MIN_STACK`, as `.cargo/config.toml` sets it for rustc.
const CARGO_STACK: &str = "268435456";

/// Under `cargo run`, drops the compiler's 256 MiB `RUST_MIN_STACK`, so
/// the game's threads get the default stacks a shipped build has. Call
/// before any thread starts.
pub fn drop_cargo_stack() {
    if std::env::var_os("CARGO").is_some()
        && std::env::var("RUST_MIN_STACK").is_ok_and(|size| size == CARGO_STACK)
    {
        // SAFETY: no other thread exists yet, so none reads the environment.
        unsafe { std::env::remove_var("RUST_MIN_STACK") };
    }
}

/// glibc's malloc arenas at most for `threads` hardware threads: half of
/// them, from 4 to 32, against glibc's 8 per thread. Melon runs ~135 threads
/// (the integrated server's pools among them) and glibc gives nearly each its
/// own arena, whose freed memory stays resident. What sets the cost is
/// arenas per thread running at once: measured on 16 threads at render
/// distance 32 (Fabulous), half (8) held 20-70 MB less at the same chunk
/// cost, a quarter (4) cost 5 % per chunk, an eighth (2) 10 % with 22 ms spikes.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn malloc_arenas(threads: usize) -> std::ffi::c_int {
    std::ffi::c_int::try_from((threads / 2).clamp(4, 32)).unwrap_or(32)
}

/// Above how many bytes glibc's malloc maps an allocation of its own:
/// glibc's starting value (`DEFAULT_MMAP_THRESHOLD_MIN`), kept there. Left to
/// itself glibc raises it to the largest block freed so far, up to 32 MiB, and
/// from then on every big buffer (a chunk's mesh, a packet's decompressed
/// data) lands in an arena, where what it frees fragments and stays resident.
/// Measured flying for 300 s at render distance 32 (Fabulous), 16 threads:
/// glibc held 126 to 310 MiB free, growing; at a fixed threshold 26 to 78 MiB,
/// the memory in use the same. No trimming, no timer: the big buffers go back
/// to the kernel the moment they are freed.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
const MMAP_THRESHOLD: std::ffi::c_int = 128 * 1024;

/// Whether the user set glibc's malloc option themselves, by its own variable
/// (`env`, e.g. `MALLOC_ARENA_MAX`) or among `GLIBC_TUNABLES` (`tunable`,
/// e.g. `glibc.malloc.arena_max`): glibc read it already and it stays.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn malloc_set_by_user(env: &str, tunable: &str) -> bool {
    std::env::var_os(env).is_some()
        || std::env::var("GLIBC_TUNABLES").is_ok_and(|t| tunables_name(&t, tunable))
}

/// Whether the `GLIBC_TUNABLES` value `tunables` (`name=value:name=value`)
/// sets `tunable`.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn tunables_name(tunables: &str, tunable: &str) -> bool {
    tunables.split(':').any(|pair| {
        pair.split_once('=')
            .is_some_and(|(name, _)| name == tunable)
    })
}

/// Sets glibc's malloc up for a game's many threads and big, short-lived
/// buffers: at most `malloc_arenas` arenas for the threads this process may
/// run on, and big blocks mapped on their own above a fixed
/// `MMAP_THRESHOLD`. Each only where the user didn't set it
/// (`MALLOC_ARENA_MAX`, `MALLOC_MMAP_THRESHOLD_` or their `GLIBC_TUNABLES`).
/// Nothing on other C libraries (musl, Windows, macOS). Call first in `main`,
/// before any thread starts.
pub fn tune_malloc() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        use std::ffi::c_int;
        /// `M_ARENA_MAX` and `M_MMAP_THRESHOLD` in glibc's `malloc.h`.
        const M_ARENA_MAX: c_int = -8;
        const M_MMAP_THRESHOLD: c_int = -3;
        unsafe extern "C" {
            fn mallopt(param: c_int, value: c_int) -> c_int;
        }
        let set = |param: c_int, name: &str, value: c_int| {
            // SAFETY: `mallopt` takes the main arena's lock itself; either
            // option changes only how later allocations are placed.
            if unsafe { mallopt(param, value) } == 0 {
                crate::warn!("malloc: glibc refused {name} {value}");
            }
        };
        if !malloc_set_by_user("MALLOC_ARENA_MAX", "glibc.malloc.arena_max") {
            let threads = std::thread::available_parallelism().map_or(8, std::num::NonZero::get);
            set(M_ARENA_MAX, "M_ARENA_MAX", malloc_arenas(threads));
        }
        if !malloc_set_by_user("MALLOC_MMAP_THRESHOLD_", "glibc.malloc.mmap_threshold") {
            set(M_MMAP_THRESHOLD, "M_MMAP_THRESHOLD", MMAP_THRESHOLD);
        }
    }
}

/// The name and time on a core (user and kernel, in ns) of every thread of
/// this process. It takes milliseconds: the kernel's snapshot lists the whole system's threads.
#[cfg(windows)]
#[must_use]
pub fn thread_cpu_times() -> Vec<(String, u64)> {
    win_threads::all()
}

/// Every thread of this process by id and name, to name the threads of a system trace.
#[cfg(windows)]
#[must_use]
pub fn thread_names() -> Vec<(u32, String)> {
    win_threads::names()
}

/// Names the calling thread `melon`, as Linux names the main thread after the process.
pub fn name_main_thread() {
    #[cfg(windows)]
    win_threads::name_current("melon");
}

/// The calling thread's time on a core: user and kernel, in ns.
#[cfg(windows)]
#[must_use]
pub fn current_thread_cpu() -> Option<(u64, u64)> {
    win_threads::current()
}

/// This process's threads (ntdll), their times, names and priorities.
#[cfg(windows)]
mod win_threads {
    use std::sync::OnceLock;

    use windows_sys::Win32::Foundation::{
        CloseHandle, FARPROC, FILETIME, HANDLE, LocalFree, NTSTATUS,
    };
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, GetCurrentThread, GetThreadDescription, GetThreadId, GetThreadTimes,
        SetThreadDescription, SetThreadPriority, THREAD_PRIORITY, THREAD_QUERY_LIMITED_INFORMATION,
    };

    #[link(name = "ntdll")]
    unsafe extern "system" {
        /// The process's next thread after `thread` (null: the first), opened with `access`.
        /// Not in the SDK headers, but in ntdll since Vista.
        fn NtGetNextThread(
            process: HANDLE,
            thread: HANDLE,
            access: u32,
            attributes: u32,
            flags: u32,
            next: *mut HANDLE,
        ) -> NTSTATUS;
    }
    pub(super) use windows_sys::Win32::System::Threading::{
        THREAD_PRIORITY_ABOVE_NORMAL, THREAD_PRIORITY_BELOW_NORMAL,
    };

    /// A `FILETIME` span in ns.
    fn nanos(t: FILETIME) -> u64 {
        ((u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)) * 100
    }

    /// Kernel32's `name`, if this Windows has it. `GetThreadDescription` and
    /// `SetThreadDescription` came with Windows 10 1607: only their pointer types are used.
    fn kernel32_proc(name: &std::ffi::CStr) -> FARPROC {
        let module: Vec<u16> = "kernel32.dll\0".encode_utf16().collect();
        // SAFETY: NUL-terminated names, and kernel32 stays loaded for the whole process.
        unsafe {
            let module = GetModuleHandleW(module.as_ptr());
            if module.is_null() {
                return None;
            }
            GetProcAddress(module, name.as_ptr().cast())
        }
    }

    /// `GetThreadDescription`, looked up once as std does.
    fn get_thread_description() -> Option<GetThreadDescription> {
        static FOUND: OnceLock<Option<GetThreadDescription>> = OnceLock::new();
        *FOUND.get_or_init(|| {
            let found = kernel32_proc(c"GetThreadDescription")?;
            // SAFETY: the address is kernel32's `GetThreadDescription`, of this signature.
            Some(unsafe {
                std::mem::transmute::<unsafe extern "system" fn() -> isize, GetThreadDescription>(
                    found,
                )
            })
        })
    }

    /// Names the calling thread, where Windows can.
    pub(super) fn name_current(name: &str) {
        let Some(found) = kernel32_proc(c"SetThreadDescription") else {
            return;
        };
        // SAFETY: the address is kernel32's `SetThreadDescription`, of this signature.
        let describe = unsafe {
            std::mem::transmute::<unsafe extern "system" fn() -> isize, SetThreadDescription>(found)
        };
        let wide: Vec<u16> = name.encode_utf16().chain([0]).collect();
        // SAFETY: the current thread's pseudo handle and a NUL-terminated name.
        unsafe { describe(GetCurrentThread(), wide.as_ptr()) };
    }

    /// User and kernel ns of an open thread handle.
    fn times(thread: HANDLE) -> Option<(u64, u64)> {
        let mut t = [FILETIME::default(); 4];
        let [creation, exit, kernel, user] = &mut t;
        // SAFETY: `thread` is a live thread handle, and the four `FILETIME`s are ours to write.
        let ok = unsafe { GetThreadTimes(thread, creation, exit, kernel, user) };
        (ok != 0).then(|| (nanos(*user), nanos(*kernel)))
    }

    /// The calling thread's name into `buf` as ASCII (others as `?`), and
    /// its length. Only finding `GetThreadDescription`, once, allocates.
    pub(super) fn current_name_ascii(buf: &mut [u8; 64]) -> usize {
        let Some(describe) = get_thread_description() else {
            return 0;
        };
        let mut text: *mut u16 = std::ptr::null_mut();
        // SAFETY: on success `text` is a NUL-terminated string to `LocalFree`.
        unsafe {
            if describe(GetCurrentThread(), &raw mut text) < 0 || text.is_null() {
                return 0;
            }
            let mut len = 0;
            while len < buf.len() && *text.add(len) != 0 {
                let unit = *text.add(len);
                buf[len] = u8::try_from(unit).ok().filter(u8::is_ascii).unwrap_or(b'?');
                len += 1;
            }
            LocalFree(text.cast());
            len
        }
    }

    fn name(thread: HANDLE) -> Option<String> {
        let describe = get_thread_description()?;
        let mut text: *mut u16 = std::ptr::null_mut();
        // SAFETY: on success `text` is a NUL-terminated string to `LocalFree`.
        unsafe {
            if describe(thread, &raw mut text) < 0 || text.is_null() {
                return None;
            }
            let mut len = 0;
            while *text.add(len) != 0 {
                len += 1;
            }
            let name = String::from_utf16_lossy(std::slice::from_raw_parts(text, len));
            LocalFree(text.cast());
            Some(name)
        }
    }

    pub(super) fn current() -> Option<(u64, u64)> {
        // SAFETY: `GetCurrentThread` returns a pseudo handle valid in the calling thread.
        times(unsafe { GetCurrentThread() })
    }

    /// Sets the calling thread's priority; `what` names it in the warning.
    pub(super) fn set_priority(priority: THREAD_PRIORITY, what: &str) {
        // SAFETY: the current thread's pseudo handle, with a priority from the THREAD_PRIORITY range.
        if unsafe { SetThreadPriority(GetCurrentThread(), priority) } == 0 {
            crate::warn!(
                "Thread priority not {what}: {}",
                std::io::Error::last_os_error()
            );
        }
    }

    /// Calls `visit` with the id and an open handle of every thread of this process. Unlike a
    /// Toolhelp snapshot, which copies every thread of the system (thousands of fresh pages
    /// each time), it walks only this process's.
    fn each(mut visit: impl FnMut(u32, HANDLE)) {
        let mut thread: HANDLE = std::ptr::null_mut();
        loop {
            let mut next: HANDLE = std::ptr::null_mut();
            // SAFETY: the process pseudo handle is always valid, `thread` is null or the open
            // handle of the last step, and `next` lives for the call.
            let status = unsafe {
                NtGetNextThread(
                    GetCurrentProcess(),
                    thread,
                    THREAD_QUERY_LIMITED_INFORMATION,
                    0,
                    0,
                    &raw mut next,
                )
            };
            if !thread.is_null() {
                // SAFETY: opened by the last step, used no more.
                unsafe { CloseHandle(thread) };
            }
            if status < 0 {
                return;
            }
            // SAFETY: `next` is an open thread handle with query rights.
            visit(unsafe { GetThreadId(next) }, next);
            thread = next;
        }
    }

    /// A thread's name, `unnamed` without one.
    fn name_or_unnamed(thread: HANDLE) -> String {
        name(thread)
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| "unnamed".to_owned())
    }

    pub(super) fn all() -> Vec<(String, u64)> {
        let mut out = Vec::new();
        each(|_, thread| {
            if let Some((user, kernel)) = times(thread) {
                out.push((name_or_unnamed(thread), user + kernel));
            }
        });
        out
    }

    pub(super) fn names() -> Vec<(u32, String)> {
        let mut out = Vec::new();
        each(|id, thread| out.push((id, name_or_unnamed(thread))));
        out
    }
}

/// Lets the calling thread give way when the CPU is busy.
pub fn lower_thread_priority() {
    #[cfg(target_os = "linux")]
    {
        unsafe extern "C" {
            fn getpriority(which: i32, who: u32) -> i32;
            fn setpriority(which: i32, who: u32, prio: i32) -> i32;
        }
        const PRIO_PROCESS: i32 = 0;
        // SAFETY: `getpriority`/`setpriority` only read and set the calling thread's nice value.
        unsafe {
            if getpriority(PRIO_PROCESS, 0) >= BACKGROUND_NICE {
                return;
            }
            if setpriority(PRIO_PROCESS, 0, BACKGROUND_NICE) != 0 {
                crate::warn!(
                    "Thread priority not lowered: {}",
                    std::io::Error::last_os_error()
                );
            }
        }
    }
    #[cfg(windows)]
    win_threads::set_priority(win_threads::THREAD_PRIORITY_BELOW_NORMAL, "lowered");
}

/// Ranks the calling thread above the throughput threads: one a frame waits
/// on (the main thread, the urgent meshers). Windows only, and only with
/// more than 4 cores, so the server tick still gets one; Linux can't raise a
/// thread without privileges and lowers the others instead.
pub fn raise_frame_thread_priority() {
    #[cfg(windows)]
    if std::thread::available_parallelism().is_ok_and(|n| n.get() > 4) {
        win_threads::set_priority(win_threads::THREAD_PRIORITY_ABOVE_NORMAL, "raised");
    }
}

#[cfg(test)]
mod dialog_script_tests {
    #[test]
    fn applescript_titles_escape_quotes_and_backslashes() {
        assert_eq!(super::applescript_string("Pick"), r#""Pick""#);
        assert_eq!(
            super::applescript_string(r#"A "skin" in C:\x"#),
            r#""A \"skin\" in C:\\x""#
        );
    }
}

#[cfg(all(test, target_os = "linux"))]
mod dialog_tests {
    #[test]
    fn kde_desktop_is_detected_from_xdg() {
        let _env = crate::ENV_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let prev_desktop = std::env::var_os("XDG_CURRENT_DESKTOP");
        let prev_session = std::env::var_os("DESKTOP_SESSION");
        // SAFETY: the test holds `ENV_LOCK`, so no other test touches the environment meanwhile.
        unsafe {
            std::env::set_var("XDG_CURRENT_DESKTOP", "KDE");
            std::env::remove_var("DESKTOP_SESSION");
        }
        assert!(super::linux_is_kde());
        // SAFETY: the test holds `ENV_LOCK`, so no other test touches the environment meanwhile.
        unsafe { std::env::set_var("XDG_CURRENT_DESKTOP", "GNOME") };
        assert!(!super::linux_is_kde());
        // SAFETY: the test holds `ENV_LOCK`, so no other test touches the environment meanwhile.
        unsafe {
            match prev_desktop {
                Some(v) => std::env::set_var("XDG_CURRENT_DESKTOP", v),
                None => std::env::remove_var("XDG_CURRENT_DESKTOP"),
            }
            match prev_session {
                Some(v) => std::env::set_var("DESKTOP_SESSION", v),
                None => std::env::remove_var("DESKTOP_SESSION"),
            }
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    unsafe extern "C" {
        fn getpriority(which: i32, who: u32) -> i32;
    }

    fn own_nice() -> i32 {
        // SAFETY: `getpriority`/`setpriority` only read and set the calling thread's nice value.
        unsafe { getpriority(0, 0) }
    }

    #[test]
    fn lowers_only_the_calling_thread() {
        let before = own_nice();
        let lowered = std::thread::spawn(|| {
            super::lower_thread_priority();
            own_nice()
        })
        .join()
        .unwrap();
        assert_eq!(lowered, before.max(super::BACKGROUND_NICE));
        assert_eq!(own_nice(), before);
    }
}

#[cfg(all(test, any(windows, target_arch = "x86_64")))]
mod host_tests {
    #[test]
    fn names_the_cpu_and_the_memory_in_use() {
        let name = super::cpu_name().expect("CPU-Name");
        assert!(name.len() > 3, "{name:?}");
        #[cfg(any(windows, target_os = "linux"))]
        assert!(super::resident_set_bytes().is_some_and(|b| b > 1 << 20));
        crate::warn!("CPU: {name}");
    }
}

#[cfg(all(test, windows))]
mod windows_tests {
    use std::time::{Duration, Instant};

    #[test]
    fn a_named_thread_shows_with_its_time() {
        let (all, own) = std::thread::spawn(|| {
            super::name_main_thread();
            super::raise_frame_thread_priority();
            super::lower_thread_priority();
            // Longer than the scheduler's tick, so the thread has time to show.
            let until = Instant::now() + Duration::from_millis(60);
            while Instant::now() < until {
                std::hint::spin_loop();
            }
            (super::thread_cpu_times(), super::current_thread_cpu())
        })
        .join()
        .unwrap();
        assert!(
            all.iter()
                .any(|(name, nanos)| name == "melon" && *nanos > 0),
            "{all:?}"
        );
        assert!(own.is_some_and(|(user, _)| user > 0), "{own:?}");
    }

    #[test]
    fn the_memory_counters_are_read() {
        let details = super::memory_details().expect("memory details");
        assert!(details.resident > 1 << 20 && details.peak_resident >= details.resident);
        assert!(details.committed > 0);
    }

    /// Posts `WM_CLOSE` to the visible windows of `thread`; true when there was one.
    fn close_windows(thread: u32) -> bool {
        use windows_sys::Win32::Foundation::{HWND, LPARAM};
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            EnumThreadWindows, IsWindowVisible, PostMessageW, WM_CLOSE,
        };
        use windows_sys::core::BOOL;
        unsafe extern "system" fn close(window: HWND, found: LPARAM) -> BOOL {
            // SAFETY: `found` is the address of the caller's flag.
            unsafe {
                if IsWindowVisible(window) != 0 {
                    PostMessageW(window, WM_CLOSE, 0, 0);
                    *std::ptr::with_exposed_provenance_mut::<bool>(found.cast_unsigned()) = true;
                }
            }
            1
        }
        let mut found = false;
        let flag = (&raw mut found).expose_provenance().cast_signed();
        // SAFETY: the flag outlives the enumeration, which ends before the call returns.
        unsafe { EnumThreadWindows(thread, Some(close), flag) };
        found
    }

    #[test]
    #[ignore = "shows each dialog for a moment"]
    fn the_dialogs_open_and_cancel() {
        let dialogs: [fn() -> Option<std::path::PathBuf>; 2] = [
            || super::pick_file("Melon test", "jar"),
            || super::pick_folder("Melon test"),
        ];
        for dialog in dialogs {
            let (tx, rx) = std::sync::mpsc::channel();
            let shown = std::thread::spawn(move || {
                // SAFETY: plain query.
                let _ =
                    tx.send(unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() });
                dialog()
            });
            let thread = rx.recv().unwrap();
            let until = Instant::now() + Duration::from_secs(10);
            while !close_windows(thread) {
                assert!(Instant::now() < until, "no dialog showed");
                std::thread::sleep(Duration::from_millis(50));
            }
            assert_eq!(shown.join().unwrap(), None, "closing is cancelling");
        }
    }
}

/// The program's icon.
fn window_icon() -> Option<winit::window::Icon> {
    let icon = image::load_from_memory(include_bytes!("icon.png"))
        .ok()?
        .into_rgba8();
    let (width, height) = icon.dimensions();
    winit::window::Icon::from_rgba(icon.into_raw(), width, height).ok()
}

#[cfg(all(test, target_os = "linux", target_env = "gnu"))]
mod malloc_tests {
    #[test]
    fn half_the_threads_within_bounds() {
        assert_eq!(super::malloc_arenas(1), 4, "a small CPU keeps glibc's few");
        assert_eq!(super::malloc_arenas(8), 4);
        assert_eq!(super::malloc_arenas(16), 8);
        assert_eq!(super::malloc_arenas(32), 16);
        assert_eq!(super::malloc_arenas(256), 32, "a server CPU stays bounded");
    }

    #[test]
    fn tunables_are_matched_by_name() {
        let t = "glibc.malloc.arena_max=2:glibc.malloc.mmap_threshold=65536";
        assert!(super::tunables_name(t, "glibc.malloc.arena_max"));
        assert!(super::tunables_name(t, "glibc.malloc.mmap_threshold"));
        assert!(!super::tunables_name(t, "glibc.malloc.trim_threshold"));
        assert!(!super::tunables_name(
            "glibc.malloc.arena_max_x=1",
            "glibc.malloc.arena_max"
        ));
        assert!(!super::tunables_name("", "glibc.malloc.arena_max"));
    }
}
