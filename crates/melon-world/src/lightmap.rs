//! Vanilla `Lightmap` / `core/lightmap.fsh`.

/// `BLOCK_LIGHT_TINT`'s default (`DimensionDefaults` -10100 → RGB 0xFFD88C).
pub(crate) const DEFAULT_BLOCK_LIGHT_TINT: [f32; 3] = [1.0, 216.0 / 255.0, 140.0 / 255.0];
/// The overworld's `AMBIENT_LIGHT_COLOR` (RGB 0x0A0A0A).
pub(crate) const OVERWORLD_AMBIENT: [f32; 3] = [10.0 / 255.0; 3];
/// `LightmapRenderState.blockFactor` without the flicker.
pub const BLOCK_FACTOR: f32 = 1.4;

/// What the lightmap depends on besides the light levels
/// (`LightmapRenderState`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LightmapParams {
    /// `SKY_LIGHT_COLOR` times `SKY_LIGHT_FACTOR` (end flashes added).
    pub sky: [f32; 3],
    /// `brightness`: `Options.gamma` less the darkness effect.
    pub gamma: f32,
    /// `AMBIENT_LIGHT_COLOR`: what light level 0 shows.
    pub ambient: [f32; 3],
    /// `BLOCK_LIGHT_TINT`: the colour of torch light.
    pub block_tint: [f32; 3],
    /// `blockFactor`: [`BLOCK_FACTOR`] plus the torch flicker.
    pub block_factor: f32,
    /// `NIGHT_VISION_COLOR` times `nightVisionEffectIntensity`.
    pub night_vision: [f32; 3],
    /// `bossOverlayWorldDarkening`, `0..=1`.
    pub boss_darkening: f32,
    /// `darknessEffectScale`: subtracted from every entry.
    pub darkness: f32,
    /// Full HDR's block light gain (1 outside it): Melon's, not vanilla's.
    pub block_gain: f32,
}

impl LightmapParams {
    /// The overworld's ambient colour and torch tint with `sky` light.
    #[must_use]
    pub const fn overworld(sky: [f32; 3], gamma: f32) -> Self {
        Self {
            sky,
            gamma,
            ambient: OVERWORLD_AMBIENT,
            block_tint: DEFAULT_BLOCK_LIGHT_TINT,
            block_factor: BLOCK_FACTOR,
            night_vision: [0.0; 3],
            boss_darkening: 0.0,
            darkness: 0.0,
            block_gain: 1.0,
        }
    }
}

/// `Lightmap.getBrightness` for overworld ambient light 0, `level` 0..=15.
pub(crate) fn get_brightness(level: u8) -> f32 {
    let v = f32::from(level.min(15)) / 15.0;
    v / (4.0 - 3.0 * v)
}

/// `lightmap.fsh`.
#[must_use]
pub fn sample(block: u8, sky: u8, params: &LightmapParams) -> [f32; 3] {
    const BOSS_TINT: [f32; 3] = [0.7, 0.6, 0.6];
    let block_b = get_brightness(block) * params.block_factor;
    let sky_b = get_brightness(sky);
    let t = f32::from(block.min(15)) / 15.0;
    let parabolic = (2.0 * t - 1.0).powi(2);
    let mix = 0.9 * parabolic;
    let tint = params.block_tint;
    let block_color = [
        tint[0] + (1.0 - tint[0]) * mix,
        tint[1] + (1.0 - tint[1]) * mix,
        tint[2] + (1.0 - tint[2]) * mix,
    ];
    apply_brightness(
        std::array::from_fn(|i| {
            let lit = params.ambient[i].max(params.night_vision[i])
                + params.sky[i] * sky_b
                + block_color[i] * block_b;
            let darkened = lit + (lit * BOSS_TINT[i] - lit) * params.boss_darkening;
            darkened - params.darkness
        }),
        params.gamma,
    )
}

/// [`sample`] with full HDR's block light gain on it, as the terrain
/// shaders take the lightmap: for what is lit by one entry (entities).
#[must_use]
pub fn sample_lit(block: u8, sky: u8, params: &LightmapParams) -> [f32; 3] {
    let gain = block_gain(block, sky, params);
    sample(block, sky, params).map(|c| c * gain)
}

/// Full HDR's block light factor on the entry `block`, `sky` (1 outside
/// full HDR), on the encoded colour: `block_gain` lifts the block light's
/// share of the entry's light, more toward level 15: nights and caves,
/// not daylight.
#[must_use]
pub fn block_gain(block: u8, sky: u8, params: &LightmapParams) -> f32 {
    let gain = params.block_gain;
    if crate::same(gain, 1.0) {
        return 1.0;
    }
    let luma = |c: [f32; 3]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
    let total = luma(sample(block, sky, params));
    let without = luma(sample(0, sky, params));
    let share = if total > 0.0 {
        ((total - without) / total).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let ramp = (f32::from(block.min(15)) / 15.0).powi(2);
    (1.0 + (gain - 1.0) * share * ramp).max(0.0).powf(1.0 / 2.2)
}

/// `lightmap.fsh` `notGamma`, mixed with `BrightnessFactor` (`Options.gamma`).
pub(crate) fn apply_brightness(color: [f32; 3], gamma: f32) -> [f32; 3] {
    let c = [
        color[0].clamp(0.0, 1.0),
        color[1].clamp(0.0, 1.0),
        color[2].clamp(0.0, 1.0),
    ];
    let max = c[0].max(c[1]).max(c[2]);
    if max <= 0.0 {
        return [0.0; 3];
    }
    let inv = 1.0 - max;
    let scaled = 1.0 - inv * inv * inv * inv;
    let lift = scaled / max;
    let not_gamma = [c[0] * lift, c[1] * lift, c[2] * lift];
    [
        c[0] + (not_gamma[0] - c[0]) * gamma,
        c[1] + (not_gamma[1] - c[1]) * gamma,
        c[2] + (not_gamma[2] - c[2]) * gamma,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Night outdoor sky light (`SKY_LIGHT_FACTOR` 0.24) after `notGamma`.
    fn night_bright() -> f32 {
        1.0 - 0.76f32.powi(4)
    }

    #[test]
    fn moody_leaves_light_alone() {
        assert_eq!(apply_brightness([0.24; 3], 0.0), [0.24; 3]);
    }

    #[test]
    fn daylight_stays_white() {
        assert_eq!(apply_brightness([1.0; 3], 1.0), [1.0; 3]);
        assert_eq!(apply_brightness([1.0; 3], 0.5), [1.0; 3]);
    }

    #[test]
    fn bright_lifts_night() {
        let night = apply_brightness([0.24; 3], 1.0);
        assert!((night[0] - night_bright()).abs() < 1e-5, "{}", night[0]);
        assert_eq!(night[0], night[1]);
        assert_eq!(night[1], night[2]);
    }

    #[test]
    fn default_is_halfway_to_not_gamma() {
        let night = apply_brightness([0.24; 3], 0.5);
        let expected = 0.24 + (night_bright() - 0.24) * 0.5;
        assert!((night[0] - expected).abs() < 1e-5, "{}", night[0]);
    }

    #[test]
    fn zero_stays_black() {
        assert_eq!(apply_brightness([0.0; 3], 1.0), [0.0; 3]);
    }

    fn params(sky: f32, gamma: f32) -> LightmapParams {
        LightmapParams::overworld([sky; 3], gamma)
    }

    #[test]
    fn the_nether_is_lit_by_its_ambient_colour_alone() {
        let nether = LightmapParams {
            ambient: [
                f32::from(0x30_u8) / 255.0,
                f32::from(0x28_u8) / 255.0,
                f32::from(0x21_u8) / 255.0,
            ],
            ..LightmapParams::overworld([0.0; 3], 0.0)
        };
        let dark = sample(0, 0, &nether);
        assert!(dark[0] > dark[1] && dark[1] > dark[2]);
        assert_eq!(sample(0, 15, &nether), dark);
        let torch = sample(14, 0, &nether);
        assert!(torch[0] > dark[0] && torch[2] > dark[2]);
    }

    #[test]
    fn the_end_has_a_greenish_floor() {
        let end = LightmapParams {
            ambient: [
                f32::from(0x3f_u8) / 255.0,
                f32::from(0x47_u8) / 255.0,
                f32::from(0x3f_u8) / 255.0,
            ],
            ..LightmapParams::overworld([0.0; 3], 0.0)
        };
        let dark = sample(0, 0, &end);
        assert!(dark[1] > dark[0] && (dark[0] - dark[2]).abs() < 1e-6);
    }

    #[test]
    fn caves_are_darker_than_daylight() {
        let cave = sample(0, 0, &params(1.0, 0.5));
        let ground = sample(0, 15, &params(1.0, 0.5));
        assert!(cave[0] > 0.05 && cave[0] < 0.15, "{}", cave[0]);
        assert_eq!(cave[0], cave[2]);
        assert!((ground[0] - 1.0).abs() < 1e-5);
        assert_eq!(ground[0], ground[1]);
        let night = sample(0, 15, &params(0.24, 0.0));
        assert!((night[0] - (0.24 + OVERWORLD_AMBIENT[0])).abs() < 1e-5);
        let torch = sample(14, 0, &params(1.0, 0.0));
        assert!(torch[0] > cave[0]);
        assert!(torch[0] > torch[2]);
    }

    #[test]
    fn night_vision_lifts_the_floor_to_its_colour() {
        let seeing = LightmapParams {
            night_vision: [1.0; 3],
            ..params(0.0, 0.0)
        };
        assert_eq!(sample(0, 0, &seeing), [1.0; 3]);
        assert!(sample(0, 0, &params(0.0, 0.0))[0] < 0.05);
    }

    #[test]
    fn darkness_pulls_every_entry_down_and_the_boss_tints_red() {
        let day = sample(0, 15, &params(0.5, 0.0));
        let dark = LightmapParams {
            darkness: 0.45,
            ..params(0.5, 0.0)
        };
        assert!((sample(0, 15, &dark)[0] - (day[0] - 0.45)).abs() < 1e-5);
        assert_eq!(sample(0, 0, &dark), [0.0; 3]);
        let boss = LightmapParams {
            boss_darkening: 1.0,
            ..params(0.5, 0.0)
        };
        let tinted = sample(0, 15, &boss);
        assert!((tinted[0] - day[0] * 0.7).abs() < 1e-5);
        assert!((tinted[1] - day[1] * 0.6).abs() < 1e-5);
    }
}
