//! Which renderer an entity type gets.

use pumpkin_data::entity::EntityType;

/// The entity types Melon draws, by how they are drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EntityKind {
    Player,
    /// `ClientMannequin`: a player's look with no player behind it, drawn
    /// by the `AvatarRenderer` in the skin its profile names.
    Mannequin,
    Pig,
    Cow,
    /// A cow with a mushroom coat and mushrooms on its back.
    Mooshroom,
    Sheep,
    Chicken,
    Creeper,
    /// `ZombieRenderer`, and `FrostbiteRenderer`: a frostbite is a `Zombie` by
    /// class, with the zombie's data and arms, and only its type tells its
    /// look apart (`mobs::zombie::is_frostbite`).
    Zombie,
    Skeleton,
    Spider,
    /// Drawn like a zombie, with its own textures and a 1.0625 scale.
    Husk,
    /// A zombie with its own left limbs and an outer layer.
    Drowned,
    /// A skeleton in a clothing layer.
    Stray,
    /// A skeleton scaled by 1.2.
    WitherSkeleton,
    /// A skeleton with mushrooms on its head.
    Bogged,
    /// A spider scaled by 0.7.
    CaveSpider,
    /// `VillagerModel` with biome and profession clothes.
    Villager,
    /// The villager's model in a blue robe.
    WanderingTrader,
    /// The villager's model with a hat and a mole.
    Witch,
    /// A zombie in a villager's head.
    ZombieVillager,
    /// A piglin: ears, snout, a golden sword.
    Piglin,
    PiglinBrute,
    /// A zombie in a piglin's body.
    ZombifiedPiglin,
    /// `WolfModel`: tail, collar, sitting.
    Wolf,
    /// `AdultFelineModel` scaled by 0.8, with a collar.
    Cat,
    Ocelot,
    /// `HorseModel` scaled by 1.1, with markings.
    Horse,
    /// `DonkeyModel` scaled by 0.87.
    Donkey,
    /// `DonkeyModel` scaled by 0.92.
    Mule,
    SkeletonHorse,
    ZombieHorse,
    /// `IllagerModel`, a crossbow in hand.
    Pillager,
    /// `IllagerModel`, an axe.
    Vindicator,
    /// `IllagerModel`, casting spells.
    Evoker,
    /// `IllagerModel` with its hat on.
    Illusioner,
    /// `SlimeModel` in a translucent shell, `size` blocks across.
    Slime,
    /// Eight slices of lava, likewise.
    MagmaCube,
    /// `RabbitModel`: hops by keyframe animation.
    Rabbit,
    /// `BatModel`: flies and hangs by keyframe animations.
    Bat,
    /// `EndermiteModel`: four segments.
    Endermite,
    /// `SilverfishModel`: seven segments and three layers.
    Silverfish,
    /// `IronGolemModel`.
    IronGolem,
    /// `EndermanModel`: a humanoid with long limbs.
    Enderman,
    /// `BlazeModel`: a head and three rings of rods; glows.
    Blaze,
    /// `SnowGolemModel`: three balls of snow, a pumpkin on the head.
    SnowGolem,
    /// `GhastModel`: a cube with tentacles, 4.5 times over.
    Ghast,
    /// `HappyGhastModel`: a gentle ghast with a harness for riders.
    HappyGhast,
    /// `SquidModel`: tumbles through the water on its tentacles.
    Squid,
    /// A squid that lights up.
    GlowSquid,
    /// `CodModel`.
    Cod,
    /// `SalmonModel` in one of three sizes.
    Salmon,
    /// `PufferfishRenderer`: three models by how puffed it is.
    Pufferfish,
    /// Two shapes, a pattern over each, two colours.
    TropicalFish,
    /// `DolphinModel`.
    Dolphin,
    /// `TurtleModel`: rows through the water and shuffles on land.
    Turtle,
    Guardian,
    /// A guardian 2.35 times over.
    ElderGuardian,
    Tadpole,
    /// `NautilusModel`.
    Nautilus,
    Axolotl,
    /// `AdultFoxModel` / `BabyFoxModel`.
    Fox,
    /// `FrogModel`.
    Frog,
    /// `AdultCamelModel` / `BabyCamelModel`.
    Camel,
    /// `AdultArmadilloModel` / `BabyArmadilloModel`.
    Armadillo,
    /// `PolarBearModel`, adults scaled by 1.2.
    PolarBear,
    /// `AdultBeeModel` / `BabyBeeModel`.
    Bee,
    /// `GoatModel` / `BabyGoatModel`.
    Goat,
    /// `LlamaModel` / `BabyLlamaModel`.
    Llama,
    /// The wandering trader's llama.
    TraderLlama,
    /// `PandaModel` / `BabyPandaModel`.
    Panda,
    /// `ParrotModel`.
    Parrot,
    /// `HoglinModel` / `BabyHoglinModel`.
    Hoglin,
    /// A hoglin after zombification.
    Zoglin,
    /// `PhantomModel`.
    Phantom,
    /// `VexModel`.
    Vex,
    /// `AllayModel`.
    Allay,
    /// `AdultStriderModel` / `BabyStriderModel`.
    Strider,
    /// `RavagerModel`.
    Ravager,
    /// `WitherBossModel`.
    Wither,
    /// `EnderDragonModel`.
    EnderDragon,
    /// `ShulkerModel`.
    Shulker,
    /// `SnifferModel` / `SniffletModel`.
    Sniffer,
    /// `WardenModel`.
    Warden,
    /// `BreezeModel`.
    Breeze,
    /// `CreakingModel`.
    Creaking,
    /// `CopperGolemModel`.
    CopperGolem,
    /// The camel's model in a husk's coat.
    CamelHusk,
    /// `ArmorStand`: a posed humanoid frame, often invisible as a hologram.
    ArmorStand,
    /// `LeashFenceKnotEntity`: the knot a lead is tied to a fence with.
    LeashKnot,
    /// Every boat and raft, with or without a chest.
    Boat,
    /// Every minecart: `MinecartModel` (the contents are not drawn yet).
    Minecart,
    /// `FallingBlockEntity`: a block state's model, falling.
    FallingBlock,
    /// `PrimedTnt`: a block that flashes and swells until it blows.
    PrimedTnt,
    /// `ItemEntity`: a dropped stack, spinning and bobbing.
    Item,
    /// `Display.ItemDisplay`, `BlockDisplay` and `TextDisplay`.
    ItemDisplay,
    BlockDisplay,
    TextDisplay,
    /// `ItemFrame` and `GlowItemFrame`: the frame and what is in it.
    ItemFrame,
    GlowItemFrame,
    /// `Interaction`: an invisible box only the crosshair sees.
    Interaction,
    /// `FishingHook`: the bobber of a rod cast, drawn with its line.
    FishingBobber,
    /// `SulfurCubeModel` / `SmallSulfurCubeModel`: a cube mob that swallows
    /// blocks and swells like TNT before it blows.
    SulfurCube,
    /// A skeleton in its own coat.
    Parched,
    /// `GiantMobRenderer`: a zombie six times over.
    Giant,
    /// The nautilus's model in rotten flesh, or with corals for the warm one.
    ZombieNautilus,
    /// `CushionModel`: a dyed pillow on the ground.
    Cushion,
    /// `WitherSkullRenderer`: the wither's head, flying.
    WitherSkull,
    /// `ShulkerBulletModel` in a translucent glow.
    ShulkerBullet,
    /// `LlamaSpitModel`.
    LlamaSpit,
    /// `WindChargeModel`: the player's and the breeze's.
    WindCharge,
    /// `DragonFireballRenderer`: a sprite facing the camera.
    DragonFireball,
    /// `EvokerFangsModel`: jaws that snap up out of the ground.
    EvokerFangs,
    /// `EndCrystalModel`: spinning glass, and the beam to what it heals.
    EndCrystal,
    /// `TridentModel`, thrown.
    Trident,
    /// `ArrowModel` with the plain or tipped texture.
    Arrow,
    /// `ArrowModel` with the spectral texture.
    SpectralArrow,
    /// `ExperienceOrbRenderer`: a sprite by value, shimmering.
    ExperienceOrb,
    /// `ThrownItemRenderer`: its item facing the camera (snowballs, ice balls,
    /// eggs, pearls, potions, eyes of ender and fireballs).
    ThrownItem,
    /// `FireworkEntityRenderer`.
    FireworkRocket,
    /// `OminousItemSpawnerRenderer`: a spinning item that grows in.
    OminousItemSpawner,
    /// `PaintingRenderer`.
    Painting,
    /// `LightningBoltRenderer`.
    LightningBolt,
    /// Tracked but not drawn yet.
    Other,
}

/// What a renderer fixes about its model, whatever the entity.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    /// `shadowRadius`, before a baby halves it.
    pub shadow: f32,
    /// Scales the model; a baby's own model is already small, so most of them keep the adult
    /// scale.
    pub scale: f32,
    pub adult_scale: bool,
    /// How far a dying entity tips: 180 for those that end on their back.
    pub flip_degrees: f32,
}

impl Look {
    const fn new(shadow: f32) -> Self {
        Self {
            shadow,
            scale: 1.0,
            adult_scale: false,
            flip_degrees: 90.0,
        }
    }

    const fn scaled(self, scale: f32) -> Self {
        Self { scale, ..self }
    }

    /// Scales adults only: the baby model is built smaller already.
    const fn adults_scaled(self, scale: f32) -> Self {
        Self {
            scale,
            adult_scale: true,
            ..self
        }
    }

    const fn on_back(self) -> Self {
        Self {
            flip_degrees: 180.0,
            ..self
        }
    }
}

/// Each entity type's kind; the boats and minecarts are told apart before.
static KINDS: [(&EntityType, EntityKind); 132] = [
    (&EntityType::PLAYER, EntityKind::Player),
    (&EntityType::MANNEQUIN, EntityKind::Mannequin),
    (&EntityType::PIG, EntityKind::Pig),
    (&EntityType::COW, EntityKind::Cow),
    (&EntityType::MOOSHROOM, EntityKind::Mooshroom),
    (&EntityType::SHEEP, EntityKind::Sheep),
    (&EntityType::CHICKEN, EntityKind::Chicken),
    (&EntityType::CREEPER, EntityKind::Creeper),
    (&EntityType::ZOMBIE, EntityKind::Zombie),
    (&EntityType::FROSTBITE, EntityKind::Zombie),
    (&EntityType::SKELETON, EntityKind::Skeleton),
    (&EntityType::SPIDER, EntityKind::Spider),
    (&EntityType::HUSK, EntityKind::Husk),
    (&EntityType::DROWNED, EntityKind::Drowned),
    (&EntityType::STRAY, EntityKind::Stray),
    (&EntityType::WITHER_SKELETON, EntityKind::WitherSkeleton),
    (&EntityType::BOGGED, EntityKind::Bogged),
    (&EntityType::CAVE_SPIDER, EntityKind::CaveSpider),
    (&EntityType::VILLAGER, EntityKind::Villager),
    (&EntityType::WANDERING_TRADER, EntityKind::WanderingTrader),
    (&EntityType::WITCH, EntityKind::Witch),
    (&EntityType::ZOMBIE_VILLAGER, EntityKind::ZombieVillager),
    (&EntityType::PIGLIN, EntityKind::Piglin),
    (&EntityType::PIGLIN_BRUTE, EntityKind::PiglinBrute),
    (&EntityType::ZOMBIFIED_PIGLIN, EntityKind::ZombifiedPiglin),
    (&EntityType::HORSE, EntityKind::Horse),
    (&EntityType::DONKEY, EntityKind::Donkey),
    (&EntityType::MULE, EntityKind::Mule),
    (&EntityType::SKELETON_HORSE, EntityKind::SkeletonHorse),
    (&EntityType::ZOMBIE_HORSE, EntityKind::ZombieHorse),
    (&EntityType::WOLF, EntityKind::Wolf),
    (&EntityType::CAT, EntityKind::Cat),
    (&EntityType::OCELOT, EntityKind::Ocelot),
    (&EntityType::PILLAGER, EntityKind::Pillager),
    (&EntityType::VINDICATOR, EntityKind::Vindicator),
    (&EntityType::EVOKER, EntityKind::Evoker),
    (&EntityType::ILLUSIONER, EntityKind::Illusioner),
    (&EntityType::SLIME, EntityKind::Slime),
    (&EntityType::MAGMA_CUBE, EntityKind::MagmaCube),
    (&EntityType::RABBIT, EntityKind::Rabbit),
    (&EntityType::BAT, EntityKind::Bat),
    (&EntityType::ENDERMITE, EntityKind::Endermite),
    (&EntityType::SILVERFISH, EntityKind::Silverfish),
    (&EntityType::IRON_GOLEM, EntityKind::IronGolem),
    (&EntityType::ENDERMAN, EntityKind::Enderman),
    (&EntityType::BLAZE, EntityKind::Blaze),
    (&EntityType::SNOW_GOLEM, EntityKind::SnowGolem),
    (&EntityType::GHAST, EntityKind::Ghast),
    (&EntityType::HAPPY_GHAST, EntityKind::HappyGhast),
    (&EntityType::SQUID, EntityKind::Squid),
    (&EntityType::GLOW_SQUID, EntityKind::GlowSquid),
    (&EntityType::COD, EntityKind::Cod),
    (&EntityType::SALMON, EntityKind::Salmon),
    (&EntityType::PUFFERFISH, EntityKind::Pufferfish),
    (&EntityType::TROPICAL_FISH, EntityKind::TropicalFish),
    (&EntityType::DOLPHIN, EntityKind::Dolphin),
    (&EntityType::TURTLE, EntityKind::Turtle),
    (&EntityType::GUARDIAN, EntityKind::Guardian),
    (&EntityType::ELDER_GUARDIAN, EntityKind::ElderGuardian),
    (&EntityType::TADPOLE, EntityKind::Tadpole),
    (&EntityType::NAUTILUS, EntityKind::Nautilus),
    (&EntityType::AXOLOTL, EntityKind::Axolotl),
    (&EntityType::FOX, EntityKind::Fox),
    (&EntityType::FROG, EntityKind::Frog),
    (&EntityType::CAMEL, EntityKind::Camel),
    (&EntityType::ARMADILLO, EntityKind::Armadillo),
    (&EntityType::POLAR_BEAR, EntityKind::PolarBear),
    (&EntityType::BEE, EntityKind::Bee),
    (&EntityType::GOAT, EntityKind::Goat),
    (&EntityType::LLAMA, EntityKind::Llama),
    (&EntityType::TRADER_LLAMA, EntityKind::TraderLlama),
    (&EntityType::PANDA, EntityKind::Panda),
    (&EntityType::PARROT, EntityKind::Parrot),
    (&EntityType::HOGLIN, EntityKind::Hoglin),
    (&EntityType::ZOGLIN, EntityKind::Zoglin),
    (&EntityType::PHANTOM, EntityKind::Phantom),
    (&EntityType::VEX, EntityKind::Vex),
    (&EntityType::ALLAY, EntityKind::Allay),
    (&EntityType::STRIDER, EntityKind::Strider),
    (&EntityType::RAVAGER, EntityKind::Ravager),
    (&EntityType::WITHER, EntityKind::Wither),
    (&EntityType::ENDER_DRAGON, EntityKind::EnderDragon),
    (&EntityType::SHULKER, EntityKind::Shulker),
    (&EntityType::SNIFFER, EntityKind::Sniffer),
    (&EntityType::WARDEN, EntityKind::Warden),
    (&EntityType::BREEZE, EntityKind::Breeze),
    (&EntityType::CREAKING, EntityKind::Creaking),
    (&EntityType::COPPER_GOLEM, EntityKind::CopperGolem),
    (&EntityType::CAMEL_HUSK, EntityKind::CamelHusk),
    (&EntityType::LEASH_KNOT, EntityKind::LeashKnot),
    (&EntityType::ARMOR_STAND, EntityKind::ArmorStand),
    (&EntityType::FALLING_BLOCK, EntityKind::FallingBlock),
    (&EntityType::TNT, EntityKind::PrimedTnt),
    (&EntityType::ITEM, EntityKind::Item),
    (&EntityType::ITEM_DISPLAY, EntityKind::ItemDisplay),
    (&EntityType::BLOCK_DISPLAY, EntityKind::BlockDisplay),
    (&EntityType::TEXT_DISPLAY, EntityKind::TextDisplay),
    (&EntityType::ITEM_FRAME, EntityKind::ItemFrame),
    (&EntityType::GLOW_ITEM_FRAME, EntityKind::GlowItemFrame),
    (&EntityType::INTERACTION, EntityKind::Interaction),
    (&EntityType::FISHING_BOBBER, EntityKind::FishingBobber),
    (&EntityType::SULFUR_CUBE, EntityKind::SulfurCube),
    (&EntityType::PARCHED, EntityKind::Parched),
    (&EntityType::GIANT, EntityKind::Giant),
    (&EntityType::ZOMBIE_NAUTILUS, EntityKind::ZombieNautilus),
    (&EntityType::CUSHION, EntityKind::Cushion),
    (&EntityType::WITHER_SKULL, EntityKind::WitherSkull),
    (&EntityType::SHULKER_BULLET, EntityKind::ShulkerBullet),
    (&EntityType::LLAMA_SPIT, EntityKind::LlamaSpit),
    (&EntityType::WIND_CHARGE, EntityKind::WindCharge),
    (&EntityType::BREEZE_WIND_CHARGE, EntityKind::WindCharge),
    (&EntityType::DRAGON_FIREBALL, EntityKind::DragonFireball),
    (&EntityType::EVOKER_FANGS, EntityKind::EvokerFangs),
    (&EntityType::END_CRYSTAL, EntityKind::EndCrystal),
    (&EntityType::TRIDENT, EntityKind::Trident),
    (&EntityType::ARROW, EntityKind::Arrow),
    (&EntityType::SPECTRAL_ARROW, EntityKind::SpectralArrow),
    (&EntityType::EXPERIENCE_ORB, EntityKind::ExperienceOrb),
    (&EntityType::SNOWBALL, EntityKind::ThrownItem),
    (&EntityType::ICE_BALL, EntityKind::ThrownItem),
    (&EntityType::EGG, EntityKind::ThrownItem),
    (&EntityType::ENDER_PEARL, EntityKind::ThrownItem),
    (&EntityType::EXPERIENCE_BOTTLE, EntityKind::ThrownItem),
    (&EntityType::SPLASH_POTION, EntityKind::ThrownItem),
    (&EntityType::LINGERING_POTION, EntityKind::ThrownItem),
    (&EntityType::EYE_OF_ENDER, EntityKind::ThrownItem),
    (&EntityType::FIREBALL, EntityKind::ThrownItem),
    (&EntityType::SMALL_FIREBALL, EntityKind::ThrownItem),
    (&EntityType::FIREWORK_ROCKET, EntityKind::FireworkRocket),
    (
        &EntityType::OMINOUS_ITEM_SPAWNER,
        EntityKind::OminousItemSpawner,
    ),
    (&EntityType::PAINTING, EntityKind::Painting),
    (&EntityType::LIGHTNING_BOLT, EntityKind::LightningBolt),
];

impl EntityKind {
    /// Drawn as one block's model: a falling block, primed TNT.
    #[must_use]
    pub fn is_block(self) -> bool {
        matches!(self, Self::FallingBlock | Self::PrimedTnt)
    }

    /// `MoveSimulationType.SERVER_AND_CLIENT`.
    pub(crate) fn simulates_movement(self) -> bool {
        self.is_block() || self == Self::Item
    }

    /// The renderer's fixed values for this kind.
    #[must_use]
    pub const fn look(self) -> Look {
        match self {
            Self::Pig
            | Self::Cow
            | Self::Mooshroom
            | Self::Sheep
            | Self::IronGolem
            | Self::Squid
            | Self::GlowSquid
            | Self::Dolphin
            | Self::Turtle
            | Self::Nautilus
            | Self::Camel
            | Self::CamelHusk
            | Self::Goat
            | Self::Llama
            | Self::TraderLlama
            | Self::Hoglin
            | Self::Zoglin
            | Self::Minecart
            | Self::ZombieNautilus => Look::new(0.7),
            Self::Chicken | Self::Rabbit | Self::Cod | Self::Frog | Self::Parrot | Self::Vex => {
                Look::new(0.3)
            }
            Self::Bat | Self::SulfurCube => Look::new(0.25),
            Self::Spider => Look::new(0.8).on_back(),
            Self::CaveSpider => Look::new(0.56).scaled(0.7).on_back(),
            Self::Endermite | Self::Silverfish => Look::new(0.3).on_back(),
            Self::Blaze
            | Self::SnowGolem
            | Self::Guardian
            | Self::Axolotl
            | Self::Wolf
            | Self::ZombieVillager
            | Self::Strider
            | Self::Breeze
            | Self::CopperGolem
            | Self::EnderDragon
            | Self::Creeper
            | Self::Enderman
            | Self::Zombie
            | Self::Drowned
            | Self::Piglin
            | Self::PiglinBrute
            | Self::ZombifiedPiglin
            | Self::Skeleton
            | Self::Stray
            | Self::Bogged
            | Self::FallingBlock
            | Self::PrimedTnt
            | Self::Parched
            | Self::EndCrystal => Look::new(0.5),
            Self::Ghast => Look::new(1.5),
            Self::HappyGhast => Look::new(2.0),
            Self::Salmon | Self::Ocelot | Self::Fox | Self::Armadillo | Self::Bee | Self::Allay => {
                Look::new(0.4)
            }
            _ => self.look_tail(),
        }
    }

    /// [`Self::look`] for the other shadow sizes.
    const fn look_tail(self) -> Look {
        match self {
            Self::Pufferfish => Look::new(0.2),
            Self::TropicalFish | Self::Item | Self::ExperienceOrb => Look::new(0.15),
            Self::ElderGuardian => Look::new(1.2),
            Self::Tadpole => Look::new(0.14),
            Self::Horse => Look::new(0.75).adults_scaled(1.1),
            Self::Donkey => Look::new(0.75).adults_scaled(0.87),
            Self::Mule => Look::new(0.75).adults_scaled(0.92),
            Self::SkeletonHorse | Self::ZombieHorse | Self::Phantom => Look::new(0.75),
            Self::Cat => Look::new(0.4).adults_scaled(0.8),
            Self::Slime
            | Self::MagmaCube
            | Self::Shulker
            | Self::ArmorStand
            | Self::Cushion
            | Self::WitherSkull
            | Self::ShulkerBullet
            | Self::LlamaSpit
            | Self::WindCharge
            | Self::DragonFireball
            | Self::EvokerFangs
            | Self::Trident
            | Self::Arrow
            | Self::SpectralArrow
            | Self::ThrownItem
            | Self::FireworkRocket
            | Self::OminousItemSpawner
            | Self::Painting
            | Self::LightningBolt
            | Self::LeashKnot
            | Self::Other
            | Self::ItemDisplay
            | Self::BlockDisplay
            | Self::TextDisplay
            | Self::ItemFrame
            | Self::GlowItemFrame
            | Self::Interaction
            | Self::FishingBobber => Look::new(0.0),
            Self::Witch
            | Self::Pillager
            | Self::Vindicator
            | Self::Evoker
            | Self::Illusioner
            | Self::Player
            | Self::Mannequin => Look::new(0.5).scaled(0.9375),
            Self::Villager | Self::WanderingTrader => Look::new(0.5).adults_scaled(0.9375),
            Self::Husk => Look::new(0.5).adults_scaled(1.0625),
            Self::WitherSkeleton => Look::new(0.5).scaled(1.2),
            Self::PolarBear => Look::new(0.9).adults_scaled(1.2),
            Self::Panda | Self::Warden => Look::new(0.9),
            Self::Ravager | Self::Sniffer => Look::new(1.1),
            Self::Wither => Look::new(1.0),
            Self::Creaking => Look::new(0.6),
            Self::Boat => Look::new(0.8),
            Self::Giant => Look::new(3.0).scaled(6.0),
            _ => panic!("the first half has it"),
        }
    }

    #[must_use]
    pub fn of(ty: &EntityType) -> Self {
        if ty.boat.is_some() {
            return Self::Boat;
        }
        if ty.resource_name.ends_with("minecart") {
            return Self::Minecart;
        }
        KINDS
            .iter()
            .find(|(t, _)| t.id == ty.id)
            .map_or(Self::Other, |&(_, kind)| kind)
    }

    /// An item frame, glowing or not.
    #[must_use]
    pub fn is_item_frame(self) -> bool {
        matches!(self, Self::ItemFrame | Self::GlowItemFrame)
    }

    /// An `Avatar`: drawn by the `AvatarRenderer`, a player or a mannequin.
    #[must_use]
    pub fn is_avatar(self) -> bool {
        matches!(self, Self::Player | Self::Mannequin)
    }

    /// A `Display` entity.
    #[must_use]
    pub fn is_display(self) -> bool {
        matches!(
            self,
            Self::ItemDisplay | Self::BlockDisplay | Self::TextDisplay
        )
    }

    /// Whether it is a `Mob`, whose body turns by `BodyRotationControl`
    pub(crate) fn is_mob(self) -> bool {
        !matches!(
            self,
            Self::Player
                | Self::Mannequin
                | Self::LeashKnot
                | Self::ArmorStand
                | Self::FallingBlock
                | Self::PrimedTnt
                | Self::Item
                | Self::ItemDisplay
                | Self::BlockDisplay
                | Self::TextDisplay
                | Self::ItemFrame
                | Self::GlowItemFrame
                | Self::Boat
                | Self::Minecart
                | Self::Other
        ) && !self.is_projectile()
            && !matches!(
                self,
                Self::Cushion | Self::EndCrystal | Self::Painting | Self::LightningBolt
            )
    }

    /// A `Projectile` (or an orb, a spawner): not alive, drawn by its own
    /// renderer rather than `LivingEntityRenderer`.
    pub(crate) fn is_projectile(self) -> bool {
        matches!(
            self,
            Self::WitherSkull
                | Self::ShulkerBullet
                | Self::LlamaSpit
                | Self::WindCharge
                | Self::DragonFireball
                | Self::EvokerFangs
                | Self::Trident
                | Self::Arrow
                | Self::SpectralArrow
                | Self::ExperienceOrb
                | Self::ThrownItem
                | Self::FireworkRocket
                | Self::OminousItemSpawner
        )
    }

    /// Drawn as a camera-facing sprite or item, not a model.
    #[must_use]
    pub fn is_sprite(self) -> bool {
        matches!(
            self,
            Self::LightningBolt
                | Self::DragonFireball
                | Self::ExperienceOrb
                | Self::ThrownItem
                | Self::FireworkRocket
                | Self::OminousItemSpawner
        )
    }

    /// The saddle and armor slots of the mount menu `handleMountScreenOpen`
    /// opens (`AbstractHorse`s and `AbstractNautilus`es only), by the
    /// `can_equip_saddle` and `can_wear_horse_armor` tags; a llama's carpet
    /// takes the armor slot. Tameness and age are not tracked, so the slots
    /// show whatever `canUseSlot` says.
    #[must_use]
    pub fn mount_slots(self) -> Option<(bool, bool)> {
        match self {
            Self::Horse | Self::ZombieHorse | Self::Nautilus | Self::ZombieNautilus => {
                Some((true, true))
            }
            Self::Donkey | Self::Mule | Self::SkeletonHorse | Self::Camel | Self::CamelHusk => {
                Some((true, false))
            }
            Self::Llama | Self::TraderLlama => Some((false, true)),
            _ => None,
        }
    }

    /// `LivingEntity.getAgeScale` applies: `AgeableMob`s and zombies.
    pub(crate) fn can_be_baby(self) -> bool {
        matches!(
            self,
            Self::Pig
                | Self::Rabbit
                | Self::Cow
                | Self::Mooshroom
                | Self::Wolf
                | Self::Horse
                | Self::Donkey
                | Self::Mule
                | Self::SkeletonHorse
                | Self::ZombieHorse
                | Self::Cat
                | Self::Ocelot
                | Self::Sheep
                | Self::Chicken
                | Self::Zombie
                | Self::Husk
                | Self::Drowned
                | Self::Piglin
                | Self::ZombifiedPiglin
                | Self::Villager
                | Self::ZombieVillager
                | Self::HappyGhast
                | Self::Squid
                | Self::GlowSquid
                | Self::Dolphin
                | Self::Turtle
                | Self::Nautilus
                | Self::Axolotl
                | Self::Fox
                | Self::Camel
                | Self::CamelHusk
                | Self::Armadillo
                | Self::PolarBear
                | Self::Bee
                | Self::Goat
                | Self::Llama
                | Self::TraderLlama
                | Self::Panda
                | Self::Hoglin
                | Self::Zoglin
                | Self::Strider
                | Self::Sniffer
                | Self::SulfurCube
                | Self::ZombieNautilus
        )
    }

    /// Lives in the water: whether it is in it changes how it moves.
    pub(crate) fn is_aquatic(self) -> bool {
        matches!(
            self,
            Self::Squid
                | Self::GlowSquid
                | Self::Cod
                | Self::Salmon
                | Self::Pufferfish
                | Self::TropicalFish
                | Self::Dolphin
                | Self::Turtle
                | Self::Guardian
                | Self::ElderGuardian
                | Self::Tadpole
                | Self::Nautilus
                | Self::Axolotl
                | Self::Frog
        )
    }

    pub(crate) fn is_squid(self) -> bool {
        matches!(self, Self::Squid | Self::GlowSquid)
    }

    /// `AbstractCubeMob`: sized by metadata, squashes when it lands.
    pub(crate) fn is_cube(self) -> bool {
        matches!(self, Self::Slime | Self::MagmaCube | Self::SulfurCube)
    }

    /// Drawn with the zombie's model and arms.
    pub(crate) fn is_zombie(self) -> bool {
        matches!(
            self,
            Self::Zombie
                | Self::Husk
                | Self::Drowned
                | Self::ZombifiedPiglin
                | Self::ZombieVillager
                | Self::Giant
        )
    }

    /// Drawn with a piglin's model.
    pub(crate) fn is_piglin(self) -> bool {
        matches!(
            self,
            Self::Piglin | Self::PiglinBrute | Self::ZombifiedPiglin
        )
    }

    /// A `TamableAnimal` with the tamed and sitting flags.
    #[cfg(test)]
    pub(crate) fn is_tamable(self) -> bool {
        matches!(self, Self::Wolf | Self::Cat | Self::Parrot)
    }

    /// Drawn with `AbstractEquineModel`.
    #[must_use]
    pub fn is_equine(self) -> bool {
        matches!(
            self,
            Self::Horse | Self::Donkey | Self::Mule | Self::SkeletonHorse | Self::ZombieHorse
        )
    }

    /// Drawn with `IllagerModel`.
    #[cfg(test)]
    pub(crate) fn is_illager(self) -> bool {
        matches!(
            self,
            Self::Pillager | Self::Vindicator | Self::Evoker | Self::Illusioner
        )
    }

    /// Drawn with `SkeletonModel`, which holds a bow.
    #[must_use]
    pub fn is_skeleton(self) -> bool {
        matches!(
            self,
            Self::Skeleton | Self::Stray | Self::WitherSkeleton | Self::Bogged | Self::Parched
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_come_from_the_registry() {
        let pig = EntityType::from_raw(EntityType::PIG.id).unwrap();
        assert_eq!(EntityKind::of(pig), EntityKind::Pig);
        assert_eq!(EntityKind::of(&EntityType::ARROW), EntityKind::Arrow);
        assert_eq!(EntityKind::of(&EntityType::MARKER), EntityKind::Other);
        assert_eq!(
            EntityKind::of(&EntityType::WITHER_SKULL),
            EntityKind::WitherSkull
        );
        assert_eq!(
            EntityKind::of(&EntityType::SULFUR_CUBE),
            EntityKind::SulfurCube
        );
        assert!(EntityKind::SulfurCube.is_cube() && EntityKind::SulfurCube.is_mob());
        assert!(!EntityKind::WitherSkull.is_mob());
        assert_eq!(
            EntityKind::of(&EntityType::MOOSHROOM),
            EntityKind::Mooshroom
        );
        assert!(EntityKind::Mooshroom.can_be_baby());
        assert_eq!(EntityKind::of(&EntityType::FOX), EntityKind::Fox);
        assert_eq!(EntityKind::of(&EntityType::BOGGED), EntityKind::Bogged);
        assert_eq!(
            EntityKind::of(&EntityType::ILLUSIONER),
            EntityKind::Illusioner
        );
        assert!(EntityKind::Fox.can_be_baby());
        assert!(EntityKind::Bogged.is_skeleton());
        assert!(EntityKind::Illusioner.is_illager());
        assert_eq!(EntityKind::of(&EntityType::BEE), EntityKind::Bee);
        assert_eq!(EntityKind::of(&EntityType::WARDEN), EntityKind::Warden);
        assert_eq!(
            EntityKind::of(&EntityType::ENDER_DRAGON),
            EntityKind::EnderDragon
        );
        assert_eq!(
            EntityKind::of(&EntityType::CAMEL_HUSK),
            EntityKind::CamelHusk
        );
        assert!(EntityKind::Sniffer.can_be_baby());
        assert!(EntityKind::Parrot.is_tamable());
    }

    /// `EntityRenderers.register`: every type has a renderer of its own but
    /// the two `NoopRenderer`s, so nothing new falls to [`EntityKind::Other`].
    #[test]
    fn every_type_but_the_noop_ones_is_drawn() {
        let undrawn: Vec<_> = (0..=u16::MAX)
            .map_while(EntityType::from_raw)
            .filter(|ty| EntityKind::of(ty) == EntityKind::Other)
            .map(|ty| ty.resource_name)
            .collect();
        assert_eq!(undrawn, ["area_effect_cloud", "marker"]);
        assert_eq!(EntityKind::of(&EntityType::FROSTBITE), EntityKind::Zombie);
        assert_eq!(
            EntityKind::of(&EntityType::ICE_BALL),
            EntityKind::ThrownItem
        );
    }

    /// `HorseInventoryMenu`'s slots by the saddle and horse armor tags; no
    /// menu for anything else (a strider has a saddle but no inventory).
    #[test]
    fn mount_menus_follow_the_vanilla_tags() {
        use EntityKind as K;
        assert_eq!(K::Horse.mount_slots(), Some((true, true)));
        assert_eq!(K::ZombieNautilus.mount_slots(), Some((true, true)));
        assert_eq!(K::SkeletonHorse.mount_slots(), Some((true, false)));
        assert_eq!(K::CamelHusk.mount_slots(), Some((true, false)));
        assert_eq!(K::TraderLlama.mount_slots(), Some((false, true)));
        assert_eq!(K::Strider.mount_slots(), None);
        assert_eq!(K::Pig.mount_slots(), None);
    }
}
