//! The main colours of item icons (the catalog's `colors`): the texels of
//! the textures an item's model draws, tinted, weighed by how much of the
//! model they cover, grouped into coarse buckets. Made once per item and
//! resource pack set, on all cores the first time the catalog is asked for.

use std::path::Path;
use std::sync::Arc;

use melon_assets::assets::packs::{self, ResourceStack};
use melon_world::item_model::{ItemModel, potion_color};
use melon_world::json_model::TextureCache;
use miraculix::cast::Cast;
use pumpkin_data::item_stack::ItemStack;
use rustc_hash::FxHashMap;

/// At most this many colours per icon.
const MAX_COLORS: usize = 4;
/// A colour covering less than this share of the icon is left out.
const MIN_SHARE: f32 = 0.05;
/// Bits kept of each channel for grouping.
const BUCKET_BITS: u32 = 3;

/// The item and its potion colour: what an icon's colours depend on.
type Key = (u16, Option<[u8; 3]>);

/// Colours made so far, for one resource pack set.
#[derive(Default)]
pub(crate) struct Colors {
    /// The packs and assets they were made from.
    made_from: Option<(Arc<ResourceStack>, Arc<Path>)>,
    by_item: FxHashMap<Key, Arc<[u32]>>,
}

fn key(stack: &ItemStack) -> Key {
    (stack.item.id, potion_color(stack))
}

/// Weighted texels by bucket: weight and weighted RGB sums.
#[derive(Default)]
pub(crate) struct Histogram {
    buckets: FxHashMap<u32, [f32; 4]>,
}

impl Histogram {
    /// Adds the opaque texels (RGBA by `pixel`) of an image `size` texels
    /// big within `[x0, y0, x1, y1)`, multiplied by `tint`, the region
    /// weighing `weight` in all.
    pub(crate) fn add(
        &mut self,
        (pixel, size): (impl Fn(u32, u32) -> [u8; 4], (u32, u32)),
        [x0, y0, x1, y1]: [u32; 4],
        tint: [u8; 3],
        weight: f32,
    ) {
        let (x1, y1) = (x1.min(size.0), y1.min(size.1));
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let each = weight / ((x1 - x0) * (y1 - y0)).nearest_as::<f32>();
        for y in y0..y1 {
            for x in x0..x1 {
                let [r, g, b, a] = pixel(x, y);
                if a < 128 {
                    continue;
                }
                let times = |c: u8, t: u8| (u32::from(c) * u32::from(t) / 255).wrapping_as::<u8>();
                self.push(
                    [times(r, tint[0]), times(g, tint[1]), times(b, tint[2])],
                    each,
                );
            }
        }
    }

    /// One texel's colour, weighing `weight`.
    pub(crate) fn push(&mut self, [r, g, b]: [u8; 3], weight: f32) {
        let shift = 8 - BUCKET_BITS;
        let bucket = (u32::from(r) >> shift) << (2 * BUCKET_BITS)
            | (u32::from(g) >> shift) << BUCKET_BITS
            | u32::from(b) >> shift;
        let sums = self.buckets.entry(bucket).or_default();
        sums[0] += weight;
        sums[1] += f32::from(r) * weight;
        sums[2] += f32::from(g) * weight;
        sums[3] += f32::from(b) * weight;
    }

    /// The buckets' mean colours as `0xRRGGBB`, most covering first.
    pub(crate) fn main(&self) -> Vec<u32> {
        let total: f32 = self.buckets.values().map(|s| s[0]).sum();
        if total <= 0.0 {
            return Vec::new();
        }
        let mut buckets: Vec<_> = self.buckets.iter().collect();
        buckets.sort_by(|a, b| b.1[0].total_cmp(&a.1[0]).then(a.0.cmp(b.0)));
        buckets
            .into_iter()
            .enumerate()
            .filter(|(i, (_, s))| *i == 0 || s[0] / total >= MIN_SHARE)
            .take(MAX_COLORS)
            .map(|(_, (_, s))| {
                let channel = |sum: f32| (sum / s[0]).round().saturating_as::<u32>().min(255);
                channel(s[1]) << 16 | channel(s[2]) << 8 | channel(s[3])
            })
            .collect()
    }
}

/// The pixel rectangle `[x0, y0, x1, y1)` a quad's `uvs` cover of an image
/// `size` texels big; one texel at least.
fn texel_rect(uvs: &[[f32; 2]; 4], (width, height): (u32, u32)) -> [u32; 4] {
    let (w, h) = (width.nearest_as::<f32>(), height.nearest_as::<f32>());
    let min = |i: usize| uvs.iter().map(|uv| uv[i]).fold(f32::MAX, f32::min);
    let max = |i: usize| uvs.iter().map(|uv| uv[i]).fold(f32::MIN, f32::max);
    let x0 = (min(0) * w).floor().clamp(0.0, w - 1.0);
    let y0 = (min(1) * h).floor().clamp(0.0, h - 1.0);
    let x1 = (max(0) * w).ceil().clamp(x0 + 1.0, w);
    let y1 = (max(1) * h).ceil().clamp(y0 + 1.0, h);
    [x0, y0, x1, y1].map(Cast::saturating_as::<u32>)
}

/// The main colours of `stack`'s icon; none when its model doesn't resolve.
pub(crate) fn of_stack(root: &Path, stack: &ItemStack) -> Vec<u32> {
    let Some(model) = ItemModel::resolve(root, stack.item.registry_key, potion_color(stack)) else {
        return Vec::new();
    };
    let mut textures = TextureCache::new(root);
    let quads = model.quads(root, &mut textures);
    let mut histogram = Histogram::default();
    for quad in &quads {
        let [a, b, _, d] = quad.corners;
        let area = (b - a).cross(d - a).length();
        if area <= 0.0 {
            continue;
        }
        let Some(image) = textures.get(&quad.texture) else {
            continue;
        };
        let uvs = quad.uvs.map(|uv| [uv.x, uv.y]);
        let size = image.dimensions();
        let rect = texel_rect(&uvs, size);
        histogram.add(
            (|x, y| image.get_pixel(x, y).0, size),
            rect,
            quad.tint,
            area,
        );
    }
    histogram.main()
}

/// The main colours of each of `stacks`, made where not yet known.
pub(crate) fn of_stacks(
    colors: &std::sync::Mutex<Colors>,
    root: &Arc<Path>,
    stacks: &[&ItemStack],
) -> Vec<Arc<[u32]>> {
    let active = packs::active();
    let missing: Vec<(Key, &ItemStack)> = {
        let mut colors = crate::shared::lock(colors);
        let current = colors
            .made_from
            .as_ref()
            .is_some_and(|(packs, made)| Arc::ptr_eq(packs, &active) && made == root);
        if !current {
            colors.by_item.clear();
            colors.made_from = Some((active, root.clone()));
        }
        let mut missing: Vec<(Key, &ItemStack)> = Vec::new();
        for stack in stacks {
            let key = key(stack);
            if !colors.by_item.contains_key(&key) && !missing.iter().any(|(k, _)| *k == key) {
                missing.push((key, stack));
            }
        }
        missing
    };
    if !missing.is_empty() {
        let made = make_all(root, &missing);
        crate::shared::lock(colors).by_item.extend(made);
    }
    let colors = crate::shared::lock(colors);
    stacks
        .iter()
        .map(|stack| {
            colors
                .by_item
                .get(&key(stack))
                .cloned()
                .unwrap_or_else(|| Arc::from([]))
        })
        .collect()
}

/// [`of_stack`] for each of `stacks`, split over the cores.
fn make_all(root: &Path, stacks: &[(Key, &ItemStack)]) -> Vec<(Key, Arc<[u32]>)> {
    let threads = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    let chunk = stacks.len().div_ceil(threads).max(1);
    std::thread::scope(|scope| {
        let parts: Vec<_> = stacks
            .chunks(chunk)
            .map(|part| {
                scope.spawn(move || {
                    part.iter()
                        .map(|(key, stack)| (*key, Arc::from(of_stack(root, stack))))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        parts
            .into_iter()
            .flat_map(|part| part.join().unwrap_or_default())
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_most_covering_colour_comes_first() {
        let image = |x, y| match (x, y) {
            (0, 0) => [0, 0, 0, 0],
            (_, 0) => [250, 10, 10, 255],
            _ => [10, 200, 10, 255],
        };
        let mut histogram = Histogram::default();
        histogram.add((image, (4, 4)), [0, 0, 4, 4], [255; 3], 1.0);
        assert_eq!(histogram.main(), vec![0x0A_C8_0A, 0xFA_0A_0A]);
        // A tint multiplies; a sliver under the share is left out.
        let mut tinted = Histogram::default();
        tinted.add((image, (4, 4)), [0, 1, 4, 4], [255, 255, 0], 1.0);
        tinted.push([0, 0, 255], 0.01);
        assert_eq!(tinted.main(), vec![0x0A_C8_00]);
    }

    #[test]
    fn a_quad_covers_its_texels() {
        let uvs = [[0.25, 0.0], [0.5, 0.0], [0.5, 0.5], [0.25, 0.5]];
        assert_eq!(texel_rect(&uvs, (16, 16)), [4, 0, 8, 8]);
        let point = [[0.5, 0.5]; 4];
        assert_eq!(
            texel_rect(&point, (16, 16)),
            [8, 8, 9, 9],
            "one texel at least"
        );
    }

    #[test]
    fn icons_of_real_items_have_their_colours() {
        let root = melon_assets::assets::default_root();
        if !root.join("minecraft/items/stone.json").is_file() {
            eprintln!("no extracted assets, skipping");
            return;
        }
        let colors = std::sync::Mutex::new(Colors::default());
        let root: Arc<Path> = Arc::from(root.as_path());
        let diamond = ItemStack::new(1, &pumpkin_data::item::Item::DIAMOND);
        let grass = ItemStack::new(1, &pumpkin_data::item::Item::GRASS_BLOCK);
        let made = of_stacks(&colors, &root, &[&diamond, &grass, &diamond]);
        let main = |rgb: u32| [(rgb >> 16) & 0xFF, (rgb >> 8) & 0xFF, rgb & 0xFF];
        let [r, g, b] = main(made[0][0]);
        assert!(b > r && g > r, "diamond is cyan: {:06X}", made[0][0]);
        assert!(!made[1].is_empty(), "grass has colours");
        assert_eq!(made[0], made[2]);
        assert_eq!(
            crate::shared::lock(&colors).by_item.len(),
            2,
            "made once each"
        );
    }
}
