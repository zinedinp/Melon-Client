//! `FireworkParticles.Starter`: a rocket's explosions, one every other tick,
//! as sparks (`SparkParticle`) in their shape, a flash and their sounds.

use glam::DVec3;
use melon_core::util::random::JavaRandom;
use pumpkin_data::data_component_impl::{FireworkExplosionImpl, FireworkExplosionShape};

use super::TickCtx;
use super::base::Particle;
use super::behavior::Behavior;
use super::kind::Kind;
use super::options::{ParticleData, ParticleSpec};
use super::provider::{self, rgb_of};

/// `CREEPER_PARTICLE_COORDS`.
const CREEPER: [[f64; 2]; 12] = [
    [0.0, 0.2],
    [0.2, 0.2],
    [0.2, 0.6],
    [0.6, 0.6],
    [0.6, 0.2],
    [0.2, 0.2],
    [0.2, 0.0],
    [0.4, 0.0],
    [0.4, -0.6],
    [0.2, -0.6],
    [0.2, -0.4],
    [0.0, -0.4],
];

/// `STAR_PARTICLE_COORDS`.
const STAR: [[f64; 2]; 6] = [
    [0.0, 1.0],
    [0.3455, 0.309],
    [0.9511, 0.309],
    [0.379_591_836_734_693_9, -0.126_530_612_244_897_95],
    [0.612_244_897_959_183_7, -0.804_081_632_653_061_2],
    [0.0, -0.359_183_673_469_387_73],
];

/// `FireworkExplosion.DEFAULT_COLOR_TINTS.black()`: `DyeColor.BLACK`'s
/// firework colour, for an explosion with none.
const BLACK: i32 = 0x1E_1B1B;

/// Within this squared distance of the camera the near sounds play.
const FAR_SQ: f64 = 256.0;

/// What a starter plays: `playLocalSound(.., AMBIENT, 20, pitch, true)`.
#[derive(Clone, Debug, PartialEq)]
pub struct FireworkSound {
    pub event: &'static str,
    pub at: DVec3,
    pub pitch: f32,
}

/// `FireworkParticles.Starter`.
#[derive(Clone, Debug)]
pub struct Starter {
    pos: DVec3,
    vel: DVec3,
    explosions: Vec<FireworkExplosionImpl>,
    life: i32,
    lifetime: i32,
    twinkle_delay: bool,
    play_sound: bool,
    /// The particle's own `random`.
    random: JavaRandom,
}

impl Starter {
    /// `Starter(..)`; `None` without explosions (`createFireworks` puffs
    /// smoke then instead).
    #[must_use]
    pub fn new(
        pos: DVec3,
        vel: DVec3,
        explosions: Vec<FireworkExplosionImpl>,
        play_sound: bool,
    ) -> Option<Self> {
        if explosions.is_empty() {
            return None;
        }
        let count = i32::try_from(explosions.len()).unwrap_or(i32::MAX);
        let twinkle_delay = explosions.iter().any(|e| e.has_twinkle);
        let lifetime = count.saturating_mul(2) - 1 + if twinkle_delay { 15 } else { 0 };
        Some(Self {
            pos,
            vel,
            explosions,
            life: 0,
            lifetime,
            twinkle_delay,
            play_sound,
            random: JavaRandom::create(),
        })
    }

    /// `Starter.tick`: the blast's sound first, an explosion every other
    /// tick, the twinkle's sound at the end. False once it is done.
    pub(crate) fn tick(
        &mut self,
        ctx: &TickCtx,
        camera: DVec3,
        rng: &mut JavaRandom,
        born: &mut Vec<Particle>,
        sounds: &mut Vec<FireworkSound>,
    ) -> bool {
        let far = camera.distance_squared(self.pos) >= FAR_SQ;
        if self.life == 0 && self.play_sound {
            let large = self.explosions.len() >= 3
                || self
                    .explosions
                    .iter()
                    .any(|e| e.shape == FireworkExplosionShape::LargeBall);
            let event = match (large, far) {
                (true, true) => "entity.firework_rocket.large_blast_far",
                (true, false) => "entity.firework_rocket.large_blast",
                (false, true) => "entity.firework_rocket.blast_far",
                (false, false) => "entity.firework_rocket.blast",
            };
            let pitch = 0.95 + self.random.next_float() * 0.1;
            sounds.push(FireworkSound {
                event,
                at: self.pos,
                pitch,
            });
        }
        let index = usize::try_from(self.life / 2).unwrap_or(usize::MAX);
        if self.life % 2 == 0
            && let Some(explosion) = self.explosions.get(index).cloned()
        {
            let colors = if explosion.colors.is_empty() {
                vec![BLACK]
            } else {
                explosion.colors.clone()
            };
            let mut burst = Burst {
                starter: self,
                ctx,
                rng,
                born,
                colors: &colors,
                fades: &explosion.fade_colors,
                trail: explosion.has_trail,
                twinkle: explosion.has_twinkle,
            };
            match explosion.shape {
                FireworkExplosionShape::SmallBall => burst.ball(0.25, 2),
                FireworkExplosionShape::LargeBall => burst.ball(0.5, 4),
                FireworkExplosionShape::Star => burst.shape(0.5, &STAR, false),
                FireworkExplosionShape::Creeper => burst.shape(0.5, &CREEPER, true),
                FireworkExplosionShape::Burst => burst.burst(),
            }
            // `ColorParticleOption.create(FLASH, color)`, made at once.
            let flash = ParticleSpec {
                kind: Kind::Flash,
                data: ParticleData::Color(colors[0].cast_unsigned()),
            };
            if let Some(p) = provider::create(&flash, self.pos, DVec3::ZERO, ctx, rng) {
                born.push(p);
            }
        }
        self.life += 1;
        if self.life > self.lifetime {
            if self.twinkle_delay && self.play_sound {
                let event = if far {
                    "entity.firework_rocket.twinkle_far"
                } else {
                    "entity.firework_rocket.twinkle"
                };
                let pitch = 0.9 + self.random.next_float() * 0.15;
                sounds.push(FireworkSound {
                    event,
                    at: self.pos,
                    pitch,
                });
            }
            return false;
        }
        true
    }
}

/// One explosion's sparks being made.
struct Burst<'s, 'c> {
    starter: &'s mut Starter,
    ctx: &'s TickCtx<'c>,
    rng: &'s mut JavaRandom,
    born: &'s mut Vec<Particle>,
    colors: &'s [i32],
    fades: &'s [i32],
    trail: bool,
    twinkle: bool,
}

impl Burst<'_, '_> {
    /// `createParticle`: a spark, made at once past any limit, in one of
    /// the colours and fading to one of the fade colours.
    fn spark(&mut self, vel: DVec3) {
        let spec = ParticleSpec::simple(Kind::Firework);
        let Some(mut p) = provider::create(&spec, self.starter.pos, vel, self.ctx, self.rng) else {
            return;
        };
        let random = &mut self.starter.random;
        let color = pick(self.colors, random);
        p.set_rgb(rgb_of(color.cast_unsigned()));
        let fade =
            (!self.fades.is_empty()).then(|| rgb_of(pick(self.fades, random).cast_unsigned()));
        p.behavior = Behavior::Spark {
            fade,
            trail: self.trail,
            twinkle: self.twinkle,
        };
        self.born.push(p);
    }

    /// `createParticleBall`: a hollow cube of directions, rounded.
    fn ball(&mut self, speed: f64, steps: i32) {
        for y in -steps..=steps {
            for x in -steps..=steps {
                let mut z = -steps;
                while z <= steps {
                    let random = &mut self.starter.random;
                    let mut jitter = || (random.next_double() - random.next_double()) * 0.5;
                    let xa = f64::from(x) + jitter();
                    let ya = f64::from(y) + jitter();
                    let za = f64::from(z) + jitter();
                    let len = (xa * xa + ya * ya + za * za).sqrt() / speed
                        + random.next_gaussian() * 0.05;
                    self.spark(DVec3::new(xa / len, ya / len, za / len));
                    if y != -steps && y != steps && x != -steps && x != steps {
                        z += steps * 2 - 1;
                    }
                    z += 1;
                }
            }
        }
    }

    /// `createParticleShape`: the outline, turned three times about the
    /// vertical, mirrored.
    fn shape(&mut self, speed: f64, coords: &[[f64; 2]], flat: bool) {
        let [sx, sy] = coords[0];
        self.spark(DVec3::new(sx * speed, sy * speed, 0.0));
        let base = self.starter.random.next_float() * std::f32::consts::PI;
        let step = if flat { 0.034 } else { 0.34 };
        for turn in 0..3u8 {
            let angle = f64::from(base) + f64::from(f32::from(turn) * std::f32::consts::PI) * step;
            let (mut ox, mut oy) = (sx, sy);
            for &[tx, ty] in &coords[1..] {
                let mut sub = 0.25;
                while sub <= 1.0 {
                    let xa = (ox + (tx - ox) * sub) * speed;
                    let ya = (oy + (ty - oy) * sub) * speed;
                    let za = xa * angle.sin();
                    let xa = xa * angle.cos();
                    for flip in [-1.0, 1.0] {
                        self.spark(DVec3::new(xa * flip, ya, za * flip));
                    }
                    sub += 0.25;
                }
                (ox, oy) = (tx, ty);
            }
        }
    }

    /// `createParticleBurst`: 70 sparks along the rocket's flight.
    fn burst(&mut self) {
        let random = &mut self.starter.random;
        let off_x = random.next_gaussian() * 0.05;
        let off_z = random.next_gaussian() * 0.05;
        let vel = self.starter.vel;
        for _ in 0..70 {
            let random = &mut self.starter.random;
            let xa = vel.x * 0.5 + random.next_gaussian() * 0.15 + off_x;
            let za = vel.z * 0.5 + random.next_gaussian() * 0.15 + off_z;
            let ya = vel.y * 0.5 + random.next_double() * 0.5;
            self.spark(DVec3::new(xa, ya, za));
        }
    }
}

/// `Util.getRandom(list, random)`.
fn pick(list: &[i32], random: &mut JavaRandom) -> i32 {
    let size = i32::try_from(list.len()).unwrap_or(i32::MAX);
    list[usize::try_from(random.next_int(size)).unwrap_or(0)]
}

/// `SparkParticle.tick`'s trail: a still copy half through its life, every
/// other tick of the first half.
pub(crate) fn trail(
    p: &Particle,
    fade: Option<[f32; 3]>,
    twinkle: bool,
    ctx: &TickCtx,
    rng: &mut JavaRandom,
) -> Option<Particle> {
    let spec = ParticleSpec::simple(Kind::Firework);
    let mut child = provider::create(&spec, p.pos(), DVec3::ZERO, ctx, rng)?;
    child.color = [p.color[0], p.color[1], p.color[2], 0.99];
    child.age = child.lifetime / 2;
    child.behavior = Behavior::Spark {
        fade,
        trail: false,
        twinkle,
    };
    Some(child)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn explosion(shape: FireworkExplosionShape, twinkle: bool) -> FireworkExplosionImpl {
        FireworkExplosionImpl::new(shape, vec![0xFF_0000], Vec::new(), false, twinkle)
    }

    /// Two ticks an explosion, fifteen more to twinkle.
    #[test]
    fn a_starter_lives_two_ticks_an_explosion() {
        let plain = Starter::new(
            DVec3::ZERO,
            DVec3::ZERO,
            vec![explosion(FireworkExplosionShape::SmallBall, false); 2],
            true,
        )
        .unwrap();
        assert_eq!(plain.lifetime, 3);
        let twinkling = Starter::new(
            DVec3::ZERO,
            DVec3::ZERO,
            vec![explosion(FireworkExplosionShape::Star, true)],
            true,
        )
        .unwrap();
        assert_eq!(twinkling.lifetime, 16);
        assert!(Starter::new(DVec3::ZERO, DVec3::ZERO, Vec::new(), true).is_none());
    }

    #[test]
    fn picks_from_the_list_like_util_get_random() {
        let mut random = JavaRandom::new(5);
        let mut expected = random.clone();
        let list = [1, 2, 3];
        let at = usize::try_from(expected.next_int(3)).unwrap();
        assert_eq!(pick(&list, &mut random), list[at]);
    }
}
