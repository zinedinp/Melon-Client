//! What every living entity's renderer shares (vanilla `LivingEntityRenderer`).

use glam::{Mat4, Vec3};

use super::avatar_rotations::{Flight, spin_turn};
use crate::block_placement::Dir;
use melon_core::math::angle::Rotation;
use melon_core::math::wrap_degrees;
use miraculix::cast::Cast;

/// How a swimming body is laid down.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum SwimTurn {
    #[default]
    None,
    /// A player.
    Avatar {
        in_water: bool,
        visually_swimming: bool,
    },
    /// A drowned.
    Drowned { height: f32 },
}

/// `swimAmount`, 0 to 1 over about eleven ticks, and how it lays the body.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Swim {
    pub amount: f32,
    pub turn: SwimTurn,
}

impl Swim {
    /// `LivingEntity.updateSwimAmount`'s step, once a tick.
    #[must_use]
    pub fn step(amount: f32, swimming: bool) -> f32 {
        if swimming {
            (amount + 0.09).min(1.0)
        } else {
            (amount - 0.09).max(0.0)
        }
    }
}

/// `Pose.SLEEPING`: how a body lies in its bed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lying {
    /// `bedOrientation`; `None` when the bed is gone.
    pub bed: Option<Dir>,
    /// The eye height standing, which says how far the feet are from the pillow.
    pub eye_height: f32,
}

impl Lying {
    /// `LivingEntityRenderer.submit`'s move toward the foot of the bed.
    fn offset(self) -> Vec3 {
        let Some(bed) = self.bed else {
            return Vec3::ZERO;
        };
        let [x, _, z] = bed.step();
        Vec3::new(x.nearest_as::<f32>(), 0.0, z.nearest_as::<f32>()) * -(self.eye_height - 0.1)
    }

    /// `setupRotations` in bed, for a body otherwise turned by `body_rot`.
    fn turn(self, body_rot: f32, flip_degrees: f32) -> Mat4 {
        // `sleepDirectionToRotation`.
        let angle = match self.bed {
            Some(Dir::South) => 90.0,
            Some(Dir::North) => 270.0,
            Some(Dir::East) => 180.0,
            Some(Dir::West | Dir::Up | Dir::Down) => 0.0,
            None => body_rot + 180.0,
        };
        Mat4::rot_y_deg(angle) * Mat4::rot_z_deg(flip_degrees) * Mat4::rot_y_deg(270.0)
    }
}

/// `LivingEntityRenderState`, as far as Melon's models read it.
#[derive(Clone, Copy, Debug)]
pub struct LivingRenderState {
    /// Feet, in the world (or relative to a draw's origin).
    pub position: Vec3,
    /// `bodyRot`, Melon's yaw (0 faces north), degrees.
    pub body_rot: f32,
    /// The head's yaw relative to the body (`yRot`), degrees.
    pub y_rot: f32,
    /// The head's pitch (`xRot`), degrees.
    pub x_rot: f32,
    /// `walkAnimationPos` and `walkAnimationSpeed`.
    pub walk_position: f32,
    pub walk_speed: f32,
    /// `ageInTicks`.
    pub age_in_ticks: f32,
    /// `deathTime` with the partial tick, 0 while alive.
    pub death_time: f32,
    /// Hurt or dying: the red overlay.
    pub hurt: bool,
    pub baby: bool,
    /// `isPassenger`: sitting on a vehicle, legs bent and no walking.
    pub riding: bool,
    pub swim: Swim,
    /// Asleep in a bed.
    pub lying: Option<Lying>,
    /// Drawn upside down (`isUpsideDown`), turned over about this height.
    pub upside_down: Option<f32>,
    /// Gliding or in a riptide spin.
    pub flight: Flight,
    /// `scale`: the `scale` attribute the whole model grows by, about its
    /// feet.
    pub scale: f32,
}

impl Default for LivingRenderState {
    fn default() -> Self {
        Self {
            position: Vec3::ZERO,
            body_rot: 0.0,
            y_rot: 0.0,
            x_rot: 0.0,
            walk_position: 0.0,
            walk_speed: 0.0,
            age_in_ticks: 0.0,
            death_time: 0.0,
            hurt: false,
            baby: false,
            riding: false,
            swim: Swim::default(),
            lying: None,
            upside_down: None,
            flight: Flight::default(),
            scale: 1.0,
        }
    }
}

/// How a renderer places its model.
#[derive(Clone, Copy, Debug)]
pub struct Placement {
    pub scale: Vec3,
    pub flip_degrees: f32,
    /// `CatRenderer.setupRotations`: how far a cat lies on its side.
    pub lie_down: f32,
    /// `IronGolemRenderer.setupRotations`: degrees it rocks sideways.
    pub roll_degrees: f32,
    /// `SquidRenderer.setupRotations`, which replaces the body's turn.
    pub squid: Option<super::mobs::squid::Tilt>,
    /// A fish's wag, and its flop out of water.
    pub fish: Option<super::mobs::fish::Wobble>,
    /// Extra pitch after the body's turn (`FoxRenderer.setupRotations`).
    pub extra_pitch: f32,
    /// A move in the scaled model's space before its 1.501 drop (a
    /// sulfur cube's `vOffset`).
    pub offset: Vec3,
    /// `EnderDragonRenderer.submit`'s turn (degrees about Y, then X), in
    /// place of a living body's.
    pub dragon_turn: Option<(f32, f32)>,
}

impl Default for Placement {
    fn default() -> Self {
        Self {
            scale: Vec3::ONE,
            flip_degrees: 90.0,
            lie_down: 0.0,
            roll_degrees: 0.0,
            squid: None,
            fish: None,
            extra_pitch: 0.0,
            offset: Vec3::ZERO,
            dragon_turn: None,
        }
    }
}

/// `LivingEntityRenderer.submit`'s transform: `EntityRenderDispatcher`
#[must_use]
pub fn root_transform(state: &LivingRenderState, placement: Placement) -> Mat4 {
    if let Some((y_degrees, x_degrees)) = placement.dragon_turn {
        // Not a `LivingEntityRenderer`: no scale, body turn or death fall.
        return Mat4::from_translation(state.position)
            * Mat4::rot_y_deg(y_degrees)
            * Mat4::rot_x_deg(x_degrees)
            * Mat4::from_translation(Vec3::new(0.0, 0.0, 1.0))
            * Mat4::from_scale(Vec3::new(-1.0, -1.0, 1.0))
            * Mat4::from_translation(Vec3::new(0.0, -1.501, 0.0));
    }
    let bob = placement.fish.map_or(0.0, |fish| fish.bob);
    // `poseStack.scale(scale)` before `setupRotations`, which takes its
    // moves in the scaled space (`boundingBoxHeight / entityScale`).
    let scale = if state.scale > 0.0 { state.scale } else { 1.0 };
    let grow = Mat4::from_scale(Vec3::splat(scale));
    let (offset, body_turn) = match state.lying {
        Some(lying) => (lying.offset(), Mat4::IDENTITY),
        None => (Vec3::ZERO, Mat4::rot_y(-state.body_rot.to_radians())),
    };
    let mut m = Mat4::from_translation(state.position + offset + Vec3::new(0.0, bob, 0.0))
        * grow
        * body_turn;
    if let Some(tilt) = placement.squid {
        m = Mat4::from_translation(state.position + Vec3::new(0.0, tilt.lift(), 0.0))
            * grow
            * Mat4::rot_y(-state.body_rot.to_radians())
            * Mat4::rot_x_deg(tilt.x_degrees)
            * Mat4::rot_y_deg(tilt.z_degrees)
            * Mat4::from_translation(Vec3::new(0.0, tilt.drop(), 0.0));
    } else if state.death_time > 0.0 {
        let fall = ((state.death_time - 1.0) / 20.0 * 1.6)
            .max(0.0)
            .sqrt()
            .min(1.0);
        m *= Mat4::rot_z_deg(fall * placement.flip_degrees);
    } else if state.flight.spin_attack {
        m *= spin_turn(state.x_rot, state.age_in_ticks);
    } else if let Some(lying) = state.lying {
        m *= lying.turn(state.body_rot, placement.flip_degrees);
    } else if let Some(height) = state.upside_down {
        m *= Mat4::from_translation(Vec3::new(0.0, (height + 0.1) / scale, 0.0))
            * Mat4::rot_z_deg(180.0);
    }
    if let Some(fish) = placement.fish {
        m *= Mat4::rot_y_deg(fish.yaw);
        if let Some(flop) = fish.flop {
            m *= Mat4::from_translation(flop) * Mat4::rot_z_deg(90.0);
        }
    }
    if placement.roll_degrees != 0.0 {
        m *= Mat4::rot_z_deg(placement.roll_degrees);
    }
    if placement.lie_down > 0.0 {
        let a = placement.lie_down;
        m *= Mat4::from_translation(Vec3::new(0.4 * a, 0.15 * a, 0.1 * a))
            * Mat4::rot_z_deg(90.0 * a);
    }
    if let Some(glide) = state.flight.glide_turn(state.x_rot) {
        m *= glide;
    } else if state.swim.amount > 0.0 {
        m *= swim_rotation(state);
    }
    if placement.extra_pitch != 0.0 {
        m *= Mat4::rot_x_deg(placement.extra_pitch);
    }
    m * Mat4::from_scale(Vec3::new(-1.0, -1.0, 1.0) * placement.scale)
        * Mat4::from_translation(placement.offset + Vec3::new(0.0, -1.501, 0.0))
}

/// The rest of `setupRotations` for a swimmer, after the yaw.
fn swim_rotation(state: &LivingRenderState) -> Mat4 {
    let amount = state.swim.amount;
    match state.swim.turn {
        SwimTurn::None => Mat4::IDENTITY,
        SwimTurn::Avatar {
            in_water,
            visually_swimming,
        } => {
            let target = if in_water { -90.0 - state.x_rot } else { -90.0 };
            let tipped = Mat4::rot_x_deg(amount * target);
            if visually_swimming {
                tipped * Mat4::from_translation(Vec3::new(0.0, -1.0, 0.3))
            } else {
                tipped
            }
        }
        SwimTurn::Drowned { height } => {
            let middle = Vec3::new(0.0, height / 2.0, 0.0);
            let target = -10.0 - state.x_rot;
            Mat4::from_translation(middle)
                * Mat4::rot_x_deg(amount * target)
                * Mat4::from_translation(-middle)
        }
    }
}

/// `LivingEntity.tickHeadTurn`.
pub(crate) fn tick_head_turn(body: f32, target: f32, head: f32, max_head: f32) -> f32 {
    let mut body = body + wrap_degrees(target - body) * 0.3;
    let diff = wrap_degrees(head - body);
    if diff.abs() > max_head {
        body += diff - diff.signum() * max_head;
    }
    body
}

/// `Mth.rotateIfNecessary`.
pub(crate) fn rotate_if_necessary(current: f32, target: f32, max: f32) -> f32 {
    let diff = wrap_degrees(target - current);
    target - diff.clamp(-max, max)
}

/// `BodyRotationControl.clientTick`.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct BodyRotation {
    head_stable_time: i32,
    last_stable_head: f32,
}

impl BodyRotation {
    /// `Mob.getMaxHeadYRot`.
    pub(crate) const MAX_HEAD: f32 = 75.0;

    /// One tick; `body` and `head` are updated in place.
    pub(crate) fn tick(&mut self, moved: bool, yaw: f32, body: &mut f32, head: &mut f32) {
        if moved {
            *body = yaw;
            *head = rotate_if_necessary(*head, *body, Self::MAX_HEAD);
            self.last_stable_head = *head;
            self.head_stable_time = 0;
        } else if (*head - self.last_stable_head).abs() > 15.0 {
            self.head_stable_time = 0;
            self.last_stable_head = *head;
            *body = rotate_if_necessary(*body, *head, Self::MAX_HEAD);
        } else {
            self.head_stable_time += 1;
            if self.head_stable_time > 10 {
                let fraction =
                    ((self.head_stable_time - 10).nearest_as::<f32>() / 10.0).clamp(0.0, 1.0);
                *body = rotate_if_necessary(*body, *head, Self::MAX_HEAD * (1.0 - fraction));
            }
        }
    }
}

/// `Mth.rotLerp`: from `a` toward `b` the short way round.
pub(crate) fn rot_lerp(t: f32, a: f32, b: f32) -> f32 {
    a + t * wrap_degrees(b - a)
}

#[cfg(test)]
mod upside_down_tests {
    use super::*;

    /// Where the model's down (+Y, pixels) points in the world.
    fn model_down(state: &LivingRenderState) -> f32 {
        root_transform(state, Placement::default())
            .transform_vector3(Vec3::Y)
            .y
    }

    #[test]
    fn an_upside_down_body_stands_on_its_head_but_a_dying_one_falls_as_usual() {
        let upright = LivingRenderState::default();
        assert!(model_down(&upright) < 0.0);
        let flipped = LivingRenderState {
            upside_down: Some(1.8),
            ..Default::default()
        };
        assert!(model_down(&flipped) > 0.0);
        let lift = root_transform(&flipped, Placement::default())
            .transform_point3(Vec3::ZERO)
            .y
            - root_transform(&upright, Placement::default())
                .transform_point3(Vec3::ZERO)
                .y;
        assert!(lift.abs() > 0.5, "{lift}");
        let dying = LivingRenderState {
            upside_down: Some(1.8),
            death_time: 20.0,
            ..Default::default()
        };
        assert!(model_down(&dying).abs() < 0.2, "{}", model_down(&dying));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_body_stays_within_fifty_degrees_of_the_head() {
        let body = tick_head_turn(0.0, 0.0, 120.0, 50.0);
        assert!((body - 70.0).abs() < 1e-4, "{body}");
        let body = tick_head_turn(170.0, -170.0, -170.0, 50.0);
        assert!(body > 170.0, "{body}");
    }

    #[test]
    fn a_dead_entity_falls_on_its_side() {
        let state = LivingRenderState {
            death_time: 20.0,
            ..Default::default()
        };
        let m = root_transform(&state, Placement::default());
        let up = m.transform_vector3(Vec3::NEG_Y);
        assert!(up.y.abs() < 1e-4, "{up}");
    }

    #[test]
    fn a_sleeper_lies_on_its_back_with_the_head_on_the_pillow() {
        for bed in [Dir::North, Dir::South, Dir::West, Dir::East] {
            let state = LivingRenderState {
                body_rot: 33.0,
                lying: Some(Lying {
                    bed: Some(bed),
                    eye_height: 1.62,
                }),
                ..Default::default()
            };
            let m = root_transform(&state, Placement::default());
            let [x, _, z] = bed.step();
            let toward_pillow = Vec3::new(x.nearest_as::<f32>(), 0.0, z.nearest_as::<f32>());
            let up = m.transform_vector3(Vec3::NEG_Y);
            assert!((up - toward_pillow).length() < 1e-4, "{bed:?} {up}");
            let face = m.transform_vector3(Vec3::NEG_Z);
            assert!(face.y > 0.99, "{bed:?} {face}");
            // The feet are toward the foot of the bed, the head over its own block.
            let feet = m.transform_point3(Vec3::new(0.0, 1.501, 0.0));
            assert!((feet + toward_pillow * 1.52).length() < 1e-3, "{feet}");
        }
    }

    #[test]
    fn a_swimmer_lies_flat_with_the_head_forward() {
        let state = LivingRenderState {
            swim: Swim {
                amount: 1.0,
                turn: SwimTurn::Avatar {
                    in_water: false,
                    visually_swimming: false,
                },
            },
            ..Default::default()
        };
        let m = root_transform(&state, Placement::default());
        let up = m.transform_vector3(Vec3::NEG_Y);
        assert!(up.y.abs() < 1e-4 && up.z < -0.99, "{up}");
        let tilted = LivingRenderState {
            x_rot: 30.0,
            swim: Swim {
                amount: 1.0,
                turn: SwimTurn::Avatar {
                    in_water: true,
                    visually_swimming: true,
                },
            },
            ..Default::default()
        };
        let up = root_transform(&tilted, Placement::default()).transform_vector3(Vec3::NEG_Y);
        assert!(up.y < -0.4 && up.z < -0.8, "{up}");
    }

    #[test]
    fn the_swim_amount_takes_eleven_ticks() {
        let mut amount = 0.0;
        for _ in 0..11 {
            amount = Swim::step(amount, true);
        }
        assert!(amount > 0.98);
        assert_eq!(Swim::step(1.0, true), 1.0);
        assert_eq!(Swim::step(0.05, false), 0.0);
    }
}
