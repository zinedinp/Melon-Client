//! `RealmsTextureManager`: the world template pictures the service sends (base64 PNGs), and
//! the Realms textures of the resource packs that aren't sprites (the slot pictures, the empty
//! frame, the template default). Both are decoded on first use and uploaded from the screen's
//! `upload_images` ([`upload_pending`]); until then the lookups answer `None`.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Mutex, PoisonError};

use image::RgbaImage;
use melon_assets::assets::{decode_png, packs};
use melon_base::gfx::TextureId;

/// `RealmsTextureManager.TEMPLATE_ICON_LOCATION`.
pub const TEMPLATE_ICON_LOCATION: &str = "minecraft:textures/gui/presets/isles.png";
/// `RealmsWorldSlotButton.EMPTY_SLOT_LOCATION`.
pub const EMPTY_SLOT_LOCATION: &str = "minecraft:textures/gui/realms/empty_frame.png";
/// `RealmsWorldSlotButton.DEFAULT_WORLD_SLOT_1`, `_2`, `_3`.
pub const DEFAULT_WORLD_SLOTS: [&str; 3] = [
    "minecraft:textures/gui/title/background/panorama_0.png",
    "minecraft:textures/gui/title/background/panorama_2.png",
    "minecraft:textures/gui/title/background/panorama_3.png",
];

/// A texture on its way to the GPU.
enum Slot {
    /// Decoded, to upload.
    Decoded(RgbaImage),
    Uploaded(TextureId),
    /// Didn't decode or upload: not tried again.
    Failed,
}

impl Slot {
    fn texture(&self) -> Option<TextureId> {
        match self {
            Self::Uploaded(texture) => Some(*texture),
            Self::Decoded(_) | Self::Failed => None,
        }
    }
}

/// `RealmsTextureManager.TEXTURES`: template pictures by id with the base64 they came from,
/// and pack textures by identifier.
#[derive(Default)]
struct Textures {
    templates: HashMap<String, (String, Slot)>,
    assets: HashMap<String, Slot>,
}

static TEXTURES: Mutex<Option<Textures>> = Mutex::new(None);

fn with_textures<R>(f: impl FnOnce(&mut Textures) -> R) -> R {
    let mut guard = TEXTURES.lock().unwrap_or_else(PoisonError::into_inner);
    f(guard.get_or_insert_with(Textures::default))
}

/// A base64 PNG, decoded.
fn decode_base64(encoded: &str) -> Slot {
    let decoded =
        melon_base::util::base64::decode(encoded.trim()).and_then(|bytes| decode_png(&bytes));
    if let Some(image) = decoded {
        Slot::Decoded(image)
    } else {
        melon_base::warn!("A Realms template picture does not decode");
        Slot::Failed
    }
}

/// What a texture to draw is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TemplateTexture<'a> {
    /// A pack texture (`namespace:path`).
    Asset(&'a str),
    /// A template's own picture.
    Template { id: &'a str, image: &'a str },
}

/// `RealmsTextureManager.worldTemplate(id, image)`: the template's picture, or
/// [`TEMPLATE_ICON_LOCATION`] without one.
#[must_use]
pub fn world_template<'a>(id: &'a str, image: Option<&'a str>) -> TemplateTexture<'a> {
    match image {
        Some(image) => TemplateTexture::Template { id, image },
        None => TemplateTexture::Asset(TEMPLATE_ICON_LOCATION),
    }
}

/// The texture for `texture`, once uploaded: [`asset`] or [`template`].
#[must_use]
pub fn get(assets_root: &Path, texture: TemplateTexture<'_>) -> Option<TextureId> {
    match texture {
        TemplateTexture::Asset(id) => asset(assets_root, id),
        TemplateTexture::Template { id, image } => template(id, image),
    }
}

/// `RealmsTextureManager.getTexture(id, encodedImage)`: the picture of template `id`, decoded
/// again when its image changed.
#[must_use]
pub fn template(id: &str, encoded: &str) -> Option<TextureId> {
    with_textures(|textures| {
        if let Some((image, slot)) = textures.templates.get(id)
            && image == encoded
        {
            return slot.texture();
        }
        textures
            .templates
            .insert(id.to_owned(), (encoded.to_owned(), decode_base64(encoded)));
        None
    })
}

/// A pack texture, `namespace:path` (`minecraft:textures/gui/...png`), read from the active
/// resource packs the first time.
#[must_use]
pub fn asset(assets_root: &Path, id: &str) -> Option<TextureId> {
    with_textures(|textures| {
        if let Some(slot) = textures.assets.get(id) {
            return slot.texture();
        }
        let (namespace, path) = id.split_once(':').unwrap_or(("minecraft", id));
        let slot = packs::active()
            .find(assets_root, namespace, path)
            .and_then(|(bytes, _)| decode_png(&bytes))
            .map_or_else(
                || {
                    melon_base::warn!("Realms texture missing: {id}");
                    Slot::Failed
                },
                Slot::Decoded,
            );
        textures.assets.insert(id.to_owned(), slot);
        None
    })
}

/// Uploads the textures decoded since the last call: from a Realms screen's `upload_images`.
pub fn upload_pending(upload: &mut dyn FnMut(&RgbaImage) -> Option<TextureId>) {
    with_textures(|textures| {
        let slots = textures
            .templates
            .values_mut()
            .map(|(_, slot)| slot)
            .chain(textures.assets.values_mut());
        for slot in slots {
            if let Slot::Decoded(image) = slot {
                *slot = crate::widgets::row_icon::upload_cached(image, upload)
                    .map_or(Slot::Failed, Slot::Uploaded);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 1x1 PNG in base64.
    const PIXEL: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8DwHwAFBQIAX8jx0gAAAABJRU5ErkJggg==";

    #[test]
    fn templates_upload_once_and_again_when_their_image_changes() {
        assert_eq!(
            world_template("1", None),
            TemplateTexture::Asset(TEMPLATE_ICON_LOCATION)
        );
        assert_eq!(template("test-template", PIXEL), None);
        let mut uploads = 0;
        upload_pending(&mut |image| {
            assert_eq!(image.dimensions(), (1, 1));
            uploads += 1;
            Some(TextureId(7))
        });
        assert!(uploads <= 1, "uploaded once (or found on the GPU already)");
        assert!(template("test-template", PIXEL).is_some());
        assert_eq!(template("test-template", "not base64!"), None);
        upload_pending(&mut |_| panic!("a picture that doesn't decode is not uploaded"));
        assert_eq!(template("test-template", "not base64!"), None);
    }
}
