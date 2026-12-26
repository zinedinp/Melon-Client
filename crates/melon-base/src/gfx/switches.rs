//! The driver switches: what the launcher's driver menu passes as flags
//! (`--gpu`, `--gl-floor`, `--dx-floor`, `--disable ...`), over the `MELON_*` variables
//! they stand for. Set at start; read where a device or a path is chosen.

use std::sync::Mutex;

/// A path the switches can turn off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Off {
    /// Multi-draws and the GPU's draw count (`MELON_NO_MULTIDRAW`).
    MultiDraw,
    /// The terrain expanded on the GPU (`MELON_NO_EXPAND=1`).
    Expand,
    /// Translucent terrain as compact quads (`MELON_NO_COMPACT_WATER=1`).
    CompactWater,
    /// Robust buffer access (`MELON_NO_ROBUST_BUFFERS`).
    RobustBuffers,
    /// Uploads straight into VRAM through the BAR (`MELON_NO_DIRECT_UPLOAD`).
    DirectUpload,
}

impl Off {
    pub const ALL: [Self; 5] = [
        Self::MultiDraw,
        Self::Expand,
        Self::CompactWater,
        Self::RobustBuffers,
        Self::DirectUpload,
    ];

    /// The name `--disable` takes.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::MultiDraw => "multi-draw",
            Self::Expand => "expand",
            Self::CompactWater => "compact-water",
            Self::RobustBuffers => "robust-buffers",
            Self::DirectUpload => "direct-upload",
        }
    }

    /// The path `name` names.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|off| off.name() == name.trim())
    }
}

/// What the switches say.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Switches {
    /// A GPU by index or a part of its name (`MELON_GPU`).
    pub gpu: Option<String>,
    /// The newest Vulkan version asked for, such as `1.0` (`MELON_VULKAN`).
    pub vulkan: Option<String>,
    /// GL 3.3 core alone, whatever the driver has more (`MELON_GL=3.3`).
    pub gl_floor: bool,
    /// Direct3D's feature level `11_0` alone, whatever the driver has more
    /// (`MELON_DX=11_0`).
    pub dx_floor: bool,
    /// Occlusion culling, off unless asked for (`MELON_OCCLUSION=1`).
    pub occlusion: bool,
    /// The paths turned off.
    pub off: Vec<Off>,
}

impl Switches {
    /// What the `MELON_*` variables say.
    #[must_use]
    pub fn from_env() -> Self {
        let var = |name: &str| std::env::var(name).ok();
        let set = |name: &str| std::env::var_os(name).is_some();
        let one = |name: &str| std::env::var_os(name).is_some_and(|v| v == "1");
        let off = [
            (Off::MultiDraw, set("MELON_NO_MULTIDRAW")),
            (Off::Expand, one("MELON_NO_EXPAND")),
            (Off::CompactWater, one("MELON_NO_COMPACT_WATER")),
            (Off::RobustBuffers, set("MELON_NO_ROBUST_BUFFERS")),
            (Off::DirectUpload, set("MELON_NO_DIRECT_UPLOAD")),
        ];
        Self {
            gpu: var("MELON_GPU"),
            vulkan: var("MELON_VULKAN"),
            gl_floor: std::env::var_os("MELON_GL").is_some_and(|v| v == "3.3"),
            dx_floor: std::env::var_os("MELON_DX").is_some_and(|v| v == "11_0"),
            occlusion: one("MELON_OCCLUSION"),
            off: off
                .into_iter()
                .filter(|&(_, on)| on)
                .map(|(off, _)| off)
                .collect(),
        }
    }

    #[must_use]
    pub fn is_off(&self, path: Off) -> bool {
        self.off.contains(&path)
    }
}

/// The GPU of `names` the GPU switch `setting` means: an index, or a part
/// of a name.
#[must_use]
pub fn named_gpu(names: &[String], setting: &str) -> Option<usize> {
    let setting = setting.trim();
    if let Ok(index) = setting.parse::<usize>() {
        return (index < names.len()).then_some(index);
    }
    let needle = setting.to_ascii_lowercase();
    names
        .iter()
        .position(|n| n.to_ascii_lowercase().contains(&needle))
}

/// The process's switches once [`set`].
static SWITCHES: Mutex<Option<Switches>> = Mutex::new(None);

/// Makes `switches` the process's, for every device made from now on.
pub fn set(switches: Switches) {
    *SWITCHES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(switches);
}

/// The process's switches: those [`set`], else the variables'.
#[must_use]
pub fn get() -> Switches {
    SWITCHES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
        .unwrap_or_else(Switches::from_env)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gpu_is_named_by_index_or_name() {
        let names = ["Intel UHD 770".to_owned(), "Intel Arc B580".to_owned()];
        assert_eq!(named_gpu(&names, "0"), Some(0));
        assert_eq!(named_gpu(&names, "arc"), Some(1));
        assert_eq!(named_gpu(&names, "7"), None);
        assert_eq!(named_gpu(&names, "radeon"), None);
    }

    #[test]
    fn paths_parse_by_name() {
        for off in Off::ALL {
            assert_eq!(Off::parse(off.name()), Some(off));
        }
        assert_eq!(Off::parse(" expand "), Some(Off::Expand));
        assert_eq!(Off::parse("compute"), None);
    }
}
