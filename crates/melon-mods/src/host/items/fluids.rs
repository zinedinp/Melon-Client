//! Fluids for lists beside items (the catalog's `fluids`, the panel's
//! `fluid` op): their source forms, names, tags, buckets and the still
//! texture they are drawn with, in their colour.

use std::path::Path;

use melon_assets::i18n::Lang;
use melon_world::json_model::TextureCache;
use pumpkin_data::fluid::Fluid;
use pumpkin_data::item::Item;
use pumpkin_data::item_stack::ItemStack;
use pumpkin_data::tag::{RegistryKey, get_latest_map};

use super::colors::Histogram;

/// `BiomeColors.getAverageWaterColor` in plains, as the GUI draws water.
pub(crate) const WATER_TINT: [u8; 3] = [0x3F, 0x76, 0xE4];

/// Every fluid but empty, source forms only, in registry order.
pub(crate) fn sources() -> impl Iterator<Item = &'static Fluid> {
    (0..)
        .map_while(Fluid::from_id)
        .filter(|fluid| fluid.id != Fluid::EMPTY.id && !fluid.name.starts_with("flowing_"))
}

/// `namespace` and `path` of a fluid id, `minecraft` without a namespace.
pub(crate) fn split(id: &str) -> (&str, &str) {
    id.split_once(':').unwrap_or(("minecraft", id))
}

/// `namespace:path` of `fluid`.
pub(crate) fn id_of(fluid: &Fluid) -> String {
    if fluid.name.contains(':') {
        fluid.name.to_owned()
    } else {
        format!("minecraft:{}", fluid.name)
    }
}

/// The still texture `id` is drawn with (`minecraft:block/water_still`).
pub(crate) fn still_texture(id: &str) -> String {
    let (namespace, path) = split(id);
    format!("{namespace}:block/{path}_still")
}

/// The colour `id`'s texture is multiplied by.
pub(crate) fn tint(id: &str) -> [u8; 3] {
    match split(id) {
        ("minecraft", "water") => WATER_TINT,
        _ => [0xFF; 3],
    }
}

/// The shown name of `id` (`Water`).
pub(crate) fn name(lang: Option<&Lang>, id: &str) -> String {
    let (namespace, path) = split(id);
    let key = format!("block.{namespace}.{path}");
    match lang {
        Some(lang) if lang.has(&key) => lang.get_dynamic(&key).to_owned(),
        _ => path.to_owned(),
    }
}

/// The bucket that holds `id`, if any (`minecraft:water_bucket`).
pub(crate) fn bucket(id: &str) -> Option<ItemStack> {
    let (namespace, path) = split(id);
    let item = if namespace == "minecraft" {
        Item::from_registry_key(&format!("{path}_bucket"))
    } else {
        melon_world::creative_tabs::intern_item(&format!("{namespace}:{path}_bucket"))
    }?;
    Some(ItemStack::new(1, item))
}

/// The fluid tags `fluid` is in: vanilla's and those mods add, sorted.
pub(crate) fn tags(fluid: &Fluid) -> Vec<String> {
    let mut tags: Vec<String> = get_latest_map(RegistryKey::Fluid)
        .entries()
        .filter(|(_, tag)| tag.1.contains(&fluid.id))
        .map(|(name, _)| (*name).to_owned())
        .collect();
    for extra in pumpkin_data::extra::tags::of(RegistryKey::Fluid, fluid.id) {
        if !tags.contains(&extra) {
            tags.push(extra);
        }
    }
    tags.sort_unstable();
    tags
}

/// The colour `id` is drawn in: its still texture's main colour, tinted;
/// the tint alone without the texture.
pub(crate) fn color(root: Option<&Path>, id: &str) -> u32 {
    let tint = tint(id);
    let texture = still_texture(id);
    let main = root.and_then(|root| {
        let mut textures = TextureCache::new(root);
        let image = textures.get(&texture)?;
        let size = image.dimensions();
        let mut histogram = Histogram::default();
        histogram.add(
            (|x, y| image.get_pixel(x, y).0, size),
            [0, 0, size.0, size.1],
            tint,
            1.0,
        );
        histogram.main().first().copied()
    });
    main.unwrap_or_else(|| u32::from(tint[0]) << 16 | u32::from(tint[1]) << 8 | u32::from(tint[2]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn water_and_lava_are_the_sources() {
        let ids: Vec<String> = sources().map(id_of).collect();
        assert_eq!(ids, ["minecraft:water", "minecraft:lava"]);
        assert_eq!(
            still_texture("minecraft:water"),
            "minecraft:block/water_still"
        );
        assert_eq!(
            bucket("minecraft:lava").map(|b| b.item.id),
            Some(Item::LAVA_BUCKET.id)
        );
        assert!(tags(&Fluid::WATER).contains(&"minecraft:water".to_owned()));
        assert_eq!(tint("minecraft:lava"), [0xFF; 3]);
        assert_eq!(color(None, "minecraft:water"), 0x3F_76_E4);
    }
}
