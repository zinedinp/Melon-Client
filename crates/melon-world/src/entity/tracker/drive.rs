//! The vehicle the local player steers. Vanilla calls it local-instance
//! authoritative: the client moves it, reports it with
//! `ServerboundMoveVehiclePacket`, and the server can only snap it back
//! (`ClientboundMoveVehiclePacket`) or teleport it. Its other moves only
//! keep the position codec's base. The vehicles' own movement lives in
//! [`crate::entity::movement`]; this is the glue to the tracked entity.

use super::entities::TrackerFlag;
use super::{
    Aabb, ClientEntity, DVec3, Entities, EntityKind, EntityMark, Level, Placement, PositionPath,
    SetPosition, relative,
};
use crate::border::WorldBorder;
use crate::entity::appearance::AppearanceFlag;
use crate::entity::movement::collision::{Other, OtherFlag, on_climbable};
use crate::entity::movement::currents::{Heights, WATER_DRAG};
use crate::entity::movement::living::{Attributes, Mob, Ride, RiderInput, Trait, Traits};
use crate::entity::movement::{
    Body, Surroundings, boat, camel, happy_ghast, horse, nautilus, pig, strider,
};
use crate::inside_blocks::Movements;
use melon_core::bits::Bits;
use melon_core::math::angle;
use miraculix::cast::Cast;
use pumpkin_data::tag::{self, Taggable};

/// `setValuesFromPositionPacket`'s limit: a teleport farther than this
/// (squared) jumps instead of gliding.
const TELEPORT_GLIDE_LIMIT: f64 = 4096.0;

/// The steered vehicle and the client's simulation of it.
pub(super) struct Driven {
    pub(super) id: i32,
    sim: VehicleSim,
}

/// A boat, or a living mob and which kind of rider-steered mob it is.
enum VehicleSim {
    Boat(boat::BoatSim),
    Mob(Box<Mob>, Ridden),
}

/// The mobs a player steers (`getControllingPassenger` is the player).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ridden {
    Horse,
    Camel,
    Pig,
    Strider,
    HappyGhast,
    Nautilus,
}

impl Ridden {
    fn of(kind: EntityKind) -> Option<Self> {
        Some(match kind {
            k if k.is_equine() => Self::Horse,
            EntityKind::Camel | EntityKind::CamelHusk => Self::Camel,
            EntityKind::Pig => Self::Pig,
            EntityKind::Strider => Self::Strider,
            EntityKind::HappyGhast => Self::HappyGhast,
            EntityKind::Nautilus | EntityKind::ZombieNautilus => Self::Nautilus,
            _ => return None,
        })
    }

    /// Where `LivingEntity` asks the kind.
    fn traits(self, entity: &ClientEntity) -> Traits {
        let skeleton_horse = entity.kind == EntityKind::SkeletonHorse;
        let floats = entity
            .ty
            .has_tag(&tag::EntityType::MINECRAFT_CAN_FLOAT_WHILE_RIDDEN);
        Traits {
            flags: Bits::NONE
                .with(Trait::StandsOnLava, self == Self::Strider)
                .with(Trait::FloatsWhileRidden, floats)
                .with(Trait::Climbs, self != Self::HappyGhast)
                .with(Trait::PushedByFluid, self != Self::Nautilus)
                .with(Trait::Swims, self == Self::Nautilus),
            water_slow_down: if skeleton_horse { 0.96 } else { WATER_DRAG },
        }
    }

    fn tick(self, ride: &mut Ride) {
        match self {
            Self::Horse => horse::tick(ride),
            Self::Camel => camel::tick(ride),
            Self::Pig => pig::tick(ride),
            Self::Strider => strider::tick(ride),
            Self::HappyGhast => happy_ghast::tick(ride),
            Self::Nautilus => nautilus::tick(ride),
        }
    }
}

/// What the rider does to the vehicle this tick.
#[derive(Clone, Copy, Debug)]
pub enum DriveInput {
    /// This tick's keys, for `AbstractBoat.setInput` after the boat moved.
    Boat(boat::BoatInput),
    /// What a ridden mob reads of its rider.
    Mob(RiderInput),
}

impl DriveInput {
    /// Whether `entity` is driven by this kind of input.
    fn fits(&self, entity: &ClientEntity) -> bool {
        match self {
            Self::Boat(_) => entity.kind == EntityKind::Boat,
            Self::Mob(_) => Ridden::of(entity.kind).is_some(),
        }
    }
}

/// The world a steered vehicle moves in, beyond the tracked entities.
pub struct DriveWorld<'a> {
    pub level: &'a Level,
    /// `Entity.collide` keeps it inside the border.
    pub border: &'a WorldBorder,
    /// Whether the tracked player with this UUID is a spectator.
    pub spectator: &'a dyn Fn(uuid::Uuid) -> bool,
    /// `EnvironmentAttributes.FAST_LAVA`.
    pub fast_lava: bool,
    /// `Level.getMinY`.
    pub min_y: i32,
    /// `Level.getGameTime`.
    pub game_time: i64,
}

/// What the server hears about the steered vehicle each tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DrivenVehicle {
    pub pos: DVec3,
    pub yaw: f32,
    pub pitch: f32,
    pub on_ground: bool,
    /// A boat's paddles (`ServerboundPaddleBoatPacket`); `None` for others.
    pub paddles: Option<(bool, bool)>,
}

impl Entities {
    /// One tick of the steered vehicle: the boat's `tick` or the mob's
    /// `LivingEntity.tick` with `travelRidden`. `None`, a vehicle the
    /// input does not fit, or one the player no longer steers hands it
    /// back to the server.
    pub fn drive(&mut self, world: &DriveWorld, input: Option<DriveInput>) {
        let steered = self.own_vehicle.filter(|id| {
            self.by_id.get(id).is_some_and(|e| {
                e.passengers.first() == Some(&self.own_id)
                    && e.appearance.health > 0.0
                    && input.is_some_and(|i| i.fits(e))
            })
        });
        let (Some(id), Some(input)) = (steered, input) else {
            return self.release();
        };
        if self.driven.as_ref().is_some_and(|d| d.id != id) {
            self.release();
        }
        let Some(entity) = self.by_id.get(&id) else {
            return;
        };
        let body = body_of(entity);
        let near = body.bounds().deflate(-3.0);
        let mut colliders = match input {
            DriveInput::Boat(_) => self.vehicle_colliders(world, id, &near),
            DriveInput::Mob(_) => self.mob_colliders(id, &near, entity.pos.y, entity.kind),
        };
        if entity.kind == EntityKind::Strider {
            colliders.extend(strider::lava_floors(world.level, &near, entity.pos.y));
        }
        colliders.extend(world.border.collision_boxes(&body.bounds()));
        let surroundings = Surroundings {
            level: world.level,
            colliders: &colliders,
            fast_lava: world.fast_lava,
            min_y: world.min_y,
            game_time: world.game_time,
        };
        let Some(entity) = self.by_id.get_mut(&id) else {
            return;
        };
        let driven = self.driven.get_or_insert_with(|| {
            entity.marks.set(EntityMark::Driven, true);
            let sim = match input {
                DriveInput::Boat(_) => {
                    let keys = entity.mount_mut().boat_input;
                    VehicleSim::Boat(boat::BoatSim::new(world.level, &body, keys))
                }
                DriveInput::Mob(_) => VehicleSim::Mob(
                    Box::new(mob_of(entity, body)),
                    Ridden::of(entity.kind).unwrap_or(Ridden::Horse),
                ),
            };
            Driven { id, sim }
        });
        match (&mut driven.sim, input) {
            (VehicleSim::Boat(sim), DriveInput::Boat(input)) => {
                drive_boat(sim, entity, &surroundings, body, input);
            }
            (VehicleSim::Mob(mob, ridden), DriveInput::Mob(rider)) => {
                drive_mob(mob, *ridden, entity, &surroundings, rider);
            }
            // `fits` keeps the kind of a vehicle fixed while it is driven.
            _ => return self.release(),
        }
        self.position_riders();
    }

    /// The server takes the vehicle back; the codec's base stays what the
    /// server's packets made it.
    fn release(&mut self) {
        if let Some(driven) = self.driven.take()
            && let Some(entity) = self.by_id.get_mut(&driven.id)
        {
            entity.marks.set(EntityMark::Driven, false);
        }
    }

    pub(super) fn steers_vehicle(&self, id: i32) -> bool {
        self.driven.as_ref().is_some_and(|d| d.id == id)
    }

    /// `EntityGetter.getEntityCollisions` for the steered vehicle
    /// (`AbstractBoat.canCollideWith`): every entity that stops it, but
    /// those riding along with it.
    fn vehicle_colliders(&self, world: &DriveWorld, id: i32, near: &Aabb) -> Vec<Aabb> {
        let root = self.root_vehicle(id);
        self.by_id
            .values()
            .filter(|e| e.id != id)
            .filter_map(|e| {
                let (w, h) = e.size();
                let bounds = Aabb::at_feet(e.pos, f64::from(w), f64::from(h));
                (bounds.intersects(near)
                    && self.root_vehicle(e.id) != root
                    && other_of(e, world).stops_vehicle())
                .then_some(bounds)
            })
            .collect()
    }

    /// `Entity.canCollideWith` for a ridden mob: what `canBeCollidedWith`
    /// it, but those riding along with it.
    fn mob_colliders(&self, id: i32, near: &Aabb, feet: f64, kind: EntityKind) -> Vec<Aabb> {
        let root = self.root_vehicle(id);
        self.by_id
            .values()
            .filter(|e| e.id != id && self.root_vehicle(e.id) != root)
            .filter_map(|e| e.collider_for(feet, kind))
            .filter(|b| b.intersects(near))
            .collect()
    }

    /// `getRootVehicle`, by id.
    fn root_vehicle(&self, mut id: i32) -> i32 {
        for _ in 0..16 {
            match self.by_id.get(&id).and_then(|e| e.vehicle) {
                Some(vehicle) if self.by_id.contains_key(&vehicle) => id = vehicle,
                _ => break,
            }
        }
        id
    }

    /// `PlayerRideableJumping.onPlayerJump` on the steered mob.
    pub fn mount_jump(&mut self, power: i32) {
        let Some(Driven {
            id,
            sim: VehicleSim::Mob(mob, ridden),
        }) = &self.driven
        else {
            return;
        };
        let (ridden, on_ground) = (*ridden, mob.body.on_ground);
        let Some(entity) = self.by_id.get_mut(id) else {
            return;
        };
        let mut look = entity.appearance;
        let mount = entity.mount_mut();
        match ridden {
            Ridden::Horse => horse::on_player_jump(mount, &mut look, power, true),
            Ridden::Camel => camel::on_player_jump(mount, &mut look, power, on_ground),
            Ridden::Nautilus => nautilus::on_player_jump(mount, power),
            _ => {}
        }
        entity.appearance = look;
    }

    /// `LocalPlayer.jumpableVehicle` and its `getJumpCooldown`: `None`
    /// when the steered vehicle takes no charged jump now (`canJump`).
    #[must_use]
    pub fn jump_cooldown(&self, game_time: i64) -> Option<i32> {
        let Some(Driven {
            id,
            sim: VehicleSim::Mob(_, ridden),
        }) = &self.driven
        else {
            return None;
        };
        let entity = self.by_id.get(id)?;
        let cooldown = entity.mount().map_or(0, |m| m.dash_cooldown);
        match ridden {
            Ridden::Horse => Some(0),
            Ridden::Nautilus => Some(cooldown),
            Ridden::Camel => {
                (!camel::refuses_to_move(&entity.appearance, game_time)).then_some(cooldown)
            }
            _ => None,
        }
    }

    /// The steered boat's `deltaRotation`, which turns its rider.
    #[must_use]
    pub fn driven_turn(&self) -> Option<f32> {
        match &self.driven.as_ref()?.sim {
            VehicleSim::Boat(sim) => Some(sim.delta_rotation()),
            VehicleSim::Mob(..) => None,
        }
    }

    /// The steered vehicle as `ServerboundMoveVehiclePacket.fromEntity`
    /// sees it (`getClientPositionAndRotation`: the end of a teleport's
    /// glide while it runs), and the boat's paddles.
    #[must_use]
    pub fn driven_vehicle(&self) -> Option<DrivenVehicle> {
        let driven = self.driven.as_ref()?;
        let entity = self.by_id.get(&driven.id)?;
        let paddles = match &driven.sim {
            VehicleSim::Boat(sim) => Some(sim.paddles),
            VehicleSim::Mob(..) => None,
        };
        let at = entity.target();
        Some(DrivenVehicle {
            pos: at.pos,
            yaw: at.yaw,
            pitch: at.pitch,
            on_ground: entity.on_ground,
            paddles,
        })
    }

    /// `ClientPacketListener.handleMoveVehicle`: the server refused a move
    /// and puts the steered vehicle back (`absSnapTo`; its speed stays).
    /// Returns whether the player steers one, which then answers with
    /// where it is now.
    pub fn snap_driven(&mut self, pos: DVec3, yaw: f32, pitch: f32) -> bool {
        let Some(id) = self.driven.as_ref().map(|d| d.id) else {
            return false;
        };
        let Some(entity) = self.by_id.get_mut(&id) else {
            return false;
        };
        if pos.distance(entity.target().pos) > f64::from(1.0e-5_f32) {
            entity.lerp.cancel();
            entity.pos = pos;
            entity.prev_pos = pos;
            entity.yaw = yaw % 360.0;
            entity.pitch = pitch.clamp(-90.0, 90.0) % 360.0;
            entity.prev_yaw = entity.yaw;
            entity.prev_pitch = entity.pitch;
            self.position_riders();
        }
        true
    }

    /// Whether the steered vehicle's chunk is loaded, so the level ticks
    /// it (`ClientLevel.isTickingEntity`): call before its packets.
    pub fn update_driven_ticking(&mut self, level: &Level) {
        let ticking = self
            .driven
            .as_ref()
            .and_then(|d| self.by_id.get(&d.id))
            .is_some_and(|e| {
                level.is_loaded_at(
                    e.pos.x.floor().saturating_as::<i32>(),
                    e.pos.z.floor().saturating_as::<i32>(),
                )
            });
        self.flags.set(TrackerFlag::DrivenTicking, ticking);
    }

    /// `handleTeleportEntity` on the steered vehicle: a ticking one glides
    /// there in its three steps with the new speed (as does any with a
    /// relative position), one far away or out of the ticking level jumps
    /// and then answers with a move (see [`Self::take_vehicle_report`]).
    pub(super) fn teleport_driven(&mut self, p: &SetPosition) {
        let ticking = self.flags.on(TrackerFlag::DrivenTicking);
        let Some(entity) = self.by_id.get_mut(&p.id) else {
            return;
        };
        let now = entity.target();
        let to = absolute(p, now, entity.velocity);
        let has_relative = p.relative & (relative::X | relative::Y | relative::Z) != 0;
        let interpolate = ticking || has_relative;
        let glide = interpolate && now.pos.distance_squared(to.0.pos) <= TELEPORT_GLIDE_LIMIT;
        entity.velocity = to.1;
        if glide {
            entity.interpolate_to(&PositionPath::Linear(to.0.pos), to.0.yaw, to.0.pitch);
        } else {
            let before = Placement {
                pos: entity.prev_pos,
                yaw: entity.prev_yaw,
                pitch: entity.prev_pitch,
            };
            let old = absolute(p, before, DVec3::ZERO).0;
            entity.lerp.cancel();
            (entity.pos, entity.yaw, entity.pitch) = (to.0.pos, to.0.yaw, to.0.pitch);
            (entity.prev_pos, entity.prev_yaw, entity.prev_pitch) = (old.pos, old.yaw, old.pitch);
        }
        entity.on_ground = p.on_ground;
        if !glide {
            self.flags.set(TrackerFlag::VehicleReport, true);
            self.flags.set(TrackerFlag::SeatJumped, true);
            self.position_riders();
        }
    }

    /// Whether a teleport jumped the steered vehicle since the last call,
    /// which vanilla answers by seating the rider again and a
    /// `ServerboundMoveVehiclePacket`.
    pub fn take_vehicle_report(&mut self) -> bool {
        self.flags.take(TrackerFlag::VehicleReport)
    }
}

/// `PositionMoveRotation.calculateAbsolute`: where a teleport puts
/// something at `from` moving at `velocity`, and its new velocity.
fn absolute(packet: &SetPosition, from: Placement, velocity: DVec3) -> (Placement, DVec3) {
    let is_relative = |flag: i32| packet.relative & flag != 0;
    let add = |flag: i32, current: f64, new: f64| {
        if is_relative(flag) {
            current + new
        } else {
            new
        }
    };
    let turn = |flag: i32, current: f32, new: f32| {
        if is_relative(flag) {
            current + new
        } else {
            new
        }
    };
    let to = match &packet.pos {
        PositionPath::Linear(to) => *to,
        PositionPath::Stepped { steps, .. } => steps.last().map_or([0.0; 3], |(to, _)| *to),
    };
    let speed = packet.velocity.unwrap_or_default();
    let placement = Placement {
        pos: DVec3::new(
            add(relative::X, from.pos.x, to[0]),
            add(relative::Y, from.pos.y, to[1]),
            add(relative::Z, from.pos.z, to[2]),
        ),
        yaw: turn(relative::Y_ROT, from.yaw, packet.yaw),
        pitch: turn(relative::X_ROT, from.pitch, packet.pitch).clamp(-90.0, 90.0),
    };
    let current = if is_relative(relative::ROTATE_DELTA) {
        let pitch_turn = f64::from(from.pitch - placement.pitch).to_radians();
        let yaw_turn = f64::from(from.yaw - placement.yaw).to_radians();
        y_rot(
            x_rot(velocity, pitch_turn.nearest_as::<f32>()),
            yaw_turn.nearest_as::<f32>(),
        )
    } else {
        velocity
    };
    let velocity = DVec3::new(
        add(relative::DELTA_X, current.x, speed[0]),
        add(relative::DELTA_Y, current.y, speed[1]),
        add(relative::DELTA_Z, current.z, speed[2]),
    );
    (placement, velocity)
}

/// `Vec3.xRot`.
fn x_rot(v: DVec3, radians: f32) -> DVec3 {
    let (sin, cos) = (
        f64::from(angle::sin(radians)),
        f64::from(angle::cos(radians)),
    );
    DVec3::new(v.x, v.y * cos + v.z * sin, v.z * cos - v.y * sin)
}

/// `Vec3.yRot`.
fn y_rot(v: DVec3, radians: f32) -> DVec3 {
    let (sin, cos) = (
        f64::from(angle::sin(radians)),
        f64::from(angle::cos(radians)),
    );
    DVec3::new(v.x * cos + v.z * sin, v.y, v.z * cos - v.x * sin)
}

/// The steered vehicle's [`Body`], from its tracked entity.
fn body_of(entity: &ClientEntity) -> Body {
    let (width, height) = entity.size();
    Body {
        pos: entity.pos,
        yaw: entity.yaw,
        width: f64::from(width),
        height: f64::from(height),
        velocity: entity.velocity,
        on_ground: entity.on_ground,
        no_gravity: entity.appearance.flags.on(AppearanceFlag::NoGravity),
        support: entity.support,
    }
}

/// A ridden mob's [`Mob`] as it is when the player takes it over.
fn mob_of(entity: &mut ClientEntity, body: Body) -> Mob {
    let mut mob = Mob {
        body,
        pitch: entity.pitch,
        eye_height: f64::from(entity.eye_height()),
        attributes: attributes_of(entity),
        effects: entity.mount_mut().effects,
        sprinting: false,
        horizontal_collision: false,
        fluids: Heights::default(),
        speed: entity.movement_speed,
        stuck: DVec3::ZERO,
        movements: Movements::default(),
    };
    refresh(&mut mob, entity, body);
    mob
}

/// What the server or the tracker may have changed since the last tick.
fn refresh(mob: &mut Mob, entity: &mut ClientEntity, body: Body) {
    mob.body = body;
    mob.pitch = entity.pitch;
    mob.eye_height = f64::from(entity.eye_height());
    mob.attributes = attributes_of(entity);
    mob.effects = entity.mount_mut().effects;
    // `Entity.isSprinting`: shared flag 3.
    mob.sprinting = entity.appearance.shared_flags & (1 << 3) != 0;
}

fn attributes_of(entity: &mut ClientEntity) -> Attributes {
    let (speed, jump_strength, step_height) = (
        entity.movement_speed,
        entity.jump_strength,
        entity.step_height,
    );
    let ride = entity.mount_mut().attributes;
    Attributes {
        speed,
        flying_speed: ride.flying_speed,
        jump_strength,
        step_height,
        gravity: ride.gravity,
        movement_efficiency: ride.movement_efficiency,
        water_movement_efficiency: ride.water_movement_efficiency,
        friction_modifier: ride.friction_modifier,
        air_drag_modifier: ride.air_drag_modifier,
    }
}

/// What `canVehicleCollide` reads of a tracked entity.
fn other_of(entity: &ClientEntity, world: &DriveWorld) -> Other {
    let living = entity.is_living();
    let alive = !living || entity.appearance.health > 0.0;
    let spectator = entity.kind == EntityKind::Player && (world.spectator)(entity.uuid);
    let flags = &entity.appearance.flags;
    Other {
        kind: entity.kind,
        pose: entity.appearance.pose,
        flags: Bits::NONE
            .with(OtherFlag::Alive, alive)
            .with(OtherFlag::Living, living)
            .with(OtherFlag::Spectator, spectator)
            .with(
                OtherFlag::Climbing,
                living && !spectator && on_climbable(world.level, entity.pos),
            )
            .with(OtherFlag::Carrying, !entity.passengers.is_empty())
            .with(
                OtherFlag::StaysStill,
                flags.on(AppearanceFlag::GhastStaysStill),
            )
            .with(
                OtherFlag::Frozen,
                !flags.on(AppearanceFlag::CreakingCanMove),
            ),
    }
}

fn drive_boat(
    sim: &mut boat::BoatSim,
    entity: &mut ClientEntity,
    world: &Surroundings,
    mut body: Body,
    input: boat::BoatInput,
) {
    sim.tick(world, &mut body);
    sim.set_input(input);
    entity.mount_mut().boat_input = input;
    entity.pos = body.pos;
    entity.yaw = body.yaw;
    entity.velocity = body.velocity;
    entity.on_ground = body.on_ground;
    entity.support = body.support;
    // `setPaddleState` on the client, then the paddles' clocks.
    entity.appearance.paddles = sim.paddles;
    entity.paddles.tick(sim.paddles);
}

fn drive_mob(
    mob: &mut Mob,
    ridden: Ridden,
    entity: &mut ClientEntity,
    world: &Surroundings,
    rider: RiderInput,
) {
    refresh(mob, entity, body_of(entity));
    let traits = ridden.traits(entity);
    let mut look = entity.appearance;
    let mut mount = *entity.mount_mut();
    // `LivingEntity.aiStep`: no travel for a dead mob, which `drive` already left.
    ridden.tick(&mut Ride {
        world,
        mob,
        rider,
        mount: &mut mount,
        look: &mut look,
        traits,
    });
    *entity.mount_mut() = mount;
    entity.appearance = look;
    let moved = mob.body.pos - entity.pos;
    entity.pos = mob.body.pos;
    entity.velocity = mob.body.velocity;
    entity.on_ground = mob.body.on_ground;
    entity.support = mob.body.support;
    // `tickRidden`: `yRotO = yBodyRot = yHeadRot = getYRot()`.
    entity.yaw = mob.body.yaw;
    entity.prev_yaw = mob.body.yaw;
    entity.pitch = mob.pitch;
    entity.body = mob.body.yaw;
    entity.head = mob.body.yaw;
    // `calculateEntityAnimation`, along the ground but for a flier.
    let distance = if ridden == Ridden::HappyGhast {
        moved.length()
    } else {
        (moved.x * moved.x + moved.z * moved.z).sqrt()
    };
    if entity.vehicle.is_none() {
        entity.update_walk_animation(distance.nearest_as::<f32>());
    }
}
