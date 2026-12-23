//! What a mob's pose reads each frame ([`PoseInput`]).

use super::{
    Arm, ArmPose, AttackStyle, ChargedProjectilesImpl, ClientEntity, EntityKind, EquipmentSlot,
    HumanoidRenderState, Item, PoseInput, SwingPose, Taggable, allay, armadillo, armor_stand, bee,
    dragon, enderman, feline, fox, frog, ghast, goat, golem, hoglin, horse, illager, panda, parrot,
    phantom, piglin, placement, projectile, ravager, shulker, sniffer, strider, turtle, vehicle,
    vex, villager, wither, wolf,
};
use crate::entity::appearance::AppearanceFlag;
use crate::entity::avatar_rotations;
use crate::entity::humanoid::{HumanoidFlag, SpearPose};
use crate::entity::mobs::PoseFlag;
use crate::entity::mobs::bee::BeeFlag;
use crate::entity::mobs::fox::FoxFlag;
use crate::entity::spear::{HandUse, SpearTimes};
use crate::player::hands::Hand;
use melon_core::bits::Bits;
use pumpkin_data::data_component_impl::SwingAnimationType;
use pumpkin_data::item_stack::ItemStack;

/// Everything the pose of `entity` reads this frame.
pub fn pose_input(entity: &ClientEntity, partial: f32) -> PoseInput {
    let mut living = entity.living_state(partial);
    if entity.kind == EntityKind::Enderman && entity.appearance.flags.on(AppearanceFlag::Creepy) {
        let (dx, dz) = enderman::creepy_shake(living.age_in_ticks, 1.0);
        living.position.x += dx;
        living.position.z += dz;
    }
    let mut humanoid = humanoid_state(entity, partial, &living);
    let kind = KindPoses::of(entity, partial, &mut humanoid);
    let mut input = PoseInput {
        thing: entity.thing_pose(partial),
        living,
        humanoid,
        flags: Bits::NONE
            .with(PoseFlag::SkeletonMelee, kind.skeleton_melee)
            .with(PoseFlag::InWater, entity.in_water)
            .with(PoseFlag::Moving, entity.moving)
            .with(
                PoseFlag::BatResting,
                entity.appearance.flags.on(AppearanceFlag::Resting),
            ),
        flap: entity.flap(partial),
        squish: entity.squish(partial),
        piglin: kind.piglin,
        villager: kind.villager,
        illager: kind.illager,
        wolf: kind.wolf,
        feline: kind.feline,
        equine: kind.equine,
        golem: kind.golem,

        anim: entity.anim,
        enderman: kind.enderman,
        fox: kind.fox,
        ..PoseInput::default()
    };
    creature_poses(&mut input, entity, partial);
    mob_poses(&mut input, entity, partial);
    input
}

/// The humanoid state every humanoid model reads: crouch, swim, item use, swing.
fn humanoid_state(
    entity: &ClientEntity,
    partial: f32,
    living: &crate::entity::living::LivingRenderState,
) -> HumanoidRenderState {
    let mut humanoid = HumanoidRenderState::from_living(living);
    let a = &entity.appearance;
    let main_arm = a.main_arm(entity.kind);
    humanoid
        .flags
        .set(HumanoidFlag::Crouching, a.crouching_pose());
    humanoid
        .flags
        .set(HumanoidFlag::FallFlying, a.fall_flying());
    humanoid.speed_value = avatar_rotations::speed_value(entity.velocity(), a.fall_flying());
    humanoid.swim_amount = living.swim.amount;
    humanoid
        .flags
        .set(HumanoidFlag::UsingItem, a.using_hand().is_some());
    humanoid.flags.set(
        HumanoidFlag::DrownedSwim,
        entity.kind == EntityKind::Drowned,
    );
    humanoid.swing = entity.swing.current().map(|(hand, swing)| SwingPose {
        arm: hand.arm(main_arm),
        animation: entity.swing.animation(partial),
        kind: swing.animation,
    });
    humanoid.spear = spear_pose(entity, partial, main_arm, living.swim.amount);
    if uses_humanoid_mob_arms(entity.kind) {
        for (arm, hand) in [(main_arm, Hand::Main), (main_arm.opposite(), Hand::Off)] {
            if uses_spear_pose(entity.equipment.hand(hand), arm, humanoid.swing) {
                match arm {
                    Arm::Right => humanoid.right_arm_pose = ArmPose::Spear,
                    Arm::Left => humanoid.left_arm_pose = ArmPose::Spear,
                }
            }
        }
    }
    humanoid
}

/// The kinds `HumanoidMobRenderer.getArmPose` poses (the zombies, skeletons and piglins).
fn uses_humanoid_mob_arms(kind: EntityKind) -> bool {
    matches!(
        kind,
        EntityKind::Zombie
            | EntityKind::Husk
            | EntityKind::Drowned
            | EntityKind::ZombieVillager
            | EntityKind::ZombifiedPiglin
            | EntityKind::Giant
            | EntityKind::Skeleton
            | EntityKind::Stray
            | EntityKind::WitherSkeleton
            | EntityKind::Bogged
            | EntityKind::Parched
            | EntityKind::Piglin
            | EntityKind::PiglinBrute
    )
}

/// `HumanoidMobRenderer.usesSpearPose`: a spear in `arm`'s hand, or a `STAB` swing of it.
#[must_use]
pub fn uses_spear_pose(stack: &ItemStack, arm: Arm, swing: Option<SwingPose>) -> bool {
    swing.is_some_and(|s| s.arm == arm && s.kind == SwingAnimationType::Stab)
        || stack
            .item
            .has_tag(&pumpkin_data::tag::Item::MINECRAFT_SPEARS)
}

/// What `SpearAnimations` reads of a living entity: its use, its weapons, its last kinetic hit.
#[must_use]
pub fn spear_pose(entity: &ClientEntity, partial: f32, main_arm: Arm, swim: f32) -> SpearPose {
    let a = &entity.appearance;
    let stack = |arm: Arm| {
        let hand = if arm == main_arm {
            Hand::Main
        } else {
            Hand::Off
        };
        SpearTimes::of(entity.equipment.hand(hand))
    };
    SpearPose {
        hand_use: HandUse {
            ticks_using: entity.ticks_using_item(partial),
            using_arm: a.using_hand().map(|hand| hand.arm(main_arm)),
            flat: a.fall_flying() || swim > 0.0,
        },
        times: [stack(Arm::Right), stack(Arm::Left)],
        feedback: entity.kinetic_feedback(partial),
    }
}

/// The poses only some kinds fill; the others keep their defaults.
#[derive(Default)]
struct KindPoses {
    skeleton_melee: bool,
    piglin: piglin::PiglinPose,
    villager: villager::VillagerPose,
    illager: illager::IllagerPose,
    wolf: wolf::WolfPose,
    feline: feline::FelinePose,
    equine: horse::EquinePose,
    golem: golem::GolemPose,
    enderman: enderman::EndermanPose,
    fox: fox::FoxPose,
}

impl KindPoses {
    /// `entity`'s, setting what of `humanoid` its kind changes.
    fn of(entity: &ClientEntity, partial: f32, humanoid: &mut HumanoidRenderState) -> Self {
        let a = &entity.appearance;
        let main_arm = a.main_arm(entity.kind);
        let main_hand = entity.equipment.get(EquipmentSlot::MainHand);
        let holding_bow = main_hand.item.id == Item::BOW.id;
        let mut poses = Self::default();
        match entity.kind {
            EntityKind::Zombie
            | EntityKind::Husk
            | EntityKind::Drowned
            | EntityKind::ZombieVillager
            | EntityKind::ZombifiedPiglin
            | EntityKind::Giant => zombie_arms(entity, humanoid),
            EntityKind::Villager | EntityKind::WanderingTrader => {
                poses.villager.unhappy = a.flags.on(AppearanceFlag::Unhappy);
            }
            EntityKind::Witch => {
                poses.villager.witch = Some(villager::WitchPose {
                    entity_id: entity.id,
                    holding_item: !main_hand.is_empty(),
                });
            }
            EntityKind::Piglin | EntityKind::PiglinBrute => {
                poses.piglin = piglin_pose(entity, partial, humanoid);
            }
            k if k.is_equine() => {
                let amounts = entity.equine_amounts(partial);
                poses.equine = horse::EquinePose {
                    eating: amounts.eat,
                    standing: amounts.stand,
                    feeding: amounts.mouth,
                    animate_tail: false,
                    has_chest: a.flags.on(AppearanceFlag::HasChest),
                    in_water: false,
                };
            }
            EntityKind::IronGolem => poses.golem = entity.golem_pose(partial),
            EntityKind::Enderman => {
                poses.enderman = enderman::EndermanPose {
                    carrying: a.carrying(),
                    creepy: a.flags.on(AppearanceFlag::Creepy),
                };
            }
            EntityKind::Wolf => {
                poses.wolf = wolf::WolfPose {
                    angry: a.flags.on(AppearanceFlag::Angry),
                    sitting: a.sitting(),
                    tail_angle: wolf::tail_angle(
                        a.flags.on(AppearanceFlag::Angry),
                        a.tame(),
                        a.health,
                    ),
                    head_roll: entity.head_roll(partial),
                };
            }
            EntityKind::Cat | EntityKind::Ocelot => {
                let amounts = entity.feline_amounts(partial);
                poses.feline = feline::FelinePose {
                    crouching: a.crouching(),
                    sprinting: a.sprinting(),
                    sitting: entity.kind == EntityKind::Cat && a.sitting(),
                    lie_down: amounts.lie_down,
                    lie_down_tail: amounts.lie_down_tail,
                    relax_one: amounts.relax_one,
                };
            }
            EntityKind::Pillager
            | EntityKind::Vindicator
            | EntityKind::Evoker
            | EntityKind::Illusioner => poses.illager = illager_pose(entity, partial, humanoid),
            EntityKind::Stray
            | EntityKind::Skeleton
            | EntityKind::WitherSkeleton
            | EntityKind::Bogged
            | EntityKind::Parched => {
                if a.aggressive() && holding_bow {
                    match main_arm {
                        Arm::Right => humanoid.right_arm_pose = ArmPose::BowAndArrow,
                        Arm::Left => humanoid.left_arm_pose = ArmPose::BowAndArrow,
                    }
                }
                poses.skeleton_melee = a.aggressive() && !holding_bow;
            }
            EntityKind::Fox => poses.fox = fox_pose(entity, partial),
            _ => {}
        }
        poses
    }
}

/// A zombie's arms: raised when aggressive, a drowned's trident thrown.
fn zombie_arms(entity: &ClientEntity, humanoid: &mut HumanoidRenderState) {
    let a = &entity.appearance;
    let main_hand = entity.equipment.get(EquipmentSlot::MainHand);
    humanoid.attack = AttackStyle::Zombie {
        aggressive: a.aggressive(),
        baby_holding: a.flags.on(AppearanceFlag::Baby) && !main_hand.is_empty(),
    };
    if entity.kind == EntityKind::Drowned && a.aggressive() && main_hand.item.id == Item::TRIDENT.id
    {
        match a.main_arm(entity.kind) {
            Arm::Right => humanoid.right_arm_pose = ArmPose::ThrowTrident,
            Arm::Left => humanoid.left_arm_pose = ArmPose::ThrowTrident,
        }
    }
}

/// `PiglinModel`'s arms; a melee swing is the arms', not the humanoid's.
fn piglin_pose(
    entity: &ClientEntity,
    partial: f32,
    humanoid: &mut HumanoidRenderState,
) -> piglin::PiglinPose {
    let a = &entity.appearance;
    let main_hand = entity.equipment.get(EquipmentSlot::MainHand);
    let off_hand = entity.equipment.get(EquipmentSlot::OffHand);
    let melee = a.aggressive() && !main_hand.is_empty() && main_hand.item.id != Item::CROSSBOW.id;
    let arms = if a.flags.on(AppearanceFlag::Dancing) {
        piglin::ArmsPose::Dancing
    } else if entity.kind == EntityKind::Piglin
        && off_hand
            .item
            .has_tag(&pumpkin_data::tag::Item::MINECRAFT_PIGLIN_LOVED)
    {
        piglin::ArmsPose::Admiring
    } else if melee {
        piglin::ArmsPose::Melee {
            swing: humanoid.swing.map_or(0.0, |s| s.animation),
        }
    } else if a.flags.on(AppearanceFlag::ChargingCrossbow) {
        piglin::ArmsPose::CrossbowCharge {
            ticks: entity.ticks_using_item(partial),
            max: CROSSBOW_CHARGE_TICKS,
        }
    } else if main_hand.item.id == Item::CROSSBOW.id
        && main_hand
            .get_data_component::<ChargedProjectilesImpl>()
            .is_some_and(|c| !c.projectiles.is_empty())
    {
        piglin::ArmsPose::CrossbowHold
    } else {
        piglin::ArmsPose::Default
    };
    if matches!(arms, piglin::ArmsPose::Melee { swing } if swing > 0.0) {
        humanoid.swing = None;
    }
    piglin::PiglinPose {
        arms,
        main_arm: a.main_arm(entity.kind),
    }
}

/// `IllagerModel`'s arms.
fn illager_pose(
    entity: &ClientEntity,
    partial: f32,
    humanoid: &HumanoidRenderState,
) -> illager::IllagerPose {
    let a = &entity.appearance;
    let main_hand = entity.equipment.get(EquipmentSlot::MainHand);
    let swing = humanoid.swing.map_or(0.0, |s| s.animation);
    let weapon = !main_hand.is_empty();
    let arms = match entity.kind {
        EntityKind::Evoker | EntityKind::Illusioner if a.flags.on(AppearanceFlag::CastingSpell) => {
            illager::ArmPose::Spellcasting
        }
        EntityKind::Pillager if a.flags.on(AppearanceFlag::ChargingCrossbow) => {
            illager::ArmPose::CrossbowCharge {
                ticks: entity.ticks_using_item(partial),
                max: CROSSBOW_CHARGE_TICKS,
            }
        }
        EntityKind::Pillager if main_hand.item.id == Item::CROSSBOW.id => {
            illager::ArmPose::CrossbowHold
        }
        EntityKind::Evoker | EntityKind::Illusioner => {
            if a.flags.on(AppearanceFlag::Celebrating) {
                illager::ArmPose::Celebrating
            } else {
                illager::ArmPose::Crossed
            }
        }
        EntityKind::Pillager if !a.aggressive() => illager::ArmPose::Neutral,
        _ if a.aggressive() => illager::ArmPose::Attacking { weapon, swing },
        _ if a.flags.on(AppearanceFlag::Celebrating) => illager::ArmPose::Celebrating,
        _ => illager::ArmPose::Crossed,
    };
    illager::IllagerPose {
        hat: entity.kind == EntityKind::Illusioner,
        arms,
        main_arm: a.main_arm(entity.kind),
    }
}

/// A fox's flags, crouch and head roll.
fn fox_pose(entity: &ClientEntity, partial: f32) -> fox::FoxPose {
    let flags = entity.appearance.fox_flags;
    fox::FoxPose {
        flags: Bits::NONE
            .with(FoxFlag::Sitting, flags & fox::FLAG_SITTING != 0)
            .with(FoxFlag::Sleeping, flags & fox::FLAG_SLEEPING != 0)
            .with(FoxFlag::Crouching, flags & fox::FLAG_CROUCHING != 0)
            .with(FoxFlag::Pouncing, flags & fox::FLAG_POUNCING != 0)
            .with(FoxFlag::Faceplanted, flags & fox::FLAG_FACEPLANTED != 0),

        crouch_amount: entity.fox_crouch(partial),
        head_roll: entity.head_roll(partial),
    }
}

/// The poses of turtles to llamas.
fn creature_poses(input: &mut PoseInput, entity: &ClientEntity, partial: f32) {
    let a = &entity.appearance;
    input.turtle = turtle::TurtlePose {
        on_land: !entity.in_water && entity.on_ground,
        laying_egg: a.flags.on(AppearanceFlag::LayingEgg),
        has_egg: !a.flags.on(AppearanceFlag::Baby) && a.flags.on(AppearanceFlag::HasEgg),
    };
    input.guardian = if matches!(
        entity.kind,
        EntityKind::Guardian | EntityKind::ElderGuardian
    ) {
        entity.guardian_pose(partial)
    } else {
        super::guardian::GuardianPose::default()
    };
    input.axolotl = if entity.kind == EntityKind::Axolotl {
        entity.axolotl_factors(partial)
    } else {
        super::axolotl::Factors::default()
    };
    input.squid_angle = if entity.kind.is_squid() {
        entity.squid_pose(partial).0
    } else {
        0.0
    };
    input.happy_ghast = ghast::HappyGhastPose {
        harnessed: !entity.equipment.get(EquipmentSlot::Body).is_empty(),
        ridden: false,
    };
    input.rowing = if entity.kind == EntityKind::Boat {
        entity.rowing(partial)
    } else {
        vehicle::Rowing::default()
    };
    input.polar_stand = if entity.kind == EntityKind::PolarBear {
        entity.polar_stand(partial)
    } else {
        0.0
    };
    input.flags.set(
        PoseFlag::ArmadilloHiding,
        entity.kind == EntityKind::Armadillo
            && armadillo::hide_in_shell(a.armadillo_state, entity.armadillo_ticks()),
    );
    input.camel_jump = 0.0;
    input.flags.set(
        PoseFlag::FrogCroak,
        entity.kind == EntityKind::Frog && a.pose == frog::POSE_CROAKING,
    );
    input.flags.set(PoseFlag::Sheared, a.sheared());
    input.goat = goat::GoatPose {
        has_left_horn: a.flags.on(AppearanceFlag::GoatLeftHorn),
        has_right_horn: a.flags.on(AppearanceFlag::GoatRightHorn),
        ramming_x_head_rot: 0.0,
    };
    input.flags.set(
        PoseFlag::LlamaChest,
        matches!(entity.kind, EntityKind::Llama | EntityKind::TraderLlama)
            && a.flags.on(AppearanceFlag::HasChest),
    );
}

/// The poses of pandas to armor stands.
fn mob_poses(input: &mut PoseInput, entity: &ClientEntity, partial: f32) {
    let a = &entity.appearance;
    let main_hand = entity.equipment.get(EquipmentSlot::MainHand);
    let age_in_ticks = input.living.age_in_ticks;
    input.panda = panda::pose_from_flags(a.panda_flags);
    input.parrot = parrot::pose(
        false,
        entity.kind == EntityKind::Parrot && a.sitting(),
        entity.kind == EntityKind::Parrot && !entity.on_ground,
    );
    input.parrot_flap = entity.flap(partial).0;
    input.hoglin = hoglin::HoglinPose::default();
    input.bee = bee::BeePose {
        roll_amount: if a.bee_flags & bee::FLAG_ROLL != 0 {
            1.0
        } else {
            0.0
        },
        flags: Bits::NONE
            .with(BeeFlag::HasStinger, a.bee_flags & bee::FLAG_HAS_STUNG == 0)
            .with(BeeFlag::OnGround, entity.on_ground)
            .with(BeeFlag::Angry, a.flags.on(AppearanceFlag::Angry))
            .with(BeeFlag::Nectar, a.bee_flags & bee::FLAG_HAS_NECTAR != 0),
    };
    input.strider = strider::StriderPose {
        suffocating: a.flags.on(AppearanceFlag::StriderCold),
        ridden: false,
    };
    input.ravager = ravager::RavagerPose::default();
    input.shulker = shulker::ShulkerPose {
        peek: entity.peek(partial),
        attach: a.attach_face,
    };
    input.wither = wither::WitherPose {
        invul: a.wither_invul > 0,
    };
    input.vex = vex::VexPose {
        charging: a.flags.on(AppearanceFlag::Charging),
        right_item: !main_hand.is_empty(),
        left_item: !entity.equipment.get(EquipmentSlot::OffHand).is_empty(),
    };
    input.allay = allay::AllayPose {
        dancing: a.flags.on(AppearanceFlag::Dancing),
        spinning: false,
        spinning_progress: 0.0,
        holding: if entity.kind == EntityKind::Allay && !main_hand.is_empty() {
            1.0
        } else {
            0.0
        },
    };
    // `distanceToEgg`: to the podium's top, taken at the fight origin.
    let egg = entity.pos(partial) - glam::DVec3::new(0.5, 64.5, 0.5);
    input.dragon = dragon::DragonPose {
        flap_time: (age_in_ticks * 0.1).fract(),
        history: entity.dragon_history(partial),
        perch: dragon::Perch::of_phase(a.dragon_phase, egg.length_squared()),
    };
    input.phantom_flap = phantom::flap_time(entity.id, age_in_ticks);
    input.flags.set(
        PoseFlag::SnifferSearching,
        a.sniffer_state == sniffer::STATE_SEARCHING,
    );
    input.warden_tendril = entity.warden.tendril(partial);
    input.flags.set(
        PoseFlag::CreakingMove,
        a.flags.on(AppearanceFlag::CreakingActive),
    );
    input.flags.set(
        PoseFlag::CopperHolding,
        entity.kind == EntityKind::CopperGolem && !main_hand.is_empty(),
    );
    input.armor_stand = armor_stand::StandPoseInput::of(a, entity.yaw_degrees(partial));
}

// From model space to the world.
pub fn root(entity: &ClientEntity, input: &PoseInput, partial: f32) -> glam::Mat4 {
    use crate::entity::living;
    let position = input.living.position;
    match entity.kind {
        EntityKind::Boat => vehicle::boat_root(
            position,
            entity.yaw_degrees(partial),
            entity.vehicle_shake(partial),
            entity.bubble_angle(partial),
        ),
        EntityKind::Minecart => vehicle::minecart_root(
            position,
            entity.yaw_degrees(partial),
            entity.pitch_degrees(partial),
            entity.vehicle_shake(partial),
        ),
        kind if kind.is_projectile()
            || matches!(kind, EntityKind::EndCrystal | EntityKind::Cushion) =>
        {
            projectile::root(
                kind,
                position,
                entity.yaw_degrees(partial),
                entity.pitch_degrees(partial),
                entity.age_in_ticks(partial),
            )
        }
        _ => living::root_transform(&input.living, placement(entity, partial)),
    }
}

/// `CrossbowItem.getChargeDuration` without Quick Charge (1.25 seconds).
pub(super) const CROSSBOW_CHARGE_TICKS: f32 = 25.0;
