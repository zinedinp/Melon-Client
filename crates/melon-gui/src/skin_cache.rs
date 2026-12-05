//! Players' skins by profile id for the menus (vanilla's `SkinManager` behind
//! `ResolvableProfile.createUnresolved`): fetched once each, in the background;
//! the default skin until one arrives.

use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Mutex, MutexGuard, PoisonError};

use image::RgbaImage;
use melon_base::gfx::TextureId;
use uuid::Uuid;

use crate::assets::GuiAssets;

/// Where a player's skin is.
enum Slot {
    /// Asked for, not here yet.
    Fetching,
    Loaded(TextureId),
    /// The player has none of their own, or it failed: the default one.
    Default,
}

struct Cache {
    slots: HashMap<Uuid, Slot>,
    send: Sender<(Uuid, Option<RgbaImage>)>,
    arrived: Receiver<(Uuid, Option<RgbaImage>)>,
}

static CACHE: Mutex<Option<Cache>> = Mutex::new(None);

fn cache() -> MutexGuard<'static, Option<Cache>> {
    CACHE.lock().unwrap_or_else(PoisonError::into_inner)
}

fn with_cache<T>(f: impl FnOnce(&mut Cache) -> T) -> T {
    let mut guard = cache();
    let cache = guard.get_or_insert_with(|| {
        let (send, arrived) = mpsc::channel();
        Cache {
            slots: HashMap::new(),
            send,
            arrived,
        }
    });
    f(cache)
}

/// The skin of `id`, asking for it the first time; the default skin until it is in.
pub(crate) fn skin(id: Uuid, assets: &GuiAssets) -> TextureId {
    let loaded = with_cache(|cache| match cache.slots.get(&id) {
        Some(Slot::Loaded(texture)) => Some(*texture),
        Some(Slot::Fetching | Slot::Default) => None,
        None => {
            cache.slots.insert(id, Slot::Fetching);
            fetch(id, cache.send.clone());
            None
        }
    });
    loaded.unwrap_or_else(|| assets.friends.default_skin(id))
}

/// Fetches the skin of `id` on a thread of its own.
fn fetch(id: Uuid, send: Sender<(Uuid, Option<RgbaImage>)>) {
    let spawned = std::thread::Builder::new()
        .name("Skin fetch".into())
        .spawn(move || {
            let skin = melon_base::auth::skin::fetch_skin(&id.simple().to_string())
                .map_err(|e| melon_base::warn!("Skin of {id} not loaded: {e:#}"))
                .ok();
            let _ = send.send((id, skin.map(|skin| skin.image)));
        });
    if let Err(error) = spawned {
        melon_base::warn!("Skin of {id} not fetched: {error}");
    }
}

/// Uploads the skins that came since the last call; once a frame.
pub fn upload(load: &mut dyn FnMut(&RgbaImage) -> Option<TextureId>) {
    let mut guard = cache();
    let Some(cache) = guard.as_mut() else {
        return;
    };
    while let Ok((id, image)) = cache.arrived.try_recv() {
        let slot = image
            .and_then(|image| load(&image))
            .map_or(Slot::Default, Slot::Loaded);
        cache.slots.insert(id, slot);
    }
}
