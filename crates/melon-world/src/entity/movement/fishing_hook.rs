//! A fishing bobber as vanilla's client runs `FishingHook.tick`: it flies, bobs on water and
//! follows what it hooked, while the server's positions pull it along a 3-step glide
//! (`LinearInterpolationHandler`). Event 31 reels the hooked entity in (`pullEntity`).

use glam::DVec3;

use melon_core::util::random::JavaRandom;
use miraculix::cast::Cast;

/// `FishingHook.GRAVITY`.
pub(crate) const GRAVITY: f64 = 0.03;
/// `FishingHook.handleEntityEvent`'s reel-in.
pub const EVENT_REEL_IN: u8 = 31;
/// `FishingHook.tick`: ticks on the ground before it is gone.
const MAX_GROUND_LIFE: i32 = 1200;
/// `LinearInterpolationHandler.DEFAULT_INTERPOLATION_STEPS`.
const LERP_STEPS: u32 = 3;
/// `FishingHook.tick`'s `inertia`.
const INERTIA: f64 = 0.92;

/// `FishingHook.FishHookState`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum HookState {
    #[default]
    Flying,
    HookedInEntity,
    Bobbing,
}

/// `PositionAndRotation`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Placed {
    pub pos: DVec3,
    pub yaw: f32,
    pub pitch: f32,
}

/// `LinearInterpolationHandler` as `AbstractInterpolationHandler` drives it.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct LinearLerp {
    target: Placed,
    remaining: u32,
    /// `lastPositionAndRotation`.
    last: Placed,
}

impl LinearLerp {
    /// `target`, while it runs.
    pub(crate) fn target(&self) -> Option<Placed> {
        (self.remaining > 0).then_some(self.target)
    }

    pub(crate) fn cancel(&mut self) {
        self.remaining = 0;
    }

    /// `interpolateTo` from where the entity is now.
    pub(crate) fn interpolate_to(&mut self, now: Placed, end: Placed) {
        if self.target() == Some(end) {
            return;
        }
        self.target = end;
        self.remaining = LERP_STEPS;
        self.last = now;
    }

    /// `adjustInterpolationPosition`: the target moves by `delta` where the box fits.
    fn adjust(&mut self, delta: DVec3, fits: &impl Fn(DVec3) -> bool) {
        let moved = self.target.pos + delta;
        if fits(moved) {
            self.target.pos = moved;
        }
    }

    /// `applyPredictedMovement`: the entity moved itself by `delta`.
    pub(crate) fn apply_predicted(&mut self, delta: DVec3, fits: &impl Fn(DVec3) -> bool) {
        self.adjust(delta, fits);
        self.last.pos += delta;
    }

    /// `interpolate`, in `commonTick`: where the entity at `now` is after this tick's step.
    pub(crate) fn interpolate(&mut self, now: Placed, fits: &impl Fn(DVec3) -> bool) -> Placed {
        if self.remaining == 0 {
            return now;
        }
        let delta = now.pos - self.last.pos;
        if delta.length_squared() > f64::from(1.0e-5_f32) {
            self.adjust(delta, fits);
        }
        self.target.yaw += now.yaw - self.last.yaw;
        self.target.pitch += now.pitch - self.last.pitch;
        let alpha = 1.0 / f64::from(self.remaining);
        let alpha_f = 1.0 / self.remaining.nearest_as::<f32>();
        let next = Placed {
            pos: now.pos.lerp(self.target.pos, alpha),
            yaw: crate::entity::living::rot_lerp(alpha_f, now.yaw, self.target.yaw),
            pitch: now.pitch + alpha_f * (self.target.pitch - now.pitch),
        };
        self.remaining -= 1;
        self.last = next;
        next
    }
}

/// `FishingHook`'s client state.
#[derive(Clone, Debug)]
pub struct FishingHook {
    /// `getOwner`, by id: the player who cast it.
    pub(crate) owner: i32,
    pub(crate) state: HookState,
    /// `hookedIn`, by id (`DATA_HOOKED_ENTITY` less one).
    pub(crate) hooked: Option<i32>,
    /// `biting` (`DATA_BITING`).
    biting: bool,
    life: i32,
    /// `synchronizedRandom`.
    synchronized: JavaRandom,
    pub(crate) lerp: LinearLerp,
    /// `Projectile.leftOwner`: it has flown clear of its owner's vehicle graph.
    pub(crate) left_owner: bool,
    /// `Entity.stuckSpeedMultiplier`, used up by the next move.
    pub(crate) stuck: DVec3,
}

impl FishingHook {
    /// `recreateFromPacket`: the owner is the spawn data.
    pub(crate) fn new(owner: i32) -> Self {
        Self {
            owner,
            state: HookState::Flying,
            hooked: None,
            biting: false,
            life: 0,
            synchronized: JavaRandom::new(0),
            lerp: LinearLerp::default(),
            left_owner: false,
            stuck: DVec3::ZERO,
        }
    }
}

/// What one tick of the bobber reads and writes of the entity.
pub(crate) struct HookBody<'a> {
    pub pos: DVec3,
    pub velocity: DVec3,
    pub on_ground: bool,
    /// The water height in its block (`FluidState.getHeight`), 0 for none.
    pub liquid_height: f32,
    /// Where its hooked entity is (`getX`, `getY(0.8)`, `getZ`), `None` once that is gone.
    pub hooked_at: Option<DVec3>,
    /// `Entity.random`.
    pub random: &'a mut JavaRandom,
    /// `getUUID().getLeastSignificantBits() ^ level().getGameTime()`.
    pub seed: i64,
}

/// What the tick asks of the entity after its state steps.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum HookStep {
    /// `discard`.
    Discard,
    /// The tick ends early.
    Done,
    /// It stays where `setPos` put it.
    Placed,
    /// `move(MoverType.SELF, deltaMovement)` and the rest of the tick follow.
    Move,
}

impl FishingHook {
    /// `onSyncedDataUpdated(DATA_HOOKED_ENTITY)`.
    pub(crate) fn set_hooked(&mut self, id_plus_one: i32) {
        self.hooked = (id_plus_one > 0).then(|| id_plus_one - 1);
    }

    /// `onSyncedDataUpdated(DATA_BITING)`: a bite dips it.
    pub(crate) fn set_biting(&mut self, biting: bool, velocity: &mut DVec3) {
        self.biting = biting;
        if biting {
            let r = self.synchronized.next_float() * (1.0 - 0.6) + 0.6;
            velocity.y = f64::from(-0.4 * r);
        }
    }

    /// `FishingHook.tick` on the client, up to the move; `pos` changes only when hooked.
    pub(crate) fn tick(&mut self, body: &mut HookBody<'_>) -> HookStep {
        if body.on_ground {
            self.life += 1;
            if self.life >= MAX_GROUND_LIFE {
                return HookStep::Discard;
            }
        } else {
            self.life = 0;
        }
        let in_water = body.liquid_height > 0.0;
        match self.state {
            HookState::Flying => {
                if self.hooked.is_some() {
                    body.velocity = DVec3::ZERO;
                    self.state = HookState::HookedInEntity;
                    return HookStep::Done;
                }
                if in_water {
                    body.velocity *= DVec3::new(0.3, 0.2, 0.3);
                    self.state = HookState::Bobbing;
                    return HookStep::Done;
                }
            }
            HookState::HookedInEntity => {
                if self.hooked.is_some() {
                    if let Some(at) = body.hooked_at {
                        body.pos = at;
                        return HookStep::Placed;
                    }
                    self.hooked = None;
                    self.state = HookState::Flying;
                }
                return HookStep::Done;
            }
            HookState::Bobbing => self.bob(body, in_water),
        }
        HookStep::Move
    }

    /// `FishingHook.tick`'s `BOBBING` buoyancy and the bite's jitter.
    fn bob(&mut self, body: &mut HookBody<'_>, in_water: bool) {
        let movement = body.velocity;
        let block_y = body.pos.y.floor();
        let mut force = body.pos.y + movement.y - block_y - f64::from(body.liquid_height);
        if force.abs() < 0.01 {
            force += force.signum() * 0.1;
        }
        body.velocity = DVec3::new(
            movement.x * 0.9,
            movement.y - force * f64::from(body.random.next_float()) * 0.2,
            movement.z * 0.9,
        );
        if in_water && self.biting {
            self.synchronized.set_seed(body.seed);
            let jitter = self.synchronized.next_float() * self.synchronized.next_float();
            body.velocity.y += -0.1 * f64::from(jitter);
        }
    }

    /// Whether gravity pulls it this tick: out of water, off the ground, hooking nothing.
    pub(crate) fn falls(&self, in_water: bool, on_ground: bool) -> bool {
        !in_water && !on_ground && self.hooked.is_none()
    }

    /// The end of `FishingHook.tick` after the move: a flying bobber that hit stops, then the
    /// inertia.
    pub(crate) fn after_move(&self, velocity: DVec3, on_ground: bool, horizontal: bool) -> DVec3 {
        let velocity = if self.state == HookState::Flying && (on_ground || horizontal) {
            DVec3::ZERO
        } else {
            velocity
        };
        velocity * INERTIA
    }
}

/// `FishingHook.pullEntity`: what reeling in adds to the hooked entity's movement.
#[must_use]
pub fn pull(owner: DVec3, hook: DVec3) -> DVec3 {
    (owner - hook) * 0.1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reel_in_pulls_a_tenth_of_the_way_to_the_owner() {
        let pulled = pull(DVec3::new(10.0, 64.0, 0.0), DVec3::new(0.0, 62.0, 0.0));
        assert!(pulled.abs_diff_eq(DVec3::new(1.0, 0.2, 0.0), 1e-12));
    }

    #[test]
    fn a_bite_dips_the_bobber_by_the_synchronized_random() {
        let mut hook = FishingHook::new(0);
        let mut velocity = DVec3::ZERO;
        hook.set_biting(true, &mut velocity);
        let expected = -0.4 * (JavaRandom::new(0).next_float() * 0.4 + 0.6);
        assert!((velocity.y - f64::from(expected)).abs() < 1e-9);
    }

    #[test]
    fn the_glide_takes_three_steps_and_follows_the_bobbers_own_move() {
        let mut lerp = LinearLerp::default();
        let fits = |_: DVec3| true;
        let start = Placed::default();
        lerp.interpolate_to(
            start,
            Placed {
                pos: DVec3::new(3.0, 0.0, 0.0),
                ..start
            },
        );
        lerp.apply_predicted(DVec3::new(0.0, -1.0, 0.0), &fits);
        let mut now = Placed {
            pos: DVec3::new(0.0, -1.0, 0.0),
            ..start
        };
        for _ in 0..3 {
            now = lerp.interpolate(now, &fits);
        }
        assert!(now.pos.abs_diff_eq(DVec3::new(3.0, -1.0, 0.0), 1e-9));
        assert!(lerp.target().is_none());
    }
}
