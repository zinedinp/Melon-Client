//! The pipeline cache each device's pipelines are built with, kept here so
//! the builders take no parameter for it. Without one they build uncached.

use std::sync::{Mutex, MutexGuard, PoisonError};

use ash::vk;
use majestix_vk::{PipelineCache, Simple as _};

static CACHES: Mutex<Vec<(vk::Device, PipelineCache)>> = Mutex::new(Vec::new());

fn caches() -> MutexGuard<'static, Vec<(vk::Device, PipelineCache)>> {
    CACHES.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `device`'s cache, if one is installed.
#[must_use]
pub fn of(device: &majestix_vk::Device) -> Option<PipelineCache> {
    let handle = device.raw().handle();
    caches()
        .iter()
        .find(|&&(d, _)| d == handle)
        .map(|&(_, c)| c)
}

/// [`of`]'s raw handle, null without one, for pipelines still made raw.
#[must_use]
pub fn raw_of(device: &ash::Device) -> vk::PipelineCache {
    let handle = device.handle();
    caches()
        .iter()
        .find(|&&(d, _)| d == handle)
        .map_or(vk::PipelineCache::null(), |&(_, c)| c.raw())
}

/// Keeps a cache the one [`of`] gives for its device, until dropped.
pub struct Installed {
    device: vk::Device,
}

impl Installed {
    /// Installs `cache` for `device`, replacing the one it had. Retire the
    /// cache only after dropping the guard: a stale one panics when used.
    #[must_use]
    pub fn new(device: &majestix_vk::Device, cache: PipelineCache) -> Self {
        let handle = device.raw().handle();
        let mut caches = caches();
        caches.retain(|&(d, _)| d != handle);
        caches.push((handle, cache));
        Self { device: handle }
    }
}

impl Drop for Installed {
    fn drop(&mut self) {
        caches().retain(|&(d, _)| d != self.device);
    }
}
