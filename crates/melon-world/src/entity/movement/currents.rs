//! `EntityFluidInteraction.applyCurrentsTo` for an entity that is no player.

use glam::DVec3;

use crate::fluid::FluidKind;
use crate::level::Level;
use crate::physics::{self, Aabb};

/// `WaterFluid.getFlowScale`.
const WATER_SCALE: f64 = 0.014;
/// `LavaFluid.getFlowScale`, with and without `FAST_LAVA`.
const LAVA_SCALE: f64 = 0.002_333_333_333_333_333_5;
const FAST_LAVA_SCALE: f64 = 0.007;
/// The least push a current gives something almost still.
const MIN_PUSH: f64 = 0.004_500_000_000_000_000_5;

/// `Entity.updateFluidInteraction`'s push on `velocity` for a body with
/// `bounds`: each fluid's summed flow normalised (`CurrentAccumulator.getImpulse`
/// for a non-player), at least [`MIN_PUSH`] while nearly still.
pub(crate) fn apply(level: &Level, bounds: &Aabb, velocity: &mut DVec3, fast_lava: bool) {
    update(level, bounds, velocity, fast_lava, true);
}

/// How far water and lava reach above the feet (`getFluidHeight`), 0 out of them.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Heights {
    pub water: f64,
    pub lava: f64,
}

impl Heights {
    /// `isInWater`.
    pub(crate) fn in_water(self) -> bool {
        self.water > 0.0
    }

    /// `isInLava`.
    pub(crate) fn in_lava(self) -> bool {
        self.lava > 0.0
    }

    /// `isInLiquid`.
    pub(crate) fn in_liquid(self) -> bool {
        self.in_water() || self.in_lava()
    }

    /// `EntityFluidInteraction.getDrag`: the least drag of the fluids it is in.
    pub(crate) fn drag(self) -> Option<f32> {
        match (self.in_water(), self.in_lava()) {
            (_, true) => Some(LAVA_DRAG),
            (true, false) => Some(WATER_DRAG),
            (false, false) => None,
        }
    }
}

/// `Fluid.getDrag` of water and lava.
pub(crate) const WATER_DRAG: f32 = 0.8;
pub(crate) const LAVA_DRAG: f32 = 0.5;

/// `Entity.updateFluidInteraction` for an entity that is no player: the
/// fluid heights, and the currents' push when `pushed` (`isPushedByFluid`).
pub(crate) fn update(
    level: &Level,
    bounds: &Aabb,
    velocity: &mut DVec3,
    fast_lava: bool,
    pushed: bool,
) -> Heights {
    let region = bounds.deflate(0.001);
    let mut impulse = DVec3::ZERO;
    let mut heights = Heights::default();
    for kind in [FluidKind::Water, FluidKind::Lava] {
        let current = physics::fluid_current(level, &region, bounds.min.y, kind);
        match kind {
            FluidKind::Water => heights.water = current.height,
            FluidKind::Lava => heights.lava = current.height,
        }
        impulse += fluid_impulse(
            current.flow,
            current.count,
            flow_scale(kind, fast_lava),
            false,
        );
    }
    if pushed {
        *velocity += with_min_push(*velocity, impulse);
    }
    heights
}

/// `CurrentAccumulator.getImpulse`: a player's flow averaged over its cells, any other's normalised.
pub(crate) fn fluid_impulse(flow: DVec3, count: u32, scale: f64, player: bool) -> DVec3 {
    if count == 0 || flow.length_squared() < f64::from(1.0e-5_f32) {
        return DVec3::ZERO;
    }
    let direction = if player {
        flow * (1.0 / f64::from(count))
    } else {
        flow.normalize()
    };
    direction * scale
}

/// `applyCurrentsTo`'s floor on the summed `impulse`: at least [`MIN_PUSH`] while nearly still.
pub(crate) fn with_min_push(velocity: DVec3, impulse: DVec3) -> DVec3 {
    let length = impulse.length();
    let (x, z) = (velocity.x + impulse.x, velocity.z + impulse.z);
    if x * x + z * z < 9.0e-6 && length > f64::from(1.0e-5_f32) && length < MIN_PUSH {
        impulse.normalize() * MIN_PUSH
    } else {
        impulse
    }
}

/// `LavaFluid.getFlowScale` and `WaterFluid`'s.
pub(crate) fn flow_scale(kind: FluidKind, fast_lava: bool) -> f64 {
    match kind {
        FluidKind::Water => WATER_SCALE,
        FluidKind::Lava if fast_lava => FAST_LAVA_SCALE,
        FluidKind::Lava => LAVA_SCALE,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chunk::{Chunk, Section};
    use pumpkin_data::Block;

    #[test]
    fn flowing_water_pushes_a_still_boat_downstream_at_its_scale() {
        let mut level = Level::default();
        level.insert(Chunk::new(
            0,
            0,
            (0..24).map(|_| Section::empty()).collect(),
        ));
        let stone = Block::STONE.default_state.id.as_u16();
        let source = Block::WATER.default_state.id.as_u16();
        for x in 0..16 {
            for z in 0..16 {
                level.set_block([x, 60, z], stone, false);
            }
            level.set_block([x, 61, 4], source, false);
        }
        // Level 7 water, lower than the source to its north: flows south.
        let flowing = source + 7;
        for x in 0..16 {
            level.set_block([x, 61, 5], flowing, false);
        }
        let bounds = Aabb::at_feet(DVec3::new(8.0, 61.0, 5.5), 0.5, 0.5);
        let mut velocity = DVec3::ZERO;
        apply(&level, &bounds, &mut velocity, false);
        assert!(velocity.z > 0.0 && velocity.x.abs() < 1e-9, "{velocity}");
        assert!((velocity.length() - WATER_SCALE).abs() < 1e-9, "{velocity}");
    }
}
