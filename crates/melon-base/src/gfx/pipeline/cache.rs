//! The pipeline cache each device's pipelines are built with, kept here so
//! the builders take no parameter for it. Without one they build uncached.

use std::sync::{Mutex, MutexGuard, PoisonError};

use majestix_vk::PipelineCache;

/// A handle is live only on the device that made it, so the list needs no
/// key.
static CACHES: Mutex<Vec<PipelineCache>> = Mutex::new(Vec::new());

fn caches() -> MutexGuard<'static, Vec<PipelineCache>> {
    CACHES.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `device`'s cache, if one is installed.
#[must_use]
pub fn of(device: &majestix_vk::Device) -> Option<PipelineCache> {
    caches().iter().copied().find(|c| device.is_live(c))
}

/// Keeps a cache the one [`of`] gives for its device, until dropped.
pub struct Installed {
    cache: PipelineCache,
}

impl Installed {
    /// Installs `cache` for `device`, replacing the one it had. Retire the
    /// cache only after dropping the guard: a stale one panics when used.
    #[must_use]
    pub fn new(device: &majestix_vk::Device, cache: PipelineCache) -> Self {
        let mut caches = caches();
        caches.retain(|c| !device.is_live(c));
        caches.push(cache);
        Self { cache }
    }
}

impl Drop for Installed {
    fn drop(&mut self) {
        caches().retain(|&c| c != self.cache);
    }
}
