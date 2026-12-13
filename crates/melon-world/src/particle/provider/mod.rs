//! `ParticleResources.registerProviders`: what each particle type becomes when
//! it is spawned.
//!
//! `provider` is the table: each type's provider, one function each, in
//! a file per family. The `match` is exhaustive, so a new [`Kind`] does not
//! compile until it has one.

mod block;
mod liquid;
mod living;
mod magic;
mod nature;
mod smoke;

use super::Kind as P;
use super::animation::Rect;
use super::animation::fade::{Glow, LifetimeAlpha, SizeCurve};
use super::base::{Atlas, Particle};
use super::behavior::{Behavior, Drip, DripStage, Leaf, Plume};
use super::motion::{self, emitter::Emitter};
use super::options::{ParticleData, ParticleSpec};
use super::{Kind, TickCtx};
use crate::fluid::FluidKind;
use glam::DVec3;
use melon_core::util::random::JavaRandom;
use miraculix::cast::Cast;

/// What `ParticleProvider.createParticle` is handed: the options, where,
/// the packet's or caller's `aux` (speed or offset), and the level.
#[derive(Clone, Copy)]
struct Cx<'a> {
    spec: &'a ParticleSpec,
    kind: Kind,
    pos: DVec3,
    aux: DVec3,
    ctx: &'a TickCtx<'a>,
}

impl Cx<'_> {
    /// `SpriteSet.get(random)`: one of the type's sprites, at random.
    fn sprite(&self, rng: &mut JavaRandom) -> Rect {
        self.ctx.sprites.random(self.kind, rng.next_float())
    }
}

/// One type's provider.
#[derive(Clone, Copy)]
enum Provider {
    /// Always makes a particle.
    Always(fn(&Cx, &mut JavaRandom) -> Particle),
    /// Makes none when the options do not fit.
    Maybe(fn(&Cx, &mut JavaRandom) -> Option<Particle>),
}

/// A new particle of `spec` at `pos`; `aux` is the packet's or caller's
/// speed or offset. `None` when the type has no provider or its options do
/// not fit.
pub fn create(
    spec: &ParticleSpec,
    pos: DVec3,
    aux: DVec3,
    ctx: &TickCtx,
    rng: &mut JavaRandom,
) -> Option<Particle> {
    let kind = spec.kind;
    let cx = Cx {
        spec,
        kind,
        pos,
        aux,
        ctx,
    };
    let mut p = match provider(kind)? {
        Provider::Always(make) => make(&cx, rng),
        Provider::Maybe(make) => make(&cx, rng)?,
    };
    if p.look.animated {
        p.look.uv = ctx.sprites.at_age(kind, p.age, p.lifetime);
    }
    Some(p)
}

/// `ParticleResources.registerProviders`: each type's provider. The
/// elder guardian's is a model, not a particle (`MobAppearanceParticle`).
fn provider(kind: Kind) -> Option<Provider> {
    Some(match kind {
        P::Heart => Provider::Always(living::heart),
        P::AngryVillager => Provider::Always(living::angry_villager),
        P::Block | P::BlockCrumble | P::DustPillar => Provider::Maybe(block::block),
        P::BlockMarker => Provider::Maybe(block::block_marker),
        P::BubbleColumnUp => Provider::Always(liquid::bubble_column_up),
        P::CurrentDown => Provider::Always(liquid::current_down),
        P::Bubble => Provider::Always(liquid::bubble),
        P::BubblePop => Provider::Always(liquid::bubble_pop),
        P::CampfireCosySmoke | P::CampfireSignalSmoke => Provider::Always(smoke::campfire_smoke),
        P::Cloud | P::Sneeze => Provider::Always(smoke::cloud),
        P::Composter | P::Dolphin | P::EggCrack | P::HappyVillager | P::Mycelium => {
            Provider::Always(living::composter)
        }
        P::Flame | P::SoulFireFlame | P::CopperFireFlame | P::SmallFlame => {
            Provider::Always(smoke::flame)
        }
        P::Crit | P::DamageIndicator | P::EnchantedHit => Provider::Always(living::crit),
        P::DragonBreath => Provider::Always(smoke::dragon_breath),
        P::DrippingLava
        | P::FallingLava
        | P::LandingLava
        | P::DrippingWater
        | P::FallingWater
        | P::DrippingHoney
        | P::FallingHoney
        | P::LandingHoney
        | P::FallingNectar
        | P::FallingSporeBlossom
        | P::DrippingObsidianTear
        | P::FallingObsidianTear
        | P::LandingObsidianTear
        | P::DrippingDripstoneLava
        | P::FallingDripstoneLava
        | P::DrippingDripstoneWater
        | P::FallingDripstoneWater => Provider::Always(liquid::drip),
        P::Dust | P::DustColorTransition => Provider::Always(magic::dust),
        P::Effect
        | P::InstantEffect
        | P::EntityEffect
        | P::Witch
        | P::Infested
        | P::RaidOmen
        | P::TrialOmen => Provider::Always(magic::effect),
        P::Enchant | P::Nautilus | P::VaultConnection => Provider::Always(magic::enchant),
        P::EndRod | P::TotemOfUndying => Provider::Always(magic::end_rod),
        P::ExplosionEmitter => Provider::Always(smoke::explosion_emitter),
        P::Explosion | P::SonicBoom => Provider::Always(smoke::explosion),
        P::SweepAttack => Provider::Always(living::sweep_attack),
        P::FallingDust => Provider::Maybe(block::falling_dust),
        P::Glow | P::WaxOn | P::WaxOff | P::ElectricSpark | P::Scrape => {
            Provider::Always(magic::glow)
        }
        P::Item | P::ItemSlime | P::ItemCobweb | P::SulfurCubeGoo => Provider::Always(block::item),
        P::LargeSmoke | P::Smoke | P::WhiteSmoke => Provider::Always(smoke::smoke),
        P::Ash => Provider::Always(smoke::ash),
        P::WhiteAsh => Provider::Always(smoke::white_ash),
        P::Lava => Provider::Always(liquid::lava),
        P::Note => Provider::Always(magic::note),
        P::Poof | P::Spit => Provider::Always(smoke::poof),
        P::Portal | P::ReversePortal => Provider::Always(magic::portal),
        P::Rain | P::Splash => Provider::Always(liquid::rain),
        P::SquidInk | P::GlowSquidInk => Provider::Always(liquid::squid_ink),
        P::Underwater | P::CrimsonSpore | P::WarpedSpore | P::SporeBlossomAir => {
            Provider::Always(nature::underwater)
        }
        P::Snowflake => Provider::Always(nature::snowflake),
        P::Freezing => Provider::Always(nature::freezing),
        P::Trail => Provider::Maybe(magic::trail),
        P::Vibration => Provider::Maybe(magic::vibration),
        P::PauseMobGrowth | P::ResetMobGrowth => Provider::Always(magic::mob_growth),
        P::Soul | P::SculkSoul => Provider::Always(smoke::soul),
        P::SulfurBubbles => Provider::Always(liquid::sulfur_bubbles),
        P::NoxiousGas => Provider::Always(smoke::noxious_gas),
        P::NoxiousGasCloud => Provider::Always(smoke::noxious_gas_cloud),
        P::Geyser => Provider::Maybe(liquid::geyser),
        P::GeyserBase | P::GeyserPoof => Provider::Maybe(liquid::geyser_base),
        P::GeyserPlume => Provider::Maybe(liquid::geyser_plume),
        P::Gust | P::SmallGust => Provider::Always(smoke::gust),
        P::GustEmitterLarge | P::GustEmitterSmall => Provider::Always(smoke::gust_emitter),
        P::Firework => Provider::Always(magic::firework),
        P::Flash => Provider::Always(magic::flash),
        P::Fishing => Provider::Always(liquid::fishing),
        P::CherryLeaves
        | P::PaleOakLeaves
        | P::RedPoplarLeaves
        | P::OrangePoplarLeaves
        | P::YellowPoplarLeaves
        | P::TintedLeaves => Provider::Always(nature::leaves),
        P::SculkCharge | P::SculkChargePop => Provider::Always(magic::sculk_charge),
        P::Shriek => Provider::Maybe(magic::shriek),
        P::DustPlume => Provider::Always(smoke::dust_plume),
        P::TrialSpawnerDetection | P::TrialSpawnerDetectionOminous => {
            Provider::Always(magic::trial_spawner_detection)
        }
        P::OminousSpawning => Provider::Always(magic::ominous_spawning),
        P::Firefly => Provider::Always(nature::firefly),
        P::ElderGuardian => return None,
    })
}

/// `0xRRGGBB` as floats.
pub(crate) fn rgb_of(rgb: u32) -> [f32; 3] {
    [
        ((rgb >> 16) & 0xFF).nearest_as::<f32>() / 255.0,
        ((rgb >> 8) & 0xFF).nearest_as::<f32>() / 255.0,
        (rgb & 0xFF).nearest_as::<f32>() / 255.0,
    ]
}

fn lerp(t: f32, a: f32, b: f32) -> f32 {
    a + (b - a) * t
}
