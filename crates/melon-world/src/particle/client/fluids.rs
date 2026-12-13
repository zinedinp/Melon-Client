//! `FluidState.animateTick` and the drips under fluids.

use glam::{DVec3, IVec3};

use super::super::{Kind, Spawn, World};
use super::{Animation, SoundChannel};
use crate::fluid::{self, FluidKind};
use melon_core::util::random::JavaRandom;

/// The fluid in `state`'s animation.
pub fn animate(
    world: &World,
    state: u16,
    pos: IVec3,
    rng: &mut JavaRandom,
    out: &mut Animation<'_>,
) {
    let Some(here) = fluid::fluid_of(state) else {
        return;
    };
    let base = pos.as_dvec3();
    match here.kind {
        // `WaterFluid.animateTick`: flowing water murmurs, still or
        // falling water bubbles.
        FluidKind::Water => {
            let source_or_falling = here.amount == 8 || here.falling;
            if !source_or_falling {
                if rng.next_int(64) == 0 {
                    let volume = rng.next_float() * 0.25 + 0.75;
                    let pitch = rng.next_float() + 0.5;
                    let at = base + DVec3::splat(0.5);
                    out.sound(
                        "block.water.ambient",
                        SoundChannel::Ambient,
                        at,
                        volume,
                        pitch,
                    );
                }
            } else if rng.next_int(10) == 0 {
                let at = base + DVec3::new(rng.next_double(), rng.next_double(), rng.next_double());
                out.push(Spawn::simple(Kind::Underwater, at, DVec3::ZERO));
            }
        }
        // `LavaFluid.animateTick`: pops and its rumble under open air.
        FluidKind::Lava => {
            let above = world
                .level
                .block_state(pos.x, pos.y + 1, pos.z)
                .unwrap_or(0);
            if super::sounds::air(above) {
                if rng.next_int(100) == 0 {
                    let at = base + DVec3::new(rng.next_double(), 1.0, rng.next_double());
                    out.push(Spawn::simple(Kind::Lava, at, DVec3::ZERO));
                    let (volume, pitch) = quiet_pitch(rng);
                    out.sound("block.lava.pop", SoundChannel::Ambient, at, volume, pitch);
                }
                if rng.next_int(200) == 0 {
                    let (volume, pitch) = quiet_pitch(rng);
                    out.sound(
                        "block.lava.ambient",
                        SoundChannel::Ambient,
                        base,
                        volume,
                        pitch,
                    );
                }
            }
        }
    }
    if out.level_random().next_int(10) == 0 {
        let below = world
            .level
            .block_state(pos.x, pos.y - 1, pos.z)
            .unwrap_or(0);
        let sturdy = crate::block::state_flags::is_solid(state);
        drip_below(world, pos - IVec3::Y, below, here.kind, sturdy, out);
    }
}

/// `0.2F + random.nextFloat() * 0.2F, 0.9F + random.nextFloat() * 0.15F`.
fn quiet_pitch(rng: &mut JavaRandom) -> (f32, f32) {
    let volume = 0.2 + rng.next_float() * 0.2;
    let pitch = 0.9 + rng.next_float() * 0.15;
    (volume, pitch)
}

/// `trySpawnDripParticles`.
fn drip_below(
    world: &World,
    pos: IVec3,
    state: u16,
    kind: FluidKind,
    top_solid: bool,
    out: &mut Animation<'_>,
) {
    if fluid::fluid_of(state).is_some() {
        return;
    }
    let (bottom, top) = shape_span(world, pos);
    let drip = match kind {
        FluidKind::Water => Kind::DrippingWater,
        FluidKind::Lava => Kind::DrippingLava,
    };
    let base = pos.as_dvec3();
    let y = if top < 1.0 {
        if !top_solid {
            return;
        }
        1.0 - 0.05
    } else if impermeable(state) {
        return;
    } else if bottom > 0.0 {
        bottom - 0.05
    } else {
        let under = pos - IVec3::Y;
        let under_state = world
            .level
            .block_state(under.x, under.y, under.z)
            .unwrap_or(0);
        if shape_span(world, under).1 >= 1.0 || fluid::fluid_of(under_state).is_some() {
            return;
        }
        -0.05
    };
    let rng = out.level_random();
    let at = base + DVec3::new(rng.next_double(), y, rng.next_double());
    out.push(Spawn::simple(drip, at, DVec3::ZERO));
}

/// The lowest and highest point of a block's collision shape, `(0, 0)`
fn shape_span(world: &World, pos: IVec3) -> (f64, f64) {
    let y = f64::from(pos.y);
    let (lo, hi) = crate::physics::block_shapes(world.level, (pos.x, pos.y, pos.z))
        .fold((f64::MAX, 0.0f64), |(lo, hi), b| {
            (lo.min(b.min.y - y), hi.max(b.max.y - y))
        });
    if crate::same(lo, f64::MAX) {
        (0.0, 0.0)
    } else {
        (lo, hi)
    }
}

/// `BlockTags.IMPERMEABLE`: glass doesn't let a drop through.
fn impermeable(state: u16) -> bool {
    let name = super::block_name(state);
    name == "glass"
        || name.ends_with("stained_glass")
        || name == "tinted_glass"
        || name == "barrier"
}
