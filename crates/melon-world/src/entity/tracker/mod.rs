//! The entities the server tracks for this client (vanilla `ClientLevel`'s entities).

use melon_core::util::random::JavaRandom;
use std::collections::HashMap;

use glam::{DVec3, Vec3};
use melon_protocol::component::Component;
use pumpkin_data::attributes::Attributes as AttributeId;
use pumpkin_data::entity::EntityType;
use pumpkin_data::item_stack::ItemStack;

use super::appearance::{self, Appearance};
use super::display;
use super::interaction_box;
use super::keyframe::AnimationState;
use super::kind::EntityKind;
use super::living::{
    BodyRotation, LivingRenderState, Lying, Swim, SwimTurn, rot_lerp, tick_head_turn,
};
use super::magic_name::Magic;
use super::mobs::{
    self, armadillo, breeze, camel, copper_golem, creaking, feline, fox, golem, horse, sniffer,
    warden,
};
use super::movement::bubble_column;
use super::movement::mount::{Mount, RideAttributes};
use super::movement::{camel as camel_ride, nautilus as nautilus_ride};
use super::ride;
use super::walk::WalkAnimation;
use crate::block_placement::Dir;
use crate::command_block::CommandBlock;
use crate::entity::appearance::ThingFlag;
use crate::entity::wire::{
    AddEntity, EVENT_DEATH, EntityPacket, EquipmentSlot, MoveEntity, PositionPath, SetPosition,
    relative,
};
use crate::item_model::KeyedStack;
use crate::level::Level;
use crate::physics::{self, Aabb};
use crate::player::hands::{Hand, SwingState};
use melon_core::bits::Bits;
use melon_core::math::wrap_degrees;
use miraculix::cast::Cast;

mod drive;
mod entities;
mod hook;
mod interpolation;
mod movement;
mod pickup;
mod pose;
mod push;
mod range;
mod rocket;
#[cfg(test)]
mod tests;
mod tick;

pub use drive::{DriveInput, DriveWorld, DrivenVehicle};
pub use entities::Entities;
pub use hook::{KineticHit, OwnBody};
use interpolation::{Interpolation, Placement};
pub use rocket::{RocketHolder, hand_holding_rocket};

/// `LivingEntity`'s interpolation and head lerp.
const LERP_STEPS: u32 = 3;
/// A move farther than this jumps instead of gliding there.
const SNAP_DISTANCE: f64 = 64.0;
/// `LivingEntity.hurtDuration`.
pub const HURT_DURATION: i32 = 10;
/// `LivingEntity.tickDeath`: the server removes the body after 20 ticks.
pub const DEATH_DURATION: i32 = 25;
/// `Creeper.maxSwell`.
const MAX_SWELL: i32 = 30;
/// `Entity.getDefaultGravity` of a falling block and primed TNT.
const GRAVITY: f64 = 0.04;
/// `Entity.getAirDrag`.
const AIR_DRAG: f32 = 0.98;
/// `VecDeltaCodec`'s steps per block.
const DELTA_STEPS: f64 = 4096.0;

/// What an entity holds and wears.
#[derive(Clone, Default)]
pub struct Equipment {
    slots: [Option<ItemStack>; 8],
    /// Something in the saddle slot; only whether, for riding on a click.
    pub saddled: bool,
}

impl Equipment {
    fn index(slot: EquipmentSlot) -> usize {
        match slot {
            EquipmentSlot::MainHand => 0,
            EquipmentSlot::OffHand => 1,
            EquipmentSlot::Feet => 2,
            EquipmentSlot::Legs => 3,
            EquipmentSlot::Chest => 4,
            EquipmentSlot::Head => 5,
            EquipmentSlot::Body => 6,
            EquipmentSlot::Saddle => 7,
        }
    }

    pub fn set(&mut self, slot: EquipmentSlot, stack: ItemStack) {
        if slot == EquipmentSlot::Saddle {
            self.saddled = !stack.is_empty();
        }
        let i = Self::index(slot);
        self.slots[i] = (!stack.is_empty()).then_some(stack);
    }

    /// Whether nothing is held or worn.
    pub fn is_empty(&self) -> bool {
        self.slots.iter().all(Option::is_none)
    }

    /// The stack in `slot`, empty if none.
    #[must_use]
    pub fn get(&self, slot: EquipmentSlot) -> &ItemStack {
        self.slots[Self::index(slot)]
            .as_ref()
            .unwrap_or(ItemStack::EMPTY)
    }

    /// The worn pieces by `ArmorSlot::ALL`: head, chest, legs, feet.
    #[must_use]
    pub fn armor(&self) -> [&ItemStack; 4] {
        [
            EquipmentSlot::Head,
            EquipmentSlot::Chest,
            EquipmentSlot::Legs,
            EquipmentSlot::Feet,
        ]
        .map(|slot| self.get(slot))
    }

    #[must_use]
    pub fn hand(&self, hand: Hand) -> &ItemStack {
        self.get(match hand {
            Hand::Main => EquipmentSlot::MainHand,
            Hand::Off => EquipmentSlot::OffHand,
        })
    }
}

melon_core::bits! {
    /// [`ClientEntity`]'s on/off fields.
    enum EntityMark {
        WasOnGround,
        /// The name changed and its effect (`Magic`) is not worked out yet.
        NamePending,
        /// `isPickable`, from the type once rather than at every pick.
        Pickable,
        /// The local player steers it: the client moves it.
        Driven,
        /// Its last move hit a wall (`horizontalCollision`).
        HorizontalCollision,
    }
}

/// `LivingEntity.hurtTime`, `hurtDir` and `deathTime`.
#[derive(Clone, Copy, Debug, Default)]
struct Wince {
    hurt_time: i32,
    /// Only a player's turns (`Player.animateHurt`).
    hurt_dir: f32,
    death_time: i32,
}

/// One tracked entity. Angles are vanilla's degrees (yaw 0 faces south).
#[derive(Clone)]
pub struct ClientEntity {
    pub id: i32,
    pub uuid: uuid::Uuid,
    pub kind: EntityKind,
    pub ty: &'static EntityType,
    /// `VecDeltaCodec.base`.
    base: DVec3,
    pos: DVec3,
    prev_pos: DVec3,
    /// `Entity.deltaMovement`, per tick.
    velocity: DVec3,
    yaw: f32,
    prev_yaw: f32,
    pitch: f32,
    prev_pitch: f32,
    head: f32,
    prev_head: f32,
    body: f32,
    prev_body: f32,
    lerp: Interpolation,
    head_lerp: Option<(f32, u32)>,
    body_rotation: BodyRotation,
    pub walk: WalkAnimation,
    pub swing: SwingState,
    wince: Wince,
    age: u32,
    /// A mod movement state it began (`melon:movement`'s `Started`) and the
    /// ticks since, for the mod's look; gone after [`CUSTOM_MOVE_TICKS`].
    // TODO(mods): stored only; no hook yet lets a mod pose or draw it.
    custom_move: Option<(String, u32)>,
    /// `getTicksUsingItem`: ticks since it began using an item.
    using_ticks: u32,
    /// A cat's lying amounts, this tick's and last tick's.
    feline: (feline::Amounts, feline::Amounts),
    /// `Wolf.interestedAngle`, this tick's and last tick's.
    interest: (f32, f32),
    /// A horse's eating, rearing and mouth amounts, likewise.
    equine: (horse::Amounts, horse::Amounts),
    /// A rabbit's hop and idle timers.
    rabbit: mobs::rabbit::RabbitClock,
    /// A camel's idle timeout.
    camel: camel::CamelClock,
    /// Fox crouch amount, this tick and last.
    fox_crouch: (f32, f32),
    /// Polar bear stand animation, 0..6, this tick and last.
    polar_stand: (f32, f32),
    /// Ticks spent in the armadillo's current synced state.
    armadillo_ticks: u32,
    armadillo_seen: i32,
    /// Ticks since `camel_pose_tick` last changed.
    camel_pose_age: u32,
    camel_seen_tick: i64,
    /// The keyframe animation clocks (`AnimationState`s), by slot.
    pub anim: [AnimationState; mobs::ANIMATION_SLOTS],
    /// An iron golem's arm swing and flower offer, in ticks left.
    golem: (i32, i32),
    /// A warden's tendrils and heartbeat.
    pub warden: mobs::warden::WardenClock,
    /// `EnderDragon.flightHistory`; `None` for any other kind.
    dragon_flight: Option<Box<mobs::dragon::FlightHistory>>,
    /// An illusioner's mirror images; `None` for any other kind.
    illusion: Option<Box<crate::entity::illusion::Illusion>>,
    /// Sounds the entity makes itself this tick (a warden's heartbeat),
    /// with their pitch.
    pub(super) sounds: Vec<(&'static str, f32)>,
    /// `Entity.random`: what the entity rolls on the client, its voice.
    random: JavaRandom,
    swell: i32,
    prev_swell: i32,
    /// `Chicken.flap`, `flapSpeed` and `flapping`, with last tick's.
    flap: f32,
    prev_flap: f32,
    flap_speed: f32,
    prev_flap_speed: f32,
    flapping: f32,
    /// `swimAmount` now and a tick ago, and whether the swimming box is in water.
    swim_amount: f32,
    prev_swim_amount: f32,
    pub in_water: bool,
    /// Which way the bed it sleeps in lies (`getBedOrientation`), as of the tick.
    bed: Option<Dir>,
    /// Moved sideways this tick (`horizontalDistanceSqr > 1.0E-7`).
    pub moving: bool,
    /// `AbstractCubeMob.squish`, its last tick's and `targetSquish`.
    squish: f32,
    prev_squish: f32,
    target_squish: f32,
    /// `Shulker.currentPeekAmount` now and a tick ago.
    peek: f32,
    prev_peek: f32,
    /// The [`EntityMark`]s that are on.
    marks: Bits<EntityMark>,
    /// A boat's paddle clocks.
    paddles: mobs::vehicle::Paddles,
    /// `Squid.aiStep`'s swimming.
    squid: mobs::squid::Swim,
    /// `Guardian.aiStep`'s tail and spikes.
    guardian: mobs::guardian::Swim,
    /// `Axolotl`'s four eased factors.
    axolotl: mobs::axolotl::Animators,
    pub on_ground: bool,
    /// `Entity.mainSupportingBlockPos`, for the block factor.
    support: crate::physics::Support,
    pub appearance: Appearance,
    /// `Entity.getCustomName` as plain text, for the name tag.
    pub custom_name: Option<Box<Component>>,
    pub equipment: Equipment,
    /// `ItemEntity.DATA_ITEM`: the dropped stack.
    pub item: KeyedStack,
    /// A display entity's data and easing, for those.
    pub display: Option<Box<display::DisplayState>>,
    /// An `Interaction`'s synced box and response flag.
    pub interaction: Option<interaction_box::InteractionBox>,
    /// An item frame's facing (`Direction.get3DDataValue`, from the spawn data).
    pub hang: i32,
    pub frame_turn: i32,
    /// `ItemEntity.bobOffs`.
    pub bob_offs: f32,
    /// `Leashable.getLeashHolder`: the entity holding its lead, by id.
    pub leash_holder: Option<i32>,
    /// `TamableAnimal.getOwnerReference`: who tamed it. Boxed, as few
    /// entities have one: 8 bytes each rather than 17.
    pub(crate) tame_owner: Option<Box<uuid::Uuid>>,
    /// What it rides (`getVehicle`), and who rides it (`getPassengers`), in order.
    pub vehicle: Option<i32>,
    pub passengers: Vec<i32>,
    /// `Attributes.MAX_HEALTH`: the type's, until the server says more.
    pub max_health: f32,
    /// `Attributes.MOVEMENT_SPEED`, `JUMP_STRENGTH` and `STEP_HEIGHT`.
    movement_speed: f32,
    jump_strength: f32,
    step_height: f32,
    /// `Attributes.SCALE` (`LivingEntity.getScale`): the box and the model
    /// grow with it.
    scale_attribute: f32,
    /// `Attributes.NAME_TAG_DISTANCE` and `BELOW_NAME_DISTANCE`, in blocks.
    pub name_tag_distance: f32,
    pub below_name_distance: f32,
    /// The body turn of the living vehicle it rides, last tick's and this tick's.
    vehicle_body: Option<(f32, f32)>,
    /// `EvokerFangs.lifeTicks` once the bite began (`clientSideAttackStarted`).
    pub fangs_life: Option<i32>,
    /// `AbstractArrow.shakeTime`: ticks left of the wobble when it sticks.
    pub arrow_shake: i32,
    /// `SulfurCube.fuse` or `MinecartTNT.fuse`: ticks until it blows, -1
    /// unlit.
    pub fuse_ticks: i32,
    /// A mannequin's profile and description; `None` for anything else.
    pub mannequin: Option<Box<Mannequin>>,
    /// `MinecartCommandBlock.getCommandBlock`; `None` for anything else.
    pub command_block: Option<Box<CommandBlock>>,
    /// `EnderDragon.nearestCrystal`: the end crystal healing it, by id.
    pub nearest_crystal: Option<i32>,
    /// What vanilla keeps on a rideable entity between rides; made when
    /// first needed.
    mount: Option<Box<Mount>>,
    /// A bobber's simulation and a kinetic hit's feedback.
    gear: hook::Gear,
}

/// `Mannequin`'s synced look.
#[derive(Clone, Debug)]
pub struct Mannequin {
    /// `DATA_PROFILE`.
    pub profile: crate::head_profile::AvatarProfile,
    /// `DATA_DESCRIPTION`: the line under its name, the "Mannequin" label
    /// until the server says otherwise; `None` once hidden.
    pub description: Option<Component>,
}

impl Default for Mannequin {
    fn default() -> Self {
        Self {
            profile: crate::head_profile::AvatarProfile::default(),
            description: Some(Component::translatable(
                "entity.minecraft.mannequin.label",
                Vec::new(),
            )),
        }
    }
}

/// How long a started mod movement state stays on an entity.
pub(crate) const CUSTOM_MOVE_TICKS: u32 = 40;

impl ClientEntity {
    /// An entity of `ty` in its default state at the origin, as a spawn
    /// packet would make it; `None` for a type that can't be made.
    #[must_use]
    pub fn fresh(ty: &EntityType, id: i32) -> Option<Self> {
        Self::spawn(&AddEntity {
            id,
            uuid: uuid::Uuid::nil(),
            kind: i32::from(ty.id),
            pos: [0.0; 3],
            velocity: [0.0; 3],
            pitch: 0.0,
            yaw: 0.0,
            head_yaw: 0.0,
            data: 0,
        })
    }

    /// `recreateFromPacket`; `None` for a type the registry doesn't know.
    pub fn spawn(add: &AddEntity) -> Option<Self> {
        let (ty, kind) = spawn_type(add)?;
        let (pos, attrs) = (DVec3::from_array(add.pos), type_attrs(ty));
        Some(Self {
            id: add.id,
            uuid: add.uuid,
            kind,
            ty,
            base: pos,
            pos,
            prev_pos: pos,
            velocity: DVec3::from_array(add.velocity),
            yaw: add.yaw,
            prev_yaw: add.yaw,
            pitch: add.pitch,
            prev_pitch: add.pitch,
            head: add.head_yaw,
            prev_head: add.head_yaw,
            body: add.head_yaw,
            prev_body: add.head_yaw,
            lerp: Interpolation::default(),
            head_lerp: None,
            body_rotation: BodyRotation::default(),
            walk: WalkAnimation::default(),
            swing: SwingState::default(),
            wince: Wince::default(),
            age: 0,
            custom_move: None,
            using_ticks: 0,
            feline: Default::default(),
            interest: (0.0, 0.0),
            equine: Default::default(),
            rabbit: mobs::rabbit::RabbitClock::new(add.id),
            camel: camel::CamelClock::new(add.id),
            fox_crouch: (0.0, 0.0),
            polar_stand: (0.0, 0.0),
            armadillo_ticks: 0,
            armadillo_seen: i32::MIN,
            camel_pose_age: 0,
            camel_seen_tick: 0,
            anim: Default::default(),
            golem: (0, 0),
            warden: mobs::warden::WardenClock::default(),
            dragon_flight: None,
            illusion: (kind == EntityKind::Illusioner).then(Box::default),
            sounds: Vec::new(),
            random: JavaRandom::create(),
            swell: 0,
            prev_swell: 0,
            flap: 0.0,
            prev_flap: 0.0,
            flap_speed: 0.0,
            prev_flap_speed: 0.0,
            swim_amount: 0.0,
            prev_swim_amount: 0.0,
            in_water: false,
            bed: None,
            moving: false,
            squish: 0.0,
            prev_squish: 0.0,
            target_squish: 0.0,
            peek: 0.0,
            prev_peek: 0.0,
            marks: spawn_marks(ty),
            paddles: mobs::vehicle::Paddles::default(),
            squid: mobs::squid::Swim::new(add.id),
            guardian: mobs::guardian::Swim::new(add.id),
            axolotl: mobs::axolotl::Animators::default(),
            flapping: 1.0,
            on_ground: false,
            support: crate::physics::Support::default(),
            custom_name: None,
            appearance: Appearance::holding_block(spawn_block_state(kind, add.data)),
            equipment: Equipment::default(),
            item: KeyedStack::new(ItemStack::EMPTY.clone()),
            display: None,
            interaction: None,
            hang: add.data,
            frame_turn: 0,
            bob_offs: bob_offset(add.uuid),
            leash_holder: None,
            tame_owner: None,
            vehicle: None,
            passengers: Vec::new(),
            max_health: attrs[0],
            movement_speed: attrs[1],
            jump_strength: attrs[2],
            step_height: attrs[3],
            scale_attribute: attrs[4],
            name_tag_distance: attrs[5],
            below_name_distance: attrs[6],
            vehicle_body: None,
            fangs_life: None,
            arrow_shake: 0,
            fuse_ticks: -1,
            command_block: (ty.id == EntityType::COMMAND_BLOCK_MINECART.id).then(Box::default),
            mannequin: (kind == EntityKind::Mannequin).then(Default::default),
            nearest_crystal: None,
            mount: None,
            gear: hook::Gear::new(kind, add.data),
        })
    }

    /// The UUID of the player who tamed it, when the server synced one.
    #[must_use]
    pub fn tame_owner(&self) -> Option<uuid::Uuid> {
        self.tame_owner.as_deref().copied()
    }

    fn apply(&mut self, packet: EntityPacket) {
        match packet {
            EntityPacket::Move(m) => self.relative_move(&m),
            EntityPacket::SetPosition(p) => self.set_position(&p),
            EntityPacket::Motion { velocity, .. } if self.kind == EntityKind::Player => {
                self.gear.flight.lerp_motion(DVec3::from_array(velocity));
            }
            EntityPacket::Motion { velocity, .. } => self.velocity = DVec3::from_array(velocity),
            EntityPacket::AddMotion { impulse, .. } => self.velocity += DVec3::from_array(impulse),
            EntityPacket::HeadRotation { yaw, .. } => self.head_lerp = Some((yaw, LERP_STEPS)),
            EntityPacket::Data { values, .. } => {
                for (index, value) in &values {
                    self.apply_value(*index, value);
                }
            }
            EntityPacket::Equipment { slots, .. } => {
                for (slot, stack) in slots {
                    self.equipment.set(slot, stack);
                }
            }
            EntityPacket::Hurt { yaw, .. } => {
                if self.kind == EntityKind::Player {
                    self.wince.hurt_dir = yaw;
                }
                self.wince.hurt_time = HURT_DURATION;
            }
            EntityPacket::Damage { .. } => self.wince.hurt_time = HURT_DURATION,
            EntityPacket::Swing { hand, swing, .. } => {
                self.swing.start_if_able(hand, swing);
            }
            EntityPacket::Event { event, .. } => self.apply_event(event),
            EntityPacket::Leash { holder, .. } => self.leash_holder = holder,
            EntityPacket::Attributes { values, .. } => self.apply_attributes(&values),
            EntityPacket::Add(_)
            | EntityPacket::Remove(_)
            | EntityPacket::Take { .. }
            | EntityPacket::Passengers { .. } => {}
        }
    }
    /// One `SynchedEntityData` value: the held item, a mannequin's, a frame's,
    /// an interaction's or display's, else the appearance's.
    fn apply_value(&mut self, index: u8, value: &crate::entity::wire::DataValue) {
        // `ItemEntity.DATA_ITEM`, and the thrown items', rockets' and
        // spawners' stack (index 8 of each).
        let holds_item = match self.kind {
            EntityKind::Item => index == pumpkin_data::tracked_data::item::DATA_ITEM.id.0,
            EntityKind::ThrownItem
            | EntityKind::FireworkRocket
            | EntityKind::OminousItemSpawner => index == 8,
            _ => false,
        };
        if holds_item && let crate::entity::wire::DataValue::Item(stack) = value {
            self.item.set((**stack).clone());
        }
        if let Some(block) = &mut self.command_block {
            use crate::entity::wire::DataValue;
            use pumpkin_data::tracked_data::command_block_minecart as m;
            match value {
                DataValue::String(command) if index == m::DATA_ID_COMMAND_NAME.id.0 => {
                    command.as_ref().clone_into(&mut block.command);
                }
                DataValue::Text(output) if index == m::DATA_ID_LAST_OUTPUT.id.0 => {
                    block.last_output = Some((**output).clone());
                }
                _ => {}
            }
        }
        if let Some(mannequin) = &mut self.mannequin {
            use pumpkin_data::tracked_data::mannequin as m;
            match value {
                crate::entity::wire::DataValue::Profile(profile)
                    if index == m::DATA_PROFILE.id.0 =>
                {
                    mannequin.profile = (**profile).clone();
                }
                crate::entity::wire::DataValue::Name(text) if index == m::DATA_DESCRIPTION.id.0 => {
                    mannequin.description = text.as_deref().cloned();
                }
                _ => {}
            }
        }
        if self.kind.is_item_frame() {
            match (index, value) {
                (9, crate::entity::wire::DataValue::Item(stack)) => {
                    self.item.set((**stack).clone());
                }
                (10, v) => self.frame_turn = v.int().unwrap_or(0),
                _ => {}
            }
        }
        if appearance::owner_index(self.kind) == Some(index) {
            if let Some(owner) = value.entity_ref() {
                self.tame_owner = owner.map(Box::new);
            }
            return;
        }
        if self.kind == EntityKind::Interaction
            && self
                .interaction
                .get_or_insert_with(Default::default)
                .apply(index, value)
        {
            return;
        }
        if self.kind.is_display() && index >= 8 {
            self.display
                .get_or_insert_with(Default::default)
                .apply(self.kind, index, value);
            return;
        }
        if self.apply_hook_value(index, value) {
            return;
        }
        if self.kind == EntityKind::Other && melon_core::probe::enabled() {
            melon_core::probe::note(
                "entity.data",
                format!("{} #{index}", self.ty.resource_name),
                || format!("{value:?}"),
            );
        }
        let thing = self.appearance.thing;
        let living = self.is_living();
        self.appearance.apply((self.kind, living), index, value);
        self.ride_data_synced(index);
        let now = self.appearance.thing;
        // `AbstractArrow.onSyncedDataUpdated`: it shakes as it sticks.
        if now.flags.on(ThingFlag::InGround)
            && !thing.flags.on(ThingFlag::InGround)
            && self.age > 0
            && self.arrow_shake <= 0
        {
            self.arrow_shake = mobs::projectile::ARROW_SHAKE_TICKS;
        }
        // `SulfurCube.onSyncedDataUpdated(MAX_FUSE)`.
        if now.max_fuse != thing.max_fuse {
            self.fuse_ticks = now.max_fuse;
        }
        if index == appearance::CUSTOM_NAME_INDEX
            && let Some(name) = value.name()
        {
            self.custom_name = name.cloned().map(Box::new);
            self.marks.set(EntityMark::NamePending, true);
        }
    }

    /// `handleEntityEvent`: what an event starts or ends.
    fn apply_event(&mut self, event: u8) {
        if event == EVENT_DEATH && self.kind != EntityKind::Player {
            self.appearance.health = 0.0;
        }
        if self.kind.is_squid() && event == mobs::squid::EVENT_STROKE {
            self.squid.stroke();
        }
        if self.kind == EntityKind::Minecart
            && self.ty.resource_name == "tnt_minecart"
            && event == mobs::vehicle::EVENT_PRIME_TNT
        {
            self.fuse_ticks = crate::entity::appearance::DEFAULT_FUSE;
        }
        if self.kind == EntityKind::EvokerFangs && event == mobs::projectile::EVENT_FANGS_ATTACK {
            self.fangs_life = Some(mobs::projectile::FANGS_LIFE_TICKS);
        }
        // `AbstractBoat.handleBubbleColumnEffect`: only where the client moves it.
        if self.kind == EntityKind::Boat && self.marks.on(EntityMark::Driven) {
            let down = event == bubble_column::EVENT_DRAG_DOWN;
            if down || event == bubble_column::EVENT_PUSH_UP {
                self.velocity = bubble_column::surface_effect(self.velocity, down);
            }
        }
        if self.kind == EntityKind::Rabbit && event == mobs::rabbit::EVENT_JUMP {
            self.rabbit.jump();
        }
        if self.kind == EntityKind::Warden {
            self.warden
                .event(event, &mut self.anim, self.age.wrapping_as::<i32>());
        }
        if self.kind == EntityKind::IronGolem {
            match event {
                golem::EVENT_ATTACK => self.golem.0 = golem::ATTACK_TICKS,
                golem::EVENT_OFFER_FLOWER => self.golem.1 = golem::OFFER_FLOWER_TICKS,
                golem::EVENT_STOP_OFFER_FLOWER => self.golem.1 = 0,
                _ => {}
            }
        }
    }

    /// The attributes the server synced.
    fn apply_attributes(&mut self, values: &[(i32, f64)]) {
        for &(attribute, value) in values {
            let value = value.nearest_as::<f32>();
            if attribute == crate::entity::wire::ATTRIBUTE_MAX_HEALTH {
                self.max_health = value;
            } else if attribute == crate::entity::wire::ATTRIBUTE_MOVEMENT_SPEED {
                self.movement_speed = value;
            } else if attribute == crate::entity::wire::ATTRIBUTE_JUMP_STRENGTH {
                self.jump_strength = value;
            } else if attribute == crate::entity::wire::ATTRIBUTE_STEP_HEIGHT {
                self.step_height = value;
            } else if attribute == crate::entity::wire::ATTRIBUTE_SCALE {
                self.scale_attribute = value;
            } else if attribute == crate::entity::wire::ATTRIBUTE_NAME_TAG_DISTANCE {
                self.name_tag_distance = value;
            } else if attribute == crate::entity::wire::ATTRIBUTE_BELOW_NAME_DISTANCE {
                self.below_name_distance = value;
            } else {
                self.apply_ride_attribute(attribute, value);
            }
        }
    }
}

impl ClientEntity {
    /// Its [`Mount`], made with its type's attributes the first time.
    pub(crate) fn mount_mut(&mut self) -> &mut Mount {
        let ty = self.ty;
        self.mount.get_or_insert_with(|| {
            use crate::entity::wire as w;
            let defaults = RideAttributes::default();
            Box::new(Mount {
                attributes: RideAttributes {
                    flying_speed: type_attr(ty, w::ATTRIBUTE_FLYING_SPEED, defaults.flying_speed),
                    gravity: f64::from(type_attr(
                        ty,
                        w::ATTRIBUTE_GRAVITY,
                        defaults.gravity.nearest_as::<f32>(),
                    )),
                    camera_distance: type_camera_distance(ty),
                    ..defaults
                },
                ..Mount::default()
            })
        })
    }

    /// Its [`Mount`], if it has one yet.
    #[must_use]
    pub fn mount(&self) -> Option<&Mount> {
        self.mount.as_deref()
    }

    /// `Attributes.CAMERA_DISTANCE`: how far back a third-person view of its rider goes.
    pub(crate) fn camera_distance(&self) -> f32 {
        self.mount().map_or_else(
            || type_camera_distance(self.ty),
            |mount| mount.attributes.camera_distance,
        )
    }

    /// The attributes only riding reads.
    fn apply_ride_attribute(&mut self, attribute: i32, value: f32) {
        use crate::entity::wire as w;
        let set: fn(&mut RideAttributes, f32) = match attribute {
            a if a == w::ATTRIBUTE_FLYING_SPEED => |r, v| r.flying_speed = v,
            a if a == w::ATTRIBUTE_GRAVITY => |r, v| r.gravity = f64::from(v),
            a if a == w::ATTRIBUTE_MOVEMENT_EFFICIENCY => |r, v| r.movement_efficiency = v,
            a if a == w::ATTRIBUTE_WATER_MOVEMENT_EFFICIENCY => {
                |r, v| r.water_movement_efficiency = v
            }
            a if a == w::ATTRIBUTE_FRICTION_MODIFIER => |r, v| r.friction_modifier = v,
            a if a == w::ATTRIBUTE_AIR_DRAG_MODIFIER => |r, v| r.air_drag_modifier = v,
            a if a == camera_distance_id() => |r, v| r.camera_distance = v,
            _ => return,
        };
        set(&mut self.mount_mut().attributes, value);
    }

    /// `onSyncedDataUpdated` of what riding keeps: a boost's start, a dash's cooldown.
    fn ride_data_synced(&mut self, index: u8) {
        use pumpkin_data::tracked_data as t;
        let first_tick = self.age == 0;
        match self.kind {
            EntityKind::Pig if index == t::pig::DATA_BOOST_TIME.id.0 => {
                let total = self.appearance.boost_time;
                self.mount_mut().steering.on_synced(total);
            }
            EntityKind::Strider if index == t::strider::DATA_BOOST_TIME.id.0 => {
                let total = self.appearance.boost_time;
                self.mount_mut().steering.on_synced(total);
            }
            EntityKind::Camel if !first_tick && index == t::camel::DASH.id.0 => {
                self.mount_mut().dash_synced(camel_ride::DASH_COOLDOWN);
            }
            EntityKind::CamelHusk if !first_tick && index == t::camel_husk::DASH.id.0 => {
                self.mount_mut().dash_synced(camel_ride::DASH_COOLDOWN);
            }
            EntityKind::Nautilus if !first_tick && index == t::nautilus::DASH.id.0 => {
                self.mount_mut().dash_synced(nautilus_ride::DASH_COOLDOWN);
            }
            EntityKind::ZombieNautilus if !first_tick && index == t::zombie_nautilus::DASH.id.0 => {
                self.mount_mut().dash_synced(nautilus_ride::DASH_COOLDOWN);
            }
            _ => {}
        }
    }
}

/// The type and kind `add` spawns, noted for the probe.
fn spawn_type(add: &AddEntity) -> Option<(&'static EntityType, EntityKind)> {
    let ty = EntityType::from_raw(u16::try_from(add.kind).ok()?)?;
    let kind = EntityKind::of(ty);
    note_spawn(add, ty, kind);
    Some((ty, kind))
}

/// The probe's count of spawns, and a note of the first of a kind not drawn.
fn note_spawn(add: &AddEntity, ty: &EntityType, kind: EntityKind) {
    if melon_core::probe::enabled() {
        melon_core::probe::count("entity.spawned", ty.resource_name);
        if kind == EntityKind::Other {
            melon_core::probe::note("entity.not_drawn", ty.resource_name, || {
                format!("first at {:?}, data {}", add.pos, add.data)
            });
        }
    }
}

/// The block a falling block or primed TNT shows from its spawn `data`.
fn spawn_block_state(kind: EntityKind, data: i32) -> u16 {
    match kind {
        EntityKind::FallingBlock => u16::try_from(data).unwrap_or(0),
        EntityKind::PrimedTnt => pumpkin_data::Block::TNT.default_state.id.as_u16(),
        _ => 0,
    }
}

/// The type's max health, speed, jump, step height, scale and name tag
/// distances, before the server syncs any.
fn type_attrs(ty: &EntityType) -> [f32; 7] {
    use crate::entity::wire as w;
    [
        type_attr(ty, w::ATTRIBUTE_MAX_HEALTH, 20.0),
        type_attr(ty, w::ATTRIBUTE_MOVEMENT_SPEED, 0.7),
        type_attr(ty, w::ATTRIBUTE_JUMP_STRENGTH, 0.42),
        type_attr(ty, w::ATTRIBUTE_STEP_HEIGHT, 0.6),
        type_attr(ty, w::ATTRIBUTE_SCALE, 1.0),
        type_attr(ty, w::ATTRIBUTE_NAME_TAG_DISTANCE, 64.0),
        type_attr(ty, w::ATTRIBUTE_BELOW_NAME_DISTANCE, 10.0),
    ]
}

/// `Attributes.CAMERA_DISTANCE`'s id.
fn camera_distance_id() -> i32 {
    i32::from(AttributeId::CAMERA_DISTANCE.id)
}

/// The type's `CAMERA_DISTANCE`, or the attribute's default.
fn type_camera_distance(ty: &EntityType) -> f32 {
    type_attr(
        ty,
        camera_distance_id(),
        AttributeId::CAMERA_DISTANCE
            .default_value
            .nearest_as::<f32>(),
    )
}

/// `VecDeltaCodec.decode`: an axis with no delta keeps the base exactly.
fn decode_delta(base: DVec3, [x, y, z]: [i16; 3]) -> DVec3 {
    let axis = |b: f64, d: i16| {
        if d == 0 {
            b
        } else {
            ((b * DELTA_STEPS).round() + f64::from(d)) / DELTA_STEPS
        }
    };
    DVec3::new(axis(base.x, x), axis(base.y, y), axis(base.z, z))
}

fn type_attr(ty: &EntityType, id: i32, fallback: f32) -> f32 {
    ty.attributes
        .iter()
        .find(|(a, _)| i32::from(a.id) == id)
        .map_or(fallback, |(_, v)| (*v).nearest_as::<f32>())
}

/// The [`EntityMark`]s a new entity starts with.
fn spawn_marks(ty: &EntityType) -> Bits<EntityMark> {
    Bits::NONE
        .with(EntityMark::WasOnGround, false)
        .with(EntityMark::NamePending, false)
        .with(EntityMark::Pickable, pickable(ty))
        .with(EntityMark::Driven, false)
}

/// `Entity.isPickable`.
fn pickable(ty: &EntityType) -> bool {
    // `EnderDragon.isPickable`: only its parts are.
    !ty.attributes.is_empty() && ty.id != EntityType::ENDER_DRAGON.id
        || ty.boat.is_some()
        || ty.resource_name.ends_with("minecart")
        || matches!(
            ty.resource_name,
            "end_crystal"
                | "tnt"
                | "falling_block"
                | "shulker_bullet"
                | "fireball"
                | "wind_charge"
                | "breeze_wind_charge"
                // `BlockAttachedEntity.isPickable`.
                | "painting"
                | "item_frame"
                | "glow_item_frame"
                | "cushion"
        )
        || ty.id == EntityType::LEASH_KNOT.id
        || ty.id == EntityType::INTERACTION.id
}

/// `ItemEntity.bobOffs`, which vanilla draws at random for each client.
fn bob_offset(uuid: uuid::Uuid) -> f32 {
    let (hi, lo) = uuid.as_u64_pair();
    let bits = (hi ^ lo.rotate_left(17)) >> 40;
    bits.nearest_as::<f32>() / (1u64 << 24).nearest_as::<f32>() * std::f32::consts::TAU
}
