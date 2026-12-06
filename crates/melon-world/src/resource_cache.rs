//! Item definitions, models and textures read once and shared by every
//! item model and icon, on any thread, until the resource packs change.

use std::path::{Path, PathBuf};
use std::sync::{Arc, PoisonError, RwLock};

use image::RgbaImage;
use rustc_hash::FxHashMap;
use serde_json::Value;

use crate::texture_animation::Frames;

/// A decoded texture: its first frame, and its frames when animated.
pub(crate) type Decoded = (Option<RgbaImage>, Option<Arc<Frames>>);

/// What was read under one assets root.
struct Cache<T> {
    root: PathBuf,
    map: FxHashMap<(&'static str, String), T>,
}

static JSON: RwLock<Option<Cache<Option<Arc<Value>>>>> = RwLock::new(None);
static TEXTURES: RwLock<Option<Cache<Arc<Decoded>>>> = RwLock::new(None);

/// Forgets everything read: the packs changed.
pub fn clear() {
    *JSON.write().unwrap_or_else(PoisonError::into_inner) = None;
    *TEXTURES.write().unwrap_or_else(PoisonError::into_inner) = None;
}

/// `<kind>/<id>.json` through the resource packs, read once.
pub(crate) fn json(root: &Path, kind: &'static str, id: &str) -> Option<Arc<Value>> {
    cached(&JSON, root, kind, id, || {
        melon_assets::assets::json_resource(root, kind, id).map(Arc::new)
    })
}

/// Texture `id` decoded by `load`, once.
pub(crate) fn texture(root: &Path, id: &str, load: impl FnOnce() -> Decoded) -> Arc<Decoded> {
    cached(&TEXTURES, root, "textures", id, || Arc::new(load()))
}

fn cached<T: Clone>(
    lock: &RwLock<Option<Cache<T>>>,
    root: &Path,
    kind: &'static str,
    id: &str,
    load: impl FnOnce() -> T,
) -> T {
    {
        let read = lock.read().unwrap_or_else(PoisonError::into_inner);
        if let Some(cache) = read.as_ref().filter(|cache| cache.root == root)
            && let Some(value) = cache.map.get(&(kind, id.to_owned()))
        {
            return value.clone();
        }
    }
    // Read outside the lock: other threads keep reading meanwhile.
    let value = load();
    let mut write = lock.write().unwrap_or_else(PoisonError::into_inner);
    let cache = match write.as_mut() {
        Some(cache) if cache.root == root => cache,
        _ => write.insert(Cache {
            root: root.to_path_buf(),
            map: FxHashMap::default(),
        }),
    };
    cache
        .map
        .entry((kind, id.to_owned()))
        .or_insert(value)
        .clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_once_per_root() {
        static LOCAL: RwLock<Option<Cache<Option<Arc<Value>>>>> = RwLock::new(None);
        let mut reads = 0;
        for root in ["a", "a", "b", "b", "a"] {
            let got = cached(&LOCAL, Path::new(root), "items", "x", || {
                reads += 1;
                Some(Arc::new(Value::Bool(true)))
            });
            assert_eq!(got.as_deref(), Some(&Value::Bool(true)));
        }
        assert_eq!(reads, 3);
    }
}
