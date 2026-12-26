//! What the machine runs, as far as it changes the fix for an error: OS, distribution,
//! sandbox, display session, C library, GPUs with their kernel drivers, overlays.
//! Only what can be read is filled in; the rest stays unknown.

use numerobis::pci::Vendor;
use std::sync::OnceLock;

/// The operating system.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Os {
    Windows {
        /// `CurrentBuild`: 22000 and up is Windows 11; 0 when unknown.
        build: u32,
        /// Windows on ARM (Snapdragon).
        arm: bool,
    },
    MacOs,
    Linux,
    Other,
}

/// A Linux distribution's package family, from `ID` and `ID_LIKE` in `/etc/os-release`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    /// Debian, Ubuntu, Mint, Pop!_OS: `apt`.
    Debian,
    /// Fedora, RHEL, Nobara, Bazzite: `dnf`.
    Fedora,
    /// Arch, Manjaro, `EndeavourOS`, `SteamOS`: `pacman`.
    Arch,
    /// openSUSE: `zypper`.
    Suse,
    /// Alpine: `apk`, musl.
    Alpine,
    Other,
}

/// A Linux distribution.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Distro {
    /// `PRETTY_NAME`, e.g. "Ubuntu 24.04.1 LTS".
    pub name: String,
    pub family: Family,
    /// `SteamOS` (Steam Deck): a read-only system that updates as a whole.
    pub steamos: bool,
    /// An image-based system (Fedora Atomic, Bazzite): packages are layered, not installed.
    pub immutable: bool,
}

/// How the program was installed when it runs boxed in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Sandbox {
    /// With its app id (`FLATPAK_ID`), when set.
    Flatpak(Option<String>),
    Snap,
    AppImage,
}

/// The kind of desktop session (`XDG_SESSION_TYPE`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionKind {
    Wayland,
    X11,
    /// A text console.
    Tty,
    Unknown,
}

/// The compositor or desktop, from `XDG_CURRENT_DESKTOP` and the compositors' own variables.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Compositor {
    /// GNOME's Mutter.
    Gnome,
    /// KDE's `KWin`.
    Kde,
    Sway,
    Hyprland,
    /// Valve's gamescope (Steam Deck game mode, Steam Big Picture sessions).
    Gamescope,
    Weston,
    Other,
    Unknown,
}

/// The Linux display session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Session {
    pub kind: SessionKind,
    pub compositor: Compositor,
    /// `WAYLAND_DISPLAY` (or `WAYLAND_SOCKET`), when set and not empty.
    pub wayland_display: Option<String>,
    /// `DISPLAY`, when set and not empty.
    pub x11_display: Option<String>,
}

/// The C library programs load.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Libc {
    Glibc {
        major: u32,
        minor: u32,
    },
    /// musl alone (Alpine, Void musl): glibc programs don't start.
    Musl,
    Unknown,
}

/// A graphics adapter the OS lists, whether or not anything draws on it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Adapter {
    pub vendor: Vendor,
    /// The OS's name for it (Windows' `DriverDesc`); empty on Linux.
    pub name: String,
    /// The kernel driver bound to it on Linux: `amdgpu`, `radeon`, `i915`, `xe`, `nvidia`,
    /// `nouveau`.
    pub driver: Option<String>,
}

/// The graphics API something draws with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GraphicsApi {
    Vulkan,
    DirectX12,
    DirectX11,
    OpenGl,
}

/// What a device draws on: a GPU of its own, one sharing the system's memory, or the CPU.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceKind {
    Discrete,
    Integrated,
    /// A software rasterizer: llvmpipe, lavapipe, WARP, `SwiftShader`, GDI Generic.
    Software,
    Other,
}

/// The device that draws, as the renderer reported it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub name: String,
    pub vendor: Vendor,
    pub kind: DeviceKind,
    pub api: GraphicsApi,
}

/// A program that hooks into the game's drawing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Overlay {
    /// OBS Studio's Game Capture hook.
    Obs,
    Steam,
    MangoHud,
    RivaTuner,
    ReShade,
    Overwolf,
}

impl Overlay {
    /// The name players know it by.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Obs => "OBS Game Capture",
            Self::Steam => "Steam overlay",
            Self::MangoHud => "MangoHud",
            Self::RivaTuner => "RivaTuner Statistics Server",
            Self::ReShade => "ReShade",
            Self::Overwolf => "Overwolf",
        }
    }

    /// The overlay a Vulkan layer's name or manifest path belongs to.
    fn of_layer(text: &str) -> Option<Self> {
        let text = text.to_ascii_lowercase();
        [
            ("obs", Self::Obs),
            ("steam_overlay", Self::Steam),
            ("gameoverlayrenderer", Self::Steam),
            ("mangohud", Self::MangoHud),
            ("rtss", Self::RivaTuner),
            ("rivatuner", Self::RivaTuner),
            ("reshade", Self::ReShade),
            ("overwolf", Self::Overwolf),
        ]
        .into_iter()
        .find_map(|(word, overlay)| text.contains(word).then_some(overlay))
    }
}

/// The machine, as far as it shapes a diagnosis. Fields are public so tests can build one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Environment {
    pub os: Os,
    /// Linux only.
    pub distro: Option<Distro>,
    pub sandbox: Option<Sandbox>,
    /// Linux only.
    pub session: Option<Session>,
    pub libc: Libc,
    /// The adapters the OS lists (Linux: `/sys/class/drm`, Windows: the display class).
    pub adapters: Vec<Adapter>,
    /// What draws, once a renderer said so ([`Self::with_device`]).
    pub device: Option<Device>,
    /// Overlays whose Vulkan layer is active or that are preloaded.
    pub overlays: Vec<Overlay>,
    /// Installed system memory in bytes.
    pub ram: Option<u64>,
    /// A Remote Desktop or SSH session.
    pub remote: bool,
}

impl Environment {
    /// Nothing known: every diagnosis falls back to its generic steps.
    #[must_use]
    pub const fn unknown() -> Self {
        Self {
            os: Os::Other,
            distro: None,
            sandbox: None,
            session: None,
            libc: Libc::Unknown,
            adapters: Vec::new(),
            device: None,
            overlays: Vec::new(),
            ram: None,
            remote: false,
        }
    }

    /// This machine, read once per process.
    pub fn current() -> &'static Self {
        static CURRENT: OnceLock<Environment> = OnceLock::new();
        CURRENT.get_or_init(Self::collect)
    }

    /// Reads this machine: environment variables, a few small files, the registry.
    #[must_use]
    pub fn collect() -> Self {
        let var = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
        Self {
            os: os(),
            distro: linux::distro(),
            sandbox: sandbox(&var),
            session: cfg!(target_os = "linux").then(|| session(&var)),
            libc: linux::libc(),
            adapters: adapters(),
            device: None,
            overlays: overlays(&var),
            ram: numerobis::ram::read().map(|ram| ram.total),
            remote: var("SSH_CONNECTION").is_some()
                || var("SESSIONNAME").is_some_and(|name| name.starts_with("RDP-")),
        }
    }

    /// With the device a renderer draws on.
    #[must_use]
    pub fn with_device(mut self, info: &crate::gfx::DeviceInfo) -> Self {
        self.device = Some(Device::of(info));
        self
    }

    /// Whether a fast GPU sits next to a slower one: NVIDIA or AMD with Intel, or NVIDIA with
    /// AMD. A desktop with its integrated GPU on counts too.
    #[must_use]
    pub fn hybrid(&self) -> bool {
        let has = |vendor: Vendor| self.adapters.iter().any(|a| a.vendor == vendor);
        (has(Vendor::Nvidia) && (has(Vendor::Intel) || has(Vendor::Amd)))
            || (has(Vendor::Amd) && has(Vendor::Intel))
    }

    /// The adapter of `vendor`'s kernel driver, if one is listed.
    #[must_use]
    pub fn driver_of(&self, vendor: Vendor) -> Option<&str> {
        self.adapters
            .iter()
            .find(|a| a.vendor == vendor)
            .and_then(|a| a.driver.as_deref())
    }

    /// The vendor most likely to draw: the device's, else the first discrete-class adapter's.
    #[must_use]
    pub fn main_vendor(&self) -> Option<Vendor> {
        if let Some(device) = &self.device
            && device.kind != DeviceKind::Software
        {
            return Some(device.vendor);
        }
        [
            Vendor::Nvidia,
            Vendor::Amd,
            Vendor::Intel,
            Vendor::Qualcomm,
            Vendor::Apple,
        ]
        .into_iter()
        .find(|&v| self.adapters.iter().any(|a| a.vendor == v))
        .or_else(|| self.adapters.first().map(|a| a.vendor))
    }

    /// One line for the log, e.g. "Linux (Arch Linux), wayland on KDE, glibc 2.40, Flatpak".
    #[must_use]
    pub fn summary(&self) -> String {
        let mut parts = vec![match (&self.os, &self.distro) {
            (Os::Windows { build, arm }, _) => {
                format!("Windows build {build}{}", if *arm { " (ARM)" } else { "" })
            }
            (Os::MacOs, _) => "macOS".to_owned(),
            (Os::Linux, Some(distro)) => format!("Linux ({})", distro.name),
            (Os::Linux, None) => "Linux".to_owned(),
            (Os::Other, _) => std::env::consts::OS.to_owned(),
        }];
        if let Some(session) = &self.session {
            parts.push(format!("{:?} on {:?}", session.kind, session.compositor));
        }
        match self.libc {
            Libc::Glibc { major, minor } => parts.push(format!("glibc {major}.{minor}")),
            Libc::Musl => parts.push("musl".to_owned()),
            Libc::Unknown => {}
        }
        match &self.sandbox {
            Some(Sandbox::Flatpak(_)) => parts.push("Flatpak".to_owned()),
            Some(Sandbox::Snap) => parts.push("Snap".to_owned()),
            Some(Sandbox::AppImage) => parts.push("AppImage".to_owned()),
            None => {}
        }
        if !self.overlays.is_empty() {
            let names: Vec<_> = self.overlays.iter().map(|o| o.name()).collect();
            parts.push(format!("overlays: {}", names.join(", ")));
        }
        parts.join(", ")
    }
}

impl Device {
    /// The device `info` describes.
    #[must_use]
    pub fn of(info: &crate::gfx::DeviceInfo) -> Self {
        let name = info.name.to_ascii_lowercase();
        let software = info.type_suffix == " (software)"
            || [
                "llvmpipe",
                "lavapipe",
                "softpipe",
                "swiftshader",
                "microsoft basic render",
                "gdi generic",
            ]
            .iter()
            .any(|s| name.contains(s));
        let kind = if software {
            DeviceKind::Software
        } else {
            match info.type_suffix {
                " (dGPU)" => DeviceKind::Discrete,
                " (iGPU)" => DeviceKind::Integrated,
                _ => DeviceKind::Other,
            }
        };
        Self {
            name: info.name.clone(),
            vendor: info.gpu.vendor,
            kind,
            api: if info.backend.starts_with("Vulkan") {
                GraphicsApi::Vulkan
            } else if info.backend.starts_with("Direct3D 11") {
                GraphicsApi::DirectX11
            } else if info.backend.starts_with("Direct3D") {
                GraphicsApi::DirectX12
            } else {
                GraphicsApi::OpenGl
            },
        }
    }
}

fn os() -> Os {
    if cfg!(windows) {
        #[cfg(windows)]
        let build = crate::sysinfo::win::string(
            r"SOFTWARE\Microsoft\Windows NT\CurrentVersion",
            "CurrentBuild",
        )
        .and_then(|b| b.parse().ok())
        .unwrap_or(0);
        #[cfg(not(windows))]
        let build = 0;
        Os::Windows {
            build,
            arm: cfg!(target_arch = "aarch64"),
        }
    } else if cfg!(target_os = "macos") {
        Os::MacOs
    } else if cfg!(target_os = "linux") {
        Os::Linux
    } else {
        Os::Other
    }
}

fn sandbox(var: &impl Fn(&str) -> Option<String>) -> Option<Sandbox> {
    if cfg!(target_os = "linux") && std::path::Path::new("/.flatpak-info").exists() {
        return Some(Sandbox::Flatpak(var("FLATPAK_ID")));
    }
    if var("SNAP").is_some() && var("SNAP_NAME").is_some() {
        return Some(Sandbox::Snap);
    }
    var("APPIMAGE").map(|_| Sandbox::AppImage)
}

fn session(var: &impl Fn(&str) -> Option<String>) -> Session {
    let kind = match var("XDG_SESSION_TYPE").as_deref() {
        Some("wayland") => SessionKind::Wayland,
        Some("x11") => SessionKind::X11,
        Some("tty") => SessionKind::Tty,
        _ => SessionKind::Unknown,
    };
    let desktop = var("XDG_CURRENT_DESKTOP")
        .unwrap_or_default()
        .to_ascii_lowercase();
    let compositor = if var("GAMESCOPE_WAYLAND_DISPLAY").is_some() || desktop.contains("gamescope")
    {
        Compositor::Gamescope
    } else if var("HYPRLAND_INSTANCE_SIGNATURE").is_some() || desktop.contains("hyprland") {
        Compositor::Hyprland
    } else if var("SWAYSOCK").is_some() || desktop.contains("sway") {
        Compositor::Sway
    } else if desktop.contains("kde") {
        Compositor::Kde
    } else if desktop.contains("gnome") {
        Compositor::Gnome
    } else if desktop.contains("weston") {
        Compositor::Weston
    } else if desktop.is_empty() {
        Compositor::Unknown
    } else {
        Compositor::Other
    };
    Session {
        kind,
        compositor,
        wayland_display: var("WAYLAND_DISPLAY").or_else(|| var("WAYLAND_SOCKET")),
        x11_display: var("DISPLAY"),
    }
}

/// The adapters the OS lists.
fn adapters() -> Vec<Adapter> {
    #[cfg(target_os = "linux")]
    return linux::adapters();
    #[cfg(windows)]
    return windows_adapters();
    #[cfg(not(any(windows, target_os = "linux")))]
    Vec::new()
}

/// The display class's driver entries: `0000`, `0001`, ... until one is missing.
#[cfg(windows)]
fn windows_adapters() -> Vec<Adapter> {
    const CLASS: &str =
        r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";
    (0..16)
        .map_while(|i| {
            let key = format!(r"{CLASS}\{i:04}");
            let name = crate::sysinfo::win::string(&key, "DriverDesc")?;
            // "pci\ven_10de&dev_2520" (or ACPI ids on Snapdragon, which leave the vendor open).
            let vendor = crate::sysinfo::win::string(&key, "MatchingDeviceId")
                .and_then(|id| {
                    let id = id.to_ascii_lowercase();
                    let hex = id.split("ven_").nth(1)?.get(..4)?.to_owned();
                    u32::from_str_radix(&hex, 16).ok()
                })
                .map_or_else(|| Vendor::from_name(&name), |id| Some(Vendor::from_pci(id)));
            Some(Adapter {
                vendor: vendor.unwrap_or(Vendor::Other(0)),
                name,
                driver: None,
            })
        })
        .collect()
}

/// Active overlays: Vulkan implicit layers that load (their enable and disable variables
/// as the loader reads them) and libraries in `LD_PRELOAD`.
fn overlays(var: &impl Fn(&str) -> Option<String>) -> Vec<Overlay> {
    let mut found = Vec::new();
    for manifest in implicit_layer_manifests() {
        let Ok(text) = std::fs::read_to_string(&manifest) else {
            continue;
        };
        let Ok(json) = serde_json::from_str::<serde_json::Value>(&text) else {
            continue;
        };
        let layer = &json["layer"];
        let name = layer["name"].as_str().unwrap_or_default();
        let Some(overlay) =
            Overlay::of_layer(name).or_else(|| Overlay::of_layer(&manifest.to_string_lossy()))
        else {
            continue;
        };
        let names = |key: &str| -> Vec<String> {
            layer[key]
                .as_object()
                .map_or_default(|vars| vars.keys().cloned().collect())
        };
        let disabled = names("disable_environment")
            .iter()
            .any(|v| std::env::var_os(v).is_some());
        let enable = names("enable_environment");
        let enabled = enable.is_empty() || enable.iter().any(|v| var(v).is_some());
        if enabled && !disabled && !found.contains(&overlay) {
            found.push(overlay);
        }
    }
    let preload = var("LD_PRELOAD").unwrap_or_default();
    for overlay in preload.split([':', ' ']).filter_map(Overlay::of_layer) {
        if !found.contains(&overlay) {
            found.push(overlay);
        }
    }
    found
}

/// Where the Vulkan loader finds implicit layers' manifests.
fn implicit_layer_manifests() -> Vec<std::path::PathBuf> {
    #[cfg(windows)]
    {
        use crate::sysinfo::win;
        const KEY: &str = r"SOFTWARE\Khronos\Vulkan\ImplicitLayers";
        [win::HKEY_LOCAL_MACHINE, win::HKEY_CURRENT_USER]
            .into_iter()
            .flat_map(|hive| win::value_names(hive, KEY))
            .map(std::path::PathBuf::from)
            .collect()
    }
    #[cfg(not(windows))]
    {
        let mut dirs: Vec<std::path::PathBuf> = Vec::new();
        let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
        if let Some(data) = std::env::var_os("XDG_DATA_HOME") {
            dirs.push(data.into());
        } else if let Some(home) = &home {
            dirs.push(home.join(".local/share"));
        }
        let shared = std::env::var("XDG_DATA_DIRS")
            .unwrap_or_else(|_| "/usr/local/share:/usr/share".to_owned());
        dirs.extend(shared.split(':').filter(|d| !d.is_empty()).map(Into::into));
        dirs.push("/etc".into());
        dirs.iter()
            .map(|dir| dir.join("vulkan/implicit_layer.d"))
            .filter_map(|dir| std::fs::read_dir(dir).ok())
            .flat_map(|entries| entries.filter_map(|e| e.ok().map(|e| e.path())))
            .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
            .collect()
    }
}

/// What only Linux has; elsewhere each says nothing.
mod linux {
    use super::{Distro, Family, Libc};

    /// `/etc/os-release`.
    pub(super) fn distro() -> Option<Distro> {
        if !cfg!(target_os = "linux") {
            return None;
        }
        parse_os_release(&std::fs::read_to_string("/etc/os-release").ok()?)
    }

    /// The distribution an `os-release` file names.
    pub(super) fn parse_os_release(text: &str) -> Option<Distro> {
        let field = |key: &str| {
            text.lines()
                .find_map(|l| l.strip_prefix(key)?.strip_prefix('='))
                .map(|v| v.trim().trim_matches('"').to_ascii_lowercase())
        };
        let id = field("ID")?;
        let like = field("ID_LIKE").unwrap_or_default();
        let words: Vec<&str> = std::iter::once(id.as_str())
            .chain(like.split_whitespace())
            .collect();
        let is = |name: &str| words.contains(&name);
        let family = if is("debian") || is("ubuntu") {
            Family::Debian
        } else if is("fedora") || is("rhel") || is("centos") {
            Family::Fedora
        } else if is("arch") || is("steamos") {
            Family::Arch
        } else if words
            .iter()
            .any(|w| w.starts_with("opensuse") || *w == "suse")
        {
            Family::Suse
        } else if is("alpine") {
            Family::Alpine
        } else {
            Family::Other
        };
        let name = text
            .lines()
            .find_map(|l| l.strip_prefix("PRETTY_NAME="))
            .map_or_else(|| id.clone(), |v| v.trim().trim_matches('"').to_owned());
        Some(Distro {
            name,
            family,
            steamos: id == "steamos",
            immutable: std::path::Path::new("/run/ostree-booted").exists(),
        })
    }

    /// The C library: glibc's version, or musl where only musl's loader exists.
    pub(super) fn libc() -> Libc {
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        {
            unsafe extern "C" {
                fn gnu_get_libc_version() -> *const std::ffi::c_char;
            }
            // SAFETY: glibc returns a static, NUL-terminated string.
            let version = unsafe { std::ffi::CStr::from_ptr(gnu_get_libc_version()) };
            parse_glibc(&version.to_string_lossy())
        }
        #[cfg(all(target_os = "linux", not(target_env = "gnu")))]
        {
            let arch = std::env::consts::ARCH;
            let musl = std::path::Path::new(&format!("/lib/ld-musl-{arch}.so.1")).exists();
            if musl { Libc::Musl } else { Libc::Unknown }
        }
        #[cfg(not(target_os = "linux"))]
        {
            Libc::Unknown
        }
    }

    /// "2.39" as glibc's version.
    #[cfg(any(test, all(target_os = "linux", target_env = "gnu")))]
    pub(super) fn parse_glibc(version: &str) -> Libc {
        let mut parts = version.trim().split('.').map(str::parse::<u32>);
        match (parts.next(), parts.next()) {
            (Some(Ok(major)), Some(Ok(minor))) => Libc::Glibc { major, minor },
            _ => Libc::Unknown,
        }
    }

    /// `/sys/class/drm/cardN`: the PCI vendor and the bound kernel driver of each GPU.
    #[cfg(target_os = "linux")]
    pub(super) fn adapters() -> Vec<super::Adapter> {
        let Ok(entries) = std::fs::read_dir("/sys/class/drm") else {
            return Vec::new();
        };
        let mut cards: Vec<_> = entries
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            // `card1-HDMI-A-1` and the like are its connectors.
            .filter(|name| {
                name.strip_prefix("card")
                    .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
            })
            .collect();
        cards.sort();
        cards
            .iter()
            .filter_map(|card| {
                let device = std::path::Path::new("/sys/class/drm")
                    .join(card)
                    .join("device");
                let vendor = std::fs::read_to_string(device.join("vendor")).ok()?;
                let vendor =
                    u32::from_str_radix(vendor.trim().trim_start_matches("0x"), 16).ok()?;
                let driver = std::fs::read_link(device.join("driver"))
                    .ok()
                    .and_then(|link| link.file_name().map(|n| n.to_string_lossy().into_owned()));
                Some(super::Adapter {
                    vendor: numerobis::pci::Vendor::from_pci(vendor),
                    name: String::new(),
                    driver,
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn os_release_names_the_family() {
        let ubuntu =
            "NAME=\"Ubuntu\"\nID=ubuntu\nID_LIKE=debian\nPRETTY_NAME=\"Ubuntu 24.04.1 LTS\"\n";
        let distro = linux::parse_os_release(ubuntu).unwrap();
        assert_eq!(distro.family, Family::Debian);
        assert_eq!(distro.name, "Ubuntu 24.04.1 LTS");
        let deck = "NAME=\"SteamOS\"\nID=steamos\nID_LIKE=arch\n";
        let distro = linux::parse_os_release(deck).unwrap();
        assert!(distro.steamos && distro.family == Family::Arch);
        let tumbleweed = "ID=\"opensuse-tumbleweed\"\nID_LIKE=\"opensuse suse\"\n";
        assert_eq!(
            linux::parse_os_release(tumbleweed).unwrap().family,
            Family::Suse
        );
        assert_eq!(
            linux::parse_os_release("ID=nobara\nID_LIKE=\"rhel centos fedora\"\n")
                .unwrap()
                .family,
            Family::Fedora
        );
    }

    #[test]
    fn glibc_versions_parse() {
        assert_eq!(
            linux::parse_glibc("2.39"),
            Libc::Glibc {
                major: 2,
                minor: 39
            }
        );
        assert_eq!(linux::parse_glibc("x"), Libc::Unknown);
    }

    #[test]
    fn layers_name_their_overlay() {
        assert_eq!(Overlay::of_layer("VK_LAYER_OBS_HOOK"), Some(Overlay::Obs));
        assert_eq!(
            Overlay::of_layer("VK_LAYER_VALVE_steam_overlay_64"),
            Some(Overlay::Steam)
        );
        assert_eq!(
            Overlay::of_layer("VK_LAYER_MANGOHUD_overlay_x86_64"),
            Some(Overlay::MangoHud)
        );
        assert_eq!(
            Overlay::of_layer("VK_LAYER_reshade_1"),
            Some(Overlay::ReShade)
        );
        assert_eq!(Overlay::of_layer("VK_LAYER_MESA_device_select"), None);
        assert_eq!(Overlay::of_layer("VK_LAYER_VALVE_steam_fossilize_64"), None);
    }

    #[test]
    fn reads_this_machine() {
        let env = Environment::collect();
        println!("{}\n{env:#?}", env.summary());
        assert_eq!(cfg!(windows), matches!(env.os, Os::Windows { .. }));
    }
}
