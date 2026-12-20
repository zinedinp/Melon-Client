//! `AbstractBoat`: a boat the local player steers, as the client runs it.

use glam::{DVec3, IVec3};

use super::block_effects::Feeler;
use super::{Body, Surroundings, block_effects, currents, mover};
use crate::fluid::{self, FluidKind};
use crate::inside_blocks::{Movement, Movements};
use crate::level::Level;
use crate::physics::{self, Aabb};
use melon_core::bits::Bits;
use melon_core::math::angle::{DEG_TO_RAD, cos, sin};
use miraculix::cast::Cast;

/// `AbstractBoat.getDefaultGravity`.
const GRAVITY: f64 = 0.04;

/// `AbstractBoat.Status`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    InWater,
    UnderWater,
    UnderFlowingWater,
    OnLand,
    InAir,
}

melon_core::bits! {
    /// [`BoatInput`]'s on/off fields.
    pub enum BoatKey {
        Left,
        Right,
        Up,
        Down,
    }
}

/// The keys that steer it (`AbstractBoat.setInput`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BoatInput {
    /// The [`BoatKey`]s that are on.
    pub keys: Bits<BoatKey>,
}

impl BoatInput {
    /// `controlBoat`'s paddle state.
    #[must_use]
    pub fn paddles(self) -> (bool, bool) {
        (
            self.keys.on(BoatKey::Right) && !self.keys.on(BoatKey::Left)
                || self.keys.on(BoatKey::Up),
            self.keys.on(BoatKey::Left) && !self.keys.on(BoatKey::Right)
                || self.keys.on(BoatKey::Up),
        )
    }
}

/// What the boat keeps from tick to tick.
#[derive(Clone, Debug)]
pub(crate) struct BoatSim {
    pub status: Status,
    old_status: Status,
    water_level: f64,
    land_friction: f32,
    last_yd: f64,
    delta_rotation: f32,
    /// `stuckSpeedMultiplier`, for the next move.
    stuck: DVec3,
    /// `inputLeft` and the rest: `LocalPlayer.rideTick` sets them after the
    /// boat moved, so a tick steers with the keys of the one before.
    input: BoatInput,
    /// `DATA_ID_PADDLE_LEFT`/`RIGHT` as `controlBoat` sets them: what
    /// `ServerboundPaddleBoatPacket` reports.
    pub paddles: (bool, bool),
}

/// The water in a block: its height, and whether it is a source.
fn water_at(level: &Level, x: i32, y: i32, z: i32) -> Option<(f32, bool)> {
    let state = fluid::fluid_of(physics::block_at(level, x, y, z))
        .filter(|f| f.kind == FluidKind::Water)?;
    let height = physics::fluid_height(level, IVec3::new(x, y, z), FluidKind::Water)?;
    Some((height, state.amount == 8 && !state.falling))
}

impl BoatSim {
    /// A boat the player takes over. Vanilla works out its status every
    /// tick, steered or not: the last one is where it is now.
    /// It steers first with `input`, the keys it last had (they stay on the boat).
    pub(crate) fn new(level: &Level, body: &Body, input: BoatInput) -> Self {
        let mut sim = Self {
            status: Status::InAir,
            old_status: Status::InAir,
            water_level: 0.0,
            land_friction: 0.0,
            last_yd: 0.0,
            delta_rotation: 0.0,
            stuck: DVec3::ZERO,
            input,
            paddles: (false, false),
        };
        sim.status = sim.status_of(level, body);
        sim.old_status = sim.status;
        sim
    }

    /// `AbstractBoat.tick`'s authoritative half: currents, float, steer
    /// with last tick's keys, move, then the blocks it is in (twice, as
    /// vanilla runs `applyEffectsFromBlocks` twice). Returns how many
    /// bubble column tops it passed (`onAboveBubbleColumn`).
    pub(crate) fn tick(&mut self, world: &Surroundings, body: &mut Body) -> u32 {
        let old = body.pos;
        self.old_status = self.status;
        self.status = self.status_of(world.level, body);
        currents::apply(
            world.level,
            &body.bounds(),
            &mut body.velocity,
            world.fast_lava,
        );
        self.float(world.level, body);
        self.steer(body);
        let mut movements = Movements::default();
        mover::move_self(
            world,
            body,
            &mut self.stuck,
            &mut movements,
            mover::Rules::boat(GRAVITY),
        );
        let moves = movements.take_final(old, body.pos);
        let mut above =
            block_effects::apply(world.level, body, &mut self.stuck, &moves, Feeler::Boat);
        // `AbstractBoat.checkFallDamage`, from the first pass only.
        self.last_yd = body.velocity.y;
        let last = [Movement {
            from: old,
            to: body.pos,
            asked: None,
        }];
        above += block_effects::apply(world.level, body, &mut self.stuck, &last, Feeler::Boat);
        above
    }

    /// `AbstractBoat.setInput`: the keys the next tick steers with.
    pub(crate) fn set_input(&mut self, input: BoatInput) {
        self.input = input;
    }

    /// `deltaRotation`: how fast it turns, which turns its rider too.
    pub(crate) fn delta_rotation(&self) -> f32 {
        self.delta_rotation
    }

    /// `AbstractBoat.getStatus`.
    fn status_of(&mut self, level: &Level, body: &Body) -> Status {
        let bounds = body.bounds();
        if let Some(under) = under_water(level, &bounds) {
            self.water_level = bounds.max.y;
            return under;
        }
        if self.check_in_water(level, &bounds) {
            return Status::InWater;
        }
        let friction = ground_friction(level, &bounds);
        if friction > 0.0 {
            self.land_friction = friction;
            Status::OnLand
        } else {
            Status::InAir
        }
    }

    /// `checkInWater`.
    fn check_in_water(&mut self, level: &Level, bounds: &Aabb) -> bool {
        let (x0, x1) = (
            bounds.min.x.floor().saturating_as::<i32>(),
            bounds.max.x.ceil().saturating_as::<i32>(),
        );
        let (y0, y1) = (
            bounds.min.y.floor().saturating_as::<i32>(),
            (bounds.min.y + 0.001).ceil().saturating_as::<i32>(),
        );
        let (z0, z1) = (
            bounds.min.z.floor().saturating_as::<i32>(),
            bounds.max.z.ceil().saturating_as::<i32>(),
        );
        let mut in_water = false;
        self.water_level = -f64::MAX;
        for x in x0..x1 {
            for y in y0..y1 {
                for z in z0..z1 {
                    if let Some((height, _)) = water_at(level, x, y, z) {
                        let top = f64::from(y.nearest_as::<f32>() + height);
                        self.water_level = self.water_level.max(top);
                        in_water |= bounds.min.y < top;
                    }
                }
            }
        }
        in_water
    }

    /// `getWaterLevelAbove`: the surface above the boat's top.
    fn water_level_above(&self, level: &Level, bounds: &Aabb) -> f64 {
        let (x0, x1) = (
            bounds.min.x.floor().saturating_as::<i32>(),
            bounds.max.x.ceil().saturating_as::<i32>(),
        );
        let y0 = bounds.max.y.floor().saturating_as::<i32>();
        let y1 = (bounds.max.y - self.last_yd).ceil().saturating_as::<i32>();
        let (z0, z1) = (
            bounds.min.z.floor().saturating_as::<i32>(),
            bounds.max.z.ceil().saturating_as::<i32>(),
        );
        for y in y0..y1 {
            let mut height = 0.0_f32;
            let mut full = false;
            'column: for x in x0..x1 {
                for z in z0..z1 {
                    if let Some((h, _)) = water_at(level, x, y, z) {
                        height = height.max(h);
                    }
                    if height >= 1.0 {
                        full = true;
                        break 'column;
                    }
                }
            }
            if !full {
                return f64::from(y.nearest_as::<f32>() + height);
            }
        }
        f64::from(y1) + 1.0
    }

    /// `floatBoat`: gravity, buoyancy and the drag of whatever it is in.
    fn float(&mut self, level: &Level, body: &mut Body) {
        let mut v_speed = -body.gravity(GRAVITY);
        let mut buoyancy = 0.0;
        let inv_friction: f32;
        let landed_in_water = self.old_status == Status::InAir
            && self.status != Status::InAir
            && self.status != Status::OnLand;
        if landed_in_water {
            // `getY(1.0)`: the top of the box.
            self.water_level = body.pos.y + body.height;
            let target = self.water_level_above(level, &body.bounds()) - body.height + 0.101;
            let moved = body
                .bounds()
                .offset(DVec3::new(0.0, target - body.pos.y, 0.0));
            if physics::no_collision(level, &moved) {
                body.pos.y = target;
                body.velocity.y = 0.0;
                self.last_yd = 0.0;
            }
            self.status = Status::InWater;
            return;
        }
        match self.status {
            Status::InWater => {
                buoyancy = (self.water_level - body.pos.y) / body.height;
                inv_friction = 0.9;
            }
            Status::UnderFlowingWater => {
                v_speed = -7.0e-4;
                inv_friction = 0.9;
            }
            Status::UnderWater => {
                buoyancy = f64::from(0.01_f32);
                inv_friction = 0.45;
            }
            Status::InAir => inv_friction = 0.9,
            Status::OnLand => {
                inv_friction = self.land_friction;
                self.land_friction /= 2.0;
            }
        }
        let drag = f64::from(inv_friction);
        let v = body.velocity;
        body.velocity = DVec3::new(v.x * drag, v.y + v_speed, v.z * drag);
        self.delta_rotation *= inv_friction;
        if buoyancy > 0.0 {
            body.velocity.y = (body.velocity.y + buoyancy * (GRAVITY / 0.65)) * 0.75;
        }
    }

    /// `controlBoat`: the turn, and the push along where it faces.
    fn steer(&mut self, body: &mut Body) {
        let keys = self.input.keys;
        let mut acceleration = 0.0_f32;
        if keys.on(BoatKey::Left) {
            self.delta_rotation -= 1.0;
        }
        if keys.on(BoatKey::Right) {
            self.delta_rotation += 1.0;
        }
        if keys.on(BoatKey::Right) != keys.on(BoatKey::Left)
            && !keys.on(BoatKey::Up)
            && !keys.on(BoatKey::Down)
        {
            acceleration += 0.005;
        }
        body.yaw += self.delta_rotation;
        if keys.on(BoatKey::Up) {
            acceleration += 0.04;
        }
        if keys.on(BoatKey::Down) {
            acceleration -= 0.005;
        }
        body.velocity += DVec3::new(
            f64::from(sin(-body.yaw * DEG_TO_RAD) * acceleration),
            0.0,
            f64::from(cos(body.yaw * DEG_TO_RAD) * acceleration),
        );
        self.paddles = self.input.paddles();
    }
}

/// `isUnderwater`.
fn under_water(level: &Level, bounds: &Aabb) -> Option<Status> {
    let top = bounds.max.y + 0.001;
    let (x0, x1) = (
        bounds.min.x.floor().saturating_as::<i32>(),
        bounds.max.x.ceil().saturating_as::<i32>(),
    );
    let (y0, y1) = (
        bounds.max.y.floor().saturating_as::<i32>(),
        top.ceil().saturating_as::<i32>(),
    );
    let (z0, z1) = (
        bounds.min.z.floor().saturating_as::<i32>(),
        bounds.max.z.ceil().saturating_as::<i32>(),
    );
    let mut under = false;
    for x in x0..x1 {
        for y in y0..y1 {
            for z in z0..z1 {
                if let Some((height, source)) = water_at(level, x, y, z)
                    && top < f64::from(y.nearest_as::<f32>() + height)
                {
                    if !source {
                        return Some(Status::UnderFlowingWater);
                    }
                    under = true;
                }
            }
        }
    }
    under.then_some(Status::UnderWater)
}

/// `getGroundFriction`.
fn ground_friction(level: &Level, bounds: &Aabb) -> f32 {
    let underside = Aabb {
        min: bounds.min,
        max: DVec3::new(bounds.max.x, bounds.min.y, bounds.max.z),
    };
    let probe = Aabb {
        min: DVec3::new(bounds.min.x, bounds.min.y - 0.001, bounds.min.z),
        max: underside.max,
    };
    let (x0, x1) = (
        probe.min.x.floor().saturating_as::<i32>() - 1,
        probe.max.x.ceil().saturating_as::<i32>() + 1,
    );
    let (y0, y1) = (
        probe.min.y.floor().saturating_as::<i32>() - 1,
        probe.max.y.ceil().saturating_as::<i32>() + 1,
    );
    let (z0, z1) = (
        probe.min.z.floor().saturating_as::<i32>() - 1,
        probe.max.z.ceil().saturating_as::<i32>() + 1,
    );
    let mut friction = 0.0;
    let mut count = 0;
    for x in x0..x1 {
        for z in z0..z1 {
            let edges = i32::from(x == x0 || x == x1 - 1) + i32::from(z == z0 || z == z1 - 1);
            if edges == 2 {
                continue;
            }
            for y in y0..y1 {
                if edges > 0 && (y == y0 || y == y1 - 1) {
                    continue;
                }
                let state = physics::block_at(level, x, y, z);
                let block = pumpkin_data::Block::from_state_id(
                    pumpkin_data::BlockStateId::new_or_air(state),
                );
                if block.id == pumpkin_data::Block::LILY_PAD.id {
                    continue;
                }
                if physics::block_shapes(level, (x, y, z)).any(|shape| shape.intersects(&probe)) {
                    friction += block.slipperiness;
                    count += 1;
                }
            }
        }
    }
    if count == 0 {
        0.0
    } else {
        friction / count.nearest_as::<f32>()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chunk::{Chunk, Section};
    use pumpkin_data::Block;

    /// A lake: water from `y = 61` to `63` over a stone floor at 60.
    fn lake() -> Level {
        let mut level = Level::default();
        level.insert(Chunk::new(
            0,
            0,
            (0..24).map(|_| Section::empty()).collect(),
        ));
        let stone = Block::STONE.default_state.id.as_u16();
        let water = Block::WATER.default_state.id.as_u16();
        for x in 0..16 {
            for z in 0..16 {
                level.set_block([x, 60, z], stone, false);
                for y in 61..=63 {
                    level.set_block([x, y, z], water, false);
                }
            }
        }
        level
    }

    fn body(y: f64) -> Body {
        Body {
            pos: DVec3::new(8.0, y, 8.0),
            yaw: 0.0,
            width: 1.375,
            height: 0.5625,
            velocity: DVec3::ZERO,
            on_ground: false,
            no_gravity: false,
            support: physics::Support::default(),
        }
    }

    fn world(level: &Level) -> Surroundings<'_> {
        Surroundings {
            level,
            colliders: &[],
            fast_lava: false,
            min_y: -64,
            game_time: 0,
        }
    }

    fn run(level: &Level, body: &mut Body, input: BoatInput, ticks: usize) -> BoatSim {
        let mut sim = BoatSim::new(level, body, BoatInput::default());
        for _ in 0..ticks {
            sim.tick(&world(level), body);
            sim.set_input(input);
        }
        sim
    }

    #[test]
    fn a_boat_dropped_on_the_water_floats_at_its_surface() {
        let level = lake();
        let mut boat = body(66.0);
        let sim = run(&level, &mut boat, BoatInput::default(), 200);
        assert!(matches!(sim.status, Status::InWater | Status::UnderWater));
        assert!(boat.pos.y > 62.0 && boat.pos.y < 65.0, "{boat:?}");
        assert!(boat.velocity.y.abs() < 0.05, "{boat:?}");
    }

    #[test]
    fn a_tick_steers_with_the_keys_of_the_tick_before() {
        let level = lake();
        let mut boat = body(63.5);
        let ahead = BoatInput {
            keys: Bits::of(&[BoatKey::Up]),
        };
        let mut sim = BoatSim::new(&level, &boat, BoatInput::default());
        sim.set_input(BoatInput::default());
        sim.tick(&world(&level), &mut boat);
        sim.set_input(ahead);
        assert!(boat.velocity.z.abs() < 1e-9, "no key yet: {boat:?}");
        assert_eq!(sim.paddles, (false, false));
        sim.tick(&world(&level), &mut boat);
        assert!(boat.velocity.z > 0.03, "{boat:?}");
        assert_eq!(sim.paddles, (true, true));
    }

    #[test]
    fn taking_over_a_floating_boat_does_not_snap_it_as_if_it_landed() {
        let level = lake();
        let mut boat = body(66.0);
        run(&level, &mut boat, BoatInput::default(), 200);
        let floating = boat.pos.y;
        let mut taken = boat;
        let mut sim = BoatSim::new(&level, &taken, BoatInput::default());
        sim.tick(&world(&level), &mut taken);
        assert!(
            (taken.pos.y - floating).abs() < 0.005,
            "{floating} -> {taken:?}"
        );
    }

    #[test]
    fn paddling_forward_moves_it_along_where_it_faces() {
        let level = lake();
        let mut boat = body(63.5);
        let ahead = BoatInput {
            keys: Bits::of(&[BoatKey::Up]),
        };
        run(&level, &mut boat, ahead, 40);
        assert!(boat.pos.z > 8.0 + 3.0, "{boat:?}");
        assert!((boat.pos.x - 8.0).abs() < 0.01, "{boat:?}");
    }

    #[test]
    fn turning_right_turns_the_yaw_up_and_drifts_the_boat() {
        let level = lake();
        let mut boat = body(63.5);
        let right = BoatInput {
            keys: Bits::of(&[BoatKey::Right]),
        };
        run(&level, &mut boat, right, 20);
        assert!(boat.yaw > 10.0, "{boat:?}");
    }

    #[test]
    fn a_wall_stops_the_boat_and_its_speed() {
        let mut level = lake();
        let stone = Block::STONE.default_state.id.as_u16();
        for y in 61..=66 {
            for x in 0..16 {
                level.set_block([x, y, 11], stone, false);
            }
        }
        let mut boat = body(63.5);
        let ahead = BoatInput {
            keys: Bits::of(&[BoatKey::Up]),
        };
        run(&level, &mut boat, ahead, 80);
        assert!(boat.pos.z + 1.375 / 2.0 <= 11.0 + 1.0e-6, "{boat:?}");
        assert!(boat.velocity.z.abs() < 0.05, "{boat:?}");
    }

    #[test]
    fn paddles_move_for_a_turn_or_for_ahead() {
        let key = |left, right, up| BoatInput {
            keys: Bits::NONE
                .with(BoatKey::Left, left)
                .with(BoatKey::Right, right)
                .with(BoatKey::Up, up)
                .with(BoatKey::Down, false),
        };
        assert_eq!(key(false, false, false).paddles(), (false, false));
        assert_eq!(key(false, true, false).paddles(), (true, false));
        assert_eq!(key(true, false, false).paddles(), (false, true));
        assert_eq!(key(false, false, true).paddles(), (true, true));
    }
}
