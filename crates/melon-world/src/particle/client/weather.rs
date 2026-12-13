//! `ClientLevel.tickWeatherEffects`'s particles.

use glam::{DVec3, IVec3};

use super::super::{Kind, Spawn, World};
use super::{block_name, lit};
use crate::fluid::{self, FluidKind};
use crate::particle::ParticleStatus;
use melon_core::util::random::JavaRandom;
use miraculix::cast::Cast;

/// The seed of `tickWeatherEffects`' random in the tick of `game_time`.
#[must_use]
pub fn rain_seed(game_time: i64) -> i64 {
    game_time.wrapping_mul(312_987_231)
}

/// The rain's splashes this tick, up to `radius` blocks around `camera`,
/// rolled from `rng` (seeded with [`rain_seed`]); the block the last one
/// fell on comes back, for the rain's sound. With minimal particles there
/// are none, and the first block rained on is the one.
pub fn rain_splashes(
    world: &World,
    (camera, radius): (IVec3, i32),
    rain: f32,
    status: ParticleStatus,
    rains_at: &dyn Fn(IVec3) -> bool,
    rng: &mut JavaRandom,
    out: &mut Vec<Spawn>,
) -> Option<IVec3> {
    if rain <= 0.0 || radius < 0 {
        return None;
    }
    let diameter = 2 * radius + 1;
    let thin = if status == ParticleStatus::Decreased {
        2
    } else {
        1
    };
    let drops = (0.225 * (diameter * diameter).nearest_as::<f32>() * rain * rain)
        .saturating_as::<i32>()
        / thin;
    let min_y = world.level.height().0;
    let mut spot = None;
    for _ in 0..drops {
        let x = camera.x + rng.next_int(diameter) - radius;
        let z = camera.z + rng.next_int(diameter) - radius;
        let top = world.level.motion_blocking_height(x, z);
        if top <= min_y || (top - camera.y).abs() > 10 {
            continue;
        }
        let at = IVec3::new(x, top, z);
        if !rains_at(at) {
            continue;
        }
        let ground = at - IVec3::Y;
        spot = Some(ground);
        if status == ParticleStatus::Minimal {
            break;
        }
        let bx = rng.next_double();
        let bz = rng.next_double();
        let state = world
            .level
            .block_state(ground.x, ground.y, ground.z)
            .unwrap_or(0);
        let block_top = crate::physics::block_shapes(world.level, (ground.x, ground.y, ground.z))
            .filter(|b| {
                let (px, pz) = (f64::from(ground.x) + bx, f64::from(ground.z) + bz);
                b.min.x <= px && px <= b.max.x && b.min.z <= pz && pz <= b.max.z
            })
            .map(|b| b.max.y - f64::from(ground.y))
            .fold(0.0, f64::max);
        let here = fluid::fluid_of(state);
        let fluid_top = here.map_or(0.0, |f| f64::from(f.own_height()));
        let lava = here.is_some_and(|f| f.kind == FluidKind::Lava);
        let name = block_name(state);
        let hot = lava || name == "magma_block" || (name.ends_with("campfire") && lit(state));
        let kind = if hot { Kind::Smoke } else { Kind::Rain };
        let pos = ground.as_dvec3() + DVec3::new(bx, block_top.max(fluid_top), bz);
        out.push(Spawn::simple(kind, pos, DVec3::ZERO));
    }
    spot
}
