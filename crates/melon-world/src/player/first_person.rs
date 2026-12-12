//! `FirstPersonHandsAndItemsRenderer`'s transforms, in the camera's own space.

use glam::{Mat4, Vec3};

use crate::entity::player::Arm;
use melon_core::math::angle::{self, PI, Rotation};
use miraculix::cast::Cast;
use pumpkin_data::data_component_impl::SwingAnimationType;

fn invert(arm: Arm) -> f32 {
    match arm {
        Arm::Right => 1.0,
        Arm::Left => -1.0,
    }
}

fn rotate_x(degrees: f32) -> Mat4 {
    Mat4::rot_x_deg(degrees)
}

fn rotate_y(degrees: f32) -> Mat4 {
    Mat4::rot_y_deg(degrees)
}

fn rotate_z(degrees: f32) -> Mat4 {
    Mat4::rot_z_deg(degrees)
}

/// `positionArmPreSwing`: the bare arm's place, `attack` into a whack.
fn arm_pre_swing(invert: f32, lowered: f32, attack: f32, sqrt_attack: f32) -> Mat4 {
    let x_swing = -0.3 * angle::sin(sqrt_attack * PI);
    let y_swing = 0.4 * angle::sin(sqrt_attack * PI * 2.0);
    let z_swing = -0.4 * angle::sin(attack * PI);
    Mat4::from_translation(Vec3::new(
        invert * (x_swing + 0.640_000_05),
        y_swing - 0.6 + lowered * -0.6,
        z_swing - 0.719_999_97,
    )) * rotate_y(invert * 45.0)
}

/// `submitPlayerArm`: the bare arm. 26.4 `applyArmSwing` moves it only when this hand swings
/// (`swing`), and as the swing's animation says: a punch for `WHACK`, a thrust for `STAB`.
pub(crate) fn player_arm(
    arm: Arm,
    lowered: f32,
    attack: f32,
    swing: Option<SwingAnimationType>,
) -> Mat4 {
    let invert = invert(arm);
    let pose = match swing {
        Some(SwingAnimationType::Whack) => {
            let sqrt_attack = attack.sqrt();
            let z_swing_rotation = angle::sin(attack * attack * PI);
            let y_swing_rotation = angle::sin(sqrt_attack * PI);
            arm_pre_swing(invert, lowered, attack, sqrt_attack)
                * rotate_y(invert * y_swing_rotation * 70.0)
                * rotate_z(invert * z_swing_rotation * -20.0)
        }
        Some(SwingAnimationType::Stab) => {
            arm_pre_swing(invert, lowered, 0.0, 0.0) * spear_attack(arm, attack, 0.0, true)
        }
        Some(SwingAnimationType::None) | None => arm_pre_swing(invert, lowered, 0.0, 0.0),
    };
    pose * Mat4::from_translation(Vec3::new(-invert, 3.6, 3.5))
        * rotate_z(invert * 120.0)
        * rotate_x(200.0)
        * rotate_y(invert * -135.0)
        * Mat4::from_translation(Vec3::new(invert * 5.6, 0.0, 0.0))
}

/// `applyItemArmTransform`: where an item sits in hand.
#[must_use]
pub fn item_arm(arm: Arm, lowered: f32) -> Mat4 {
    Mat4::from_translation(Vec3::new(invert(arm) * 0.56, -0.52 + lowered * -0.6, -0.72))
}

/// `SpearAnimations.progress`.
fn progress(time: f32, start: f32, end: f32) -> f32 {
    ((time - start) / (end - start)).clamp(0.0, 1.0)
}

/// `Ease.inOutSine`.
fn in_out_sine(x: f32) -> f32 {
    -(angle::cos(PI * x) - 1.0) / 2.0
}

/// `Ease.outBack`.
fn out_back(x: f32) -> f32 {
    let x = x - 1.0;
    1.0 + 2.701_58 * x * x * x + 1.701_58 * x * x
}

/// `Ease.inOutExpo`.
fn in_out_expo(x: f32) -> f32 {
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

/// `SpearAnimations.firstPersonAttack`: a spear's `STAB`, thrust forward and pulled back.
/// `translation` and `rotate` are the map's variant (26.4).
#[must_use]
pub fn spear_attack(arm: Arm, attack: f32, translation: f32, rotate: bool) -> Mat4 {
    let invert = invert(arm);
    let starting = in_out_sine(progress(attack, 0.0, 0.05));
    let middle = out_back(progress(attack, 0.05, 0.2));
    let ending = in_out_expo(progress(attack, 0.4, 1.0));
    let thrust = Mat4::from_translation(Vec3::new(
        invert * 0.1 * (starting - middle),
        -0.075 * (starting - ending) + translation,
        0.65 * (starting - middle),
    ));
    let tilt = if rotate {
        rotate_x(-70.0 * (starting - ending))
    } else {
        Mat4::IDENTITY
    };
    thrust * tilt * Mat4::from_translation(Vec3::new(0.0, -translation, -0.25 * (ending - middle)))
}

/// `swingArmWithItem`: the held item swept forward and down.
#[must_use]
pub fn swing_item(arm: Arm, attack: f32) -> Mat4 {
    let invert = invert(arm);
    let sqrt_attack = attack.sqrt();
    let position = Vec3::new(
        invert * -0.4 * angle::sin(sqrt_attack * PI),
        0.2 * angle::sin(sqrt_attack * PI * 2.0),
        -0.2 * angle::sin(attack * PI),
    );
    let y_swing_rotation = angle::sin(attack * attack * PI);
    let xz_swing_rotation = angle::sin(sqrt_attack * PI);
    Mat4::from_translation(position)
        * rotate_y(invert * (45.0 + y_swing_rotation * -20.0))
        * rotate_z(invert * xz_swing_rotation * -20.0)
        * rotate_x(xz_swing_rotation * -80.0)
        * rotate_y(invert * -45.0)
}

/// `applyEatTransform`.
#[must_use]
pub fn eat(arm: Arm, remaining: i32, partial: f32, duration: i32) -> Mat4 {
    let invert = invert(arm);
    let usage = remaining.nearest_as::<f32>() - partial + 1.0;
    let scaled = usage / duration.max(1).nearest_as::<f32>();
    let mut matrix = Mat4::IDENTITY;
    if scaled < 0.8 {
        let bob = (angle::cos(usage / 4.0 * PI) * 0.1).abs();
        matrix *= Mat4::from_translation(Vec3::new(0.0, bob, 0.0));
    }
    let jiggle = 1.0 - scaled.powf(27.0);
    matrix
        * Mat4::from_translation(Vec3::new(jiggle * 0.6 * invert, jiggle * -0.5, 0.0))
        * rotate_y(invert * jiggle * 90.0)
        * rotate_x(jiggle * 10.0)
        * rotate_z(invert * jiggle * 30.0)
}

/// `ItemUseAnimation.BOW` after `applyItemArmTransform`.
#[must_use]
pub fn draw_bow(arm: Arm, remaining: i32, partial: f32, duration: i32) -> Mat4 {
    let invert = invert(arm);
    let held = duration.nearest_as::<f32>() - (remaining.nearest_as::<f32>() - partial + 1.0);
    let power = (held / 20.0).max(0.0);
    let power = ((power * power + power * 2.0) / 3.0).min(1.0);
    Mat4::from_translation(Vec3::new(invert * -0.278_568_2, 0.183_443_87, 0.157_315_31))
        * rotate_x(-13.935)
        * rotate_y(invert * 35.3)
        * rotate_z(invert * -9.785)
        * hold_shake(held, power)
        * Mat4::from_translation(Vec3::new(0.0, 0.0, power * 0.04))
        * Mat4::from_scale(Vec3::new(1.0, 1.0, 1.0 + power * 0.2))
        * rotate_y(invert * -45.0)
}

/// `ItemUseAnimation.TRIDENT` after `applyItemArmTransform`.
#[must_use]
pub fn draw_trident(arm: Arm, remaining: i32, partial: f32, duration: i32) -> Mat4 {
    let invert = invert(arm);
    let held = duration.nearest_as::<f32>() - (remaining.nearest_as::<f32>() - partial + 1.0);
    let power = (held / 10.0).clamp(0.0, 1.0);
    Mat4::from_translation(Vec3::new(invert * -0.5, 0.7, 0.1))
        * rotate_x(-55.0)
        * rotate_y(invert * 35.3)
        * rotate_z(invert * -9.785)
        * hold_shake(held, power)
        * Mat4::from_translation(Vec3::new(0.0, 0.0, power * 0.2))
        * Mat4::from_scale(Vec3::new(1.0, 1.0, 1.0 + power * 0.2))
        * rotate_y(invert * -45.0)
}

/// The tremble of a bow or trident held at full draw.
fn hold_shake(held: f32, power: f32) -> Mat4 {
    if power <= 0.1 {
        return Mat4::IDENTITY;
    }
    let shake = angle::sin((held - 0.1) * 1.3) * (power - 0.1);
    Mat4::from_translation(Vec3::new(0.0, shake * 0.004, 0.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn at_rest_the_arm_matches_the_old_fixed_chain() {
        let arm = player_arm(Arm::Right, 0.0, 0.0, None);
        let origin = arm.transform_point3(Vec3::ZERO);
        let fixed = Mat4::from_translation(Vec3::new(0.640_000_05, -0.6, -0.719_999_97))
            * rotate_y(45.0)
            * Mat4::from_translation(Vec3::new(-1.0, 3.6, 3.5))
            * rotate_z(120.0)
            * rotate_x(200.0)
            * rotate_y(-135.0)
            * Mat4::from_translation(Vec3::new(5.6, 0.0, 0.0));
        assert!(origin.distance(fixed.transform_point3(Vec3::ZERO)) < 1e-5);
    }

    #[test]
    fn only_a_whack_punches_the_bare_arm() {
        let at = |swing| player_arm(Arm::Right, 0.0, 0.3, swing).transform_point3(Vec3::ZERO);
        let rest = player_arm(Arm::Right, 0.0, 0.0, None).transform_point3(Vec3::ZERO);
        assert!(at(Some(SwingAnimationType::Whack)).distance(rest) > 0.05);
        assert!(at(Some(SwingAnimationType::None)).distance(rest) < 1e-5);
        assert!(at(None).distance(rest) < 1e-5, "another hand's swing");
        assert!(at(Some(SwingAnimationType::Stab)).distance(rest) > 0.01);
    }

    #[test]
    fn a_spear_thrust_goes_out_and_comes_back() {
        assert!(spear_attack(Arm::Right, 0.0, 0.0, true).abs_diff_eq(Mat4::IDENTITY, 1e-5));
        let drawn = spear_attack(Arm::Right, 0.05, 0.0, true).transform_point3(Vec3::ZERO);
        assert!((drawn.z - 0.65).abs() < 1e-4, "drawn back first: {drawn}");
        let thrust = spear_attack(Arm::Right, 0.2, 0.0, true).transform_point3(Vec3::ZERO);
        assert!(thrust.z < drawn.z - 0.5, "then thrust: {thrust}");
        let back = spear_attack(Arm::Right, 1.0, 0.0, true);
        assert!(back.transform_point3(Vec3::ZERO).length() < 1e-4);
    }

    #[test]
    fn the_eases_match_vanilla() {
        assert!((in_out_sine(0.5) - 0.5).abs() < 1e-6);
        assert!((out_back(0.5) - 1.087_697_5).abs() < 1e-5);
        assert_eq!(in_out_expo(0.0), 0.0);
        assert!((in_out_expo(0.25) - 2f32.powi(-6)).abs() < 1e-6);
    }

    #[test]
    fn a_swing_moves_the_item_and_comes_back() {
        let rest = swing_item(Arm::Right, 0.0);
        assert!(rest.abs_diff_eq(Mat4::IDENTITY, 1e-5));
        let mid = swing_item(Arm::Right, 0.25).transform_point3(Vec3::ZERO);
        assert!(mid.x < -0.2, "{mid}");
        let end = swing_item(Arm::Right, 1.0);
        assert!(end.transform_point3(Vec3::ZERO).length() < 1e-5);
    }

    #[test]
    fn the_left_hand_mirrors_the_right() {
        let right = item_arm(Arm::Right, 0.5).transform_point3(Vec3::ZERO);
        let left = item_arm(Arm::Left, 0.5).transform_point3(Vec3::ZERO);
        assert_eq!(right.x, -left.x);
        assert!((right.y - (-0.52 - 0.3)).abs() < 1e-6);
    }
}
