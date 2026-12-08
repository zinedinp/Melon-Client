//! General facts about the machine for logs and bug reports. Nothing about the user: paths that
//! lie in the home folder are shown from `~`.

use miraculix::cast::Cast;
use std::path::Path;

/// The operating system, e.g. "Windows 11 Pro 24H2 (build 26100.2605)" or
/// "Arch Linux, kernel 6.11.5-arch1-1".
#[must_use]
pub fn os() -> String {
    #[cfg(windows)]
    {
        const KEY: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
        let build: u32 = win::string(KEY, "CurrentBuild")
            .and_then(|b| b.parse().ok())
            .unwrap_or(0);
        // ProductName still says "Windows 10" on Windows 11.
        let mut name = win::string(KEY, "ProductName").unwrap_or_else(|| "Windows".into());
        if build >= 22000 {
            name = name.replace("Windows 10", "Windows 11");
        }
        let release = win::string(KEY, "DisplayVersion").map_or_default(|v| format!(" {v}"));
        let ubr = win::dword(KEY, "UBR").map_or_default(|u| format!(".{u}"));
        format!("{name}{release} (build {build}{ubr})")
    }
    #[cfg(target_os = "linux")]
    {
        let release = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
        let field = |key: &str| {
            release
                .lines()
                .find_map(|l| l.strip_prefix(key)?.strip_prefix('='))
                .map(|v| v.trim_matches('"').to_owned())
        };
        let name = field("PRETTY_NAME")
            .or_else(|| field("NAME"))
            .unwrap_or_else(|| "Linux".into());
        let kernel = std::fs::read_to_string("/proc/sys/kernel/osrelease").unwrap_or_default();
        format!("{name}, kernel {}", kernel.trim())
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        std::env::consts::OS.to_owned()
    }
}

/// The CPU's name and how many threads it runs, e.g. "AMD Ryzen 7 5800X3D, 16 threads".
#[must_use]
pub fn cpu() -> String {
    #[cfg(windows)]
    let name = win::string(
        r"HARDWARE\DESCRIPTION\System\CentralProcessor\0",
        "ProcessorNameString",
    );
    #[cfg(target_os = "linux")]
    let name = std::fs::read_to_string("/proc/cpuinfo")
        .ok()
        .and_then(|info| {
            info.lines().find_map(|l| {
                l.strip_prefix("model name")?
                    .split_once(':')
                    .map(|(_, v)| v.to_owned())
            })
        });
    #[cfg(not(any(windows, target_os = "linux")))]
    let name: Option<String> = None;
    let name = name.map_or_else(
        || std::env::consts::ARCH.to_owned(),
        |n| n.trim().to_owned(),
    );
    match std::thread::available_parallelism() {
        Ok(threads) => format!("{name}, {threads} threads"),
        Err(_) => name,
    }
}

/// Installed memory, e.g. "31.9 GiB".
#[must_use]
pub fn memory() -> Option<String> {
    #[cfg(windows)]
    let bytes = win::total_memory();
    #[cfg(target_os = "linux")]
    let bytes = std::fs::read_to_string("/proc/meminfo")
        .ok()
        .and_then(|info| {
            let kib: u64 = info
                .lines()
                .find_map(|l| l.strip_prefix("MemTotal:"))?
                .trim()
                .trim_end_matches("kB")
                .trim()
                .parse()
                .ok()?;
            Some(kib * 1024)
        });
    #[cfg(not(any(windows, target_os = "linux")))]
    let bytes: Option<u64> = None;
    bytes.map(|b| {
        format!(
            "{:.1} GiB",
            b.nearest_as::<f64>() / (1u64 << 30).nearest_as::<f64>()
        )
    })
}

/// Bytes the process can still allocate before Windows refuses: RAM and page
/// file together, which can run out while RAM is free. None elsewhere.
#[cfg(windows)]
#[must_use]
pub fn commit_free() -> Option<u64> {
    win::commit_free()
}

/// None: elsewhere memory is usually overcommitted.
#[cfg(not(windows))]
#[must_use]
pub fn commit_free() -> Option<u64> {
    None
}

/// The C and C++ runtimes a game binary would load, e.g. "glibc 2.40, libstdc++.so.6.0.33".
/// On Windows Melon links them in, so this names a libstdc++ on PATH that could get in between.
#[must_use]
pub fn runtimes() -> String {
    #[cfg(windows)]
    {
        let found = std::env::var_os("PATH")
            .into_iter()
            .flat_map(|path| std::env::split_paths(&path).collect::<Vec<_>>())
            .map(|dir| dir.join("libstdc++-6.dll"))
            .find(|dll| dll.is_file());
        match found {
            Some(dll) => format!("libstdc++-6.dll on PATH at {}", home_relative(&dll)),
            None => "no libstdc++-6.dll on PATH".to_owned(),
        }
    }
    #[cfg(target_os = "linux")]
    {
        #[cfg(target_env = "gnu")]
        let libc = {
            unsafe extern "C" {
                fn gnu_get_libc_version() -> *const std::ffi::c_char;
            }
            // SAFETY: glibc returns a static, NUL-terminated string.
            let version = unsafe { std::ffi::CStr::from_ptr(gnu_get_libc_version()) };
            format!("glibc {}", version.to_string_lossy())
        };
        #[cfg(not(target_env = "gnu"))]
        let libc = format!("libc {}", std::env::consts::ARCH);
        // Debian's multiarch folders are named after the CPU
        // (`aarch64-linux-gnu`), Fedora's are `lib64` on every 64-bit one.
        let arch = std::env::consts::ARCH;
        let dirs = [
            "/usr/lib64".to_owned(),
            format!("/usr/lib/{arch}-linux-gnu"),
            format!("/lib/{arch}-linux-gnu"),
            "/usr/lib".to_owned(),
            "/lib64".to_owned(),
        ];
        // The real file behind the soname tells the version: libstdc++.so.6.0.33.
        let cxx = dirs
            .iter()
            .find_map(|dir| std::fs::canonicalize(Path::new(dir).join("libstdc++.so.6")).ok())
            .and_then(|file| file.file_name().map(|n| n.to_string_lossy().into_owned()))
            .unwrap_or_else(|| "no libstdc++.so.6 in the usual folders".to_owned());
        format!("{libc}, {cxx}")
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        String::new()
    }
}

/// The desktop session on Linux, e.g. "wayland, KDE"; nothing elsewhere.
#[must_use]
pub fn session() -> Option<String> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    let kind = std::env::var("XDG_SESSION_TYPE").unwrap_or_else(|_| "unknown".into());
    Some(match std::env::var("XDG_CURRENT_DESKTOP") {
        Ok(desktop) if !desktop.is_empty() => format!("{kind}, {desktop}"),
        _ => kind,
    })
}

/// `path` with the home folder written as `~`, so a log does not carry the user's name.
#[must_use]
pub fn home_relative(path: &Path) -> String {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
    match home
        .as_deref()
        .and_then(|home| path.strip_prefix(home).ok())
    {
        Some(rest) => Path::new("~").join(rest).display().to_string(),
        None => path.display().to_string(),
    }
}

#[cfg(windows)]
pub(crate) mod win {
    use miraculix::cast::Cast;
    pub(crate) use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE,
    };
    use windows_sys::Win32::System::Registry::{
        KEY_READ, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegCloseKey, RegEnumValueW, RegGetValueW,
        RegOpenKeyExW,
    };
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }

    /// The names of the values of `key` under `hive`; none when the key is missing.
    pub(crate) fn value_names(hive: HKEY, key: &str) -> Vec<String> {
        let key = wide(key);
        let mut opened: HKEY = std::ptr::null_mut();
        // SAFETY: `opened` receives the handle, closed below.
        if unsafe { RegOpenKeyExW(hive, key.as_ptr(), 0, KEY_READ, &raw mut opened) } != 0 {
            return Vec::new();
        }
        let mut names = Vec::new();
        let mut buf = vec![0u16; 32_768];
        for index in 0.. {
            let mut len = buf.len().wrapping_as::<u32>();
            // SAFETY: `buf` holds `len` UTF-16 units; the data is not asked for.
            let read = unsafe {
                RegEnumValueW(
                    opened,
                    index,
                    buf.as_mut_ptr(),
                    &raw mut len,
                    std::ptr::null(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            };
            // ERROR_NO_MORE_ITEMS after the last; any other error ends it too.
            if read != 0 {
                break;
            }
            names.push(String::from_utf16_lossy(&buf[..len as usize]));
        }
        // SAFETY: the handle was opened above and is closed once.
        unsafe { RegCloseKey(opened) };
        names
    }

    /// A string value under `HKEY_LOCAL_MACHINE`.
    pub(crate) fn string(key: &str, value: &str) -> Option<String> {
        let (key, value) = (wide(key), wide(value));
        let mut len = 0u32;
        // SAFETY: the first call only asks for the size; the second fills a buffer of that size.
        unsafe {
            let flags = RRF_RT_REG_SZ;
            let probe = RegGetValueW(
                HKEY_LOCAL_MACHINE,
                key.as_ptr(),
                value.as_ptr(),
                flags,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &raw mut len,
            );
            if probe != 0 || len == 0 {
                return None;
            }
            let mut buf = vec![0u16; len as usize / 2];
            let read = RegGetValueW(
                HKEY_LOCAL_MACHINE,
                key.as_ptr(),
                value.as_ptr(),
                flags,
                std::ptr::null_mut(),
                buf.as_mut_ptr().cast(),
                &raw mut len,
            );
            if read != 0 {
                return None;
            }
            let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            Some(String::from_utf16_lossy(&buf[..end]))
        }
    }

    /// A DWORD value under `HKEY_LOCAL_MACHINE`.
    pub(crate) fn dword(key: &str, value: &str) -> Option<u32> {
        let (key, value) = (wide(key), wide(value));
        let (mut data, mut len) = (0u32, 4u32);
        // SAFETY: `data` holds the 4 bytes a DWORD needs.
        let read = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                key.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_DWORD,
                std::ptr::null_mut(),
                (&raw mut data).cast(),
                &raw mut len,
            )
        };
        (read == 0).then_some(data)
    }

    fn memory_status() -> Option<MEMORYSTATUSEX> {
        let mut status = MEMORYSTATUSEX {
            dwLength: size_of::<MEMORYSTATUSEX>().wrapping_as::<u32>(),
            ..Default::default()
        };
        // SAFETY: `dwLength` is set as the call requires.
        (unsafe { GlobalMemoryStatusEx(&raw mut status) } != 0).then_some(status)
    }

    /// Installed physical memory in bytes.
    pub(super) fn total_memory() -> Option<u64> {
        memory_status().map(|s| s.ullTotalPhys)
    }

    /// Bytes this process can still commit, RAM and page file together.
    pub(super) fn commit_free() -> Option<u64> {
        memory_status().map(|s| s.ullAvailPageFile)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_machine() {
        let (os, cpu) = (os(), cpu());
        println!(
            "{os}\n{cpu}\n{:?}\n{}\n{:?}",
            memory(),
            runtimes(),
            session()
        );
        assert!(!os.is_empty() && !cpu.is_empty());
        assert!(memory().is_some());
        assert_eq!(commit_free().is_some_and(|free| free > 0), cfg!(windows));
    }

    #[test]
    fn home_becomes_tilde() {
        let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).unwrap();
        let inside = Path::new(&home).join("melon").join("x.log");
        assert_eq!(
            home_relative(&inside),
            Path::new("~")
                .join("melon")
                .join("x.log")
                .display()
                .to_string()
        );
        assert_eq!(
            home_relative(Path::new("/opt/x")),
            Path::new("/opt/x").display().to_string()
        );
    }
}
