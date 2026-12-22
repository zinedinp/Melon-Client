//! Mipmaps for the block atlas (vanilla `MipmapGenerator`).

use image::RgbaImage;
use miraculix::cast::Cast;

/// Levels below the full-size image (vanilla's default `mipmapLevels`).
pub const LEVELS: u32 = 4;
/// Sprites start on multiples of this, so level [`LEVELS`] still has whole texels.
pub const ALIGN: u32 = 1 << LEVELS;
/// `MipmapGenerator.ALPHA_CUTOFF`: the alpha a cutout sprite's levels keep
/// the coverage at, the cutout terrain's shader cutoff.
const ALPHA_CUTOFF: f32 = 0.5;
/// `STRICT_CUTOUT`'s cutoff.
const STRICT_ALPHA_CUTOFF: f32 = 0.3;

/// `MipmapStrategy`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Strategy {
    /// `CUTOUT` with a clear pixel, else `MEAN`.
    #[default]
    Auto,
    Mean,
    Cutout,
    StrictCutout,
    /// The clear pixels darkened (`fillEmptyAreasWithDarkColor`): what
    /// leaves show drawn opaque.
    DarkCutout,
}

/// A sprite's `.mcmeta` `texture` section as its mipmaps read it
/// (`TextureMetadataSection`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Meta {
    pub strategy: Strategy,
    /// `alpha_cutoff_bias`: added to each smaller level's alpha.
    pub bias: f32,
}

impl Cutout {
    /// Its cutoff's and bias' bits, to tell two apart.
    pub(crate) fn bits(self) -> (u32, u32) {
        (self.cutoff.to_bits(), self.bias.to_bits())
    }
}

impl Meta {
    /// From a texture's whole `.mcmeta`; vanilla's defaults without one.
    pub(crate) fn of(mcmeta: Option<&serde_json::Value>) -> Self {
        let Some(texture) = mcmeta.and_then(|m| m.get("texture")) else {
            return Self::default();
        };
        let strategy = match texture.get("mipmap_strategy").and_then(|v| v.as_str()) {
            Some("mean") => Strategy::Mean,
            Some("cutout") => Strategy::Cutout,
            Some("strict_cutout") => Strategy::StrictCutout,
            Some("dark_cutout") => Strategy::DarkCutout,
            _ => Strategy::Auto,
        };
        let bias = texture
            .get("alpha_cutoff_bias")
            .and_then(serde_json::Value::as_f64)
            .map_or(0.0, Cast::nearest_as::<f32>);
        Self { strategy, bias }
    }
}

/// How a cutout sprite's smaller levels keep its coverage.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cutout {
    cutoff: f32,
    bias: f32,
}

/// `generateMipLevels`' first step: level 0 of `sprite` (not an item's)
/// filled for its strategy, and, for a cutout one, how the smaller levels
/// keep its coverage.
pub(crate) fn prepare(sprite: &mut RgbaImage, meta: Meta, item: bool) -> Option<Cutout> {
    let strategy = match meta.strategy {
        Strategy::Auto if sprite.pixels().any(|p| p.0[3] == 0) => Strategy::Cutout,
        Strategy::Auto => Strategy::Mean,
        other => other,
    };
    if !item {
        match strategy {
            Strategy::Cutout | Strategy::StrictCutout => solidify(sprite),
            Strategy::DarkCutout => fill_dark(sprite),
            Strategy::Auto | Strategy::Mean => {}
        }
    }
    let cutoff = match strategy {
        Strategy::Auto | Strategy::Mean => return None,
        Strategy::StrictCutout => STRICT_ALPHA_CUTOFF,
        Strategy::Cutout | Strategy::DarkCutout => ALPHA_CUTOFF,
    };
    Some(Cutout {
        cutoff,
        bias: meta.bias,
    })
}

/// `sprite`'s levels 1 to [`LEVELS`], each half the size of the one before
/// (`generateMipLevels`). With `cutout` each level's alpha is scaled to
/// keep the sprite's coverage; `sprite` should be [`prepare`]d first.
#[must_use]
pub fn chain(sprite: &RgbaImage, cutout: Option<Cutout>) -> Vec<RgbaImage> {
    let target = cutout.map(|c| (c, coverage(sprite, c.cutoff, 1.0)));
    let mut levels: Vec<RgbaImage> = Vec::with_capacity(LEVELS as usize);
    for _ in 0..LEVELS {
        let mut next = halve(levels.last().unwrap_or(sprite));
        if let Some((cutout, target)) = target {
            scale_to_coverage(&mut next, target, cutout);
        }
        levels.push(next);
    }
    levels
}

/// `TextureUtil.fillEmptyAreasWithDarkColor`: each clear pixel takes three
/// quarters of the darkest visible one's colour (the least `r + g + b`,
/// the first found column by column), its alpha left at 0; white without one.
fn fill_dark(image: &mut RgbaImage) {
    let mut darkest = [255u8; 3];
    let mut least = u32::MAX;
    let (width, height) = image.dimensions();
    for x in 0..width {
        for y in 0..height {
            let [r, g, b, a] = image.get_pixel(x, y).0;
            let sum = u32::from(r) + u32::from(g) + u32::from(b);
            if a != 0 && sum < least {
                least = sum;
                darkest = [r, g, b];
            }
        }
    }
    let dark = darkest.map(|c| (u16::from(c) * 3 / 4).wrapping_as::<u8>());
    for p in image.pixels_mut() {
        if p.0[3] == 0 {
            p.0 = [dark[0], dark[1], dark[2], 0];
        }
    }
}

/// `TextureUtil.solidify`: each clear pixel takes the colour of the nearest
/// visible one, its alpha left at 0, so the smaller levels and the blend
/// between them don't bring the clear pixels' colour (often black) into
/// the edges.
pub(crate) fn solidify(image: &mut RgbaImage) {
    let (width, height) = image.dimensions();
    let index = |x: u32, y: u32| (y * width + x) as usize;
    let mut nearest = vec![[0u8; 3]; (width * height) as usize];
    let mut distance = vec![u32::MAX; (width * height) as usize];
    let mut queue = std::collections::VecDeque::new();
    for x in 0..width {
        for y in 0..height {
            let p = image.get_pixel(x, y).0;
            if p[3] != 0 {
                distance[index(x, y)] = 0;
                nearest[index(x, y)] = [p[0], p[1], p[2]];
                queue.push_back((x, y));
            }
        }
    }
    while let Some((x, y)) = queue.pop_front() {
        let here = index(x, y);
        for (dx, dy) in [(1i64, 0i64), (-1, 0), (0, 1), (0, -1)] {
            let (nx, ny) = (i64::from(x) + dx, i64::from(y) + dy);
            if nx < 0 || ny < 0 || nx >= i64::from(width) || ny >= i64::from(height) {
                continue;
            }
            let (nx, ny) = (nx.wrapping_as::<u32>(), ny.wrapping_as::<u32>());
            let next = index(nx, ny);
            if distance[next] > distance[here] + 1 {
                distance[next] = distance[here] + 1;
                nearest[next] = nearest[here];
                queue.push_back((nx, ny));
            }
        }
    }
    for (x, y, p) in image.enumerate_pixels_mut() {
        if p.0[3] == 0 {
            p.0[..3].copy_from_slice(&nearest[index(x, y)]);
        }
    }
}

/// Each 2x2 block averaged (`ARGB.meanLinear`): colour in linear light at
/// 10 bits, alpha plain, both rounded down. An odd last row or column is
/// averaged with itself.
pub(super) fn halve(image: &RgbaImage) -> RgbaImage {
    let (w, h) = image.dimensions();
    let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
    let (to_linear, to_srgb) = srgb_luts();
    let stride = w as usize * 4;
    let src = image.as_raw();
    let row = |y: u32| &src[y.min(h - 1) as usize * stride..][..stride];
    let mut out = Vec::with_capacity(nw as usize * nh as usize * 4);
    for y in 0..nh {
        let (top, bottom) = (row(2 * y), row(2 * y + 1));
        for x in 0..nw as usize {
            let (left, right) = (8 * x, (2 * x + 1).min(w as usize - 1) * 4);
            let quad = [
                &top[left..],
                &top[right..],
                &bottom[left..],
                &bottom[right..],
            ];
            for c in 0..3 {
                let linear: u32 = quad
                    .iter()
                    .map(|p| u32::from(to_linear[usize::from(p[c])]))
                    .sum();
                out.push(to_srgb[(linear / 4) as usize]);
            }
            let alpha: u32 = quad.iter().map(|p| u32::from(p[3])).sum();
            out.push((alpha / 4).wrapping_as::<u8>());
        }
    }
    RgbaImage::from_raw(nw, nh, out).expect("nw * nh pixels")
}

/// `ARGB.SRGB_TO_LINEAR` (a byte to linear light at 10 bits) and
/// `ARGB.LINEAR_TO_SRGB`, built the same way, value for value.
fn srgb_luts() -> &'static ([u16; 256], [u8; 1024]) {
    static LUTS: std::sync::OnceLock<([u16; 256], [u8; 1024])> = std::sync::OnceLock::new();
    LUTS.get_or_init(|| {
        let to_linear = std::array::from_fn(|i| {
            let x = i.nearest_as::<f32>() / 255.0;
            let linear = if x >= 0.04045 {
                ((f64::from(x) + 0.055) / 1.055)
                    .powf(2.4)
                    .nearest_as::<f32>()
            } else {
                x / 12.92
            };
            (linear * 1023.0).round().saturating_as::<u16>()
        });
        let to_srgb = std::array::from_fn(|i| {
            let x = i.nearest_as::<f32>() / 1023.0;
            let srgb = if x >= 0.003_130_8 {
                (1.055 * f64::from(x).powf(0.416_666_666_666_666_7) - 0.055).nearest_as::<f32>()
            } else {
                12.92 * x
            };
            (srgb * 255.0).round().saturating_as::<u8>()
        });
        (to_linear, to_srgb)
    })
}

/// `alphaTestCoverage`: the share of bilinear samples (4x4 per texel) over
/// `cutoff` once alpha is scaled by `scale`. NaN for an image one
/// pixel wide or high, as vanilla's 0/0. A texel whose four corners share
/// one alpha has the same samples as every other such texel, so those are
/// counted once per alpha.
fn coverage(image: &RgbaImage, cutoff: f32, scale: f32) -> f32 {
    let (w, h) = image.dimensions();
    let (w, h) = (w as usize, h as usize);
    let alphas: Vec<u8> = image.pixels().map(|p| p.0[3]).collect();
    let scaled = |a: u8| (f32::from(a) / 255.0 * scale).clamp(0.0, 1.0);
    let mut uniform = [None; 256];
    let mut total = 0.0f32;
    for y in 0..h.saturating_sub(1) {
        let (top, bottom) = (&alphas[y * w..][..w], &alphas[(y + 1) * w..][..w]);
        for x in 0..w.saturating_sub(1) {
            let corners = [top[x], top[x + 1], bottom[x], bottom[x + 1]];
            let hits = if corners.iter().all(|&a| a == corners[0]) {
                *uniform[usize::from(corners[0])]
                    .get_or_insert_with(|| samples_over_cutoff([scaled(corners[0]); 4], cutoff))
            } else {
                samples_over_cutoff(corners.map(scaled), cutoff)
            };
            total += f32::from(hits) / 16.0;
        }
    }
    total / (w.saturating_sub(1) * h.saturating_sub(1)).nearest_as::<f32>()
}

/// How many of a texel's 4x4 bilinear samples between its corner alphas
/// (`[a00, a10, a01, a11]`) are over `cutoff`, in vanilla's float order.
fn samples_over_cutoff([a00, a10, a01, a11]: [f32; 4], cutoff: f32) -> u8 {
    let mut hits = 0;
    for sy in 0..4 {
        let fy = (sy.nearest_as::<f32>() + 0.5) / 4.0;
        for sx in 0..4 {
            let fx = (sx.nearest_as::<f32>() + 0.5) / 4.0;
            let a = a00 * (1.0 - fx) * (1.0 - fy)
                + a10 * fx * (1.0 - fy)
                + a01 * (1.0 - fx) * fy
                + a11 * fx * fy;
            hits += u8::from(a > cutoff);
        }
    }
    hits
}

/// `scaleAlphaToCoverage`: five halving steps for the alpha scale closest
/// to `desired`, then every alpha scaled and raised by the bias and 0.025.
fn scale_to_coverage(image: &mut RgbaImage, desired: f32, cutout: Cutout) {
    let (mut min, mut max) = (0.0f32, 4.0f32);
    let (mut scale, mut best_scale, mut best_error) = (1.0f32, 1.0f32, f32::MAX);
    for _ in 0..5 {
        let current = coverage(image, cutout.cutoff, scale);
        let error = (current - desired).abs();
        if error < best_error {
            best_error = error;
            best_scale = scale;
        }
        if current < desired {
            min = scale;
        } else if current > desired {
            max = scale;
        } else {
            break;
        }
        scale = f32::midpoint(min, max);
    }
    for p in image.pixels_mut() {
        let alpha = (f32::from(p.0[3]) / 255.0 * best_scale + cutout.bias + 0.025).clamp(0.0, 1.0);
        p.0[3] = (alpha * 255.0).floor().saturating_as::<u8>();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CUTOUT: Cutout = Cutout {
        cutoff: ALPHA_CUTOFF,
        bias: 0.0,
    };

    /// `dark_cutout` (leaves): the clear pixels take 3/4 of the darkest
    /// visible colour, so leaves drawn opaque show dark holes.
    #[test]
    fn dark_cutout_fills_the_holes_with_the_darkest_colour() {
        let mut leaves = checker();
        leaves.put_pixel(0, 0, image::Rgba([40, 80, 20, 255]));
        let meta = Meta::of(Some(
            &serde_json::json!({"texture": {"mipmap_strategy": "dark_cutout"}}),
        ));
        assert_eq!(meta.strategy, Strategy::DarkCutout);
        let cutout = prepare(&mut leaves, meta, false);
        assert_eq!(cutout, Some(CUTOUT));
        let hole = leaves.pixels().find(|p| p.0[3] == 0).unwrap().0;
        assert_eq!(hole, [30, 60, 15, 0]);
    }

    /// `strict_cutout` keeps coverage at 0.3 and `alpha_cutoff_bias` rides
    /// along; `mean` neither fills nor keeps coverage; an item isn't filled.
    #[test]
    fn strategies_pick_their_fill_and_cutoff() {
        let strict = Meta::of(Some(&serde_json::json!({
            "texture": {"mipmap_strategy": "strict_cutout", "alpha_cutoff_bias": 0.1}
        })));
        let mut sprite = checker();
        let cutout = prepare(&mut sprite, strict, false).unwrap();
        assert_eq!((cutout.cutoff, cutout.bias), (STRICT_ALPHA_CUTOFF, 0.1));
        let mean = Meta::of(Some(
            &serde_json::json!({"texture": {"mipmap_strategy": "mean"}}),
        ));
        let mut plain = checker();
        assert_eq!(prepare(&mut plain, mean, false), None);
        assert_eq!(plain, checker());
        let mut item = checker();
        assert_eq!(prepare(&mut item, Meta::default(), true), Some(CUTOUT));
        assert_eq!(item, checker());
    }

    /// Spot values and sums of vanilla's tables, dumped from Java.
    #[test]
    fn srgb_tables_are_vanillas() {
        let (to_linear, to_srgb) = srgb_luts();
        let weighted = |t: &[u32]| {
            t.iter()
                .enumerate()
                .map(|(i, &v)| i as u64 * u64::from(v))
                .sum::<u64>()
        };
        let to_linear: Vec<u32> = to_linear.iter().map(|&v| u32::from(v)).collect();
        let to_srgb: Vec<u32> = to_srgb.iter().map(|&v| u32::from(v)).collect();
        assert_eq!(
            (to_linear[128], to_linear[200], to_linear[255]),
            (221, 591, 1023)
        );
        assert_eq!(
            (to_srgb[1], to_srgb[100], to_srgb[512], to_srgb[1023]),
            (3, 88, 188, 255)
        );
        assert_eq!(
            (to_linear.iter().sum::<u32>(), weighted(&to_linear)),
            (81452, 15_822_850)
        );
        assert_eq!(
            (to_srgb.iter().sum::<u32>(), weighted(&to_srgb)),
            (180_055, 109_293_966)
        );
    }

    /// `ARGB.meanLinear` of black, white and two greys: linear light, alpha rounded down.
    #[test]
    fn halving_is_the_linear_mean() {
        let mut quad = RgbaImage::new(2, 2);
        quad.put_pixel(0, 0, image::Rgba([0, 0, 0, 255]));
        quad.put_pixel(1, 0, image::Rgba([255, 255, 255, 254]));
        quad.put_pixel(0, 1, image::Rgba([128, 128, 128, 0]));
        quad.put_pixel(1, 1, image::Rgba([128, 128, 128, 0]));
        let (to_linear, to_srgb) = srgb_luts();
        let grey = to_srgb[usize::from((1023 + 2 * to_linear[128]) / 4)];
        assert_eq!(halve(&quad).get_pixel(0, 0).0, [grey, grey, grey, 127]);
    }

    #[test]
    fn opaque_sprite_halves_to_its_average() {
        let mut sprite = RgbaImage::from_pixel(16, 16, image::Rgba([255, 0, 0, 255]));
        for y in 0..16 {
            for x in (0..16).step_by(2) {
                sprite.put_pixel(x, y, image::Rgba([0, 0, 255, 255]));
            }
        }
        let levels = chain(&sprite, None);
        assert_eq!(levels.len(), LEVELS as usize);
        assert_eq!(levels[0].dimensions(), (8, 8));
        assert_eq!(levels[3].dimensions(), (1, 1));
        let p = levels[0].get_pixel(3, 3).0;
        assert!(p[0] > 128 && p[2] > 128 && p[3] == 255, "{p:?}");
    }

    /// A 16x16 cutout: a green checker of 2x2 blocks on clear black.
    fn checker() -> RgbaImage {
        RgbaImage::from_fn(16, 16, |x, y| {
            if (x / 2 + y / 2) % 2 == 0 {
                image::Rgba([40, 200, 40, 255])
            } else {
                image::Rgba([0, 0, 0, 0])
            }
        })
    }

    #[test]
    fn solidify_fills_clear_pixels_with_the_nearest_colour() {
        let mut sprite = checker();
        solidify(&mut sprite);
        for p in sprite.pixels() {
            assert_eq!(&p.0[..3], &[40, 200, 40]);
        }
        assert_eq!(sprite.get_pixel(2, 0).0[3], 0);
    }

    #[test]
    fn clear_pixels_do_not_darken() {
        let mut sprite = checker();
        solidify(&mut sprite);
        for level in chain(&sprite, Some(CUTOUT)) {
            for p in level.pixels() {
                assert_eq!(&p.0[..3], &[40, 200, 40], "{p:?}");
            }
        }
    }

    /// Only the first level: below it the checker averages to a flat 0.5,
    /// whose coverage is all or nothing for vanilla's search too.
    #[test]
    fn cutout_keeps_its_coverage() {
        let sprite = checker();
        let target = coverage(&sprite, ALPHA_CUTOFF, 1.0);
        let shown = coverage(&chain(&sprite, Some(CUTOUT))[0], ALPHA_CUTOFF, 1.0);
        assert!((shown - target).abs() <= 0.15, "{shown} vs {target}");
    }
}
