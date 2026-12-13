//! Players' skins by profile id for the menus (vanilla's `SkinManager` behind
//! `ResolvableProfile.createUnresolved`): asked for once each from the shared disk cache
//! ([`melon_base::auth::skin::cache`]); the default skin until one arrives.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use image::RgbaImage;
use melon_base::auth::skin::{self, cache::SkinCache};
use melon_base::gfx::TextureId;
use melon_world::entity::player::{DEFAULT_SKINS, PlayerModelType, default_skin};
use uuid::Uuid;

use crate::assets::GuiAssets;

struct Skins {
    /// The decoded skins, kept to upload them again.
    cache: SkinCache<Uuid>,
    /// The uploaded skins; a player missing here shows the default one.
    textures: HashMap<Uuid, TextureId>,
}

static SKINS: Mutex<Option<Skins>> = Mutex::new(None);

fn skins() -> MutexGuard<'static, Option<Skins>> {
    SKINS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The skin of `id`, asking for it the first time; the default skin until it is in.
pub(crate) fn skin(id: Uuid, assets: &GuiAssets) -> TextureId {
    let loaded = {
        let mut guard = skins();
        let skins = guard.get_or_insert_with(|| Skins {
            cache: SkinCache::new(
                skin::cache::dir(&melon_base::home::dir()),
                skin::cache::CLIENT_FRESH,
            ),
            textures: HashMap::new(),
        });
        let loaded = skins.textures.get(&id).copied();
        if loaded.is_none() && !skins.cache.contains(&id) {
            skins
                .cache
                .request(id, &skin::source(), &id.simple().to_string());
        }
        loaded
    };
    loaded.unwrap_or_else(|| assets.friends.default_skin(id))
}

/// `PlayerSkin.model() == SLIM` for `id`: the downloaded skin's model, else the
/// default skin's.
pub(crate) fn slim(id: Uuid) -> bool {
    let downloaded = skins()
        .as_ref()
        .and_then(|skins| skins.cache.get(&id).map(|skin| skin.slim));
    downloaded.unwrap_or_else(|| DEFAULT_SKINS[default_skin(id)].1 == PlayerModelType::Slim)
}

/// Uploads the skins that came since the last call; once a frame.
pub fn upload(load: &mut dyn FnMut(&RgbaImage) -> Option<TextureId>) {
    let mut guard = skins();
    let Some(Skins { cache, textures }) = guard.as_mut() else {
        return;
    };
    cache.poll(|id, skin| {
        if let Some(texture) = skin.and_then(|skin| load(&skin.image)) {
            textures.insert(*id, texture);
        }
    });
}

/// Uploads every skin again, for when the textures went with the device.
pub fn reupload(load: &mut dyn FnMut(&RgbaImage) -> Option<TextureId>) {
    let mut guard = skins();
    let Some(Skins { cache, textures }) = guard.as_mut() else {
        return;
    };
    textures.clear();
    for (id, skin) in cache.skins() {
        if let Some(texture) = load(&skin.image) {
            textures.insert(*id, texture);
        }
    }
}
