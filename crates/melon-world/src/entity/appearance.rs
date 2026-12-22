//! What an entity's synced data (`SET_ENTITY_DATA`) says about how it looks.

use pumpkin_data::dye_color::DyeColor;
use pumpkin_data::tracked_data::{
    TrackedData, abstract_piglin, ageable_mob, allay, armadillo, armor_stand, avatar, axolotl, bat,
    bee, boat, bogged, camel, camel_husk, cat, chicken, copper_golem, cow, creaking, creeper,
    donkey, ender_dragon, enderman, entity, evoker, fox, frog, ghast, glow_squid, goat, guardian,
    hoglin, horse, illusioner, living_entity, llama, mob, mooshroom, mule, panda, parrot, phantom,
    pig, piglin, pillager, polar_bear, primed_tnt, pufferfish, rabbit, salmon, sheep, shulker,
    skeleton, slime, sniffer, snow_golem, strider, trader_llama, tropical_fish, turtle, vex,
    villager, vindicator, warden, wither, wolf, zombie, zombie_villager,
};
use pumpkin_data::tracked_data::{
    abstract_arrow, abstract_minecart, abstract_nautilus, arrow, cushion, end_crystal,
    experience_orb, firework_rocket, happy_ghast, minecart_furnace, nautilus, painting,
    sulfur_cube, thrown_trident, wither_skull, zombie_nautilus,
};

use super::kind::EntityKind;
use super::magic_name::Magic;
use super::player::{Arm, ShownParts};
use crate::entity::wire::DataValue;
use crate::entity::wire::{LIVING_OFF_HAND, LIVING_SPIN_ATTACK, LIVING_USING_ITEM};
use crate::player::hands::Hand;
use melon_core::bits::{Bit, Bits};
use miraculix::cast::Cast;

/// `PrimedTnt.DEFAULT_FUSE_TIME`.
pub(crate) const DEFAULT_FUSE: i32 = 80;

const fn index(data: TrackedData) -> u8 {
    data.id.0
}

/// `Entity.FLAG_SHIFT_KEY_DOWN` and `FLAG_INVISIBLE`.
const SHARED_ON_FIRE: u8 = 1;
const SHARED_CROUCHING: u8 = 1 << 1;
const SHARED_SPRINTING: u8 = 1 << 3;
const SHARED_SWIMMING: u8 = 1 << 4;
const SHARED_INVISIBLE: u8 = 1 << 5;
/// `Entity.FLAG_GLOWING`.
const SHARED_GLOWING: u8 = 1 << 6;
/// `Entity.FLAG_FALL_FLYING`.
const SHARED_FALL_FLYING: u8 = 1 << 7;
/// `Mob.MOB_FLAG_LEFTHANDED` and `MOB_FLAG_AGGRESSIVE`.
const MOB_LEFT_HANDED: u8 = 1 << 1;
const MOB_AGGRESSIVE: u8 = 1 << 2;
const MOB_NO_AI: u8 = 1 << 0;
/// `EnderDragonPhase.HOVERING`'s id, `DATA_PHASE`'s default.
const DRAGON_HOVERING: i32 = 10;
/// `Sheep`'s wool byte: colour in the low bits, sheared above.
const TAMABLE_SITTING: u8 = 1;
const TAMABLE_TAME: u8 = 4;

/// `Entity.DATA_CUSTOM_NAME`'s index.
pub(crate) const CUSTOM_NAME_INDEX: u8 = index(entity::DATA_CUSTOM_NAME);
/// `LivingEntity.SLEEPING_POS_ID`'s index.
pub const SLEEPING_POS_INDEX: u8 = index(living_entity::SLEEPING_POS_ID);
/// `Entity.DATA_POSE`'s index.
pub const POSE_INDEX: u8 = index(entity::DATA_POSE);

const WOOL_COLOR: u8 = 0x0F;
const WOOL_SHEARED: u8 = 0x10;
/// `Pose.STANDING`'s, `SLEEPING`'s, `SWIMMING`'s and `CROUCHING`'s ids.
const POSE_STANDING: i32 = 0;
const POSE_FALL_FLYING: i32 = 1;
const POSE_SLEEPING: i32 = 2;
const POSE_SWIMMING: i32 = 3;
const POSE_CROUCHING: i32 = 5;

melon_core::bits! {
    /// [`Appearance`]'s on/off fields.
    pub enum AppearanceFlag {
        /// `Entity.DATA_NO_GRAVITY`: a server holds an item in the air with it.
        NoGravity,
        /// `Entity.DATA_SILENT`.
        Silent,
        Baby,
        /// `Piglin.DATA_IS_DANCING`.
        Dancing,
        /// `Piglin.DATA_IS_CHARGING_CROSSBOW`.
        ChargingCrossbow,
        /// A raider cheering (`isCelebrating`).
        Celebrating,
        /// `MushroomCow.Variant.BROWN` (id 1); red (0) otherwise.
        BrownMushrooms,
        /// Whether that is still ahead (set each tick from the game time).
        Angry,
        /// `Wolf.isInterested`: begging, the head tilted.
        Interested,
        /// `Cat.IS_LYING` and `RELAX_STATE_ONE`.
        Lying,
        Relaxed,
        /// `AbstractChestedHorse.DATA_ID_CHEST`.
        HasChest,
        /// `SpellcasterIllager.DATA_SPELL_CASTING_ID` is above 0.
        CastingSpell,
        /// `AbstractVillager.getUnhappyCounter() > 0`.
        Unhappy,
        /// A zombie villager curing (`isConverting`), a zombie drowning into a drowned, ...
        Converting,
        /// a zombie freezing into a frostbite (`isFreezingConverting`).
        FreezeConverting,
        /// `DATA_IMMUNE_TO_ZOMBIFICATION` of a piglin.
        ImmuneToZombification,
        /// A piglin that is turning into a zombified one (`isConverting`).
        Zombifying,
        Powered,
        Ignited,
        Creepy,
        /// `Enderman.DATA_STARED_AT`.
        StaredAt,
        /// `Ghast.isCharging`: it shows its fiery face.
        Charging,
        /// `SnowGolem.hasPumpkin`.
        Pumpkin,
        PlayingDead,
        /// `Turtle.hasEgg` and `isLayingEgg`.
        HasEgg,
        LayingEgg,
        /// `Guardian.isMoving`.
        GuardianMoving,
        /// A bat hangs (`Bat.isResting`).
        Resting,
        /// `PolarBear.DATA_STANDING_ID`.
        PolarStanding,
        /// `Camel.DASH` / `AbstractNautilus.DASH`.
        Dashing,
        /// `Goat.DATA_HAS_LEFT_HORN` / `DATA_HAS_RIGHT_HORN`.
        GoatLeftHorn,
        GoatRightHorn,
        /// `Strider.DATA_SUFFOCATING`.
        StriderCold,
        /// `Creaking.IS_ACTIVE`.
        CreakingActive,
        /// `Creaking.CAN_MOVE` (on until the server says otherwise).
        CreakingCanMove,
        /// `HappyGhast.STAYS_STILL`.
        GhastStaysStill,
        /// `HappyGhast.IS_LEASH_HOLDER`: it holds a lead, its ropes hang down.
        GhastLeashHolder,
        /// `Entity.DATA_CUSTOM_NAME_VISIBLE`: the name hangs over it.
        NameVisible,
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Appearance {
    pub shared_flags: u8,
    /// The [`AppearanceFlag`]s that are on.
    pub flags: Bits<AppearanceFlag>,
    pub mob_flags: u8,
    /// `DATA_LIVING_ENTITY_FLAGS`: using an item, in which hand.
    pub living_flags: u8,
    pub pose: i32,
    /// `LivingEntity.SLEEPING_POS_ID`: the head of the bed it sleeps in.
    pub sleeping_pos: Option<[i32; 3]>,
    pub health: f32,
    /// The pig, cow or chicken variant's registry id.
    pub variant: i32,
    pub wool: u8,
    /// `Creeper.DATA_SWELL_DIR`: -1 idle, 1 swelling.
    pub swell_dir: i32,
    /// `AbstractCubeMob.getSize`: 1, 2 or 4 (up to 127).
    pub size: i32,
    /// `TamableAnimal.DATA_FLAGS_ID`.
    pub tamable_flags: u8,
    /// `DATA_COLLAR_COLOR`: a dye id (red by default).
    pub collar: u8,
    /// `Wolf.DATA_VARIANT_ID`, a `WolfVariant` (pale by default).
    pub wolf_variant: i32,
    /// `Cat.DATA_VARIANT_ID`, a `CatVariant` (tabby by default).
    pub cat_variant: i32,
    /// `Wolf.DATA_ANGER_END_TIME`: the game time its anger ends, -1 for none.
    pub anger_end: i64,
    /// `AbstractHorse.DATA_ID_FLAGS`: eating 16, rearing 32, mouth open 64.
    pub horse_flags: u8,
    /// `Horse.DATA_ID_TYPE_VARIANT`: colour, and markings in the next byte.
    pub horse_variant: i32,
    /// `VillagerData`: type, profession and level (registry ids).
    pub villager: (i32, i32, i32),
    /// `DATA_TICKS_FROZEN`.
    pub frozen_ticks: i32,
    /// An enderman holds a block (`DATA_CARRY_STATE` is a state).
    pub block_state: u16,
    /// `PrimedTnt.DATA_FUSE_ID`: ticks until it blows.
    pub fuse: i32,
    /// `VehicleEntity`'s `DATA_ID_HURT`, `HURTDIR` and `DAMAGE`.
    pub vehicle_hurt: i32,
    pub vehicle_hurt_dir: i32,
    pub vehicle_damage: f32,
    /// A boat's paddles in the water, left and right.
    pub paddles: (bool, bool),
    /// `GlowSquid.getDarkTicksRemaining`: it dims after a hit.
    pub dark_ticks: i32,
    /// `Salmon.Variant`'s id: small, medium (the default), large.
    pub salmon_variant: i32,
    /// `Pufferfish.getPuffState`: 0 deflated, 1 half, 2 puffed.
    pub puff_state: i32,
    /// `TropicalFish`'s packed pattern and colours.
    pub tropical_variant: i32,
    /// `Axolotl.Variant`'s id, and whether it plays dead.
    pub axolotl_variant: i32,
    /// What the custom name makes renderers do (`Magic::of`).
    pub magic: Magic,
    /// `Rabbit.Variant`'s id (brown is 0, not the registry's temperate).
    pub rabbit_variant: i32,
    /// A player's skin layers and main arm.
    pub shown: ShownParts,
    pub player_main_arm: Arm,
    /// `Fox.DATA_FLAGS_ID`.
    pub fox_flags: u8,
    /// `Fox.DATA_TYPE_ID`: 0 red, 1 snow.
    pub fox_variant: i32,
    /// `Armadillo.ARMADILLO_STATE`.
    pub armadillo_state: i32,
    /// `Camel.LAST_POSE_CHANGE_TICK`: sitting when negative.
    pub camel_pose_tick: i64,
    /// `AbstractBoat.DATA_ID_BUBBLE_TIME`: ticks a bubble column rocks it.
    pub bubble_time: i32,
    /// A pig's or strider's `DATA_BOOST_TIME`: how long the boost lasts.
    pub boost_time: i32,
    /// `Bee.DATA_FLAGS_ID`: rolling 2, stung 4, nectar 8.
    pub bee_flags: u8,
    /// `Llama.DATA_VARIANT_ID`.
    pub llama_variant: i32,
    /// `Panda.MAIN_GENE_ID`.
    pub panda_gene: u8,
    /// `Panda.DATA_ID_FLAGS`.
    pub panda_flags: u8,
    /// `Parrot.DATA_VARIANT_ID`.
    pub parrot_variant: i32,
    /// `Sniffer.DATA_STATE`.
    pub sniffer_state: i32,
    /// `Enderman.onSyncedDataUpdated`'s `playStareSound` calls so far, wrapping.
    pub stares: u8,
    /// `EnderDragon.DATA_PHASE`: an `EnderDragonPhase` id.
    pub dragon_phase: i32,
    /// `Guardian.DATA_ID_ATTACK_TARGET`: the beam's target, 0 for none.
    pub guardian_target: i32,
    /// `Shulker.DATA_PEEK_ID`.
    pub shulker_peek: u8,
    /// `Shulker.DATA_COLOR_ID`, 16 for the default purple.
    pub shulker_color: u8,
    /// `Shulker.DATA_ATTACH_FACE_ID`.
    pub attach_face: i32,
    /// `CopperGolem.COPPER_GOLEM_STATE`.
    pub copper_state: i32,
    /// `CopperGolem.DATA_WEATHER_STATE`.
    pub copper_weather: i32,
    /// `Warden.CLIENT_ANGER_LEVEL`.
    pub warden_anger: i32,
    /// `WitherBoss.DATA_ID_INV`.
    pub wither_invul: i32,
    /// `ArmorStand.DATA_CLIENT_FLAGS`.
    pub stand_flags: u8,
    /// The limb angles in degrees (x, y, z), by `StandPose`'s order.
    pub stand_pose: [[f32; 3]; 6],
    /// What projectiles, orbs and decorations sync about how they look.
    pub thing: ThingLook,
}

/// Where each limb sits in [`Appearance::stand_pose`].
#[derive(Clone, Copy, Debug)]
pub(crate) enum StandPose {
    Head,
    Body,
    LeftArm,
    RightArm,
    LeftLeg,
    RightLeg,
}

/// `ArmorStand.DEFAULT_*_POSE`, in [`StandPose`]'s order.
pub(crate) const DEFAULT_STAND_POSE: [[f32; 3]; 6] = [
    [0.0, 0.0, 0.0],
    [0.0, 0.0, 0.0],
    [-10.0, 0.0, -10.0],
    [-15.0, 0.0, 10.0],
    [-1.0, 0.0, -1.0],
    [1.0, 0.0, 1.0],
];

pub(crate) const STAND_SMALL: u8 = 1;
pub(crate) const STAND_ARMS: u8 = 4;
pub(crate) const STAND_NO_BASE_PLATE: u8 = 8;
pub(crate) const STAND_MARKER: u8 = 16;

impl Default for Appearance {
    fn default() -> Self {
        Self {
            shared_flags: 0,
            flags: Bits::of(&[
                AppearanceFlag::Pumpkin,
                AppearanceFlag::GoatLeftHorn,
                AppearanceFlag::GoatRightHorn,
                AppearanceFlag::CreakingCanMove,
            ]),
            mob_flags: 0,
            living_flags: 0,
            pose: POSE_STANDING,
            sleeping_pos: None,
            health: f32::MAX,
            variant: 1,
            wool: 0,
            swell_dir: -1,
            size: 1,

            tamable_flags: 0,
            collar: 14,
            wolf_variant: 3,
            cat_variant: 9,
            anger_end: -1,

            horse_flags: 0,
            horse_variant: 0,

            villager: (2, 0, 1),

            frozen_ticks: 0,

            block_state: 0,
            fuse: DEFAULT_FUSE,
            vehicle_hurt: 0,
            vehicle_hurt_dir: 1,
            vehicle_damage: 0.0,
            paddles: (false, false),

            dark_ticks: 0,
            salmon_variant: 1,
            puff_state: 0,
            axolotl_variant: 0,

            tropical_variant: super::mobs::fish::DEFAULT_TROPICAL,
            rabbit_variant: 0,
            magic: Magic::None,
            shown: ShownParts::default(),
            player_main_arm: Arm::Right,
            fox_flags: 0,
            fox_variant: 0,
            armadillo_state: 0,
            camel_pose_tick: 0,
            bubble_time: 0,
            boost_time: 0,

            bee_flags: 0,
            llama_variant: 0,
            panda_gene: 0,
            panda_flags: 0,
            parrot_variant: 0,
            sniffer_state: 0,
            stares: 0,
            dragon_phase: DRAGON_HOVERING,
            guardian_target: 0,
            shulker_peek: 0,
            shulker_color: 16,
            attach_face: 1,

            copper_state: 0,
            copper_weather: 0,
            warden_anger: 0,
            wither_invul: 0,
            stand_flags: 0,
            stand_pose: DEFAULT_STAND_POSE,
            thing: ThingLook::default(),
        }
    }
}

/// `Entity.getTicksRequiredToFreeze`.
const FROZEN_TICKS_TO_FREEZE: i32 = 140;

/// `bit` from a boolean `value`, kept when it is none.
fn read_bit<T: Bit>(bits: &mut Bits<T>, bit: T, value: &DataValue) {
    if let Some(on) = value.bool() {
        bits.set(bit, on);
    }
}

impl Appearance {
    /// The defaults, showing `block_state` (a falling block's, TNT's).
    pub(crate) fn holding_block(block_state: u16) -> Self {
        Self {
            block_state,
            ..Self::default()
        }
    }
}

/// `TamableAnimal.DATA_OWNERUUID_ID`'s index for the kinds that sync an
/// owner (horses keep theirs on the server).
#[must_use]
pub(crate) fn owner_index(kind: EntityKind) -> Option<u8> {
    use EntityKind as K;
    match kind {
        K::Wolf => Some(index(wolf::DATA_OWNERUUID_ID)),
        K::Cat => Some(index(cat::DATA_OWNERUUID_ID)),
        K::Parrot => Some(index(parrot::DATA_OWNERUUID_ID)),
        K::Nautilus => Some(index(nautilus::DATA_OWNERUUID_ID)),
        K::ZombieNautilus => Some(index(zombie_nautilus::DATA_OWNERUUID_ID)),
        _ => None,
    }
}

/// One group of [`Appearance::apply_kind`]'s entity data.
type ApplyData = fn(&mut Appearance, EntityKind, u8, &DataValue) -> bool;

impl Appearance {
    /// Takes in one synced value of an entity of `kind`; `living`: a `LivingEntity`, whose
    /// data takes indices other entities use for their own.
    pub fn apply(&mut self, (kind, living): (EntityKind, bool), index_: u8, value: &DataValue) {
        let i = index_;
        let byte = || value.byte();
        let int = || value.int();
        match i {
            _ if kind == EntityKind::PrimedTnt && i >= index(primed_tnt::DATA_FUSE_ID) => {
                self.apply_kind(kind, i, value);
            }
            _ if i == index(entity::DATA_SHARED_FLAGS_ID) => {
                if let Some(b) = byte() {
                    self.shared_flags = b;
                }
            }
            _ if i == index(entity::DATA_SILENT) => {
                self.read_flag(AppearanceFlag::Silent, value);
            }
            _ if i == index(entity::DATA_NO_GRAVITY) => {
                if let Some(v) = value.bool() {
                    self.flags.set(AppearanceFlag::NoGravity, v);
                }
            }
            _ if i == index(entity::DATA_CUSTOM_NAME_VISIBLE) => {
                if let Some(v) = value.bool() {
                    self.flags.set(AppearanceFlag::NameVisible, v);
                }
            }
            _ if i == index(entity::DATA_TICKS_FROZEN) => {
                if let Some(t) = int() {
                    self.frozen_ticks = t;
                }
            }
            _ if i == index(entity::DATA_POSE) => {
                if let Some(p) = int() {
                    self.pose = p;
                }
            }
            _ if living && i == index(living_entity::DATA_LIVING_ENTITY_FLAGS) => {
                if let Some(b) = byte() {
                    self.living_flags = b;
                }
            }
            _ if living && i == SLEEPING_POS_INDEX && value.block_pos().is_some() => {
                self.sleeping_pos = value.block_pos().flatten();
            }
            _ if living && i == index(living_entity::DATA_HEALTH_ID) => {
                if let Some(h) = value.float() {
                    self.health = h;
                }
            }
            _ => self.apply_kind(kind, i, value),
        }
    }

    fn apply_kind(&mut self, kind: EntityKind, i: u8, value: &DataValue) {
        // Tried in order, the first that knows `i` takes it.
        let groups: [ApplyData; 7] = [
            Self::apply_shared,
            Self::apply_people_and_pets,
            Self::apply_animals,
            Self::apply_beasts,
            Self::apply_monsters,
            Self::apply_things,
            Self::apply_vehicles_and_mobs,
        ];
        for apply in groups {
            if apply(self, kind, i, value) {
                return;
            }
        }
    }

    /// What players, mobs, babies, armor stands and variants share; whether `i` was one.
    fn apply_shared(&mut self, kind: EntityKind, i: u8, value: &DataValue) -> bool {
        use AppearanceFlag as F;
        use EntityKind as K;
        if kind.is_avatar() {
            if i == index(avatar::DATA_PLAYER_MODE_CUSTOMISATION)
                && let Some(mask) = value.byte()
            {
                self.shown = ShownParts::from_mask(mask);
            } else if i == index(avatar::DATA_PLAYER_MAIN_HAND)
                && let Some(arm) = value.int()
            {
                self.player_main_arm = if arm == 0 { Arm::Left } else { Arm::Right };
            }
            return true;
        }
        if kind.is_mob() && i == index(mob::DATA_MOB_FLAGS_ID) {
            if let Some(b) = value.byte() {
                self.mob_flags = b;
            }
            return true;
        }
        let baby_index = match kind {
            K::Zombie | K::Husk | K::Drowned | K::ZombifiedPiglin | K::ZombieVillager => {
                Some(index(zombie::DATA_BABY_ID))
            }
            K::Piglin => Some(index(piglin::DATA_BABY_ID)),
            k if k.can_be_baby() => Some(index(ageable_mob::DATA_BABY_ID)),
            _ => None,
        };
        if Some(i) == baby_index {
            if let Some(b) = value.bool() {
                self.flags.set(F::Baby, b);
            }
            return true;
        }
        if kind == K::ArmorStand {
            let pose = [
                (armor_stand::DATA_HEAD_POSE, StandPose::Head),
                (armor_stand::DATA_BODY_POSE, StandPose::Body),
                (armor_stand::DATA_LEFT_ARM_POSE, StandPose::LeftArm),
                (armor_stand::DATA_RIGHT_ARM_POSE, StandPose::RightArm),
                (armor_stand::DATA_LEFT_LEG_POSE, StandPose::LeftLeg),
                (armor_stand::DATA_RIGHT_LEG_POSE, StandPose::RightLeg),
            ];
            if i == index(armor_stand::DATA_CLIENT_FLAGS) {
                self.stand_flags = value.byte().unwrap_or(self.stand_flags);
            } else if let Some((_, limb)) = pose.iter().find(|(d, _)| i == index(*d))
                && let Some(r) = value.rotations()
            {
                self.stand_pose[*limb as usize] = r;
            }
            return true;
        }
        let variant_index = match kind {
            K::Pig => Some(index(pig::DATA_VARIANT_ID)),
            K::Cow => Some(index(cow::DATA_VARIANT_ID)),
            K::Chicken => Some(index(chicken::DATA_VARIANT_ID)),
            K::Frog => Some(index(frog::DATA_VARIANT_ID)),
            _ => None,
        };
        if Some(i) == variant_index {
            if let Some(v) = value.int() {
                self.variant = v;
            }
            return true;
        }
        false
    }

    /// Villagers, illagers, piglins, wolves, cats and horses; whether `i` was one.
    /// `flag` from a boolean `value`, kept when it is none.
    fn read_flag(&mut self, flag: AppearanceFlag, value: &DataValue) {
        read_bit(&mut self.flags, flag, value);
    }

    fn apply_people_and_pets(&mut self, kind: EntityKind, i: u8, value: &DataValue) -> bool {
        use AppearanceFlag as F;
        use EntityKind as K;
        match kind {
            K::Villager if i == index(villager::DATA_VILLAGER_DATA) => {
                self.villager = value.villager().unwrap_or(self.villager);
            }
            K::ZombieVillager if i == index(zombie_villager::DATA_VILLAGER_DATA) => {
                self.villager = value.villager().unwrap_or(self.villager);
            }
            K::Villager | K::WanderingTrader if i == index(villager::DATA_UNHAPPY_COUNTER) => {
                self.flags
                    .set(F::Unhappy, value.int().is_some_and(|c| c > 0));
            }
            K::ZombieVillager if i == index(zombie_villager::DATA_CONVERTING_ID) => {
                self.read_flag(F::Converting, value);
            }
            K::Zombie | K::Husk | K::Drowned if i == index(zombie::DATA_DROWNED_CONVERSION_ID) => {
                self.read_flag(F::Converting, value);
            }
            K::Zombie | K::Husk | K::Drowned
                if i == index(zombie::DATA_FROSTBITE_CONVERSION_ID) =>
            {
                self.read_flag(F::FreezeConverting, value);
            }
            K::Skeleton if i == index(skeleton::DATA_STRAY_CONVERSION_ID) => {
                self.read_flag(F::Converting, value);
            }
            K::Piglin | K::PiglinBrute
                if i == index(abstract_piglin::DATA_IMMUNE_TO_ZOMBIFICATION) =>
            {
                self.flags
                    .set(F::ImmuneToZombification, value.bool().unwrap_or(false));
            }
            K::Wolf if i == index(wolf::DATA_FLAGS_ID) => {
                self.tamable_flags = value.byte().unwrap_or(self.tamable_flags);
            }
            K::Cat if i == index(cat::DATA_FLAGS_ID) => {
                self.tamable_flags = value.byte().unwrap_or(self.tamable_flags);
            }
            K::Wolf if i == index(wolf::DATA_COLLAR_COLOR) => {
                self.collar = value
                    .int()
                    .map_or(self.collar, |c| c.clamp(0, 15).wrapping_as::<u8>());
            }
            K::Cat if i == index(cat::DATA_COLLAR_COLOR) => {
                self.collar = value
                    .int()
                    .map_or(self.collar, |c| c.clamp(0, 15).wrapping_as::<u8>());
            }
            K::Wolf if i == index(wolf::DATA_VARIANT_ID) => {
                self.wolf_variant = value.int().unwrap_or(self.wolf_variant);
            }
            K::Cat if i == index(cat::DATA_VARIANT_ID) => {
                self.cat_variant = value.int().unwrap_or(self.cat_variant);
            }
            K::Wolf if i == index(wolf::DATA_ANGER_END_TIME) => {
                self.anger_end = value.long().unwrap_or(self.anger_end);
            }
            K::Wolf if i == index(wolf::DATA_INTERESTED_ID) => self.read_flag(F::Interested, value),
            K::Cat if i == index(cat::IS_LYING) => self.read_flag(F::Lying, value),
            K::Cat if i == index(cat::RELAX_STATE_ONE) => self.read_flag(F::Relaxed, value),
            k if k.is_equine() && i == index(horse::DATA_ID_FLAGS) => {
                self.horse_flags = value.byte().unwrap_or(self.horse_flags);
            }
            K::Horse if i == index(horse::DATA_ID_TYPE_VARIANT) => {
                self.horse_variant = value.int().unwrap_or(self.horse_variant);
            }
            K::Donkey if i == index(donkey::DATA_ID_CHEST) => self.read_flag(F::HasChest, value),
            K::Mule if i == index(mule::DATA_ID_CHEST) => self.read_flag(F::HasChest, value),
            K::Mooshroom if i == index(mooshroom::DATA_TYPE) => {
                self.flags.set(F::BrownMushrooms, value.int() == Some(1));
            }
            K::Pillager if i == index(pillager::IS_CELEBRATING) => {
                self.read_flag(F::Celebrating, value);
            }
            K::Vindicator if i == index(vindicator::IS_CELEBRATING) => {
                self.read_flag(F::Celebrating, value);
            }
            K::Evoker if i == index(evoker::IS_CELEBRATING) => {
                self.read_flag(F::Celebrating, value);
            }
            K::Evoker if i == index(evoker::DATA_SPELL_CASTING_ID) => {
                self.flags
                    .set(F::CastingSpell, value.byte().is_some_and(|b| b > 0));
            }
            K::Illusioner if i == index(illusioner::IS_CELEBRATING) => {
                self.read_flag(F::Celebrating, value);
            }
            K::Illusioner if i == index(illusioner::DATA_SPELL_CASTING_ID) => {
                self.flags
                    .set(F::CastingSpell, value.byte().is_some_and(|b| b > 0));
            }
            _ => return false,
        }
        true
    }

    /// Foxes to llamas, pandas and parrots; whether `i` was one.
    fn apply_animals(&mut self, kind: EntityKind, i: u8, value: &DataValue) -> bool {
        use AppearanceFlag as F;
        use EntityKind as K;
        match kind {
            K::Fox if i == index(fox::DATA_FLAGS_ID) => {
                if let Some(b) = value.byte() {
                    self.fox_flags = b;
                    self.flags
                        .set(F::Interested, b & super::mobs::fox::FLAG_INTERESTED != 0);
                }
            }
            K::Fox if i == index(fox::DATA_TYPE_ID) => {
                self.fox_variant = value.int().unwrap_or(self.fox_variant);
            }
            K::Armadillo if i == index(armadillo::ARMADILLO_STATE) => {
                self.armadillo_state = value.int().unwrap_or(self.armadillo_state);
            }
            K::PolarBear if i == index(polar_bear::DATA_STANDING_ID) => {
                self.read_flag(F::PolarStanding, value);
            }
            K::Camel if i == index(camel::LAST_POSE_CHANGE_TICK) => {
                self.camel_pose_tick = value.long().unwrap_or(self.camel_pose_tick);
            }
            K::Camel if i == index(camel::DASH) => self.read_flag(F::Dashing, value),
            K::Bee if i == index(bee::DATA_FLAGS_ID) => {
                self.bee_flags = value.byte().unwrap_or(self.bee_flags);
            }
            K::Bee if i == index(bee::DATA_ANGER_END_TIME) => {
                self.anger_end = value.long().unwrap_or(self.anger_end);
            }
            _ => return false,
        }
        true
    }

    /// Goats to the warden; whether `i` was one.
    fn apply_beasts(&mut self, kind: EntityKind, i: u8, value: &DataValue) -> bool {
        use AppearanceFlag as F;
        use EntityKind as K;
        match kind {
            K::Goat if i == index(goat::DATA_HAS_LEFT_HORN) => {
                self.read_flag(F::GoatLeftHorn, value);
            }
            K::Goat if i == index(goat::DATA_HAS_RIGHT_HORN) => {
                self.read_flag(F::GoatRightHorn, value);
            }
            K::Llama if i == index(llama::DATA_ID_CHEST) => self.read_flag(F::HasChest, value),
            K::Llama if i == index(llama::DATA_VARIANT_ID) => {
                self.llama_variant = value.int().unwrap_or(self.llama_variant);
            }
            K::TraderLlama if i == index(trader_llama::DATA_ID_CHEST) => {
                self.read_flag(F::HasChest, value);
            }
            K::TraderLlama if i == index(trader_llama::DATA_VARIANT_ID) => {
                self.llama_variant = value.int().unwrap_or(self.llama_variant);
            }
            K::Panda if i == index(panda::MAIN_GENE_ID) => {
                self.panda_gene = value.byte().unwrap_or(self.panda_gene);
            }
            K::Panda if i == index(panda::DATA_ID_FLAGS) => {
                self.panda_flags = value.byte().unwrap_or(self.panda_flags);
            }
            K::Parrot if i == index(parrot::DATA_VARIANT_ID) => {
                self.parrot_variant = value.int().unwrap_or(self.parrot_variant);
            }
            K::Parrot if i == index(parrot::DATA_FLAGS_ID) => {
                self.tamable_flags = value.byte().unwrap_or(self.tamable_flags);
            }
            K::Nautilus | K::ZombieNautilus if i == index(abstract_nautilus::DATA_FLAGS_ID) => {
                self.tamable_flags = value.byte().unwrap_or(self.tamable_flags);
            }
            K::Hoglin if i == index(hoglin::DATA_IMMUNE_TO_ZOMBIFICATION) => {
                self.flags
                    .set(F::ImmuneToZombification, value.bool().unwrap_or(false));
            }
            K::Phantom if i == index(phantom::ID_SIZE) => {
                self.size = value.int().unwrap_or(self.size);
            }
            K::Vex if i == index(vex::DATA_FLAGS_ID) => {
                self.flags
                    .set(F::Charging, value.byte().is_some_and(|b| b & 1 != 0));
            }
            K::Allay if i == index(allay::DATA_DANCING) => self.read_flag(F::Dancing, value),
            K::Strider if i == index(strider::DATA_SUFFOCATING) => {
                self.read_flag(F::StriderCold, value);
            }
            K::Shulker if i == index(shulker::DATA_PEEK_ID) => {
                self.shulker_peek = value.byte().unwrap_or(self.shulker_peek);
            }
            K::Shulker if i == index(shulker::DATA_COLOR_ID) => {
                self.shulker_color = value.byte().unwrap_or(self.shulker_color);
            }
            K::Shulker if i == index(shulker::DATA_ATTACH_FACE_ID) => {
                self.attach_face = value.int().unwrap_or(self.attach_face);
            }
            K::Sniffer if i == index(sniffer::DATA_STATE) => {
                self.sniffer_state = value.int().unwrap_or(self.sniffer_state);
            }
            K::Creaking if i == index(creaking::IS_ACTIVE) => {
                self.read_flag(F::CreakingActive, value);
            }
            K::Creaking if i == index(creaking::CAN_MOVE) => {
                self.read_flag(F::CreakingCanMove, value);
            }
            K::HappyGhast if i == index(happy_ghast::STAYS_STILL) => {
                self.read_flag(F::GhastStaysStill, value);
            }
            K::HappyGhast if i == index(happy_ghast::IS_LEASH_HOLDER) => {
                self.read_flag(F::GhastLeashHolder, value);
            }
            K::Strider if i == index(strider::DATA_BOOST_TIME) => {
                self.boost_time = value.int().unwrap_or(self.boost_time);
            }
            K::Pig if i == index(pig::DATA_BOOST_TIME) => {
                self.boost_time = value.int().unwrap_or(self.boost_time);
            }
            K::Nautilus if i == index(nautilus::DASH) => self.read_flag(F::Dashing, value),
            K::ZombieNautilus if i == index(zombie_nautilus::DASH) => {
                self.read_flag(F::Dashing, value);
            }
            K::CopperGolem if i == index(copper_golem::COPPER_GOLEM_STATE) => {
                self.copper_state = value.int().unwrap_or(self.copper_state);
            }
            K::CopperGolem if i == index(copper_golem::DATA_WEATHER_STATE) => {
                self.copper_weather = value.int().unwrap_or(self.copper_weather);
            }
            K::Warden if i == index(warden::CLIENT_ANGER_LEVEL) => {
                self.warden_anger = value.int().unwrap_or(self.warden_anger);
            }
            _ => return false,
        }
        true
    }

    /// The wither, golems' kin and crossbow wielders; whether `i` was one.
    fn apply_monsters(&mut self, kind: EntityKind, i: u8, value: &DataValue) -> bool {
        use AppearanceFlag as F;
        use EntityKind as K;
        match kind {
            K::Wither if i == index(wither::DATA_ID_INV) => {
                self.wither_invul = value.int().unwrap_or(self.wither_invul);
            }
            K::CamelHusk if i == index(camel_husk::LAST_POSE_CHANGE_TICK) => {
                self.camel_pose_tick = value.long().unwrap_or(self.camel_pose_tick);
            }
            K::CamelHusk if i == index(camel_husk::DASH) => self.read_flag(F::Dashing, value),
            K::Bogged if i == index(bogged::DATA_SHEARED) => {
                if value.bool() == Some(true) {
                    self.wool |= WOOL_SHEARED;
                } else if value.bool() == Some(false) {
                    self.wool &= !WOOL_SHEARED;
                }
            }
            K::Pillager if i == index(pillager::IS_CHARGING_CROSSBOW) => {
                self.read_flag(F::ChargingCrossbow, value);
            }
            K::Piglin if i == index(piglin::DATA_IS_CHARGING_CROSSBOW) => {
                self.read_flag(F::ChargingCrossbow, value);
            }
            K::Piglin if i == index(piglin::DATA_IS_DANCING) => self.read_flag(F::Dancing, value),
            // `Enderman.onSyncedDataUpdated`: a `DATA_CREEPY` update while stared at.
            K::Enderman if i == index(enderman::DATA_CREEPY) => {
                if self.flags.on(F::StaredAt) {
                    self.stares = self.stares.wrapping_add(1);
                }
                self.read_flag(F::Creepy, value);
            }
            K::Enderman if i == index(enderman::DATA_STARED_AT) => {
                self.read_flag(F::StaredAt, value);
            }
            K::EnderDragon if i == index(ender_dragon::DATA_PHASE) => {
                self.dragon_phase = value.int().unwrap_or(self.dragon_phase);
            }
            _ => return false,
        }
        true
    }

    /// Sulfur cubes, projectiles and things; whether `i` was one.
    fn apply_things(&mut self, kind: EntityKind, i: u8, value: &DataValue) -> bool {
        use AppearanceFlag as F;
        use EntityKind as K;
        match kind {
            K::SulfurCube if i == index(sulfur_cube::ID_SIZE) => {
                if let Some(s) = value.int() {
                    self.size = s.clamp(1, 127);
                }
            }
            K::SulfurCube if i == index(sulfur_cube::MAX_FUSE) => {
                self.thing.max_fuse = value.int().unwrap_or(self.thing.max_fuse);
            }
            K::WitherSkull if i == index(wither_skull::DATA_DANGEROUS) => {
                read_bit(&mut self.thing.flags, ThingFlag::Dangerous, value);
            }
            K::Arrow | K::SpectralArrow | K::Trident if i == index(abstract_arrow::IN_GROUND) => {
                read_bit(&mut self.thing.flags, ThingFlag::InGround, value);
            }
            K::Arrow if i == index(arrow::ID_EFFECT_COLOR) => {
                self.thing.arrow_color = value.int().unwrap_or(self.thing.arrow_color);
            }
            K::Trident if i == index(thrown_trident::ID_FOIL) => {
                read_bit(&mut self.thing.flags, ThingFlag::Foil, value);
            }
            K::EndCrystal if i == index(end_crystal::DATA_BEAM_TARGET) => {
                if let Some(target) = value.block_pos() {
                    self.thing.beam_target = target;
                }
            }
            K::EndCrystal if i == index(end_crystal::DATA_SHOW_BOTTOM) => {
                read_bit(&mut self.thing.flags, ThingFlag::ShowBottom, value);
            }
            K::ExperienceOrb if i == index(experience_orb::DATA_VALUE) => {
                self.thing.xp_value = value.int().unwrap_or(self.thing.xp_value);
            }
            K::FireworkRocket if i == index(firework_rocket::DATA_SHOT_AT_ANGLE) => {
                read_bit(&mut self.thing.flags, ThingFlag::ShotAtAngle, value);
            }
            K::FireworkRocket if i == index(firework_rocket::DATA_ATTACHED_TO_TARGET) => {
                // `OPTIONAL_UNSIGNED_INT`: 0 for none, else the id + 1.
                self.thing.attached_to = value.int().filter(|&id| id != 0).map(|id| id - 1);
            }
            K::Cushion if i == index(cushion::DATA_COLOR) => {
                self.thing.color = value
                    .int()
                    .map_or(self.thing.color, |c| c.clamp(0, 15).wrapping_as::<u8>());
            }
            K::ZombieNautilus if i == index(zombie_nautilus::DATA_VARIANT_ID) => {
                self.thing.variant = value.int().unwrap_or(self.thing.variant);
            }
            K::Painting if i == index(painting::DATA_DIRECTION) => {
                self.thing.direction = value.int().unwrap_or(self.thing.direction);
            }
            K::Painting if i == index(painting::DATA_PAINTING_VARIANT_ID) => {
                self.thing.variant = value.int().unwrap_or(self.thing.variant);
            }
            K::Slime | K::MagmaCube if i == index(slime::ID_SIZE) => {
                if let Some(s) = value.int() {
                    self.size = s.clamp(1, 127);
                }
            }
            K::Sheep if i == index(sheep::DATA_WOOL_ID) => {
                if let Some(b) = value.byte() {
                    self.wool = b;
                }
            }
            K::Creeper if i == index(creeper::DATA_SWELL_DIR) => {
                if let Some(d) = value.int() {
                    self.swell_dir = d;
                }
            }
            K::Rabbit if i == index(rabbit::DATA_TYPE_ID) => {
                self.rabbit_variant = value.int().unwrap_or(self.rabbit_variant);
            }
            K::Bat if i == index(bat::DATA_ID_FLAGS) => {
                self.flags.set(
                    F::Resting,
                    value
                        .byte()
                        .is_some_and(|flags| flags & super::mobs::bat::FLAG_RESTING != 0),
                );
            }
            K::Enderman if i == index(enderman::DATA_CARRY_STATE) => {
                self.block_state = value.int().and_then(|s| u16::try_from(s).ok()).unwrap_or(0);
            }
            _ => return false,
        }
        true
    }

    /// Boats, minecarts, TNT and the remaining mobs; whether `i` was one.
    fn apply_vehicles_and_mobs(&mut self, kind: EntityKind, i: u8, value: &DataValue) -> bool {
        use AppearanceFlag as F;
        use EntityKind as K;
        match kind {
            K::Boat | K::Minecart if i == index(boat::DATA_ID_HURT) => {
                self.vehicle_hurt = value.int().unwrap_or(0);
            }
            K::Boat | K::Minecart if i == index(boat::DATA_ID_HURTDIR) => {
                self.vehicle_hurt_dir = value.int().unwrap_or(1);
            }
            K::Boat | K::Minecart if i == index(boat::DATA_ID_DAMAGE) => {
                self.vehicle_damage = value.float().unwrap_or(0.0);
            }
            K::Minecart if i == index(abstract_minecart::DATA_ID_CUSTOM_DISPLAY_BLOCK) => {
                // A block state id, 0 for none (the type's own then).
                self.thing.display_block = value.int().unwrap_or(0);
            }
            K::Minecart if i == index(abstract_minecart::DATA_ID_DISPLAY_OFFSET) => {
                self.thing.display_offset = value.int();
            }
            K::Minecart if i == index(minecart_furnace::DATA_ID_FUEL) => {
                read_bit(&mut self.thing.flags, ThingFlag::Fuel, value);
            }
            K::Boat if i == index(boat::DATA_ID_BUBBLE_TIME) => {
                self.bubble_time = value.int().unwrap_or(0);
            }
            K::Boat if i == index(boat::DATA_ID_PADDLE_LEFT) => {
                self.paddles.0 = value.bool().unwrap_or(false);
            }
            K::Boat if i == index(boat::DATA_ID_PADDLE_RIGHT) => {
                self.paddles.1 = value.bool().unwrap_or(false);
            }
            K::PrimedTnt if i == index(primed_tnt::DATA_FUSE_ID) => {
                self.fuse = value.int().unwrap_or(self.fuse);
            }
            K::PrimedTnt if i == index(primed_tnt::DATA_BLOCK_STATE_ID) => {
                self.block_state = value.int().and_then(|s| u16::try_from(s).ok()).unwrap_or(0);
            }
            K::Ghast if i == index(ghast::DATA_IS_CHARGING) => self.read_flag(F::Charging, value),
            K::Axolotl if i == index(axolotl::DATA_VARIANT) => {
                self.axolotl_variant = value.int().unwrap_or(self.axolotl_variant);
            }
            K::Axolotl if i == index(axolotl::DATA_PLAYING_DEAD) => {
                self.read_flag(F::PlayingDead, value);
            }
            K::Turtle if i == index(turtle::HAS_EGG) => self.read_flag(F::HasEgg, value),
            K::Turtle if i == index(turtle::LAYING_EGG) => self.read_flag(F::LayingEgg, value),
            K::Guardian | K::ElderGuardian if i == index(guardian::DATA_ID_MOVING) => {
                self.read_flag(F::GuardianMoving, value);
            }
            K::Guardian | K::ElderGuardian if i == index(guardian::DATA_ID_ATTACK_TARGET) => {
                self.guardian_target = value.int().unwrap_or(self.guardian_target);
            }
            K::Salmon if i == index(salmon::DATA_TYPE) => {
                self.salmon_variant = value.int().unwrap_or(self.salmon_variant);
            }
            K::Pufferfish if i == index(pufferfish::PUFF_STATE) => {
                self.puff_state = value.int().unwrap_or(self.puff_state);
            }
            K::TropicalFish if i == index(tropical_fish::DATA_ID_TYPE_VARIANT) => {
                self.tropical_variant = value.int().unwrap_or(self.tropical_variant);
            }
            K::GlowSquid if i == index(glow_squid::DATA_DARK_TICKS_REMAINING) => {
                self.dark_ticks = value.int().unwrap_or(self.dark_ticks);
            }
            K::SnowGolem if i == index(snow_golem::DATA_PUMPKIN_ID) => {
                self.flags
                    .set(F::Pumpkin, value.byte().is_none_or(|flags| flags & 16 != 0));
            }
            K::Creeper if i == index(creeper::DATA_IS_POWERED) => self.read_flag(F::Powered, value),
            K::Creeper if i == index(creeper::DATA_IS_IGNITED) => self.read_flag(F::Ignited, value),
            _ => return false,
        }
        true
    }

    /// An enderman holds a block.
    #[must_use]
    pub fn carrying(&self) -> bool {
        self.block_state != 0
    }

    /// `ArmorStand.isSmall`.
    #[must_use]
    pub fn stand_small(&self) -> bool {
        self.stand_flags & STAND_SMALL != 0
    }

    pub(crate) fn stand_marker(&self) -> bool {
        self.stand_flags & STAND_MARKER != 0
    }

    #[must_use]
    pub fn crouching(&self) -> bool {
        self.pose == POSE_CROUCHING || self.shared_flags & SHARED_CROUCHING != 0
    }

    /// `hasPose(Pose.SLEEPING)`.
    #[must_use]
    pub fn sleeping(&self) -> bool {
        self.pose == POSE_SLEEPING
    }

    /// `LivingEntity.stopSleeping`'s pose and sleeping position.
    pub(crate) fn stop_sleeping(&mut self) {
        self.pose = POSE_STANDING;
        self.sleeping_pos = None;
    }

    /// `LivingEntity.isVisuallySwimming`: swimming or crawling, or in the gliding pose
    /// without gliding.
    pub(crate) fn visually_swimming(&self) -> bool {
        self.pose == POSE_SWIMMING || (self.pose == POSE_FALL_FLYING && !self.fall_flying())
    }

    /// `Entity.isCrouching`: the crouching pose, not the sneak key.
    #[must_use]
    pub fn crouching_pose(&self) -> bool {
        self.pose == POSE_CROUCHING
    }

    /// `LivingEntity.isAutoSpinAttack`: a riptide spin.
    #[must_use]
    pub fn auto_spin_attack(&self) -> bool {
        self.living_flags & LIVING_SPIN_ATTACK != 0
    }

    /// `LivingEntity.isUsingItem`, and the hand if so.
    #[must_use]
    pub fn using_hand(&self) -> Option<Hand> {
        let off_hand = self.living_flags & LIVING_OFF_HAND != 0;
        (self.living_flags & LIVING_USING_ITEM != 0).then_some(if off_hand {
            Hand::Off
        } else {
            Hand::Main
        })
    }

    /// `AbstractPiglin.isConverting`, given whether the dimension zombifies.
    pub(crate) fn piglin_converting(&self, dimension_zombifies: bool) -> bool {
        dimension_zombifies
            && !self.flags.on(AppearanceFlag::ImmuneToZombification)
            && self.mob_flags & MOB_NO_AI == 0
    }

    /// `Mob.isNoAi`.
    #[must_use]
    pub fn no_ai(&self) -> bool {
        self.mob_flags & MOB_NO_AI != 0
    }

    /// `LivingEntityRenderer.isShaking`.
    #[must_use]
    pub fn shaking(&self) -> bool {
        self.flags.on(AppearanceFlag::Converting)
            || self.flags.on(AppearanceFlag::FreezeConverting)
            || self.flags.on(AppearanceFlag::Zombifying)
            || self.frozen_ticks >= FROZEN_TICKS_TO_FREEZE
    }

    /// `AbstractHorse.isEating`, `isStanding` and the open mouth.
    pub(crate) fn horse_eating(&self) -> bool {
        self.horse_flags & 16 != 0
    }

    pub(crate) fn horse_rearing(&self) -> bool {
        self.horse_flags & 32 != 0
    }

    pub(crate) fn horse_mouth_open(&self) -> bool {
        self.horse_flags & 64 != 0
    }

    #[must_use]
    pub fn sprinting(&self) -> bool {
        self.shared_flags & SHARED_SPRINTING != 0
    }

    /// `TamableAnimal.isInSittingPose`.
    pub(crate) fn sitting(&self) -> bool {
        self.tamable_flags & TAMABLE_SITTING != 0
    }

    /// `TamableAnimal.isTame`.
    pub(crate) fn tame(&self) -> bool {
        self.tamable_flags & TAMABLE_TAME != 0
    }

    pub(crate) fn collar_color(&self) -> DyeColor {
        DyeColor::by_id(self.collar).unwrap_or(DyeColor::Red)
    }

    /// `isFallFlying`: gliding on elytra.
    #[must_use]
    pub fn fall_flying(&self) -> bool {
        self.shared_flags & SHARED_FALL_FLYING != 0
    }

    /// `Entity.isSwimming`.
    pub(crate) fn swimming(&self) -> bool {
        self.shared_flags & SHARED_SWIMMING != 0
    }

    #[must_use]
    pub fn invisible(&self) -> bool {
        self.shared_flags & SHARED_INVISIBLE != 0
    }

    /// The server's on-fire flag (`Entity.FLAG_ONFIRE`).
    pub(crate) fn on_fire_flag(&self) -> bool {
        self.shared_flags & SHARED_ON_FIRE != 0
    }

    /// `Entity.isCurrentlyGlowing` on the client: the glowing flag.
    #[must_use]
    pub fn glowing(&self) -> bool {
        self.shared_flags & SHARED_GLOWING != 0
    }

    /// `Mob.isAggressive`: zombies raise their arms higher, skeletons draw.
    pub(crate) fn aggressive(&self) -> bool {
        self.mob_flags & MOB_AGGRESSIVE != 0
    }

    /// `getMainArm`: a mob's from its flags, a player's from its data.
    #[must_use]
    pub fn main_arm(&self, kind: EntityKind) -> Arm {
        if kind.is_avatar() {
            self.player_main_arm
        } else if self.mob_flags & MOB_LEFT_HANDED != 0 {
            Arm::Left
        } else {
            Arm::Right
        }
    }

    /// `LivingEntity.isDeadOrDying`.
    #[must_use]
    pub fn dying(&self) -> bool {
        self.health <= 0.0
    }

    pub(crate) fn wool_color(&self) -> DyeColor {
        DyeColor::by_id(self.wool & WOOL_COLOR).unwrap_or(DyeColor::White)
    }

    pub(crate) fn sheared(&self) -> bool {
        self.wool & WOOL_SHEARED != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_wool_baby_and_variant_by_kind() {
        let mut a = Appearance::default();
        a.apply((EntityKind::Sheep, true), 18, &DataValue::Byte(0x15));
        assert!(a.sheared());
        assert_eq!(a.wool_color(), DyeColor::Lime);
        a.apply((EntityKind::Sheep, true), 16, &DataValue::Bool(true));
        assert!(a.flags.on(AppearanceFlag::Baby));
        let mut pig = Appearance::default();
        pig.apply((EntityKind::Pig, true), 19, &DataValue::Int(0));
        assert_eq!(pig.variant, 0);
        let mut creeper = Appearance::default();
        creeper.apply((EntityKind::Creeper, true), 16, &DataValue::Int(1));
        assert_eq!((creeper.swell_dir, creeper.variant), (1, 1));
    }

    /// Each kind's baby flag and variant sit at the index of its own class in the data.
    #[test]
    fn every_baby_capable_kind_reads_its_own_classes_baby_flag() {
        use EntityKind as K;
        use pumpkin_data::tracked_data as t;
        let table = [
            (K::Pig, index(t::pig::DATA_BABY_ID)),
            (K::Rabbit, index(t::rabbit::DATA_BABY_ID)),
            (K::Cow, index(t::cow::DATA_BABY_ID)),
            (K::Mooshroom, index(t::mooshroom::DATA_BABY_ID)),
            (K::Wolf, index(t::wolf::DATA_BABY_ID)),
            (K::Horse, index(t::horse::DATA_BABY_ID)),
            (K::Donkey, index(t::donkey::DATA_BABY_ID)),
            (K::Mule, index(t::mule::DATA_BABY_ID)),
            (K::SkeletonHorse, index(t::skeleton_horse::DATA_BABY_ID)),
            (K::ZombieHorse, index(t::zombie_horse::DATA_BABY_ID)),
            (K::Cat, index(t::cat::DATA_BABY_ID)),
            (K::Ocelot, index(t::ocelot::DATA_BABY_ID)),
            (K::Sheep, index(t::sheep::DATA_BABY_ID)),
            (K::Chicken, index(t::chicken::DATA_BABY_ID)),
            (K::Zombie, index(t::zombie::DATA_BABY_ID)),
            (K::Husk, index(t::husk::DATA_BABY_ID)),
            (K::Drowned, index(t::drowned::DATA_BABY_ID)),
            (K::Piglin, index(t::piglin::DATA_BABY_ID)),
            (K::ZombifiedPiglin, index(t::zombified_piglin::DATA_BABY_ID)),
            (K::Villager, index(t::villager::DATA_BABY_ID)),
            (K::ZombieVillager, index(t::zombie_villager::DATA_BABY_ID)),
            (K::HappyGhast, index(t::happy_ghast::DATA_BABY_ID)),
            (K::Squid, index(t::squid::DATA_BABY_ID)),
            (K::Dolphin, index(t::dolphin::DATA_BABY_ID)),
            (K::Turtle, index(t::turtle::DATA_BABY_ID)),
            (K::Nautilus, index(t::nautilus::DATA_BABY_ID)),
            (K::Axolotl, index(t::axolotl::DATA_BABY_ID)),
            (K::GlowSquid, index(t::glow_squid::DATA_BABY_ID)),
            (K::Fox, index(t::fox::DATA_BABY_ID)),
            (K::Camel, index(t::camel::DATA_BABY_ID)),
            (K::Armadillo, index(t::armadillo::DATA_BABY_ID)),
            (K::PolarBear, index(t::polar_bear::DATA_BABY_ID)),
            (K::Bee, index(t::bee::DATA_BABY_ID)),
            (K::Goat, index(t::goat::DATA_BABY_ID)),
            (K::Llama, index(t::llama::DATA_BABY_ID)),
            (K::TraderLlama, index(t::trader_llama::DATA_BABY_ID)),
            (K::Panda, index(t::panda::DATA_BABY_ID)),
            (K::Hoglin, index(t::hoglin::DATA_BABY_ID)),
            (K::Zoglin, index(t::zoglin::DATA_BABY_ID)),
            (K::Strider, index(t::strider::DATA_BABY_ID)),
            (K::Sniffer, index(t::sniffer::DATA_BABY_ID)),
            (K::CamelHusk, index(t::camel_husk::DATA_BABY_ID)),
        ];
        for (kind, at) in table {
            assert!(kind.can_be_baby(), "{kind:?}");
            let mut a = Appearance::default();
            a.apply((kind, true), at, &DataValue::Bool(true));
            assert!(a.flags.on(AppearanceFlag::Baby), "{kind:?} at {at}");
        }
    }

    #[test]
    fn health_at_zero_is_dying() {
        let mut a = Appearance::default();
        assert!(!a.dying());
        a.apply((EntityKind::Zombie, true), 9, &DataValue::Float(0.0));
        assert!(a.dying());
    }

    #[test]
    fn a_rocket_takes_its_holder_at_the_index_of_health() {
        let mut a = Appearance::default();
        a.apply((EntityKind::FireworkRocket, false), 9, &DataValue::Int(2));
        assert_eq!(a.thing.attached_to, Some(1));
    }
}

melon_core::bits! {
    /// [`ThingLook`]'s on/off fields.
    pub enum ThingFlag {
        /// `WitherSkull.DATA_DANGEROUS`: the blue skull.
        Dangerous,
        /// `AbstractArrow.IN_GROUND`.
        InGround,
        /// `ThrownTrident.ID_FOIL`.
        Foil,
        ShowBottom,
        /// `FireworkRocketEntity.DATA_SHOT_AT_ANGLE`.
        ShotAtAngle,
        /// `MinecartFurnace.DATA_ID_FUEL`: its furnace is lit.
        Fuel,
    }
}

/// The synced data of the things that are not mobs: projectiles, orbs,
/// crystals, paintings (and the sulfur cube's fuse, the zombie nautilus's
/// variant, which share the fields).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThingLook {
    /// The [`ThingFlag`]s that are on.
    pub flags: Bits<ThingFlag>,
    /// `Arrow.ID_EFFECT_COLOR`: above 0 for a tipped arrow.
    pub arrow_color: i32,
    /// `EndCrystal.DATA_BEAM_TARGET` and `DATA_SHOW_BOTTOM`.
    pub beam_target: Option<[i32; 3]>,
    /// `ExperienceOrb.DATA_VALUE`.
    pub xp_value: i32,
    /// `Cushion.DATA_COLOR`, a dye id.
    pub color: u8,
    /// `SulfurCube.MAX_FUSE`: the fuse it was lit with, -1 unlit.
    pub max_fuse: i32,
    /// A zombie nautilus's or painting's variant (registry id).
    pub variant: i32,
    /// `Painting.DATA_DIRECTION` (`Direction.get3DDataValue`).
    pub direction: i32,
    /// `AbstractMinecart.DATA_ID_CUSTOM_DISPLAY_BLOCK` (0 for the type's
    /// own) and `DATA_ID_DISPLAY_OFFSET` (`None` for the type's default).
    pub display_block: i32,
    pub display_offset: Option<i32>,
    /// `FireworkRocketEntity.DATA_ATTACHED_TO_TARGET`: the glider it boosts.
    pub attached_to: Option<i32>,
}

impl Default for ThingLook {
    fn default() -> Self {
        Self {
            flags: Bits::of(&[ThingFlag::ShowBottom]),
            arrow_color: -1,
            beam_target: None,
            xp_value: 0,
            color: 0,
            max_fuse: -1,
            variant: 0,
            // `HangingEntity.DEFAULT_DIRECTION`: south, which the server never sends.
            direction: 3,
            display_block: 0,
            display_offset: None,
            attached_to: None,
        }
    }
}
