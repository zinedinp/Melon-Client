//! The tracker's side of a fishing bobber (`FishingHook`'s client tick, its glide and the
//! reel-in) and of a kinetic weapon's hit (`LivingEntity.onKineticHit`).

use super::{Aabb, ClientEntity, DVec3, EntityKind, EntityMark, Level, Placement, physics};
use crate::border::WorldBorder;
use crate::entity::avatar_rotations::FlightClock;
use crate::entity::cape::AvatarBack;
use crate::entity::movement::fishing_hook::{
    self, FishingHook, HookBody, HookState, HookStep, Placed,
};
use crate::entity::movement::{Body, block_effects};
use crate::entity::wire::DataValue;
use crate::fluid::FluidKind;
use crate::inside_blocks::{self, Movement, Movements};
use crate::player::hands::kinetic_sound;
use miraculix::cast::Cast;
use pumpkin_data::sound::SoundCategory;
use pumpkin_data::tracked_data::fishing_hook as data;

/// `KineticWeapon.HIT_FEEDBACK_TICKS`: the least ticks between two hits' feedback.
const HIT_FEEDBACK_TICKS: i64 = 10;
/// `Rabbit.Variant.EVIL`'s id, the killer bunny that sounds hostile.
const RABBIT_EVIL: i32 = 99;

/// The local player as a bobber reads it.
#[derive(Clone, Copy, Debug)]
pub struct OwnBody {
    pub id: i32,
    pub feet: DVec3,
    pub height: f64,
    /// `getBoundingBox`.
    pub bounds: Aabb,
    /// `canBeHitByProjectile`: alive and no spectator.
    pub hittable: bool,
}

/// A kinetic hit's local sound (`KineticWeapon.makeLocalHitSound`), where its entity is.
#[derive(Clone, Debug, PartialEq)]
pub struct KineticHit {
    pub at: DVec3,
    pub sound: String,
    /// The entity's `getSoundSource`.
    pub source: SoundCategory,
}

/// What an entity keeps of the items used on or by it.
#[derive(Clone, Default)]
pub(super) struct Gear {
    /// A fishing bobber's own simulation (`FishingHook`).
    pub hook: Option<Box<FishingHook>>,
    /// The game time it last felt a kinetic hit at (`lastKineticHitFeedbackTime`).
    pub kinetic_hit: Option<i64>,
    /// Game ticks since that hit, as of the last tick.
    pub kinetic_since: i64,
    /// Its elytra glide's ticks and the movement it rolls by, for an avatar's pose.
    pub flight: FlightClock,
    /// What turns its wings and an avatar's cape.
    pub back: AvatarBack,
}

impl Gear {
    /// A bobber's gear knows its owner from the spawn data.
    pub(super) fn new(kind: EntityKind, data: i32) -> Self {
        Self {
            hook: (kind == EntityKind::FishingBobber).then(|| Box::new(FishingHook::new(data))),
            ..Self::default()
        }
    }
}

/// What a bobber's tick reads of the world beyond its own entity.
pub(super) struct HookWorld<'a> {
    level: &'a Level,
    border: &'a WorldBorder,
    hooked_at: Option<DVec3>,
    game_time: i64,
    /// Its owner's root vehicle and every passenger's box (`getSelfAndPassengers`).
    owner_graph: Vec<Aabb>,
    targets: Vec<Target>,
}

/// An entity a flying bobber may hit (`FishingHook.canHitEntity`).
#[derive(Clone, Copy)]
struct Target {
    bounds: Aabb,
    /// In its owner's entity graph and no item: hit only once it has `leftOwner`.
    owner_side: bool,
}

fn placed(p: Placement) -> Placed {
    Placed {
        pos: p.pos,
        yaw: p.yaw,
        pitch: p.pitch,
    }
}

impl ClientEntity {
    /// A fishing bobber's player (`Projectile.getOwner`, the spawn data).
    #[must_use]
    pub fn owner(&self) -> Option<i32> {
        self.gear.hook.as_ref().map(|hook| hook.owner)
    }

    /// `onSyncedDataUpdated` of a bobber's `DATA_HOOKED_ENTITY` and `DATA_BITING`.
    pub(super) fn apply_hook_value(&mut self, index: u8, value: &DataValue) -> bool {
        let Some(hook) = &mut self.gear.hook else {
            return false;
        };
        if index == data::DATA_HOOKED_ENTITY.id.0 {
            hook.set_hooked(value.int().unwrap_or(0));
            true
        } else if index == data::DATA_BITING.id.0 {
            hook.set_biting(value.bool().unwrap_or(false), &mut self.velocity);
            true
        } else {
            false
        }
    }

    /// The end of a bobber's glide, while it runs.
    pub(super) fn hook_target(&self) -> Option<Placement> {
        let target = self.gear.hook.as_ref()?.lerp.target()?;
        Some(Placement {
            pos: target.pos,
            yaw: target.yaw,
            pitch: target.pitch,
        })
    }

    /// `LinearInterpolationHandler.interpolateTo` for a bobber.
    pub(super) fn hook_interpolate_to(&mut self, end: Placement) {
        let now = placed(self.placement());
        if let Some(hook) = &mut self.gear.hook {
            hook.lerp.interpolate_to(now, placed(end));
        }
    }

    /// `getTicksSinceLastKineticHitFeedback`, on the game time.
    #[must_use]
    pub fn kinetic_feedback(&self, partial: f32) -> f32 {
        self.gear.kinetic_hit.map_or(0.0, |_| {
            self.gear.kinetic_since.nearest_as::<f32>() + partial
        })
    }

    /// `Entity.getSoundSource`.
    #[must_use]
    pub fn sound_source(&self) -> SoundCategory {
        match self.kind {
            EntityKind::Player => SoundCategory::Players,
            EntityKind::Rabbit if self.appearance.rabbit_variant == RABBIT_EVIL => {
                SoundCategory::Hostile
            }
            _ => self.ty.sound_source,
        }
    }

    /// The water height in the bobber's block (`FluidState.getHeight`), 0 for none.
    fn liquid_height(&self, level: &Level) -> f32 {
        let at = self.pos.floor();
        let cell = (
            at.x.saturating_as::<i32>(),
            at.y.saturating_as::<i32>(),
            at.z.saturating_as::<i32>(),
        );
        let state = physics::block_at(level, cell.0, cell.1, cell.2);
        crate::fluid::fluid_of(state)
            .filter(|fluid| fluid.kind == FluidKind::Water)
            .map_or(0.0, |fluid| {
                (physics::fluid_top(level, cell, fluid) - at.y).nearest_as::<f32>()
            })
    }

    /// `commonTick`'s glide, then `FishingHook.tick` on the client; true once it is gone.
    fn tick_hook(&mut self, world: &HookWorld) -> bool {
        let Some(mut hook) = self.gear.hook.take() else {
            return false;
        };
        let level = world.level;
        let (w, h) = self.size();
        let fits = |pos: DVec3| {
            physics::no_collision(level, &Aabb::at_feet(pos, f64::from(w), f64::from(h)))
        };
        let next = hook.lerp.interpolate(placed(self.placement()), &fits);
        self.pos = next.pos;
        self.yaw = next.yaw;
        self.pitch = next.pitch;

        let liquid_height = self.liquid_height(level);
        let in_water = liquid_height > 0.0;
        let least = self.uuid.as_u64_pair().1.wrapping_as::<i64>();
        let mut body = HookBody {
            pos: self.pos,
            velocity: self.velocity,
            on_ground: self.on_ground,
            liquid_height,
            hooked_at: world.hooked_at,
            random: &mut self.random,
            seed: least ^ world.game_time,
        };
        let step = hook.tick(&mut body);
        let (pos, velocity) = (body.pos, body.velocity);
        self.velocity = velocity;
        match step {
            HookStep::Discard => return true,
            HookStep::Done => {}
            HookStep::Placed => self.pos = pos,
            HookStep::Move => {
                if hook.state == HookState::Flying {
                    self.check_collision(&mut hook, world);
                }
                if hook.falls(in_water, self.on_ground) {
                    self.velocity.y -= fishing_hook::GRAVITY;
                }
                let horizontal = self.move_hook(&mut hook, level, &fits);
                self.update_rotation();
                self.velocity = hook.after_move(self.velocity, self.on_ground, horizontal);
            }
        }
        self.gear.hook = Some(hook);
        false
    }

    /// `move(SELF, deltaMovement)` with its stuck slowdown, then `applyEffectsFromBlocks`;
    /// returns `horizontalCollision`.
    fn move_hook(
        &mut self,
        hook: &mut FishingHook,
        level: &Level,
        fits: &impl Fn(DVec3) -> bool,
    ) -> bool {
        let stuck = hook.stuck.length_squared() > 1.0e-7;
        if stuck {
            self.velocity *= hook.stuck;
        }
        let from = self.pos;
        let asked = self.velocity;
        let (made, horizontal) = self.move_by_velocity(level);
        if stuck {
            hook.stuck = DVec3::ZERO;
            self.velocity = DVec3::ZERO;
        }
        let mut movements = Movements::default();
        if let Some(made) = made {
            hook.lerp.apply_predicted(made, fits);
            movements.push(Movement {
                from,
                to: from + made,
                asked: Some(asked),
            });
        }
        let moves = movements.take_final(self.prev_pos, self.pos);
        let (w, h) = self.size();
        let mut body = Body {
            pos: self.pos,
            yaw: self.yaw,
            width: f64::from(w),
            height: f64::from(h),
            velocity: self.velocity,
            on_ground: self.on_ground,
            no_gravity: false,
            support: self.support,
        };
        block_effects::apply(
            level,
            &mut body,
            &mut hook.stuck,
            &moves,
            block_effects::Feeler::Projectile,
        );
        self.velocity = body.velocity;
        horizontal
    }

    /// `checkCollision` as the client runs it: `ProjectileUtil.getHitResultOnMoveVector`,
    /// then `hitTargetOrDeflectSelf`. Deflections and an entity's hook are the server's, so
    /// only a block hit counts here (`onHitBlock`), which shortens the move.
    fn check_collision(&mut self, hook: &mut FishingHook, world: &HookWorld) {
        let (w, h) = self.size();
        let from = self.pos;
        let delta = self.velocity;
        let area = Aabb::at_feet(from, f64::from(w), f64::from(h))
            .expand_towards(delta)
            .deflate(-1.0);
        // `Projectile.checkLeftOwner`, which only a flying bobber reads.
        hook.left_owner = hook.left_owner || !world.owner_graph.iter().any(|b| b.intersects(&area));
        let block = crate::pick::clip_colliders(world.level, from, from + delta);
        let reached = block.unwrap_or(from + delta);
        // `clipIncludingBorder`.
        let border = world.border;
        let past_border = border.contains(from.x, from.z) && !border.contains(reached.x, reached.z);
        let to = if past_border {
            let (min_x, min_z, max_x, max_z) = border.bounds();
            let edge = f64::from(1.0e-5_f32);
            DVec3::new(
                reached.x.clamp(min_x, max_x - edge),
                reached.y,
                reached.z.clamp(min_z, max_z - edge),
            )
        } else {
            reached
        };
        let margin =
            ((self.age.wrapping_as::<i32>() - 2).nearest_as::<f32>() / 20.0).clamp(0.0, 0.3);
        let hits_entity = world.targets.iter().any(|target| {
            (!target.owner_side || hook.left_owner)
                && target.bounds.intersects(&area)
                && inside_blocks::clip(
                    target.bounds.min - DVec3::splat(f64::from(margin)),
                    target.bounds.max + DVec3::splat(f64::from(margin)),
                    from,
                    to,
                )
                .is_some()
        });
        if hits_entity || past_border {
            return;
        }
        if let Some(hit) = block {
            // `HitResult.distanceTo` is the squared distance.
            self.velocity = normalize(self.velocity) * hit.distance_squared(from);
        }
    }
}

/// `Vec3.normalize`: zero below a length of `1.0E-5F`.
fn normalize(v: DVec3) -> DVec3 {
    let length = v.length();
    if length < f64::from(1.0e-5_f32) {
        DVec3::ZERO
    } else {
        v / length
    }
}

impl super::Entities {
    /// Every bobber's client tick, after the other entities' physics, and the kinetic hit
    /// feedback's clock. A bobber whose owner is no player here is dropped
    /// (`getPlayerOwner() == null`); `spectator` tells a player in spectator mode by uuid.
    pub fn tick_gear(
        &mut self,
        level: &Level,
        border: &WorldBorder,
        own: OwnBody,
        game_time: i64,
        spectator: &dyn Fn(uuid::Uuid) -> bool,
    ) {
        for entity in self.by_id.values_mut() {
            if let Some(hit) = entity.gear.kinetic_hit {
                entity.gear.kinetic_since = game_time - hit;
            }
        }
        let bobbers: Vec<i32> = self
            .by_id
            .values()
            .filter(|e| e.gear.hook.is_some() && !self.is_frozen(e.id))
            .map(|e| e.id)
            .collect();
        for id in bobbers {
            let Some(mut entity) = self.by_id.remove(&id) else {
                continue;
            };
            let world = self.hook_world(&entity, (level, border, game_time), own, spectator);
            let gone = world.is_none_or(|world| entity.tick_hook(&world));
            self.by_id.insert(id, entity);
            if gone {
                self.remove(id);
            }
        }
    }

    /// What `bobber` reads of the others this tick; `None` without a player owner here.
    fn hook_world<'a>(
        &self,
        bobber: &ClientEntity,
        (level, border, game_time): (&'a Level, &'a WorldBorder, i64),
        own: OwnBody,
        spectator: &dyn Fn(uuid::Uuid) -> bool,
    ) -> Option<HookWorld<'a>> {
        let owner = bobber.owner()?;
        if owner != own.id && self.by_id.get(&owner)?.kind != EntityKind::Player {
            return None;
        }
        let hook = bobber.gear.hook.as_ref()?;
        let hooked_at = hook.hooked.and_then(|hooked| {
            if hooked == own.id {
                return Some(own.feet + DVec3::Y * (own.height * 0.8));
            }
            let target = self.by_id.get(&hooked)?;
            Some(target.pos + DVec3::Y * (f64::from(target.size().1) * 0.8))
        });
        let owner_root = self.graph_root(owner, own.id);
        let mut owner_graph = Vec::new();
        let mut targets = Vec::new();
        if self.graph_root(own.id, own.id) == owner_root {
            owner_graph.push(own.bounds);
        }
        if own.hittable {
            targets.push(Target {
                bounds: own.bounds,
                owner_side: self.graph_root(own.id, own.id) == owner_root,
            });
        }
        for e in self.by_id.values() {
            let (w, h) = e.size();
            let bounds = Aabb::at_feet(e.pos, f64::from(w), f64::from(h));
            let same_graph = self.graph_root(e.id, own.id) == owner_root;
            if same_graph {
                owner_graph.push(bounds);
            }
            let item = e.kind == EntityKind::Item;
            // `canBeHitByProjectile`: alive and pickable, never an interaction.
            let hittable = e.kind != EntityKind::Interaction
                && !(e.is_living() && e.appearance.dying())
                && !(e.kind == EntityKind::Player && spectator(e.uuid));
            let pick = if hittable { e.pick_box() } else { None };
            if let Some(bounds) = pick.or_else(|| item.then_some(bounds)) {
                targets.push(Target {
                    bounds,
                    owner_side: same_graph && !item,
                });
            }
        }
        Some(HookWorld {
            level,
            border,
            hooked_at,
            game_time,
            owner_graph,
            targets,
        })
    }

    /// `getRootVehicle`, by id, the local player's vehicles included.
    fn graph_root(&self, mut id: i32, own: i32) -> i32 {
        for _ in 0..16 {
            let vehicle = if id == own {
                self.own_vehicle
            } else {
                self.by_id.get(&id).and_then(|e| e.vehicle)
            };
            match vehicle {
                Some(vehicle) if vehicle == own || self.by_id.contains_key(&vehicle) => {
                    id = vehicle;
                }
                _ => break,
            }
        }
        id
    }

    /// `FishingHook.handleEntityEvent(31)`: the hooked entity is pulled toward the owner
    /// where this client moves it. The local player's pull is returned for its own movement.
    pub fn reel_in(&mut self, id: i32, own: OwnBody) -> Option<DVec3> {
        let bobber = self.by_id.get(&id)?;
        let hooked = bobber.gear.hook.as_ref()?.hooked?;
        let owner = bobber.owner()?;
        let owner_at = if owner == own.id {
            own.feet
        } else {
            self.by_id.get(&owner)?.pos
        };
        let pull = fishing_hook::pull(owner_at, bobber.pos);
        if hooked == own.id {
            return Some(pull);
        }
        if let Some(target) = self.by_id.get_mut(&hooked)
            && (target.simulates() || target.marks.on(EntityMark::Driven))
        {
            target.velocity += pull;
        }
        None
    }

    /// `LivingEntity.handleEntityEvent(2)` (`onKineticHit`) of a tracked entity: its feedback
    /// starts, and the weapon it uses sounds, unless it felt one within ten ticks.
    pub fn kinetic_hit(&mut self, id: i32, game_time: i64) -> Option<KineticHit> {
        let entity = self.by_id.get_mut(&id)?;
        if !entity.is_living()
            || entity
                .gear
                .kinetic_hit
                .is_some_and(|at| game_time - at <= HIT_FEEDBACK_TICKS)
        {
            return None;
        }
        entity.gear.kinetic_hit = Some(game_time);
        entity.gear.kinetic_since = 0;
        let hand = entity.appearance.using_hand()?;
        Some(KineticHit {
            at: entity.pos,
            sound: kinetic_sound(entity.equipment.hand(hand), true)?,
            source: entity.sound_source(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entity::wire::{AddEntity, EntityPacket};
    use pumpkin_data::entity::EntityType;

    const OWN: i32 = 1;

    fn add(id: i32, kind: &EntityType, pos: [f64; 3], data: i32) -> EntityPacket {
        EntityPacket::Add(AddEntity {
            id,
            uuid: uuid::Uuid::nil(),
            kind: i32::from(kind.id),
            pos,
            velocity: [0.0; 3],
            pitch: 0.0,
            yaw: 0.0,
            head_yaw: 0.0,
            data,
        })
    }

    fn own(feet: DVec3) -> OwnBody {
        OwnBody {
            id: OWN,
            feet,
            height: 1.8,
            bounds: Aabb::at_feet(feet, 0.6, 1.8),
            hittable: true,
        }
    }

    fn air() -> Level {
        use crate::chunk::{Chunk, Section};
        let mut level = Level::default();
        level.insert(Chunk::new(
            0,
            0,
            (0..24).map(|_| Section::empty()).collect(),
        ));
        level
    }

    #[test]
    fn a_cast_bobber_falls_by_its_gravity_and_slows_by_its_inertia() {
        let mut entities = super::super::Entities::default();
        entities.apply(
            add(7, &EntityType::FISHING_BOBBER, [0.5, 70.0, 0.5], OWN),
            OWN,
        );
        entities.tick(true);
        let own = own(DVec3::new(0.5, 64.0, 0.5));
        entities.tick_gear(&air(), &WorldBorder::default(), own, 0, &|_| false);
        let bobber = entities.get(7).unwrap();
        assert!((bobber.pos.y - (70.0 - fishing_hook::GRAVITY)).abs() < 1e-9);
        assert!((bobber.velocity.y + fishing_hook::GRAVITY * 0.92).abs() < 1e-9);
    }

    #[test]
    fn a_bobber_about_to_hit_a_block_keeps_the_squared_distance_of_its_speed() {
        let mut level = air();
        let stone = pumpkin_data::Block::STONE.default_state.id.as_u16();
        level.set_block([0, 69, 0], stone, false);
        let mut entities = super::super::Entities::default();
        entities.apply(
            add(7, &EntityType::FISHING_BOBBER, [0.5, 70.2, 0.5], OWN),
            OWN,
        );
        entities.by_id.get_mut(&7).unwrap().velocity = DVec3::new(0.0, -0.5, 0.0);
        entities.tick(true);
        let own = own(DVec3::new(0.5, 64.0, 0.5));
        entities.tick_gear(&level, &WorldBorder::default(), own, 0, &|_| false);
        // `onHitBlock` scales the move to 0.2² before gravity, so it stops short of the stone.
        let y = entities.get(7).unwrap().pos.y;
        assert!(
            (y - (70.2 - 0.04 - fishing_hook::GRAVITY)).abs() < 1e-9,
            "{y}"
        );
    }

    #[test]
    fn a_reel_in_pulls_the_hooked_local_player_toward_the_owner() {
        let mut entities = super::super::Entities::default();
        entities.apply(add(9, &EntityType::PLAYER, [10.0, 64.0, 0.0], 0), OWN);
        entities.apply(
            add(7, &EntityType::FISHING_BOBBER, [0.0, 64.0, 0.0], 9),
            OWN,
        );
        entities.apply(
            EntityPacket::Data {
                id: 7,
                values: vec![(data::DATA_HOOKED_ENTITY.id.0, DataValue::Int(OWN + 1))],
            },
            OWN,
        );
        let pull = entities.reel_in(7, own(DVec3::ZERO));
        assert_eq!(pull, Some(DVec3::new(1.0, 0.0, 0.0)));
    }
}
