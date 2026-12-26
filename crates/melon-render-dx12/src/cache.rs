//! The driver's compiled pipelines, kept on disk between runs. A file from
//! another GPU or driver seeds nothing.

use std::path::{Path, PathBuf};

use majestix_core::backend::Device as _;
use majestix_dx12::Device;

/// Under the home's `cache` directory.
const FILE: &str = "pipelines-dx12.bin";

fn path() -> PathBuf {
    melon_base::home::dir().join("cache").join(FILE)
}

/// Seeds `device`'s pipelines with last run's.
pub(crate) fn open(device: &Device) {
    let data = std::fs::read(path()).unwrap_or_default();
    if let Err(e) = device.load_pipeline_cache(&data) {
        melon_base::warn!("renderer: no pipeline cache: {e}");
    }
}

/// Writes what `device` compiled to disk.
pub(crate) fn save(device: &Device) {
    match device.pipeline_cache_bytes() {
        Ok(data) if data.is_empty() => {}
        Ok(data) => {
            if let Err(e) = write(&path(), &data) {
                melon_base::warn!("renderer: pipeline cache not saved: {e}");
            }
        }
        Err(e) => melon_base::warn!("renderer: pipeline cache not read: {e}"),
    }
}

/// Writes `data` beside `path` first, so a crash midway leaves the old file.
pub(crate) fn write(path: &Path, data: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let partial = path.with_extension("part");
    std::fs::write(&partial, data)?;
    std::fs::rename(&partial, path)
}
