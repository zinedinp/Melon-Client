//! Vanilla `SpearAnimations`: a kinetic weapon held out, thrust and hit, in either view.

use glam::{Mat4, Vec3};
use pumpkin_data::data_component_impl::KineticWeaponImpl;
use pumpkin_data::item_stack::ItemStack;

use super::player::Arm;
use crate::model_part::Pose;
use melon_core::math::angle::{self, DEG_TO_RAD, PI, RAD_TO_DEG, Rotation};
use miraculix::cast::Cast;

/// `SpearAnimations.progress`.
pub(crate) fn progress(time: f32, start: f32, end: f32) -> f32 {
    ((time - start) / (end - start)).clamp(0.0, 1.0)
}

/// `Ease.inOutSine`.
pub(crate) fn in_out_sine(x: f32) -> f32 {
    -(angle::cos(PI * x) - 1.0) / 2.0
}

/// `Ease.outBack`.
pub(crate) fn out_back(x: f32) -> f32 {
    let x = x - 1.0;
    1.0 + 2.701_58 * x * x * x + 1.701_58 * x * x
}

/// `Ease.inOutExpo`.
pub(crate) fn in_out_expo(x: f32) -> f32 {
    if x < 0.5 {
        if x <= 0.0 {
            0.0
        } else {
            (2.0_f64.powf(20.0 * f64::from(x) - 10.0) / 2.0).nearest_as::<f32>()
        }
    } else if x >= 1.0 {
        1.0
    } else {
        ((2.0 - 2.0_f64.powf(-20.0 * f64::from(x) + 10.0)) / 2.0).nearest_as::<f32>()
    }
}

/// `Ease.inQuad`.
fn in_quad(x: f32) -> f32 {
    x * x
}

/// `Ease.outCubic`.
fn out_cubic(x: f32) -> f32 {
    let inverse = 1.0 - x;
    1.0 - inverse * inverse * inverse
}

/// `Ease.outQuart`.
fn out_quart(x: f32) -> f32 {
    super::animation::out_quart(x)
}

/// `Ease.outCirc`.
fn out_circ(x: f32) -> f32 {
    (f64::from(1.0 - (x - 1.0) * (x - 1.0)))
        .sqrt()
        .nearest_as::<f32>()
}

/// `Ease.inCirc`.
fn in_circ(x: f32) -> f32 {
    (-f64::from(1.0 - x * x).sqrt()).nearest_as::<f32>() + 1.0
}

/// `Ease.inOutBack`.
fn in_out_back(x: f32) -> f32 {
    if x < 0.5 {
        return 4.0 * x * x * (7.189_819 * x - 2.594_909_4) / 2.0;
    }
    let dt = 2.0 * x - 2.0;
    dt * dt * (3.594_909_4 * dt + 2.594_909_4) / 2.0 + 1.0
}

/// `Ease.inOutElastic`.
fn in_out_elastic(x: f32) -> f32 {
    if x <= 0.0 {
        return 0.0;
    }
    if x >= 1.0 {
        return 1.0;
    }
    let x = f64::from(x);
    let sin = angle::sin_cos_double((20.0 * x - 11.125) * f64::from(PI) * 4.0 / 9.0).0;
    let value = if x < 0.5 {
        -(2.0_f64.powf(20.0 * x - 10.0) * sin) / 2.0
    } else {
        2.0_f64.powf(-20.0 * x + 10.0) * sin / 2.0 + 1.0
    };
    value.nearest_as::<f32>()
}

/// The ticks a `KineticWeapon` reads to pose its use.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SpearTimes {
    /// `delayTicks`.
    pub delay: i32,
    /// The `maxDurationTicks` of `dismountConditions`, `knockbackConditions`, `damageConditions`.
    pub dismount: i32,
    pub knockback: i32,
    pub damage: i32,
    /// `forwardMovement`.
    pub forward: f32,
}

impl SpearTimes {
    /// `stack.get(DataComponents.KINETIC_WEAPON)`.
    #[must_use]
    pub fn of(stack: &ItemStack) -> Option<Self> {
        let kinetic = stack.get_data_component::<KineticWeaponImpl>()?;
        let max = |c: Option<&pumpkin_data::data_component_impl::KineticConditionImpl>| {
            c.map_or(0, |c| c.max_duration_ticks)
        };
        Some(Self {
            delay: kinetic.delay_ticks,
            dismount: max(kinetic.dismount_conditions.as_ref()),
            knockback: max(kinetic.knockback_conditions.as_ref()),
            damage: max(kinetic.damage_conditions.as_ref()),
            forward: kinetic.forward_movement,
        })
    }
}

/// `SpearAnimations.UseParams`.
#[derive(Clone, Copy, Debug)]
struct UseParams {
    raise: f32,
    raise_start: f32,
    raise_middle: f32,
    raise_end: f32,
    sway: f32,
    lower: f32,
    raise_back: f32,
    sway_intensity: f32,
    sway_slow: f32,
    sway_fast: f32,
}

impl UseParams {
    /// `UseParams.fromKineticWeapon`.
    fn of(times: SpearTimes, time: f32) -> Self {
        let f = |ticks: i32| ticks.nearest_as::<f32>();
        let finish_raising = times.delay;
        let finish_swaying = times.dismount + finish_raising;
        let start_swaying = finish_swaying - 20;
        let finish_lowering = times.knockback + finish_raising;
        let start_lowering = finish_lowering - 40;
        let finish_raising_back = times.damage + finish_raising;
        let raise = progress(time, 0.0, f(finish_raising));
        let sway = progress(time, f(start_swaying), f(finish_swaying));
        let lower = out_cubic(in_out_elastic(progress(
            time - 20.0,
            f(start_lowering),
            f(finish_lowering),
        )));
        let raise_back = progress(time, f(finish_raising_back - 5), f(finish_raising_back));
        let sway_intensity = 2.0 * out_circ(sway) - 2.0 * in_circ(raise_back);
        Self {
            raise,
            raise_start: progress(raise, 0.0, 0.5),
            raise_middle: progress(raise, 0.5, 0.8),
            raise_end: progress(raise, 0.8, 1.0),
            sway,
            lower,
            raise_back,
            sway_intensity,
            sway_slow: angle::sin(time * 19.0 * DEG_TO_RAD) * sway_intensity,
            sway_fast: angle::sin(time * 30.0 * DEG_TO_RAD) * sway_intensity,
        }
    }
}

fn invert(arm: Arm) -> f32 {
    match arm {
        Arm::Right => 1.0,
        Arm::Left => -1.0,
    }
}

/// `PoseStack.rotateAround`.
fn around(rotation: Mat4, x: f32, y: f32, z: f32) -> Mat4 {
    let pivot = Vec3::new(x, y, z);
    Mat4::from_translation(pivot) * rotation * Mat4::from_translation(-pivot)
}

/// `SpearAnimations.hitFeedbackAmount`.
fn hit_feedback_amount(ticks: f32) -> f32 {
    0.4 * (out_quart(progress(ticks, 1.0, 3.0)) - in_out_sine(progress(ticks, 3.0, 10.0)))
}

/// What `SpearAnimations.thirdPersonHandUse` reads of the render state.
#[derive(Clone, Copy, Debug, Default)]
pub struct HandUse {
    /// `ticksUsingItem`, unfiltered by arm.
    pub ticks_using: f32,
    /// The arm using an item, while one is (`isUsingItem`, `useItemHand`).
    pub using_arm: Option<Arm>,
    /// `isFallFlying || swimAmount > 0`.
    pub flat: bool,
}

/// `SpearAnimations.thirdPersonHandUse` on `arm_pose`, the arm `holding` that holds `times`'
/// weapon, its head turned by `head` (radians).
pub(crate) fn third_person_hand_use(
    arm_pose: &mut Pose,
    head: Vec3,
    holding: Arm,
    times: Option<SpearTimes>,
    state: HandUse,
) {
    let invert = invert(holding);
    let arm = &mut arm_pose.rotation;
    arm.y = -0.1 * invert + head.y;
    arm.x = -PI / 2.0 + head.x + 0.8;
    if state.flat {
        arm.x -= 0.959_931_1;
    }
    arm.y = DEG_TO_RAD * (RAD_TO_DEG * arm.y).clamp(-60.0, 60.0);
    arm.x = DEG_TO_RAD * (RAD_TO_DEG * arm.x).clamp(-120.0, 30.0);
    let this_arm = state.using_arm.is_none_or(|using| using == holding);
    if state.ticks_using <= 0.0 || !this_arm {
        return;
    }
    let Some(times) = times else {
        return;
    };
    let p = UseParams::of(times, state.ticks_using);
    arm.y += -invert * p.sway_fast * DEG_TO_RAD * p.sway_intensity;
    arm.z += -invert * p.sway_slow * DEG_TO_RAD * p.sway_intensity * 0.5;
    arm.x += DEG_TO_RAD
        * (-40.0 * p.raise_start
            + 30.0 * p.raise_middle
            + -20.0 * p.raise_end
            + 20.0 * p.lower
            + 10.0 * p.raise_back
            + 0.6 * p.sway_slow * p.sway_intensity);
}

/// `SpearAnimations.thirdPersonAttackHand`'s thrust of `arm`, `animation` into the swing.
pub(crate) fn third_person_attack_arm(arm: &mut Pose, animation: f32) {
    let prepare = in_out_sine(progress(animation, 0.0, 0.05));
    let attack = in_quad(progress(animation, 0.05, 0.2));
    let retract = in_out_expo(progress(animation, 0.4, 1.0));
    arm.rotation.x += (90.0 * prepare - 120.0 * attack + 30.0 * retract) * DEG_TO_RAD;
}

/// `SpearAnimations.thirdPersonUseItem`: the held weapon raised as it is used `time_held` ticks;
/// `swing` is the whole body's swing animation, `feedback` the ticks since a kinetic hit.
#[must_use]
pub fn third_person_use_item(
    times: SpearTimes,
    (swing, feedback): (f32, f32),
    time_held: f32,
    arm: Arm,
) -> Mat4 {
    if time_held == 0.0 {
        return Mat4::IDENTITY;
    }
    let attack = in_quad(progress(swing, 0.05, 0.2));
    let retract = in_out_expo(progress(swing, 0.4, 1.0));
    let p = UseParams::of(times, time_held);
    let invert = invert(arm);
    let raise_modified = 1.0 - out_back(1.0 - p.raise);
    let hit = hit_feedback_amount(feedback);
    Mat4::from_translation(Vec3::new(
        0.0,
        -hit * 0.4,
        -times.forward * (raise_modified - p.raise_back) + hit,
    )) * around(
        Mat4::rot_x_deg(-(70.0 * (p.raise - p.raise_back) - 40.0 * (attack - retract))),
        0.0,
        -0.031_25,
        0.125,
    ) * around(
        Mat4::rot_y_deg(invert * 90.0 * (p.raise - p.sway + 3.0 * retract + attack)),
        0.0,
        0.0,
        0.125,
    )
}

/// `SpearAnimations.thirdPersonAttackItem`: the held weapon of a `STAB` swing; `forward` is the
/// main hand's `forwardMovement`, 0 without a kinetic weapon.
#[must_use]
pub fn third_person_attack_item(animation: f32, forward: f32) -> Mat4 {
    if animation <= 0.0 {
        return Mat4::IDENTITY;
    }
    let attack = in_quad(progress(animation, 0.05, 0.2));
    let retract = in_out_expo(progress(animation, 0.4, 1.0));
    around(
        Mat4::rot_x_deg(-70.0 * (attack - retract)),
        0.0,
        -0.125,
        0.125,
    ) * Mat4::from_translation(Vec3::new(0.0, forward * (attack - retract), 0.0))
}

/// `SpearAnimations.firstPersonUse`, after `applyItemArmTransform`'s place without lowering.
#[must_use]
pub fn first_person_use(feedback: f32, time_held: f32, arm: Arm, times: SpearTimes) -> Mat4 {
    let p = UseParams::of(times, time_held);
    let invert = invert(arm);
    Mat4::from_translation(Vec3::new(
        invert * (p.raise * 0.15 + p.raise_end * -0.05 + p.sway * -0.1 + p.sway_slow * 0.005),
        p.raise * -0.075 + p.raise_middle * 0.075 + p.sway_fast * 0.01,
        p.raise_start * 0.05 + p.raise_end * -0.05 + p.sway_slow * 0.005,
    )) * around(
        Mat4::rot_x_deg(
            -65.0 * in_out_back(p.raise) - 35.0 * p.lower
                + 100.0 * p.raise_back
                + -0.5 * p.sway_fast,
        ),
        0.0,
        0.1,
        0.0,
    ) * around(
        Mat4::rot_y_deg(
            -(invert * (-90.0 * progress(p.raise, 0.5, 0.55) + 90.0 * p.sway + 2.0 * p.sway_slow)),
        ),
        invert * 0.15,
        0.0,
        0.0,
    ) * Mat4::from_translation(Vec3::new(0.0, -hit_feedback_amount(feedback), 0.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pumpkin_data::item::Item;

    #[test]
    fn a_spear_is_raised_then_held_and_recoils_on_a_hit() {
        let times = SpearTimes::of(&ItemStack::new(1, &Item::IRON_SPEAR)).unwrap();
        assert!(times.delay > 0 && times.damage > 0);
        let start = first_person_use(0.0, 0.0, Arm::Right, times);
        let raised = first_person_use(0.0, times.delay.nearest_as::<f32>(), Arm::Right, times);
        assert!(!start.abs_diff_eq(raised, 0.01));
        let hit = first_person_use(2.0, times.delay.nearest_as::<f32>(), Arm::Right, times);
        assert!(hit.w_axis.y < raised.w_axis.y);
    }
}
