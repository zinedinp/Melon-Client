//! [`Entities`]: every tracked entity by id, and the packets that change them.

use super::{
    Aabb, ClientEntity, Component, DVec3, EntityKind, EntityPacket, EntityType, EquipmentSlot,
    HashMap, ItemStack, Level, appearance, ride,
};
use crate::bed;
use crate::border::WorldBorder;
use crate::entity::appearance::AppearanceFlag;
use crate::entity::tracker::EntityMark;
use melon_core::bits::Bits;
use melon_core::util::random::JavaRandom;
use miraculix::cast::Cast;
use std::collections::HashSet;

melon_core::bits! {
    /// [`Entities`]' on/off fields.
    pub(super) enum TrackerFlag {
        /// Some entity was renamed since [`Entities::resolve_names`].
        NamesPending,
        /// The dimension turns piglins into zombified ones.
        PiglinsZombify,
        /// A teleport jumped the steered vehicle: the server hears of it.
        VehicleReport,
        /// Whether the steered vehicle's chunk is loaded (`isTickingEntity`).
        DrivenTicking,
        /// A teleport jumped a vehicle under the local player: it sits again.
        SeatJumped,
    }
}

/// Every entity the server tracks for this client but the player itself.
#[derive(Default)]
pub struct Entities {
    /// Entity ids are small server counters: no need for `SipHash`.
    pub(super) by_id: HashMap<i32, ClientEntity, melon_core::math::ChunkHash>,
    /// The [`TrackerFlag`]s that are on.
    pub(super) flags: Bits<TrackerFlag>,
    /// `TickRateManager.tickrate`.
    pub tick_rate: f32,
    /// The vehicle the local player rides, and the local player's id.
    pub(super) own_vehicle: Option<i32>,
    pub(super) own_id: i32,
    /// The vehicle the local player steers, and its simulation.
    pub(super) driven: Option<super::drive::Driven>,
    /// The vehicle the local player just got on, not yet taken.
    new_mount: Option<i32>,
    /// Passenger lists whose vehicle has not spawned yet.
    pending_passengers: HashMap<i32, Vec<i32>, melon_core::math::ChunkHash>,
    /// Items flying into hands, and the sounds of them being taken.
    pub(super) pickups: Vec<super::pickup::Pickup>,
    pub(super) pickup_sounds: Vec<super::pickup::PickupSound>,
    /// Sounds entities made themselves (`Level.playLocalSound`).
    own_sounds: Vec<OwnSound>,
    /// Particles entities made themselves (`Level.addParticle`).
    pub(super) own_particles: Vec<crate::particle::Spawn>,
    /// `TickRateManager.isEntityFrozen` as of the last tick: the entities a
    /// frozen level holds still.
    pub(super) frozen: HashSet<i32>,
}

/// A sound an entity played itself, where it stood.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OwnSound {
    pub event: &'static str,
    pub at: DVec3,
    /// Rolled from the entity's own random.
    pub pitch: f32,
    pub volume: f32,
    /// `SoundSource.NEUTRAL` rather than `HOSTILE`.
    pub neutral: bool,
}

/// `Illusioner.aiStep` on the client: while invisible its images step, and spread anew
/// with 16 clouds and `illusioner.mirror_move` when it is hit or every minute.
fn mirror_illusioner(
    entity: &mut super::ClientEntity,
    sounds: &mut Vec<OwnSound>,
    particles: &mut Vec<crate::particle::Spawn>,
) {
    use crate::particle::{Kind, Spawn};
    let Some(illusion) = entity.illusion.as_deref_mut() else {
        return;
    };
    if !entity.appearance.invisible() {
        return;
    }
    let hurt = (entity.wince.hurt_time, super::HURT_DURATION);
    if !illusion.tick(hurt, entity.age.wrapping_as::<i32>(), &mut entity.random) {
        return;
    }
    let (w, h) = entity.size();
    let (w, h) = (f64::from(w), f64::from(h));
    for _ in 0..16 {
        // `getRandomX(0.5)`, `getRandomY()` and `getZ(0.5)`, which isn't random.
        let x = entity.pos.x + w * (2.0 * entity.random.next_double() - 1.0) * 0.5;
        let y = entity.pos.y + h * entity.random.next_double();
        let at = DVec3::new(x, y, entity.pos.z + w * 0.5);
        particles.push(Spawn::simple(Kind::Cloud, at, DVec3::ZERO));
    }
    sounds.push(OwnSound {
        event: "entity.illusioner.mirror_move",
        at: entity.pos,
        pitch: 1.0,
        volume: 1.0,
        neutral: false,
    });
}

/// A boat over bubble columns, every client's: `applyEffectsFromBlocks`
/// twice over the tick's move (`onAboveBubbleColumn`'s odd splash), then
/// `tickBubbleColumn`'s rock.
fn rock_boat(
    entity: &mut super::ClientEntity,
    level: &crate::level::Level,
    sounds: &mut Vec<OwnSound>,
    particles: &mut Vec<crate::particle::Spawn>,
) {
    use crate::entity::movement::boat_wobble;
    use crate::particle::{Kind, Spawn};
    let (w, h) = entity.size();
    let tops = boat_wobble::column_tops(
        level,
        entity.prev_pos,
        entity.pos,
        (f64::from(w), f64::from(h)),
    );
    for _ in 0..tops * 2 {
        if let Some(splash) = boat_wobble::splashes(&mut entity.random, entity.in_water) {
            sounds.push(OwnSound {
                event: "entity.generic.splash",
                at: entity.pos,
                pitch: splash.pitch,
                volume: 1.0,
                neutral: true,
            });
            let at = entity.pos + DVec3::new(f64::from(splash.dx), 0.7, f64::from(splash.dz));
            particles.push(Spawn::simple(Kind::Splash, at, DVec3::ZERO));
        }
    }
    let (bubble_time, age) = (entity.appearance.bubble_time, entity.age);
    entity.mount_mut().wobble.tick(bubble_time, age);
}

/// A rider's id, its new seat and the body turn it follows.
type RiderMove = (i32, DVec3, Option<(f32, f32)>);

impl Entities {
    pub fn set_piglins_zombify(&mut self, zombify: bool) {
        self.flags.set(TrackerFlag::PiglinsZombify, zombify);
    }

    /// Takes in a packet; `own_id`'s are the local player's, not ours.
    pub fn apply(&mut self, packet: EntityPacket, own_id: i32) {
        self.own_id = own_id;
        match packet {
            EntityPacket::Add(add) => {
                if add.id == own_id {
                    return;
                }
                if let Some(entity) = ClientEntity::spawn(&add) {
                    self.by_id.insert(add.id, entity);
                    self.bind_new_entity(add.id);
                }
            }
            EntityPacket::Remove(ids) => {
                for id in ids {
                    self.remove(id);
                }
            }
            EntityPacket::Passengers { id, passengers } => self.set_passengers(id, passengers),
            EntityPacket::Take {
                item,
                taker,
                amount,
            } => self.take_item(item, taker, amount),
            EntityPacket::Move(m) if self.steers_vehicle(m.id) => {
                if let Some(entity) = self.by_id.get_mut(&m.id) {
                    entity.track_codec_move(&m);
                }
            }
            // `handleTeleportEntity` carries a velocity; `handleEntityPositionSync`
            // only moves the codec's base of what the client moves.
            EntityPacket::SetPosition(p) if self.steers_vehicle(p.id) => {
                if p.velocity.is_some() {
                    self.teleport_driven(&p);
                } else if let Some(entity) = self.by_id.get_mut(&p.id) {
                    entity.track_codec_position(&p);
                }
            }
            // `handleTeleportEntity`: a jump (not a glide) of what carries
            // the player seats it again (`positionRider`, `setOldPosAndRot`).
            EntityPacket::SetPosition(p) if p.velocity.is_some() && self.carries_own(p.id) => {
                if let Some(entity) = self.by_id.get_mut(&p.id) {
                    let before = entity.pos;
                    entity.apply(EntityPacket::SetPosition(p));
                    if entity.pos.distance_squared(before) > super::SNAP_DISTANCE.powi(2) {
                        self.flags.set(TrackerFlag::SeatJumped, true);
                        self.position_riders();
                    }
                }
            }
            packet => {
                if let EntityPacket::Data { values, .. } = &packet {
                    let renamed = values
                        .iter()
                        .any(|(i, v)| *i == appearance::CUSTOM_NAME_INDEX && v.name().is_some());
                    if renamed {
                        self.flags.set(TrackerFlag::NamesPending, true);
                    }
                }
                if let Some(entity) = packet_id(&packet).and_then(|id| self.by_id.get_mut(&id)) {
                    entity.apply(packet);
                }
            }
        }
    }

    /// `Entity.hasIndirectPassenger` of the local player.
    fn carries_own(&self, id: i32) -> bool {
        let mut at = self.own_vehicle;
        for _ in 0..16 {
            match at {
                Some(vehicle) if vehicle == id => return true,
                Some(vehicle) => at = self.by_id.get(&vehicle).and_then(|e| e.vehicle),
                None => return false,
            }
        }
        false
    }

    /// Whether a teleport jumped a vehicle under the local player since the
    /// last call (the steered one's jump included), which seats it again.
    pub fn take_seat_jump(&mut self) -> bool {
        self.flags.take(TrackerFlag::SeatJumped)
    }

    /// Every named entity's name is looked at again by the next [`Self::resolve_names`].
    pub fn rename_all(&mut self) {
        for entity in self.by_id.values_mut() {
            entity
                .marks
                .set(EntityMark::NamePending, entity.custom_name.is_some());
        }
        self.flags.set(TrackerFlag::NamesPending, true);
    }

    /// `ClientEntity::resolve_name` for every entity renamed since the last call.
    pub fn resolve_names(&mut self, text_of: &impl Fn(&Component) -> String) {
        if !self.flags.take(TrackerFlag::NamesPending) {
            return;
        }
        for entity in self.by_id.values_mut() {
            entity.resolve_name(text_of);
        }
    }

    /// `ClientLevel.tickEntities`. While the level does not run normally
    /// only players and what carries a player tick.
    pub fn tick(&mut self, runs_normally: bool) {
        self.frozen = if runs_normally {
            HashSet::new()
        } else {
            self.frozen_ids()
        };
        let zombify = self.flags.on(TrackerFlag::PiglinsZombify);
        let frozen = &self.frozen;
        // `ClientLevel.getRelativeTickSpeed`.
        let speed = (self.tick_rate / 20.0).max(1.0);
        for entity in self.by_id.values_mut() {
            if frozen.contains(&entity.id) {
                continue;
            }
            // `AbstractBoat.tick`: a boat the client does not move stands still.
            if entity.kind == EntityKind::Boat && !entity.marks.on(EntityMark::Driven) {
                entity.velocity = DVec3::ZERO;
            }
            if matches!(entity.kind, EntityKind::Piglin | EntityKind::PiglinBrute) {
                entity.appearance.flags.set(
                    AppearanceFlag::Zombifying,
                    entity.appearance.piglin_converting(zombify),
                );
            }
            entity.tick(speed);
            mirror_illusioner(entity, &mut self.own_sounds, &mut self.own_particles);
            for (event, pitch) in entity.sounds.drain(..) {
                // `Warden.tick`'s heartbeat: volume 5.
                self.own_sounds.push(OwnSound {
                    event,
                    at: entity.pos,
                    pitch,
                    volume: 5.0,
                    neutral: false,
                });
            }
        }
        self.position_riders();
        if runs_normally {
            self.check_crystals();
        }
    }

    /// The particles entities made themselves since the last call.
    pub fn take_own_particles(&mut self) -> Vec<crate::particle::Spawn> {
        std::mem::take(&mut self.own_particles)
    }

    /// `handleUpdateMobEffect` / `handleRemoveMobEffect` for the vehicle
    /// the local player rides (`sendEffectToPassengers`): the effects its
    /// movement reads; `amplifier` `None` when it ends.
    pub fn set_vehicle_effect(&mut self, id: i32, effect: i32, amplifier: Option<i32>) {
        use pumpkin_data::effect::StatusEffect as E;
        let Some(entity) = self.by_id.get_mut(&id) else {
            return;
        };
        if !entity.is_living() {
            return;
        }
        let effects = &mut entity.mount_mut().effects;
        let is = |e: &E| i32::from(e.id) == effect;
        if is(&E::JUMP_BOOST) {
            effects.jump_boost = amplifier;
        } else if is(&E::LEVITATION) {
            effects.levitation = amplifier;
        } else if is(&E::SLOW_FALLING) {
            effects.slow_falling = amplifier.is_some();
        } else if is(&E::DOLPHINS_GRACE) {
            effects.dolphins_grace = amplifier.is_some();
        }
    }

    /// The sounds entities made themselves since the last call.
    pub fn take_own_sounds(&mut self) -> Vec<OwnSound> {
        std::mem::take(&mut self.own_sounds)
    }

    /// Whether the level holds `id` still: it is drawn where it is, as
    /// vanilla draws it with a partial tick of 1.
    #[must_use]
    pub fn is_frozen(&self, id: i32) -> bool {
        self.frozen.contains(&id)
    }

    /// `TickRateManager.isEntityFrozen` for each entity: by the root of
    /// what it rides (passengers tick with their vehicle), frozen unless
    /// that is a player or carries one, the local player among them.
    fn frozen_ids(&self) -> HashSet<i32> {
        let carries_player = |root: i32| {
            let mut stack = vec![root];
            let mut seen = 0;
            while let Some(id) = stack.pop() {
                seen += 1;
                if seen > 64 {
                    break;
                }
                let Some(entity) = self.by_id.get(&id) else {
                    continue;
                };
                for &rider in &entity.passengers {
                    let is_player = rider == self.own_id
                        || self
                            .by_id
                            .get(&rider)
                            .is_some_and(|e| e.kind == EntityKind::Player);
                    if is_player {
                        return true;
                    }
                    stack.push(rider);
                }
            }
            false
        };
        let root_of = |mut id: i32| {
            for _ in 0..16 {
                match self.by_id.get(&id).and_then(|e| e.vehicle) {
                    Some(vehicle) if self.by_id.contains_key(&vehicle) => id = vehicle,
                    _ => break,
                }
            }
            id
        };
        self.by_id
            .keys()
            .copied()
            .filter(|&id| {
                let root = root_of(id);
                let is_player = self
                    .by_id
                    .get(&root)
                    .is_some_and(|e| e.kind == EntityKind::Player);
                !is_player && !carries_player(root)
            })
            .collect()
    }

    /// `EnderDragon.checkCrystals` as the client runs it: the crystal it
    /// heals from is forgotten once gone, and one tick in ten (vanilla's
    /// `random.nextInt(10) == 0`) it looks again for the nearest within 32
    /// blocks of its box.
    fn check_crystals(&mut self) {
        let crystals: Vec<(i32, DVec3)> = self
            .by_id
            .values()
            .filter(|e| e.kind == EntityKind::EndCrystal)
            .map(|e| (e.id, e.pos))
            .collect();
        for dragon in self.by_id.values_mut() {
            if dragon.kind != EntityKind::EnderDragon || dragon.appearance.dying() {
                continue;
            }
            if let Some(id) = dragon.nearest_crystal
                && !crystals.iter().any(|&(c, _)| c == id)
            {
                dragon.nearest_crystal = None;
            }
            // A stand-in for the dragon's random: well spread over ticks
            // and dragons.
            let roll = (u64::from(dragon.age) ^ (dragon.id.wrapping_as::<u64>()).rotate_left(32))
                .wrapping_mul(0x9E37_79B9_7F4A_7C15)
                >> 32;
            if !roll.is_multiple_of(10) {
                continue;
            }
            let (min, max) = dragon.bounds(0.0);
            let (min, max) = (min - DVec3::splat(32.0), max + DVec3::splat(32.0));
            // An end crystal's box is two blocks wide and high.
            let near = |pos: DVec3| {
                pos.x + 1.0 > min.x
                    && pos.x - 1.0 < max.x
                    && pos.y + 2.0 > min.y
                    && pos.y < max.y
                    && pos.z + 1.0 > min.z
                    && pos.z - 1.0 < max.z
            };
            dragon.nearest_crystal = crystals
                .iter()
                .filter(|&&(_, pos)| near(pos))
                .min_by(|a, b| {
                    a.1.distance_squared(dragon.pos)
                        .total_cmp(&b.1.distance_squared(dragon.pos))
                })
                .map(|&(id, _)| id);
        }
    }

    /// The physics of the entities that run their own.
    pub fn simulate(&mut self, level: &Level) {
        let frozen = &self.frozen;
        self.by_id.retain(|id, entity| {
            frozen.contains(id) || !(entity.simulates() && entity.simulate(level))
        });
    }

    /// `LivingEntity.onSyncedDataUpdated(SLEEPING_POS_ID)`: puts a sleeper into its bed.
    pub fn lay_in_bed(&mut self, id: i32, level: &crate::level::Level) {
        if let Some(entity) = self.by_id.get_mut(&id)
            && let Some(head) = entity.appearance.sleeping_pos
        {
            entity.bed = bed::orientation(level, head);
            if let Some(feet) = bed::lying_feet(level, head) {
                entity.lerp.cancel();
                entity.pos = feet;
            }
        }
    }

    /// `handleAnimate`'s `WAKE_UP`: the player gets up beside its bed.
    pub fn wake_up(&mut self, id: i32, level: &Level, border: &WorldBorder) {
        if let Some(entity) = self.by_id.get_mut(&id) {
            if let Some(head) = entity.appearance.sleeping_pos
                && let Some((feet, yaw)) = bed::get_up(level, border, head, entity.yaw)
            {
                entity.lerp.cancel();
                entity.pos = feet;
                entity.yaw = yaw;
                entity.pitch = 0.0;
            }
            entity.appearance.stop_sleeping();
        }
    }

    /// Which way the sleepers' beds lie.
    pub fn update_beds(&mut self, level: &crate::level::Level) {
        for entity in self.by_id.values_mut() {
            entity.bed = entity
                .appearance
                .sleeping_pos
                .and_then(|head| bed::orientation(level, head));
        }
    }

    /// Which swimmers are in water.
    pub fn update_water(&mut self, level: &crate::level::Level) {
        for entity in self.by_id.values_mut() {
            if entity.kind == EntityKind::Boat {
                let eye = entity.pos + DVec3::new(0.0, f64::from(entity.ty.eye_height), 0.0);
                entity.in_water = crate::physics::fluid_at(
                    level,
                    eye.x.floor().saturating_as::<i32>(),
                    eye.y.floor().saturating_as::<i32>(),
                    eye.z.floor().saturating_as::<i32>(),
                ) == Some(crate::fluid::FluidKind::Water);
                rock_boat(entity, level, &mut self.own_sounds, &mut self.own_particles);
            } else if entity.kind.is_aquatic()
                || (matches!(
                    entity.kind,
                    EntityKind::Player | EntityKind::Mannequin | EntityKind::Drowned
                ) && (entity.swim_amount > 0.0 || entity.appearance.visually_swimming()))
            {
                entity.in_water = crate::physics::touches_fluid(level, &entity.water_box())
                    == Some(crate::fluid::FluidKind::Water);
            } else {
                entity.in_water = false;
            }
        }
    }

    /// Which wolves are angry at `game_time` (`NeutralMob.isAngry`).
    pub fn update_anger(&mut self, game_time: i64) {
        for entity in self.by_id.values_mut() {
            if entity.kind == EntityKind::Wolf {
                entity.appearance.flags.set(
                    AppearanceFlag::Angry,
                    entity.appearance.anger_end > game_time,
                );
            }
        }
    }

    /// Forgets everything: a new level, or leaving.
    pub fn clear(&mut self) {
        self.by_id.clear();
        self.frozen.clear();
        self.own_vehicle = None;
        self.driven = None;
        self.flags.set(TrackerFlag::VehicleReport, false);
        self.flags.set(TrackerFlag::SeatJumped, false);
        self.new_mount = None;
        self.pending_passengers.clear();
    }

    /// A newly spawned entity.
    fn bind_new_entity(&mut self, id: i32) {
        if let Some(passengers) = self.pending_passengers.remove(&id) {
            self.set_passengers(id, passengers);
        }
        self.attach_if_listed(id);
    }

    fn attach_if_listed(&mut self, rider: i32) {
        let Some(vehicle) = self
            .by_id
            .iter()
            .find_map(|(id, e)| e.passengers.contains(&rider).then_some(*id))
        else {
            return;
        };
        if rider == self.own_id {
            self.own_vehicle = Some(vehicle);
        } else if let Some(entity) = self.by_id.get_mut(&rider) {
            entity.vehicle = Some(vehicle);
            entity.lerp.cancel();
        }
    }

    /// `removeEntity`: gone, and nobody rides it or sits on it any more.
    pub(super) fn remove(&mut self, id: i32) {
        self.pending_passengers.remove(&id);
        if self.steers_vehicle(id) {
            self.driven = None;
        }
        let Some(gone) = self.by_id.remove(&id) else {
            return;
        };
        for rider in gone.passengers {
            if rider == self.own_id {
                self.own_vehicle = None;
            } else if let Some(entity) = self.by_id.get_mut(&rider) {
                entity.vehicle = None;
                entity.vehicle_body = None;
            }
        }
        if let Some(vehicle) = gone.vehicle.and_then(|v| self.by_id.get_mut(&v)) {
            vehicle.passengers.retain(|p| *p != id);
        }
    }

    /// `handleSetEntityPassengersPacket`: `passengers` now ride `vehicle`;
    fn set_passengers(&mut self, vehicle: i32, passengers: Vec<i32>) {
        let Some(mount) = self.by_id.get_mut(&vehicle) else {
            self.pending_passengers.insert(vehicle, passengers);
            return;
        };
        let before = std::mem::replace(&mut mount.passengers, passengers.clone());
        if passengers.contains(&self.own_id) && !before.contains(&self.own_id) {
            self.new_mount = Some(vehicle);
        }
        for gone in before.into_iter().filter(|p| !passengers.contains(p)) {
            if gone == self.own_id {
                self.own_vehicle = None;
            } else if let Some(entity) = self.by_id.get_mut(&gone) {
                entity.vehicle = None;
                entity.vehicle_body = None;
            }
        }
        for rider in passengers {
            if rider == self.own_id {
                self.own_vehicle = Some(vehicle);
            } else if let Some(entity) = self.by_id.get_mut(&rider) {
                entity.vehicle = Some(vehicle);
                entity.lerp.cancel();
            }
        }
    }

    /// `handleSetEntityPassengersPacket`'s mount: the kind and yaw of the
    /// vehicle the local player got on since the last call.
    pub fn take_new_mount(&mut self) -> Option<(EntityKind, f32)> {
        let vehicle = self.by_id.get(&self.new_mount.take()?)?;
        Some((vehicle.kind, vehicle.yaw))
    }

    /// The boxes near `near` that stop the local player, its feet at `feet`.
    #[cfg(test)]
    pub(crate) fn colliders_near(&self, near: &Aabb, feet: f64) -> Vec<Aabb> {
        let mut out = Vec::new();
        self.colliders_near_into(near, feet, &mut out);
        out
    }

    /// The boxes near `near` that stop the local player, its feet at
    /// `feet`, into a buffer that is emptied first.
    pub fn colliders_near_into(&self, near: &Aabb, feet: f64, out: &mut Vec<Aabb>) {
        let own = self.own_vehicle;
        out.clear();
        out.extend(
            self.by_id
                .values()
                .filter(|e| Some(e.id) != own && (own.is_none() || e.vehicle != own))
                .filter_map(|e| e.collider(feet))
                .filter(|b| b.intersects(near)),
        );
    }

    /// The local player's entity id.
    #[must_use]
    pub fn own_id(&self) -> i32 {
        self.own_id
    }

    /// Whether a living entity other than the player (or what they ride) is in `area`.
    #[must_use]
    pub fn any_living_in(&self, area: &Aabb) -> bool {
        let own = self.own_vehicle;
        self.by_id.values().any(|e| {
            e.id != self.own_id
                && Some(e.id) != own
                && e.is_living()
                && e.appearance.health > 0.0
                && {
                    let (w, h) = e.size();
                    Aabb::at_feet(e.pos, f64::from(w), f64::from(h)).intersects(area)
                }
        })
    }

    #[cfg(test)]
    pub(super) fn set_own_vehicle_for_test(&mut self, vehicle: Option<i32>) {
        self.own_vehicle = vehicle;
    }

    #[must_use]
    pub fn own_vehicle(&self) -> Option<i32> {
        self.own_vehicle
    }

    /// Where `rider` sits on `vehicle`, as a [`ride::Vehicle`] and its seat.
    fn seat_of(
        vehicle: &ClientEntity,
        rider: i32,
        rider_ty: &EntityType,
        kind: EntityKind,
    ) -> DVec3 {
        let seat = Self::seat_point(vehicle, rider, rider_ty, kind);
        ride::rider_feet(vehicle.pos, seat, rider_ty)
    }

    /// `Entity.getPassengerAttachmentPoint`: the seat of `rider` on
    /// `vehicle`, relative to the vehicle's position.
    fn seat_point(
        vehicle: &ClientEntity,
        rider: i32,
        rider_ty: &EntityType,
        kind: EntityKind,
    ) -> DVec3 {
        let index = vehicle
            .passengers
            .iter()
            .position(|p| *p == rider)
            .unwrap_or(0);
        ride::seat(
            vehicle.as_vehicle(),
            index,
            vehicle.passengers.len(),
            ride::Rider { ty: rider_ty, kind },
        )
    }

    /// `Entity.getPassengerRidingPosition`: where the entity `rider` sits
    /// this tick (its vehicle's position plus the seat), and the vehicle.
    #[must_use]
    pub fn riding_position(&self, rider: i32) -> Option<(DVec3, &ClientEntity)> {
        let entity = self.by_id.get(&rider)?;
        let vehicle = self.by_id.get(&entity.vehicle?)?;
        let seat = Self::seat_point(vehicle, rider, entity.ty, entity.kind);
        Some((vehicle.pos + seat, vehicle))
    }

    /// Where the local player's feet go while it rides.
    #[must_use]
    pub fn own_seat(&self) -> Option<DVec3> {
        let vehicle = self.by_id.get(&self.own_vehicle?)?;
        Some(Self::seat_of(
            vehicle,
            self.own_id,
            &EntityType::PLAYER,
            EntityKind::Player,
        ))
    }

    /// The local player's vehicle and what it makes of the player's held items.
    #[must_use]
    pub fn own_steering(&self, main: &ItemStack, off: &ItemStack) -> Option<ride::Steering> {
        let vehicle = self.by_id.get(&self.own_vehicle?)?;
        if vehicle.passengers.first() != Some(&self.own_id) {
            return Some(ride::Steering::Carried);
        }
        let harnessed = !vehicle.equipment.get(EquipmentSlot::Body).is_empty();
        let still = vehicle.appearance.flags.on(AppearanceFlag::GhastStaysStill);
        let gear = ride::Gear {
            saddled: vehicle.equipment.saddled,
            harness_steers: harnessed && !still,
            main_hand: main,
            off_hand: off,
            rider_is_player: true,
        };
        Some(ride::steering(vehicle.kind, vehicle.ty, gear))
    }

    /// The mount's hearts.
    #[must_use]
    pub fn own_mount_health(&self) -> Option<(f32, f32)> {
        let vehicle = self.by_id.get(&self.own_vehicle?)?;
        vehicle
            .is_living()
            .then_some((vehicle.appearance.health, vehicle.max_health))
    }

    /// The body turn of the local player's vehicle, last tick's and this tick's.
    #[must_use]
    pub fn own_vehicle_body(&self) -> Option<crate::player::RideBody> {
        use crate::player::RideBody;
        let vehicle = self.by_id.get(&self.own_vehicle?)?;
        if vehicle.kind == EntityKind::Boat {
            // `AbstractBoat.clampRotation`: `setYBodyRot(getYRot())`.
            return Some(RideBody::Set(vehicle.prev_yaw, vehicle.yaw));
        }
        let (before, now) = vehicle.body_turn()?;
        Some(RideBody::Living(before, now))
    }

    /// `Camera.alignWithEntity`'s scale and `CAMERA_DISTANCE` of the local player's vehicle,
    /// when it is living.
    #[must_use]
    pub fn own_vehicle_camera(&self) -> Option<(f32, f32)> {
        let vehicle = self.by_id.get(&self.own_vehicle?)?;
        vehicle
            .is_living()
            .then(|| (vehicle.entity_scale(), vehicle.camera_distance()))
    }

    /// The kind of the local player's vehicle.
    #[must_use]
    pub fn own_vehicle_kind(&self) -> Option<EntityKind> {
        Some(self.by_id.get(&self.own_vehicle?)?.kind)
    }

    /// `Entity.rideTick`'s second half, for every tracked rider.
    pub(super) fn position_riders(&mut self) {
        for _ in 0..3 {
            let moves: Vec<RiderMove> = self
                .by_id
                .values()
                .filter_map(|rider| {
                    let vehicle = self.by_id.get(&rider.vehicle?)?;
                    let seat = Self::seat_of(vehicle, rider.id, rider.ty, rider.kind);
                    let body = vehicle.body_turn();
                    Some((rider.id, seat, body))
                })
                .collect();
            if moves.is_empty() {
                return;
            }
            for (id, feet, body) in moves {
                if let Some(rider) = self.by_id.get_mut(&id) {
                    rider.pos = feet;
                    rider.vehicle_body = body;
                }
            }
        }
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.by_id.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.by_id.is_empty()
    }

    #[must_use]
    pub fn get(&self, id: i32) -> Option<&ClientEntity> {
        self.by_id.get(&id)
    }

    /// `BaseCommandBlock.setTrackOutput` of the command minecart `id`: no packet
    /// says it, so the client keeps what was set here. The output no longer
    /// tracked is gone.
    pub fn set_track_output(&mut self, id: i32, track: bool) {
        if let Some(block) = self
            .by_id
            .get_mut(&id)
            .and_then(|entity| entity.command_block.as_deref_mut())
        {
            block.track_output = track;
            if !track {
                block.last_output = None;
            }
        }
    }

    /// `Entity.random` of entity `id`, for what it rolls on the client.
    pub fn random_of(&mut self, id: i32) -> Option<&mut JavaRandom> {
        self.by_id.get_mut(&id).map(|entity| &mut entity.random)
    }

    /// `melon:movement`'s `Started`: entity `id` began the mod state `state`.
    pub fn start_custom_move(&mut self, id: i32, state: String) {
        if let Some(entity) = self.by_id.get_mut(&id) {
            entity.custom_move = Some((state, 0));
        }
    }

    /// Whether a bobber of `owner`'s is out (`Player.fishing != null`).
    #[must_use]
    pub fn is_fishing(&self, owner: i32) -> bool {
        self.by_id
            .values()
            .any(|e| e.kind == EntityKind::FishingBobber && e.owner() == Some(owner))
    }

    pub fn iter(&self) -> impl Iterator<Item = &ClientEntity> {
        self.by_id.values()
    }

    /// Whether `holder` holds anyone's lead.
    #[must_use]
    pub fn holds_leash(&self, holder: i32) -> bool {
        self.by_id.values().any(|e| e.leash_holder == Some(holder))
    }
}

fn packet_id(packet: &EntityPacket) -> Option<i32> {
    Some(match packet {
        EntityPacket::Move(m) => m.id,
        EntityPacket::SetPosition(p) => p.id,
        EntityPacket::Motion { id, .. }
        | EntityPacket::AddMotion { id, .. }
        | EntityPacket::HeadRotation { id, .. }
        | EntityPacket::Data { id, .. }
        | EntityPacket::Equipment { id, .. }
        | EntityPacket::Hurt { id, .. }
        | EntityPacket::Damage { id, .. }
        | EntityPacket::Swing { id, .. }
        | EntityPacket::Event { id, .. }
        | EntityPacket::Attributes { id, .. }
        | EntityPacket::Leash { id, .. } => *id,
        EntityPacket::Add(_)
        | EntityPacket::Remove(_)
        | EntityPacket::Take { .. }
        | EntityPacket::Passengers { .. } => {
            return None;
        }
    })
}
