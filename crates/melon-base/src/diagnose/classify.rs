//! The rules: which printed message means which problem, and which steps fit the machine.
//! Each message is matched as its program prints it (ash's `vk::Result` texts, majestix-vk,
//! winit, wayland-client, xkbcommon-dl, glibc's `ld.so`, the JVM, ureq and rustls).

use super::environment::{DeviceKind, Environment, Family, Libc, Os, Overlay, Sandbox};
use super::{Diagnosis, Exit, Problem, Step};
use miraculix::cast::Cast;
use numerobis::pci::Vendor;

/// Which groups of rules apply.
#[derive(Clone, Copy)]
pub(super) enum Scope {
    /// An error the program holds: every rule.
    Error,
    /// A line of a game's output: no network rules (a game's own connection troubles
    /// don't end it).
    Output,
}

/// The diagnosis for an error message.
pub(super) fn text(text: &str, env: &Environment, scope: Scope) -> Option<Diagnosis> {
    let lower = text.to_ascii_lowercase();
    files(&lower)
        .or_else(|| runtime(text, &lower, env))
        .or_else(|| display(&lower, env))
        .or_else(|| graphics(&lower, env))
        .or_else(|| java(&lower))
        .or_else(|| match scope {
            Scope::Error => network(&lower),
            Scope::Output => None,
        })
        .or_else(|| lower.contains("panicked at").then(panic))
}

/// The diagnosis for a program's last lines: the newest line that says what happened.
pub(super) fn output(lines: &[&str], env: &Environment) -> Option<Diagnosis> {
    lines
        .iter()
        .rev()
        .find_map(|line| text(line, env, Scope::Output))
}

/// Whether `lower` holds any of `needles`.
fn any(lower: &str, needles: &[&str]) -> bool {
    needles.iter().any(|n| lower.contains(n))
}

/// Disk and antivirus refusals, from `std::io::Error`'s OS messages.
fn files(lower: &str) -> Option<Diagnosis> {
    // ERROR_VIRUS_INFECTED (225).
    if any(
        lower,
        &[
            "contains a virus or potentially unwanted software",
            "(os error 225)",
        ],
    ) {
        let mut d = Diagnosis::new(Problem::Antivirus);
        d.key("step.antivirus_restore");
        d.key("step.antivirus_report");
        return Some(d);
    }
    // ENOSPC, ERROR_DISK_FULL (112).
    if any(
        lower,
        &["no space left on device", "not enough space on the disk"],
    ) {
        let mut d = Diagnosis::new(Problem::DiskFull);
        d.key("step.free_disk");
        return Some(d);
    }
    None
}

/// What the dynamic loader and the libraries winit opens say.
fn runtime(text: &str, lower: &str, env: &Environment) -> Option<Diagnosis> {
    // ld.so: "version `GLIBC_2.39' not found (required by ./melon)".
    if let Some(symbol) = between(text, lower, "version `", "'")
        && lower.contains("not found")
    {
        return Some(system_too_old(symbol, env));
    }
    // ld.so and dlopen: "libasound.so.2: cannot open shared object file: No such file ...".
    if let Some(at) = lower.find(": cannot open shared object file") {
        let lib = text[..at]
            .rsplit([' ', '\''])
            .next()
            .unwrap_or_default()
            .trim_matches(['"', '`']);
        return Some(missing_library(lib, env));
    }
    // musl's loader, or a glibc binary's interpreter missing on a musl system.
    if any(lower, &["error relocating", "error loading shared library"])
        || (env.libc == Libc::Musl && lower.contains("no such file or directory (os error 2)"))
    {
        let mut d = Diagnosis::new(Problem::MuslSystem);
        d.key("step.gcompat");
        return Some(d);
    }
    // xkbcommon-dl, wayland-client and winit's x11-dl wrapper, when dlopen found nothing.
    let lib = if lower.contains("library libxkbcommon.so could not be loaded") {
        "libxkbcommon.so.0"
    } else if lower.contains("the wayland library could not be loaded") {
        "libwayland-client.so.0"
    } else if lower.contains("failed to load one of xlib's shared libraries") {
        XLIB
    } else {
        return None;
    };
    Some(missing_library(lib, env))
}

/// Xlib and the X extensions winit opens, as one name.
const XLIB: &str = "libX11, libXcursor, libXi, libXrandr";

/// The text between `start` and `end` (searched in `lower`, cut from `text`).
fn between<'a>(text: &'a str, lower: &str, start: &str, end: &str) -> Option<&'a str> {
    let from = lower.find(start)? + start.len();
    let len = lower[from..].find(end)?;
    Some(&text[from..from + len])
}

fn system_too_old(symbol: &str, env: &Environment) -> Diagnosis {
    let (need, have) = if let Some(version) = symbol.strip_prefix("GLIBC_") {
        let have = match env.libc {
            Libc::Glibc { major, minor } => format!("glibc {major}.{minor}"),
            _ => format!("glibc < {version}"),
        };
        (format!("glibc {version}"), have)
    } else {
        // GLIBCXX_ and CXXABI_ are libstdc++'s.
        (
            format!("libstdc++ ({symbol})"),
            format!("libstdc++ < {symbol}"),
        )
    };
    let mut d = Diagnosis::new(Problem::SystemTooOld).arg(need).arg(have);
    if env.distro.as_ref().is_some_and(|d| d.steamos) {
        d.key("step.update_steamos");
    } else {
        d.key("step.update_distro");
    }
    d
}

fn missing_library(lib: &str, env: &Environment) -> Diagnosis {
    if lib.starts_with("libvulkan.so") {
        return no_vulkan_loader(env);
    }
    let mut d = Diagnosis::new(Problem::MissingLibrary).arg(lib);
    match &env.sandbox {
        Some(Sandbox::Flatpak(_)) => d.key("step.flatpak_update"),
        _ => {
            if !install(&mut d, env, library_packages(lib, env)) {
                d.step(Step::with("step.install_generic", lib));
            }
        }
    }
    d
}

/// The packages holding `lib` in the environment's distribution family.
fn library_packages(lib: &str, env: &Environment) -> Option<&'static str> {
    // Debian, Fedora, Arch, openSUSE.
    const TABLE: &[(&str, [&str; 4])] = &[
        (
            "libxkbcommon-x11",
            [
                "libxkbcommon-x11-0",
                "libxkbcommon-x11",
                "libxkbcommon-x11",
                "libxkbcommon-x11-0",
            ],
        ),
        (
            "libxkbcommon",
            [
                "libxkbcommon0",
                "libxkbcommon",
                "libxkbcommon",
                "libxkbcommon0",
            ],
        ),
        (
            "libwayland-client",
            [
                "libwayland-client0",
                "libwayland-client",
                "wayland",
                "libwayland-client0",
            ],
        ),
        (
            "libX11-xcb",
            ["libx11-xcb1", "libX11-xcb", "libx11", "libX11-xcb1"],
        ),
        (
            "libX11,",
            [
                "libx11-6 libxcursor1 libxi6 libxrandr2",
                "libX11 libXcursor libXi libXrandr",
                "libx11 libxcursor libxi libxrandr",
                "libX11-6 libXcursor1 libXi6 libXrandr2",
            ],
        ),
        ("libX11", ["libx11-6", "libX11", "libx11", "libX11-6"]),
        (
            "libXcursor",
            ["libxcursor1", "libXcursor", "libxcursor", "libXcursor1"],
        ),
        (
            "libXrandr",
            ["libxrandr2", "libXrandr", "libxrandr", "libXrandr2"],
        ),
        ("libXi", ["libxi6", "libXi", "libxi", "libXi6"]),
        ("libxcb", ["libxcb1", "libxcb", "libxcb", "libxcb1"]),
        // Ubuntu 24.04 and Debian 13 renamed it libasound2t64.
        (
            "libasound",
            ["libasound2t64", "alsa-lib", "alsa-lib", "libasound2"],
        ),
        (
            "libpulse",
            ["libpulse0", "pulseaudio-libs", "libpulse", "libpulse0"],
        ),
        (
            "libudev",
            ["libudev1", "systemd-libs", "systemd-libs", "libudev1"],
        ),
        (
            "libdbus-1",
            ["libdbus-1-3", "dbus-libs", "dbus", "libdbus-1-3"],
        ),
        ("libEGL", ["libegl1", "libglvnd-egl", "libglvnd", "libEGL1"]),
        ("libGL", ["libgl1", "libglvnd-glx", "libglvnd", "libGL1"]),
        (
            "libstdc++",
            ["libstdc++6", "libstdc++", "gcc-libs", "libstdc++6"],
        ),
        ("libgcc_s", ["libgcc-s1", "libgcc", "gcc-libs", "libgcc_s1"]),
    ];
    let column = match env.distro.as_ref()?.family {
        Family::Debian => 0,
        Family::Fedora => 1,
        Family::Arch => 2,
        Family::Suse => 3,
        Family::Alpine | Family::Other => return None,
    };
    TABLE
        .iter()
        .find(|(prefix, _)| {
            lib.strip_prefix(prefix).is_some_and(|rest| {
                rest.is_empty() || rest.starts_with(['.', ' ']) || prefix.ends_with(',')
            })
        })
        .map(|(_, packages)| packages[column])
}

/// Adds the command that installs `packages` in the environment's distribution; false when
/// none is known.
fn install(d: &mut Diagnosis, env: &Environment, packages: Option<&str>) -> bool {
    let (Some(packages), Some(distro)) = (packages, env.distro.as_ref()) else {
        return false;
    };
    if distro.immutable && distro.family == Family::Fedora {
        d.step(Step::with(
            "step.install_layered",
            format!("rpm-ostree install {packages}"),
        ));
        return true;
    }
    let command = match distro.family {
        Family::Debian => "sudo apt install",
        Family::Fedora => "sudo dnf install",
        Family::Arch => "sudo pacman -S",
        Family::Suse => "sudo zypper install",
        Family::Alpine => "sudo apk add",
        Family::Other => return false,
    };
    d.step(Step::with("step.install", format!("{command} {packages}")));
    true
}

/// winit's messages when no display can be opened.
fn display(lower: &str, env: &Environment) -> Option<Diagnosis> {
    let session = env.session.as_ref();
    let flatpak_id = match &env.sandbox {
        Some(Sandbox::Flatpak(id)) => Some(id.clone().unwrap_or_else(|| "<app id>".to_owned())),
        _ => None,
    };
    if lower.contains("neither wayland_display nor wayland_socket nor display is set") {
        let mut d = Diagnosis::new(Problem::NoDisplay);
        match flatpak_id {
            Some(id) => d.step(Step::with("step.flatpak_display", id)),
            None => d.key("step.start_from_desktop"),
        }
        return Some(d);
    }
    if lower.contains("failed to open connection to x server") {
        let shown = session
            .and_then(|s| s.x11_display.clone())
            .unwrap_or_default();
        let mut d = Diagnosis::new(Problem::X11Unreachable).arg(shown);
        if let Some(id) = flatpak_id {
            d.step(Step::with("step.flatpak_display", id));
        } else if session.is_some_and(|s| s.kind == super::SessionKind::Wayland) {
            d.key("step.xwayland");
        }
        d.key("step.no_sudo");
        return Some(d);
    }
    if lower.contains("could not find wayland compositor") {
        let shown = session
            .and_then(|s| s.wayland_display.clone())
            .unwrap_or_default();
        let mut d = Diagnosis::new(Problem::WaylandUnreachable).arg(shown);
        if let Some(id) = flatpak_id {
            d.step(Step::with("step.flatpak_display", id));
        }
        d.key("step.no_sudo");
        if session.is_some_and(|s| s.x11_display.is_some()) {
            d.key("step.use_x11");
        }
        return Some(d);
    }
    None
}

/// Vulkan's results as ash prints them, majestix-vk's and Melon's own messages, GL's.
fn graphics(lower: &str, env: &Environment) -> Option<Diagnosis> {
    if lower.contains("no vulkan loader is installed") {
        return Some(no_vulkan_loader(env));
    }
    if any(
        lower,
        &[
            "unable to find a vulkan driver",
            "error_incompatible_driver",
            "found no drivers",
        ],
    ) {
        return Some(no_vulkan_driver(Problem::NoVulkanDriver, env));
    }
    if any(
        lower,
        &[
            "the logical device has been lost",
            "direct3d 12 device was lost",
            "error_device_lost",
            "gl_context_lost",
            "context lost",
        ],
    ) {
        return Some(device_lost(env));
    }
    if any(
        lower,
        &[
            "a device memory allocation has failed",
            "error_out_of_device_memory",
            "maxmemoryallocationcount",
            "gl_out_of_memory",
        ],
    ) {
        return Some(out_of_video_memory(env));
    }
    if lower.contains("a host memory allocation has failed")
        || lower.contains("error_out_of_host_memory")
        // std's allocation failure: "memory allocation of 1048576 bytes failed".
        || (lower.contains("memory allocation of ") && lower.contains(" bytes failed"))
    {
        return Some(out_of_memory(Problem::OutOfMemory, env));
    }
    if any(
        lower,
        &[
            "initialization of an object has failed",
            "error_initialization_failed",
        ],
    ) {
        return Some(driver_broken(env));
    }
    if any(
        lower,
        &[
            "no usable vulkan gpu found",
            "no usable direct3d 12 gpu found",
            "has no family to draw with",
            "requested feature is not available on this device",
            "extension specified does not exist",
            "error_feature_not_present",
            "error_extension_not_present",
        ],
    ) {
        let mut d = update_driver(Problem::GpuUnsuitable, env);
        d.key("step.gpu_old");
        return Some(d);
    }
    if any(lower, &["no gl context", "no gl config fits the window"]) {
        return Some(update_driver(Problem::NoOpenGl, env));
    }
    if any(
        lower,
        &["no graphics api comes up", "no graphics api came up"],
    ) {
        return Some(no_vulkan_driver(Problem::NoGraphicsApi, env));
    }
    None
}

fn no_vulkan_loader(env: &Environment) -> Diagnosis {
    let mut d = Diagnosis::new(Problem::NoVulkanLoader);
    match env.os {
        Os::Linux => {
            if let Some(Sandbox::Flatpak(_)) = env.sandbox {
                d.key("step.flatpak_update");
            } else {
                let loader = env.distro.as_ref().and_then(|distro| match distro.family {
                    Family::Debian | Family::Suse => Some("libvulkan1"),
                    Family::Fedora | Family::Alpine => Some("vulkan-loader"),
                    Family::Arch => Some("vulkan-icd-loader"),
                    Family::Other => None,
                });
                if !install(&mut d, env, loader) {
                    d.step(Step::with("step.install_generic", "libvulkan.so.1"));
                }
                linux_vulkan_driver(&mut d, env);
            }
        }
        Os::MacOs => d.key("step.macos_vulkan"),
        Os::Windows { .. } | Os::Other => driver_steps(&mut d, env),
    }
    d
}

/// No Vulkan from the drivers there are: the driver to install for the GPU.
fn no_vulkan_driver(problem: Problem, env: &Environment) -> Diagnosis {
    let mut d = Diagnosis::new(problem);
    software_step(&mut d, env);
    match env.os {
        Os::Linux if env.sandbox.is_none() && !steamos(env) => {
            linux_vulkan_driver(&mut d, env);
        }
        Os::MacOs => d.key("step.macos_vulkan"),
        _ => driver_steps(&mut d, env),
    }
    windows_extras(&mut d, env);
    d
}

/// A driver that offers too little: the update for the GPU.
fn update_driver(problem: Problem, env: &Environment) -> Diagnosis {
    let mut d = Diagnosis::new(problem);
    software_step(&mut d, env);
    driver_steps(&mut d, env);
    windows_extras(&mut d, env);
    d
}

/// Windows on ARM's compatibility pack, and the note on remote sessions.
fn windows_extras(d: &mut Diagnosis, env: &Environment) {
    if let Os::Windows { arm, .. } = env.os
        && (arm || env.main_vendor() == Some(Vendor::Qualcomm))
    {
        d.key("step.windows_arm_compat_pack");
    }
    if env.remote {
        d.key("step.remote");
    }
}

/// The Vulkan driver for Linux's GPU: Mesa's package, NVK, NVIDIA's, or amdgpu over radeon.
fn linux_vulkan_driver(d: &mut Diagnosis, env: &Environment) {
    let vendor = env.main_vendor();
    match (vendor, vendor.and_then(|v| env.driver_of(v))) {
        (Some(Vendor::Nvidia), Some("nouveau")) => d.key("step.nouveau"),
        (Some(Vendor::Nvidia), _) => {
            d.key("step.driver_nvidia_linux");
            d.log("logs.nvidia_mismatch");
        }
        (Some(Vendor::Amd), Some("radeon")) => d.key("step.radeon_kernel"),
        (vendor, _) => {
            let family = env.distro.as_ref().map(|d| d.family);
            let package = match (family, vendor) {
                (Some(Family::Debian | Family::Fedora), _) => Some("mesa-vulkan-drivers"),
                (Some(Family::Arch), Some(Vendor::Amd)) => Some("vulkan-radeon"),
                (Some(Family::Arch), Some(Vendor::Intel)) => Some("vulkan-intel"),
                (Some(Family::Suse), Some(Vendor::Amd)) => Some("libvulkan_radeon"),
                (Some(Family::Suse), Some(Vendor::Intel)) => Some("libvulkan_intel"),
                (Some(Family::Alpine), Some(Vendor::Amd)) => Some("mesa-vulkan-ati"),
                (Some(Family::Alpine), Some(Vendor::Intel)) => Some("mesa-vulkan-intel"),
                _ => None,
            };
            if !install(d, env, package) {
                d.key("step.mesa_vulkan_generic");
            }
        }
    }
}

fn steamos(env: &Environment) -> bool {
    env.distro.as_ref().is_some_and(|d| d.steamos)
}

/// The driver update for the OS and the GPU's vendor.
fn driver_steps(d: &mut Diagnosis, env: &Environment) {
    match env.os {
        Os::Windows { arm, .. } => {
            if env
                .adapters
                .iter()
                .any(|a| a.name.contains("Microsoft Basic Display Adapter"))
            {
                d.key("step.basic_display");
            }
            d.key(match env.main_vendor() {
                Some(Vendor::Nvidia) => "step.driver_nvidia_windows",
                Some(Vendor::Amd) => "step.driver_amd_windows",
                Some(Vendor::Intel) => "step.driver_intel_windows",
                Some(Vendor::Qualcomm) => "step.driver_qualcomm_windows",
                _ if arm => "step.driver_qualcomm_windows",
                _ => "step.driver_windows",
            });
        }
        Os::MacOs => d.key("step.update_macos"),
        Os::Linux => {
            if steamos(env) {
                d.key("step.update_steamos");
            } else if matches!(env.sandbox, Some(Sandbox::Flatpak(_))) {
                d.key("step.flatpak_update");
            } else {
                match env.main_vendor().map(|v| (v, env.driver_of(v))) {
                    Some((Vendor::Nvidia, Some("nouveau"))) => d.key("step.nouveau"),
                    Some((Vendor::Nvidia, _)) => d.key("step.driver_nvidia_linux"),
                    _ => d.key("step.update_linux"),
                }
            }
        }
        Os::Other => d.key("step.driver_generic"),
    }
}

/// Turning off what hooks into the game, if anything does.
fn overlay_steps(d: &mut Diagnosis, env: &Environment) {
    let mut names = Vec::new();
    for &overlay in &env.overlays {
        // On Windows Melon keeps OBS's hook out unless MELON_OBS_CAPTURE asks for it.
        if overlay == Overlay::Obs && matches!(env.os, Os::Windows { .. }) {
            d.key("step.obs_capture");
        } else {
            names.push(overlay.name());
        }
    }
    if !names.is_empty() {
        d.step(Step::with("step.overlays", names.join(", ")));
    }
}

fn software_step(d: &mut Diagnosis, env: &Environment) {
    if let Some(device) = env
        .device
        .as_ref()
        .filter(|d| d.kind == DeviceKind::Software)
    {
        d.step(Step::with("step.software", device.name.clone()));
    }
}

/// The fast GPU, when the integrated one of two draws.
fn hybrid_step(d: &mut Diagnosis, env: &Environment) {
    let integrated = env
        .device
        .as_ref()
        .is_some_and(|d| d.kind == DeviceKind::Integrated);
    if integrated && env.hybrid() {
        match env.os {
            Os::Windows { .. } => d.key("step.hybrid_windows"),
            Os::Linux => d.key("step.hybrid_linux"),
            Os::MacOs | Os::Other => {}
        }
    }
}

fn driver_broken(env: &Environment) -> Diagnosis {
    let mut d = Diagnosis::new(Problem::DriverBroken);
    d.key("step.restart");
    driver_steps(&mut d, env);
    overlay_steps(&mut d, env);
    if env.os == Os::Linux && env.main_vendor() == Some(Vendor::Nvidia) {
        d.log("logs.nvidia_mismatch");
    }
    d
}

fn device_lost(env: &Environment) -> Diagnosis {
    let mut d = Diagnosis::new(Problem::DeviceLost);
    driver_steps(&mut d, env);
    overlay_steps(&mut d, env);
    d.key("step.undo_overclock");
    match env.os {
        Os::Windows { .. } => d.log("logs.tdr"),
        Os::Linux if env.sandbox.is_none() || env.sandbox == Some(Sandbox::AppImage) => {
            let vendor = env.main_vendor();
            d.log(match (vendor, vendor.and_then(|v| env.driver_of(v))) {
                (Some(Vendor::Nvidia), Some("nouveau")) => "logs.kernel",
                (Some(Vendor::Nvidia), _) => "logs.nvidia_xid",
                (Some(Vendor::Amd), _) => "logs.amdgpu",
                (Some(Vendor::Intel), _) => "logs.intel",
                _ => "logs.kernel",
            });
        }
        // A sandbox can't read the kernel's log, but the player's terminal can.
        Os::Linux => d.log("logs.kernel"),
        Os::MacOs | Os::Other => {}
    }
    d
}

fn out_of_video_memory(env: &Environment) -> Diagnosis {
    let mut d = Diagnosis::new(Problem::OutOfVideoMemory);
    d.key("step.lower_settings");
    d.key("step.close_gpu_apps");
    if env
        .device
        .as_ref()
        .is_some_and(|device| matches!(device.kind, DeviceKind::Integrated | DeviceKind::Software))
    {
        d.key("step.shared_memory");
    }
    hybrid_step(&mut d, env);
    if matches!(env.os, Os::Windows { .. }) {
        d.log("logs.task_manager");
    }
    d
}

/// Less than this much RAM is worth saying.
const SMALL_RAM: u64 = 8 << 30;

fn out_of_memory(problem: Problem, env: &Environment) -> Diagnosis {
    let mut d = Diagnosis::new(problem);
    d.key("step.close_apps");
    if let Some(ram) = env.ram.filter(|&ram| ram < SMALL_RAM) {
        d.step(Step::with("step.ram_small", numerobis::pci::bytes(ram)));
    }
    d.key("step.lower_settings");
    match env.os {
        Os::Windows { .. } => d.key("step.pagefile"),
        Os::Linux => d.log("logs.oom"),
        Os::MacOs | Os::Other => {}
    }
    d
}

/// The JVM's own messages.
fn java(lower: &str) -> Option<Diagnosis> {
    if lower.contains("no java runtime") {
        let mut d = Diagnosis::new(Problem::JavaMissing);
        d.key("step.install_java_any");
        return Some(d);
    }
    // "... compiled by a more recent version of the Java Runtime (class file version 65.0),
    // this version of the Java Runtime only recognizes class file versions up to 61.0".
    if lower.contains("unsupportedclassversionerror") || lower.contains("class file version") {
        let java_of = |after: &str| {
            let at = lower.find(after)? + after.len();
            let digits: String = lower[at..]
                .chars()
                .take_while(char::is_ascii_digit)
                .collect();
            digits
                .parse::<u32>()
                .ok()
                .map(|class| class.saturating_sub(44))
        };
        if let (Some(need), Some(have)) = (java_of("class file version "), java_of("up to ")) {
            let mut d = Diagnosis::new(Problem::JavaTooOld)
                .arg(need.to_string())
                .arg(have.to_string());
            d.step(Step::with("step.install_java", need.to_string()));
            return Some(d);
        }
    }
    if lower.contains("could not reserve enough space for") {
        let mut d = Diagnosis::new(Problem::JavaHeapReserve);
        d.key("step.lower_java_memory");
        d.key("step.close_apps");
        return Some(d);
    }
    if lower.contains("java.lang.outofmemoryerror") {
        let mut d = Diagnosis::new(Problem::JavaOutOfMemory);
        d.key("step.raise_java_memory");
        return Some(d);
    }
    if any(
        lower,
        &[
            "unrecognized option:",
            "invalid maximum heap size",
            "invalid initial heap size",
            "could not create the java virtual machine",
        ],
    ) {
        let mut d = Diagnosis::new(Problem::JavaBadArguments);
        d.key("step.check_jvm_args");
        return Some(d);
    }
    None
}

/// ureq's and rustls' messages, and the OS's for sockets.
fn network(lower: &str) -> Option<Diagnosis> {
    if any(lower, &["unknownissuer", "unknown issuer"]) {
        let mut d = Diagnosis::new(Problem::TlsIntercepted);
        d.key("step.https_scanning");
        return Some(d);
    }
    if any(
        lower,
        &[
            "certificate expired",
            "certificate not valid yet",
            "invalid peer certificate: expired",
            "invalid peer certificate: notvalidyet",
        ],
    ) {
        let mut d = Diagnosis::new(Problem::ClockWrong);
        d.key("step.set_clock");
        return Some(d);
    }
    if any(
        lower,
        &[
            "host not found",
            "failed to lookup address",
            "name or service not known",
            "temporary failure in name resolution",
            "no such host is known",
            "connection refused",
            "connection failed",
            "network is unreachable",
            "timed out",
            "timeout:",
        ],
    ) {
        let mut d = Diagnosis::new(Problem::Offline);
        d.key("step.check_connection");
        d.key("step.firewall");
        return Some(d);
    }
    // ureq's "http status: 503", the launcher's "http 503".
    let status = ["http status: 5", "http 5"].iter().find_map(|prefix| {
        let at = lower.find(prefix)? + prefix.len() - 1;
        lower
            .get(at..at + 3)
            .filter(|s| s.bytes().all(|b| b.is_ascii_digit()))
    });
    status.map(|status| {
        let mut d = Diagnosis::new(Problem::ServerError).arg(status);
        d.key("step.try_later");
        d
    })
}

fn panic() -> Diagnosis {
    let mut d = Diagnosis::new(Problem::Panic);
    d.key("step.report");
    d
}

/// What an exit code or signal alone says.
pub(super) fn exit(exit: Exit, env: &Environment) -> Option<Diagnosis> {
    // NTSTATUS values are u32 bit patterns.
    let status = exit.code.map(Cast::wrapping_as::<u32>);
    let crash = |name: &str| {
        let mut d = Diagnosis::new(Problem::NativeCrash).arg(name);
        driver_steps(&mut d, env);
        overlay_steps(&mut d, env);
        d.key("step.report");
        d
    };
    let mut d = match (matches!(env.os, Os::Windows { .. }), status, exit.signal) {
        (true, Some(0xC000_0135), _) => Diagnosis::new(Problem::DllMissing),
        (true, Some(0xC000_0139), _) => Diagnosis::new(Problem::DllMismatch),
        (true, Some(0xC000_007B), _) => Diagnosis::new(Problem::BadImage),
        (true, Some(0xC000_001D), _) | (false, _, Some(4)) => {
            Diagnosis::new(Problem::CpuUnsupported)
        }
        (true, Some(0xC000_0005), _) => return Some(crash("0xC0000005 STATUS_ACCESS_VIOLATION")),
        (true, Some(0xC000_0409), _) => {
            return Some(crash("0xC0000409 STATUS_STACK_BUFFER_OVERRUN"));
        }
        (true, Some(0xC000_00FD), _) => return Some(crash("0xC00000FD STATUS_STACK_OVERFLOW")),
        (false, _, Some(11)) => return Some(crash("SIGSEGV")),
        (false, _, Some(7)) => return Some(crash("SIGBUS")),
        (false, _, Some(6)) => return Some(crash("SIGABRT")),
        (false, _, Some(9)) => return Some(out_of_memory(Problem::Killed, env)),
        _ => return None,
    };
    match d.problem {
        Problem::DllMissing => {
            d.key("step.reinstall_game");
            d.key("step.antivirus_check");
        }
        Problem::DllMismatch => d.key("step.reinstall_game"),
        Problem::BadImage => {
            d.key("step.reinstall_game");
            d.key("step.wrong_architecture");
        }
        _ => d.key("step.report"),
    }
    Some(d)
}

/// What is wrong before anything failed.
pub(super) fn check(env: &Environment) -> Option<Diagnosis> {
    let device = env
        .device
        .as_ref()
        .filter(|d| d.kind == DeviceKind::Software)?;
    let mut d = Diagnosis::new(Problem::SoftwareRenderer).arg(device.name.clone());
    driver_steps(&mut d, env);
    if env.remote {
        d.key("step.remote");
    }
    Some(d)
}
