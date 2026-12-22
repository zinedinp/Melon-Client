//! What changes the lightmap and the sky from tick to tick: vanilla's
//! `LightmapRenderStateExtractor`, `GameRenderer.bossOverlayWorldDarkening`,
//! `ClientLevel.skyFlashTime` with the lightning bolts that set it, and
//! `EndFlashState`.

use rustc_hash::FxHashMap;

use super::InWorld;
use super::environment::FrameEnvironment;
use melon_audio::SoundInstance;
use melon_audio::source::SoundSource;
use melon_core::math::angle;
use melon_core::util::random::JavaRandom;
use melon_settings::options::Config;
use melon_settings::options::Toggle;
use melon_world::end_flash::EndFlash;
use melon_world::entity::appearance::AppearanceFlag;
use melon_world::entity::kind::EntityKind;
use melon_world::lightmap::{BLOCK_FACTOR, LightmapParams};
use melon_world::player::status_effects::{CONDUIT_POWER_ID, DARKNESS_ID, NIGHT_VISION_ID};
use miraculix::cast::Cast;

/// `MobEffects.DARKNESS.setBlendDuration(22)`: in, out and the advance.
const DARKNESS_BLEND: i32 = 22;

/// The state of the light effects between ticks.
#[derive(Debug)]
pub(super) struct LightEffects {
    /// `blockLightFlicker` and the random it walks by (vanilla's is unseeded).
    flicker: f32,
    random: JavaRandom,
    /// `bossOverlayWorldDarkening` now and a tick ago.
    boss: f32,
    old_boss: f32,
    /// Darkness' `MobEffectInstance.BlendState`, `None` without the effect.
    darkness: Option<Blend>,
    /// `ClientLevel.skyFlashTime`.
    sky_flash: i32,
    /// The lightning bolts' flashes, by entity.
    bolts: FxHashMap<i32, Bolt>,
    /// The End's flashes, in a dimension that has them.
    end_flash: Option<EndFlash>,
}

impl Default for LightEffects {
    fn default() -> Self {
        Self {
            flicker: 0.0,
            random: JavaRandom::create(),
            boss: 0.0,
            old_boss: 0.0,
            darkness: None,
            sky_flash: 0,
            bolts: FxHashMap::default(),
            end_flash: None,
        }
    }
}

/// `MobEffectInstance.BlendState`: a factor easing toward 1 while the
/// effect lasts.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Blend {
    factor: f32,
    previous: f32,
}

impl Blend {
    /// `BlendState.tick` for an effect with `duration` ticks left.
    fn tick(&mut self, duration: i32) {
        self.previous = self.factor;
        let has = duration == -1 || duration > DARKNESS_BLEND;
        let target = if has { 1.0 } else { 0.0 };
        let step = 1.0 / DARKNESS_BLEND.nearest_as::<f32>();
        self.factor += (target - self.factor).clamp(-step, step);
    }

    /// `getFactor`.
    fn at(self, partial: f32) -> f32 {
        self.previous + (self.factor - self.previous) * partial
    }
}

/// `LightningBolt`'s `life` and `flashes` as the client runs them.
#[derive(Clone, Debug)]
struct Bolt {
    life: i32,
    flashes: i32,
    random: JavaRandom,
}

impl Bolt {
    fn new() -> Self {
        let mut random = JavaRandom::create();
        random.next_long();
        let flashes = random.next_int(3) + 1;
        Self {
            life: 2,
            flashes,
            random,
        }
    }

    /// `LightningBolt.tick`'s client side at `life == 2`: the thunder's
    /// and the impact's pitches, drawn from the bolt's random.
    fn strike_pitches(&mut self) -> Option<(f32, f32)> {
        (self.life == 2).then(|| {
            let thunder = 0.8 + self.random.next_float() * 0.2;
            let impact = 0.5 + self.random.next_float() * 0.2;
            (thunder, impact)
        })
    }

    /// `LightningBolt.tick`'s client side: whether it flashes this tick.
    fn tick(&mut self) -> bool {
        self.life -= 1;
        if self.life < 0 && self.flashes > 0 && self.life < -self.random.next_int(10) {
            self.flashes -= 1;
            self.life = 1;
            self.random.next_long();
        }
        self.life >= 0
    }
}

impl LightEffects {
    /// Fresh, in a dimension with or without the End's flashes.
    pub(super) fn in_dimension(end_flashes: bool) -> Self {
        let mut light = Self::default();
        light.enter_dimension(end_flashes);
        light
    }

    /// A new dimension's: the End's flashes start over, the rest carries on.
    pub(super) fn enter_dimension(&mut self, end_flashes: bool) {
        self.end_flash = end_flashes.then(EndFlash::default);
        self.sky_flash = 0;
        self.bolts.clear();
    }

    /// `bossOverlayWorldDarkening` at `partial`.
    fn boss_darkening(&self, partial: f32) -> f32 {
        self.old_boss + (self.boss - self.old_boss) * partial
    }
}

impl InWorld {
    /// One client tick of the light effects; `runs` is false while the
    /// tick rate manager freezes the level.
    pub(super) fn tick_light_effects(&mut self, runs: bool) {
        let state = &mut self.light;
        // `LightmapRenderStateExtractor.tick`.
        let r = &mut state.random;
        state.flicker += (r.next_float() - r.next_float()) * r.next_float() * r.next_float() * 0.1;
        state.flicker *= 0.9;

        // `GameRenderer.tick`.
        if runs {
            state.old_boss = state.boss;
            if self.hud.bosses.darkens_screen() {
                state.boss = (state.boss + 0.05).min(1.0);
            } else if state.boss > 0.0 {
                state.boss -= 0.0125;
            }
        }

        match self.status_effects.get(DARKNESS_ID) {
            Some(effect) => state.darkness.get_or_insert_default().tick(effect.duration),
            None => state.darkness = None,
        }

        // `ClientLevel.tick`, then the bolts' own ticks.
        if state.sky_flash > 0 {
            state.sky_flash -= 1;
        }
        let bolts = &mut state.bolts;
        let mut seen = Vec::new();
        let mut strikes = Vec::new();
        for entity in self.entities.iter() {
            if entity.kind == EntityKind::LightningBolt {
                seen.push(entity.id);
                let bolt = bolts.entry(entity.id).or_insert_with(Bolt::new);
                if !entity.appearance.flags.on(AppearanceFlag::Silent)
                    && let Some(pitches) = bolt.strike_pitches()
                {
                    strikes.push((entity.tick_pos().to_array(), pitches));
                }
                if bolt.tick() {
                    state.sky_flash = 2;
                }
            }
        }
        bolts.retain(|id, _| seen.contains(id));
        for (at, pitches) in strikes {
            self.strike_sounds(at, pitches);
        }
        let state = &mut self.light;

        if let Some(flash) = &mut state.end_flash {
            let clock = self
                .level_info
                .dimension_type
                .default_clock
                .as_deref()
                .and_then(|clock| self.registries.index_of("minecraft:world_clock", clock))
                .map_or(0, |id| self.clocks.total_ticks(id));
            flash.tick(clock);
        }
    }

    /// `LightningBolt.tick`'s thunder and impact, `playLocalSound` at the bolt.
    fn strike_sounds(&mut self, at: [f64; 3], (thunder, impact): (f32, f32)) {
        for (event, volume, pitch) in [
            ("entity.lightning_bolt.thunder", 10000.0, thunder),
            ("entity.lightning_bolt.impact", 2.0, impact),
        ] {
            let seed = self.randoms.level.next_long();
            self.audio.push(
                SoundInstance::of(event)
                    .on(SoundSource::Weather)
                    .volume(volume)
                    .pitch(pitch)
                    .at(at)
                    .seeded(seed),
            );
        }
    }

    /// `ClientLevel.getSkyFlashTime() > 0`.
    pub(super) fn sky_flashing(&self, config: &Config) -> bool {
        !config.toggles.on(Toggle::HideLightningFlash) && self.light.sky_flash > 0
    }

    /// The End flash's intensity at `partial` and its angles in degrees
    /// (`SkyRenderer.extractRenderState`); `None` outside the End.
    pub(super) fn end_flash(&self, partial: f32) -> Option<(f32, (f32, f32))> {
        let flash = self.light.end_flash.as_ref()?;
        Some((flash.intensity(partial), flash.angles()))
    }

    /// Darkness' blend factor at `partial`, `None` without the effect.
    pub(super) fn darkness_blend(&self, partial: f32) -> Option<f32> {
        self.light.darkness.map(|blend| blend.at(partial))
    }

    /// `LightmapRenderStateExtractor.extract`; `block_gain` is full HDR's.
    pub(super) fn lightmap_params(
        &self,
        look: &FrameEnvironment,
        config: &Config,
        partial: f32,
        block_gain: f32,
    ) -> LightmapParams {
        let atmosphere = &look.atmosphere;
        let state = &self.light;
        let mut sky_factor = atmosphere.sky_light_factor;
        if let Some(flash) = &state.end_flash
            && !config.toggles.on(Toggle::HideLightningFlash)
        {
            let intensity = flash.intensity(partial);
            sky_factor += if self.hud.bosses.creates_world_fog() {
                intensity / 3.0
            } else {
                intensity
            };
        }
        let scale = config.darkness_effect_scale.nearest_as::<f32>();
        let darkness = self.darkness_blend(partial).unwrap_or(0.0) * scale;
        let pulse = {
            let ticks = self.ticks.nearest_as::<f32>() - partial;
            (angle::cos(ticks * angle::PI * 0.025) * 0.45 * darkness).max(0.0)
        };
        let effects = &self.status_effects;
        let in_water = melon_world::physics::eye_in_water(&self.level, self.player.tick_eye());
        let water_vision = self.water_vision(in_water);
        let night_vision = if let Some(effect) = effects.get(NIGHT_VISION_ID) {
            super::environment::night_vision_scale(effect, partial)
        } else if water_vision > 0.0 && effects.get(CONDUIT_POWER_ID).is_some() {
            water_vision
        } else {
            0.0
        };
        LightmapParams {
            sky: atmosphere.sky_light_color.map(|c| c * sky_factor),
            gamma: (config.gamma.nearest_as::<f32>() - darkness).max(0.0),
            ambient: atmosphere.ambient_light_color,
            block_tint: atmosphere.block_light_tint,
            block_factor: BLOCK_FACTOR + state.flicker,
            night_vision: atmosphere.night_vision_color.map(|c| c * night_vision),
            boss_darkening: state.boss_darkening(partial),
            darkness: pulse * scale,
            block_gain,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn darkness_blends_in_over_22_ticks_and_out_before_it_ends() {
        let mut blend = Blend::default();
        for _ in 0..11 {
            blend.tick(200);
        }
        assert!((blend.at(1.0) - 0.5).abs() < 1e-5);
        for _ in 0..11 {
            blend.tick(200);
        }
        assert!((blend.at(1.0) - 1.0).abs() < 1e-5);
        blend.tick(DARKNESS_BLEND);
        assert!(blend.at(1.0) < 1.0);
        assert!((blend.at(0.0) - 1.0).abs() < 1e-5);
    }

    /// `life == 2` only before its first tick: re-flashes restart at 1.
    #[test]
    fn a_bolt_thunders_once_on_its_first_tick() {
        let mut bolt = Bolt::new();
        let (thunder, impact) = bolt.strike_pitches().unwrap();
        assert!((0.8..1.0).contains(&thunder) && (0.5..0.7).contains(&impact));
        let struck = (0..200)
            .filter(|_| {
                bolt.tick();
                bolt.strike_pitches().is_some()
            })
            .count();
        assert_eq!(struck, 0);
    }

    #[test]
    fn a_bolt_flashes_for_its_first_ticks_and_ends() {
        let mut bolt = Bolt::new();
        assert!(bolt.tick() && bolt.tick());
        let flashing = (0..200).filter(|_| bolt.tick()).count();
        assert!(flashing <= 3 * 2, "{flashing}");
        assert!(!bolt.tick());
    }
}
