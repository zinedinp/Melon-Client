//! The local player's hands as drawn.

use glam::{Mat4, Vec3};

use super::InWorld;
use melon_world::entity::humanoid::{ArmPose, SpearPose, SwingPose};
use melon_world::entity::mobs::uses_spear_pose;
use melon_world::entity::player::{Arm, PlayerModelPart};
use melon_world::entity::spear::{self, HandUse, SpearTimes};
use melon_world::player::ArmPoses;
use melon_world::player::first_person;
use melon_world::player::hands::{Hand, UseAnimation, UsingItem};
use miraculix::cast::Cast;
use pumpkin_data::data_component_impl::SwingAnimationType;
use pumpkin_data::item_stack::ItemStack;

/// One thing a first-person hand draws.
pub(super) enum HandDraw<'a> {
    /// The bare arm, `matrix` placing it where `renderHand` draws it.
    Arm {
        arm: Arm,
        matrix: Mat4,
        sleeve: bool,
    },
    /// An item at `matrix`, in the hand of `arm`, raised (`using`) or not.
    Item {
        stack: &'a pumpkin_data::item_stack::ItemStack,
        arm: Arm,
        matrix: Mat4,
        using: melon_world::item_model::HeldUse,
    },
}

impl InWorld {
    /// `AvatarRenderer.getArmPose` for both arms.
    pub(super) fn arm_poses(&self, main_arm: Arm) -> ArmPoses {
        let swing = self.swing_pose(main_arm, 0.0);
        let pose = |hand: Hand| {
            if self.hand_stack(hand).is_empty() {
                ArmPose::Empty
            } else if let Some(using) = self
                .hands
                .using_in(hand)
                .filter(|using| using.remaining > 0)
            {
                using.item_use.animation.arm_pose()
            } else if uses_spear_pose(self.hand_stack(hand), hand.arm(main_arm), swing) {
                ArmPose::Spear
            } else {
                ArmPose::Item
            }
        };
        ArmPoses::new(main_arm, pose(Hand::Main), pose(Hand::Off))
    }

    /// The swing under way, `partial` of a tick on.
    pub(super) fn swing_pose(&self, main_arm: Arm, partial: f32) -> Option<SwingPose> {
        let (hand, swing) = self.hands.swing.current()?;
        Some(SwingPose {
            arm: hand.arm(main_arm),
            animation: self.hands.swing.animation(partial),
            kind: swing.animation,
        })
    }

    /// What the hands show in first person from the camera at `eye`.
    pub(super) fn first_person_hands(
        &self,
        eye: Vec3,
        main_arm: Arm,
        shown_parts: melon_world::entity::player::ShownParts,
        partial: f32,
    ) -> Vec<HandDraw<'_>> {
        let space = self.player.hand_space(eye);
        let swing = self.hands.swing.current();
        let attack = self.hands.swing.animation(partial);
        let mut draws = Vec::with_capacity(2);
        for hand in Hand::ALL {
            let arm = hand.arm(main_arm);
            let stack = self.hands.shown(hand);
            let swinging = swing.filter(|(swung, _)| *swung == hand);
            let hand_attack = if swinging.is_some() { attack } else { 0.0 };
            let lowered = self.hands.lowered(hand, partial);
            if stack.is_empty() {
                if hand == Hand::Main {
                    let sleeve = match arm {
                        Arm::Right => PlayerModelPart::RightSleeve,
                        Arm::Left => PlayerModelPart::LeftSleeve,
                    };
                    draws.push(HandDraw::Arm {
                        arm,
                        matrix: self.player.first_person_arm_transform(
                            eye,
                            arm,
                            lowered,
                            (hand_attack, swinging.map(|(_, swing)| swing.animation)),
                        ),
                        sleeve: shown_parts.shows(sleeve),
                    });
                }
                continue;
            }
            let using = self.hands.using_in(hand);
            let local = if let Some(using) = using.filter(|using| using.remaining > 0) {
                self.using_transform(arm, using, (lowered, partial), stack)
            } else {
                let base = first_person::item_arm(arm, lowered);
                // 26.4 `applyItemSwingAnimation`.
                match swinging.map(|(_, swing)| swing.animation) {
                    Some(SwingAnimationType::Whack) => {
                        base * first_person::swing_item(arm, hand_attack)
                    }
                    Some(SwingAnimationType::Stab) => {
                        base * first_person::spear_attack(arm, hand_attack, 0.0, true)
                    }
                    Some(SwingAnimationType::None) | None => base,
                }
            };
            draws.push(HandDraw::Item {
                stack,
                arm,
                matrix: space * local,
                using: self.held_use(hand, stack, using.is_some()),
            });
        }
        draws
    }

    /// `renderArmWithItem`'s place of an item in use, by its `ItemUseAnimation`.
    fn using_transform(
        &self,
        arm: Arm,
        using: &UsingItem,
        (lowered, partial): (f32, f32),
        stack: &ItemStack,
    ) -> Mat4 {
        let (remaining, duration) = (using.remaining, using.item_use.duration);
        match using.item_use.animation {
            UseAnimation::Eat | UseAnimation::Drink => {
                first_person::eat(arm, remaining, partial, duration)
                    * first_person::item_arm(arm, lowered)
            }
            UseAnimation::Bow => {
                first_person::item_arm(arm, lowered)
                    * first_person::draw_bow(arm, remaining, partial, duration)
            }
            UseAnimation::Trident => {
                first_person::item_arm(arm, lowered)
                    * first_person::draw_trident(arm, remaining, partial, duration)
            }
            UseAnimation::Spear => {
                let base = first_person::item_arm(arm, 0.0);
                let Some(times) = SpearTimes::of(stack) else {
                    return base;
                };
                let held =
                    duration.nearest_as::<f32>() - (remaining.nearest_as::<f32>() - partial + 1.0);
                let feedback = self.own_kinetic_feedback(partial);
                base * spear::first_person_use(feedback, held, arm, times)
            }
            UseAnimation::Block | UseAnimation::None => first_person::item_arm(arm, lowered),
        }
    }

    /// What the own player's spear arms read (`SpearAnimations`), `swim` its `swimAmount`.
    pub(super) fn own_spear_pose(&self, main_arm: Arm, partial: f32, swim: f32) -> SpearPose {
        let using = self.hands.using;
        let times = |arm: Arm| {
            let hand = if arm == main_arm {
                Hand::Main
            } else {
                Hand::Off
            };
            SpearTimes::of(self.hand_stack(hand))
        };
        SpearPose {
            hand_use: HandUse {
                ticks_using: using.map_or(0.0, |using| {
                    (using.item_use.duration - using.remaining).nearest_as::<f32>() + partial
                }),
                using_arm: using.map(|using| using.hand.arm(main_arm)),
                flat: self.player.gliding() || swim > 0.0,
            },
            times: [times(Arm::Right), times(Arm::Left)],
            feedback: self.own_kinetic_feedback(partial),
        }
    }
}
