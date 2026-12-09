//! `CopperGolemModel`: walk (or a held-item walk) is a keyframe cycle;

use super::{ClientEntity, LayerSpec, ModelId as M, rounded};
use crate::entity::animations::copper_golem as anim;
use crate::entity::keyframe::{AnimationDefinition, KeyframeAnimation};
use crate::entity::living::LivingRenderState;
use crate::entity::model::{LayerDefinition, Model, ModelPose, PartDefinition, PartId};
use crate::entity::quadruped::look;
use crate::model_part::{Cube, Pose};

/// Animation slots (`PoseInput::anim`).
pub(crate) const IDLE: usize = 0;
pub(crate) const WALK_ITEM: usize = 1;
pub(crate) const CHEST_ITEM_DROP: usize = 2;
pub(crate) const CHEST_ITEM_NODROP: usize = 3;
pub(crate) const CHEST_NOITEM_GET: usize = 4;
pub(crate) const CHEST_NOITEM_NOGET: usize = 5;

pub(crate) const STATE_GETTING_ITEM: i32 = 1;
pub(crate) const STATE_GETTING_NO_ITEM: i32 = 2;
pub(crate) const STATE_DROPPING_ITEM: i32 = 3;
pub(crate) const STATE_DROPPING_NO_ITEM: i32 = 4;

#[cfg(test)]
pub(crate) const WEATHER_EXPOSED: i32 = 1;
#[cfg(test)]
pub(crate) const WEATHER_OXIDIZED: i32 = 3;

/// `Z_FIGHT_MITIGATION` on the head.
const Z_FIGHT: f32 = 0.015;

pub(crate) static ANIMATIONS: [(&AnimationDefinition, usize); 6] = [
    (&anim::COPPER_GOLEM_IDLE, IDLE),
    (&anim::COPPER_GOLEM_WALK_ITEM, WALK_ITEM),
    (
        &anim::COPPER_GOLEM_CHEST_INTERACTION_ITEM_DROP,
        CHEST_ITEM_DROP,
    ),
    (
        &anim::COPPER_GOLEM_CHEST_INTERACTION_ITEM_NODROP,
        CHEST_ITEM_NODROP,
    ),
    (
        &anim::COPPER_GOLEM_CHEST_INTERACTION_NOITEM_GET,
        CHEST_NOITEM_GET,
    ),
    (
        &anim::COPPER_GOLEM_CHEST_INTERACTION_NOITEM_NOGET,
        CHEST_NOITEM_NOGET,
    ),
];

pub(crate) static WALK: &AnimationDefinition = &anim::COPPER_GOLEM_WALK;
pub(crate) static WALK_WITH_ITEM: &AnimationDefinition = &anim::COPPER_GOLEM_WALK_ITEM;

const BODY: [&str; 4] = [
    "minecraft:entity/copper_golem/copper_golem",
    "minecraft:entity/copper_golem/copper_golem_exposed",
    "minecraft:entity/copper_golem/copper_golem_weathered",
    "minecraft:entity/copper_golem/copper_golem_oxidized",
];
const EYES: [&str; 4] = [
    "minecraft:entity/copper_golem/copper_golem_eyes",
    "minecraft:entity/copper_golem/copper_golem_eyes_exposed",
    "minecraft:entity/copper_golem/copper_golem_eyes_weathered",
    "minecraft:entity/copper_golem/copper_golem_eyes_oxidized",
];

fn weathering_index(weathering: i32) -> usize {
    usize::try_from(weathering)
        .ok()
        .filter(|&i| i < 4)
        .unwrap_or(0)
}

#[must_use]
pub fn texture(weathering: i32) -> &'static str {
    BODY[weathering_index(weathering)]
}

pub(crate) fn eyes_texture(weathering: i32) -> &'static str {
    EYES[weathering_index(weathering)]
}

#[must_use]
pub fn layer() -> LayerDefinition {
    let mut root = PartDefinition::root();
    root.pose = Pose::offset(0.0, 24.0, 0.0);
    {
        let body = root.add_or_replace_child("body", vec![torso()], Pose::offset(0.0, -5.0, 0.0));
        body.add_or_replace_child("head", head_cubes(Z_FIGHT), Pose::offset(0.0, -6.0, 0.0));
        body.add_or_replace_child(
            "right_arm",
            vec![Cube::new(
                (36.0, 16.0),
                (-3.0, -1.0, -2.0),
                (3.0, 10.0, 4.0),
            )],
            Pose::offset(-4.0, -6.0, 0.0),
        );
        body.add_or_replace_child(
            "left_arm",
            vec![Cube::new((50.0, 16.0), (0.0, -1.0, -2.0), (3.0, 10.0, 4.0))],
            Pose::offset(4.0, -6.0, 0.0),
        );
    }
    root.add_or_replace_child(
        "right_leg",
        vec![Cube::new((0.0, 27.0), (-4.0, 0.0, -2.0), (4.0, 5.0, 4.0))],
        Pose::offset(0.0, -5.0, 0.0),
    );
    root.add_or_replace_child(
        "left_leg",
        vec![Cube::new((16.0, 27.0), (0.0, 0.0, -2.0), (4.0, 5.0, 4.0))],
        Pose::offset(0.0, -5.0, 0.0),
    );
    LayerDefinition::new(root, 64.0, 64.0)
}

/// The body's box, as the standing and star poses have it.
fn torso() -> Cube {
    Cube::new((0.0, 15.0), (-4.0, -6.0, -3.0), (8.0, 6.0, 6.0))
}

/// The head, nose and antenna of the standing and star poses, the head's
/// box grown by `face`.
fn head_cubes(face: f32) -> Vec<Cube> {
    vec![
        Cube::new((0.0, 0.0), (-4.0, -5.0, -5.0), (8.0, 5.0, 10.0)).grown(face),
        Cube::new((56.0, 0.0), (-1.0, -2.0, -6.0), (2.0, 3.0, 2.0)),
        Cube::new((37.0, 8.0), (-1.0, -9.0, -1.0), (2.0, 4.0, 2.0)).grown(-Z_FIGHT),
        Cube::new((37.0, 0.0), (-2.0, -13.0, -2.0), (4.0, 4.0, 4.0)).grown(-Z_FIGHT),
    ]
}

/// A limb that is only a pivot, its box in a turned child `<name>_r1`
/// (Blockbench's export).
fn turned_limb<'a>(
    parent: &'a mut PartDefinition,
    (name, pivot): (&'static str, Pose),
    (child, cube, pose): (&'static str, Cube, Pose),
) -> &'a mut PartDefinition {
    let limb = parent.add_or_replace_child(name, Vec::new(), pivot);
    limb.add_or_replace_child(child, vec![cube], pose);
    limb
}

/// `CopperGolemModel.createRunningPoseBodyLayer`.
#[must_use]
pub fn running_layer() -> LayerDefinition {
    let r = Pose::offset_rotation;
    let mut root = PartDefinition::root();
    {
        let body = root.add_or_replace_child("body", Vec::new(), Pose::offset(-1.064, -5.0, 0.0));
        body.add_or_replace_child(
            "body_r1",
            vec![Cube::new(
                (0.0, 15.0),
                (-4.02, -6.116, -3.5),
                (8.0, 6.0, 6.0),
            )],
            r((1.1, 0.1, 0.7), (0.1204, -0.0064, -0.0779)),
        );
        body.add_or_replace_child(
            "head",
            vec![
                Cube::new((0.0, 0.0), (-4.0, -5.1, -5.0), (8.0, 5.0, 10.0)),
                Cube::new((56.0, 0.0), (-1.02, -2.1, -6.0), (2.0, 3.0, 2.0)),
                Cube::new((37.0, 8.0), (-1.02, -9.1, -1.0), (2.0, 4.0, 2.0)).grown(-Z_FIGHT),
                Cube::new((37.0, 0.0), (-2.0, -13.1, -2.0), (4.0, 4.0, 4.0)).grown(-Z_FIGHT),
            ],
            Pose::offset(0.7, -5.6, -1.8),
        );
        turned_limb(
            body,
            ("right_arm", Pose::offset(-4.0, -6.0, 0.0)),
            (
                "right_arm_r1",
                Cube::new((36.0, 16.0), (-3.052, -1.11, -2.036), (3.0, 10.0, 4.0)),
                r((0.7, -0.248, -1.62), (1.0036, 0.0, 0.0)),
            ),
        );
        turned_limb(
            body,
            ("left_arm", Pose::offset(4.0, -6.0, 0.0)),
            (
                "left_arm_r1",
                Cube::new((50.0, 16.0), (0.032, -1.1, -2.0), (3.0, 10.0, 4.0)),
                r((0.732, 0.0, 0.0), (-0.8715, -0.0535, -0.0449)),
            ),
        );
    }
    turned_limb(
        &mut root,
        ("right_leg", Pose::offset(-3.064, -5.0, 0.0)),
        (
            "right_leg_r1",
            Cube::new((0.0, 27.0), (-1.856, -0.1, -1.09), (4.0, 5.0, 4.0)),
            r((1.048, 0.0, -0.9), (-0.8727, 0.0, 0.0)),
        ),
    );
    turned_limb(
        &mut root,
        ("left_leg", Pose::offset(0.936, -5.0, 0.0)),
        (
            "left_leg_r1",
            Cube::new((16.0, 27.0), (-2.088, -0.1, -2.0), (4.0, 5.0, 4.0)),
            r((1.0, 0.0, 0.0), (rounded::PI_4, 0.0, 0.0)),
        ),
    );
    LayerDefinition::new(root, 64.0, 64.0)
}

/// `CopperGolemModel.createSittingPoseBodyLayer`.
#[must_use]
pub fn sitting_layer() -> LayerDefinition {
    let r = Pose::offset_rotation;
    let mut root = PartDefinition::root();
    {
        let body = root.add_or_replace_child(
            "body",
            vec![
                Cube::new((3.0, 19.0), (-3.0, -4.0, -4.525), (6.0, 1.0, 6.0)),
                Cube::new((0.0, 15.0), (-4.0, -3.0, -3.525), (8.0, 6.0, 6.0)),
            ],
            Pose::offset(0.0, -3.0, 2.325),
        );
        body.add_or_replace_child(
            "body_r1",
            vec![Cube::new((3.0, 18.0), (-4.0, -3.0, -2.2), (8.0, 6.0, 3.0))],
            r((0.0, -1.0, -4.325), (0.0, 0.0, -rounded::PI_1)),
        );
        body.add_or_replace_child(
            "head",
            vec![
                Cube::new((37.0, 8.0), (-1.0, -7.0, -3.3), (2.0, 4.0, 2.0)).grown(-Z_FIGHT),
                Cube::new((37.0, 0.0), (-2.0, -11.0, -4.3), (4.0, 4.0, 4.0)).grown(-Z_FIGHT),
                Cube::new((0.0, 0.0), (-4.0, -3.0, -7.325), (8.0, 5.0, 10.0)),
                Cube::new((56.0, 0.0), (-1.0, 0.0, -8.325), (2.0, 3.0, 2.0)),
            ],
            Pose::offset(0.0, -6.0, -0.2),
        );
        turned_limb(
            body,
            ("right_arm", r((-4.0, -5.6, -1.8), (0.4363, 0.0, 0.0))),
            (
                "right_arm_r1",
                Cube::new((36.0, 16.0), (-3.075, -0.9733, -1.9966), (3.0, 10.0, 4.0)),
                r((0.0, 0.0893, 0.1198), (-rounded::PI_3, 0.0, 0.0)),
            ),
        );
        turned_limb(
            body,
            ("left_arm", r((4.0, -5.6, -1.7), (0.4363, 0.0, 0.0))),
            (
                "left_arm_r1",
                Cube::new((50.0, 16.0), (0.075, -1.0443, -1.8997), (3.0, 10.0, 4.0)),
                r((0.0, -0.0015, -0.0808), (-rounded::PI_3, 0.0, 0.0)),
            ),
        );
    }
    let leg = Cube::new((0.0, 27.0), (-2.0, 0.975, 0.0), (4.0, 5.0, 4.0));
    turned_limb(
        &mut root,
        ("right_leg", Pose::offset(-2.1, -2.1, -2.075)),
        (
            "right_leg_r1",
            leg,
            r((0.05, -1.9, 1.075), (-rounded::PI_2, 0.0, 0.0)),
        ),
    );
    turned_limb(
        &mut root,
        ("left_leg", Pose::offset(2.0, -2.0, -2.075)),
        (
            "left_leg_r1",
            Cube {
                uv: glam::Vec2::new(16.0, 27.0),
                ..leg
            },
            r((0.05, -2.0, 1.075), (-rounded::PI_2, 0.0, 0.0)),
        ),
    );
    LayerDefinition::new(root, 64.0, 64.0)
}

/// `CopperGolemModel.createStarPoseBodyLayer`: arms and legs spread.
#[must_use]
pub fn star_layer() -> LayerDefinition {
    let r = Pose::offset_rotation;
    let mut root = PartDefinition::root();
    {
        let body = root.add_or_replace_child("body", vec![torso()], Pose::offset(0.0, -5.0, 0.0));
        body.add_or_replace_child("head", head_cubes(0.0), Pose::offset(0.0, -6.0, 0.0));
        let arm = |u: f32| Cube::new((u, 16.0), (-1.5, -5.0, -2.0), (3.0, 10.0, 4.0));
        turned_limb(
            body,
            ("right_arm", Pose::offset(-4.0, -6.0, 0.0)),
            (
                "right_arm_r1",
                arm(36.0),
                r((1.0, 1.0, 0.0), (0.0, 0.0, 1.9199)),
            ),
        )
        .add_or_replace_child("rightItem", Vec::new(), Pose::offset(-1.0, 7.4, -1.0));
        turned_limb(
            body,
            ("left_arm", Pose::offset(4.0, -6.0, 0.0)),
            (
                "left_arm_r1",
                arm(50.0),
                r((-1.0, 1.0, 0.0), (0.0, 0.0, -1.9199)),
            ),
        );
    }
    let leg = |u: f32| Cube::new((u, 27.0), (-2.0, -2.5, -2.0), (4.0, 5.0, 4.0));
    turned_limb(
        &mut root,
        ("right_leg", Pose::offset(-3.0, -5.0, 0.0)),
        (
            "right_leg_r1",
            leg(0.0),
            r((0.35, 2.0, 0.01), (0.0, 0.0, 0.2618)),
        ),
    );
    turned_limb(
        &mut root,
        ("left_leg", Pose::offset(1.0, -5.0, 0.0)),
        (
            "left_leg_r1",
            leg(16.0),
            r((1.65, 2.0, 0.0), (0.0, 0.0, -0.2618)),
        ),
    );
    LayerDefinition::new(root, 64.0, 64.0)
}

/// `CopperGolemStatueBlock.Pose`: what a statue shows, each its own layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StatuePose {
    Standing,
    Sitting,
    Running,
    Star,
}

impl StatuePose {
    /// Every pose, in order (`Pose.BY_ID`).
    pub const ALL: [StatuePose; 4] = [
        StatuePose::Standing,
        StatuePose::Sitting,
        StatuePose::Running,
        StatuePose::Star,
    ];

    /// The `copper_golem_pose` property's value.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "standing" => StatuePose::Standing,
            "sitting" => StatuePose::Sitting,
            "running" => StatuePose::Running,
            "star" => StatuePose::Star,
            _ => return None,
        })
    }

    /// `CopperGolemStatueSpecialRenderer.Unbaked.getModel`: the layer this pose draws.
    #[must_use]
    pub fn layer(self) -> LayerDefinition {
        match self {
            StatuePose::Standing => layer(),
            StatuePose::Sitting => sitting_layer(),
            StatuePose::Running => running_layer(),
            StatuePose::Star => star_layer(),
        }
    }
}

/// `CopperGolemOxidationLevels`' body texture of a `WeatherState` index,
/// unaffected for one out of range.
#[must_use]
pub fn texture_at(weathering: usize) -> &'static str {
    BODY.get(weathering).copied().unwrap_or(BODY[0])
}

/// Every weathering's body texture.
#[must_use]
pub fn textures() -> &'static [&'static str] {
    &BODY
}

#[derive(Clone, Copy, Debug)]
pub struct CopperGolemParts {
    head: PartId,
    right_arm: PartId,
    left_arm: PartId,
}

impl CopperGolemParts {
    #[must_use]
    pub fn find(model: &Model) -> Self {
        Self {
            head: model.part("head"),
            right_arm: model.part("right_arm"),
            left_arm: model.part("left_arm"),
        }
    }
}

/// `CopperGolemModel.setupAnim`: look, then walk or the held-item walk.
pub(crate) fn setup_anim(
    parts: &CopperGolemParts,
    walk: &KeyframeAnimation,
    walk_item: &KeyframeAnimation,
    pose: &mut ModelPose,
    living: &LivingRenderState,
    holding: bool,
) {
    look(&mut pose[parts.head].pose, living);
    if holding {
        walk_item.apply_walk(pose, living.walk_position, living.walk_speed, 2.0, 2.5);
        pose_held_item_arms(parts, pose);
    } else {
        walk.apply_walk(pose, living.walk_position, living.walk_speed, 2.0, 2.5);
    }
}

fn pose_held_item_arms(parts: &CopperGolemParts, pose: &mut ModelPose) {
    let right = &mut pose[parts.right_arm].pose.rotation;
    right.x = right.x.min(-0.872_664_63);
    right.y = right.y.min(-0.113_446_4);
    right.z = right.z.min(-0.064_577_185);
    let left = &mut pose[parts.left_arm].pose.rotation;
    left.x = left.x.min(-0.872_664_63);
    left.y = left.y.max(0.113_446_4);
    left.z = left.z.max(0.064_577_185);
}

/// `CopperGolemRenderer` and its eyes.
pub(super) fn push_layers(entity: &ClientEntity, out: &mut Vec<LayerSpec>) {
    let weathering = entity.appearance.copper_weather;
    let plain = LayerSpec::plain;
    out.push(plain(M::CopperGolem, texture(weathering)));
    out.push(plain(M::CopperGolem, eyes_texture(weathering)).glowing());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_animations_bake_and_weathering_picks_a_texture() {
        let model = Model::bake(&layer());
        for (definition, _) in ANIMATIONS {
            KeyframeAnimation::bake(&model, definition).unwrap_or_else(|e| panic!("{e}"));
        }
        let walk = KeyframeAnimation::bake(&model, WALK).unwrap_or_else(|e| panic!("{e}"));
        let walk_item =
            KeyframeAnimation::bake(&model, WALK_WITH_ITEM).unwrap_or_else(|e| panic!("{e}"));
        let parts = CopperGolemParts::find(&model);
        let mut pose = model.initial_pose();
        setup_anim(
            &parts,
            &walk,
            &walk_item,
            &mut pose,
            &LivingRenderState::default(),
            true,
        );
        assert!(pose[parts.right_arm].pose.rotation.x <= -0.872_664_63);
        assert_eq!(texture(WEATHER_OXIDIZED), BODY[3]);
        assert_eq!(eyes_texture(WEATHER_EXPOSED), EYES[1]);
        assert_eq!(texture(99), BODY[0]);
    }
}
