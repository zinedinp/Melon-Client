//! What a mob's pose reads each frame ([`PoseInput`]).

use super::{
    Arm, ArmPose, AttackStyle, ChargedProjectilesImpl, ClientEntity, EntityKind, EquipmentSlot,
    HumanoidRenderState, Item, PoseInput, SwingPose, Taggable, allay, armadillo, armor_stand, bee,
    dragon, enderman, feline, fox, frog, ghast, goat, golem, hoglin, horse, illager, panda, parrot,
    phantom, piglin, placement, projectile, ravager, shulker, sniffer, strider, turtle, vehicle,
    vex, villager, wither, wolf,
};

/// Everything the pose of `entity` reads this frame.
pub fn pose_input(entity: &ClientEntity, partial: f32) -> PoseInput {
    let mut living = entity.living_state(partial);
    if entity.kind == EntityKind::Enderman && entity.appearance.creepy {
        let (dx, dz) = enderman::creepy_shake(living.age_in_ticks, 1.0);
        living.position.x += dx;
        living.position.z += dz;
    }
    let mut humanoid = humanoid_state(entity, partial, &living);
    let kind = KindPoses::of(entity, partial, &mut humanoid);
    let base = PoseInput {
        thing: entity.thing_pose(partial),
        living,
        humanoid,
        skeleton_melee: kind.skeleton_melee,
        flap: entity.flap(partial),
        squish: entity.squish(partial),
        piglin: kind.piglin,
        villager: kind.villager,
        illager: kind.illager,
        wolf: kind.wolf,
        feline: kind.feline,
        equine: kind.equine,
        golem: kind.golem,
        in_water: entity.in_water,
        moving: entity.moving,
        anim: entity.anim,
        bat_resting: entity.appearance.resting,
        enderman: kind.enderman,
        fox: kind.fox,
        ..PoseInput::default()
    };
    with_mob_poses(with_creature_poses(base, entity, partial), entity, partial)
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
    humanoid.crouching = a.crouching();
    humanoid.swim_amount = living.swim.amount;
    humanoid.using_item = a.using_hand().is_some();
    humanoid.drowned_swim = entity.kind == EntityKind::Drowned;
    humanoid.swing = entity.swing.current().map(|(hand, swing)| SwingPose {
        arm: hand.arm(main_arm),
        animation: entity.swing.animation(partial),
        whack: swing.whack,
    });
    humanoid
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
                poses.villager.unhappy = a.unhappy;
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
                    has_chest: a.has_chest,
                    in_water: false,
                };
            }
            EntityKind::IronGolem => poses.golem = entity.golem_pose(partial),
            EntityKind::Enderman => {
                poses.enderman = enderman::EndermanPose {
                    carrying: a.carrying(),
                    creepy: a.creepy,
                };
            }
            EntityKind::Wolf => {
                poses.wolf = wolf::WolfPose {
                    angry: a.angry,
                    sitting: a.sitting(),
                    tail_angle: wolf::tail_angle(a.angry, a.tame(), a.health),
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
        baby_holding: a.baby && !main_hand.is_empty(),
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
    let arms = if a.dancing {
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
    } else if a.charging_crossbow {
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
        EntityKind::Evoker | EntityKind::Illusioner if a.casting_spell => {
            illager::ArmPose::Spellcasting
        }
        EntityKind::Pillager if a.charging_crossbow => illager::ArmPose::CrossbowCharge {
            ticks: entity.ticks_using_item(partial),
            max: CROSSBOW_CHARGE_TICKS,
        },
        EntityKind::Pillager if main_hand.item.id == Item::CROSSBOW.id => {
            illager::ArmPose::CrossbowHold
        }
        EntityKind::Evoker | EntityKind::Illusioner => {
            if a.celebrating {
                illager::ArmPose::Celebrating
            } else {
                illager::ArmPose::Crossed
            }
        }
        EntityKind::Pillager if !a.aggressive() => illager::ArmPose::Neutral,
        _ if a.aggressive() => illager::ArmPose::Attacking { weapon, swing },
        _ if a.celebrating => illager::ArmPose::Celebrating,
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
        sitting: flags & fox::FLAG_SITTING != 0,
        sleeping: flags & fox::FLAG_SLEEPING != 0,
        crouching: flags & fox::FLAG_CROUCHING != 0,
        pouncing: flags & fox::FLAG_POUNCING != 0,
        faceplanted: flags & fox::FLAG_FACEPLANTED != 0,
        crouch_amount: entity.fox_crouch(partial),
        head_roll: entity.head_roll(partial),
    }
}

/// `base` with the poses of turtles to llamas.
fn with_creature_poses(base: PoseInput, entity: &ClientEntity, partial: f32) -> PoseInput {
    let a = &entity.appearance;
    PoseInput {
        turtle: turtle::TurtlePose {
            on_land: !entity.in_water && entity.on_ground,
            laying_egg: a.laying_egg,
            has_egg: !a.baby && a.has_egg,
        },
        guardian: if matches!(
            entity.kind,
            EntityKind::Guardian | EntityKind::ElderGuardian
        ) {
            entity.guardian_pose(partial)
        } else {
            super::guardian::GuardianPose::default()
        },
        axolotl: if entity.kind == EntityKind::Axolotl {
            entity.axolotl_factors(partial)
        } else {
            super::axolotl::Factors::default()
        },
        squid_angle: if entity.kind.is_squid() {
            entity.squid_pose(partial).0
        } else {
            0.0
        },
        happy_ghast: ghast::HappyGhastPose {
            harnessed: !entity.equipment.get(EquipmentSlot::Body).is_empty(),
            ridden: false,
        },
        rowing: if entity.kind == EntityKind::Boat {
            entity.rowing(partial)
        } else {
            vehicle::Rowing::default()
        },
        polar_stand: if entity.kind == EntityKind::PolarBear {
            entity.polar_stand(partial)
        } else {
            0.0
        },
        armadillo_hiding: entity.kind == EntityKind::Armadillo
            && armadillo::hide_in_shell(a.armadillo_state, entity.armadillo_ticks()),
        camel_jump: 0.0,
        frog_croak: entity.kind == EntityKind::Frog && a.pose == frog::POSE_CROAKING,
        sheared: a.sheared(),
        goat: goat::GoatPose {
            has_left_horn: a.goat_left_horn,
            has_right_horn: a.goat_right_horn,
            ramming_x_head_rot: 0.0,
        },
        llama_chest: matches!(entity.kind, EntityKind::Llama | EntityKind::TraderLlama)
            && a.has_chest,
        ..base
    }
}

/// `base` with the poses of pandas to armor stands.
fn with_mob_poses(base: PoseInput, entity: &ClientEntity, partial: f32) -> PoseInput {
    let a = &entity.appearance;
    let main_hand = entity.equipment.get(EquipmentSlot::MainHand);
    let age_in_ticks = base.living.age_in_ticks;
    PoseInput {
        panda: panda::pose_from_flags(a.panda_flags),
        parrot: parrot::pose(
            false,
            entity.kind == EntityKind::Parrot && a.sitting(),
            entity.kind == EntityKind::Parrot && !entity.on_ground,
        ),
        parrot_flap: entity.flap(partial).0,
        hoglin: hoglin::HoglinPose::default(),
        bee: bee::BeePose {
            roll_amount: if a.bee_flags & bee::FLAG_ROLL != 0 {
                1.0
            } else {
                0.0
            },
            has_stinger: a.bee_flags & bee::FLAG_HAS_STUNG == 0,
            on_ground: entity.on_ground,
            angry: a.angry,
            nectar: a.bee_flags & bee::FLAG_HAS_NECTAR != 0,
        },
        strider: strider::StriderPose {
            suffocating: a.strider_cold,
            ridden: false,
        },
        ravager: ravager::RavagerPose::default(),
        shulker: shulker::ShulkerPose {
            peek: entity.peek(partial),
            attach: a.attach_face,
        },
        wither: wither::WitherPose {
            invul: a.wither_invul > 0,
        },
        vex: vex::VexPose {
            charging: a.charging,
            right_item: !main_hand.is_empty(),
            left_item: !entity.equipment.get(EquipmentSlot::OffHand).is_empty(),
        },
        allay: allay::AllayPose {
            dancing: a.dancing,
            spinning: false,
            spinning_progress: 0.0,
            holding: if entity.kind == EntityKind::Allay && !main_hand.is_empty() {
                1.0
            } else {
                0.0
            },
        },
        dragon: dragon::DragonPose {
            flap_time: (age_in_ticks * 0.1).fract(),
        },
        phantom_flap: phantom::flap_time(entity.id, age_in_ticks),
        sniffer_searching: a.sniffer_state == sniffer::STATE_SEARCHING,
        warden_tendril: entity.warden.tendril(partial),
        creaking_move: a.creaking_active,
        copper_holding: entity.kind == EntityKind::CopperGolem && !main_hand.is_empty(),
        armor_stand: armor_stand::StandPoseInput::of(a, entity.yaw_degrees(partial)),
        ..base
    }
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
