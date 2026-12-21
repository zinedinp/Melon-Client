//! Elytra wings on a humanoid's back (`WingsLayer`, `ElytraModel`, `ElytraAnimationState`).

use std::sync::Arc;

use glam::{DVec3, Vec3};
use pumpkin_data::data_component_impl::{EquipmentSlot, EquippableImpl};
use pumpkin_data::item_stack::ItemStack;

use crate::entity::equipment_asset;
use crate::entity::mobs::ghast;
use crate::entity::model::{LayerDefinition, Model, ModelPose, PartDefinition, PartId};
use crate::model_part::{Cube, Pose};
use melon_core::math::angle::double;
use miraculix::cast::Cast;

/// `WingsLayer.submit`'s shift back from the body, in blocks.
pub const BACK_OFFSET: f32 = 0.125;

/// `(float) (Math.PI / divisor)`.
fn pi_over(divisor: f64) -> f32 {
    (double::PI / divisor).nearest_as::<f32>()
}

/// `ElytraAnimationState`: the wings' angles, eased toward the pose's each tick.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ElytraAnimationState {
    rot: Vec3,
    rot_old: Vec3,
}

impl ElytraAnimationState {
    /// `ElytraAnimationState.tick`.
    pub fn tick(&mut self, fall_flying: bool, crouching: bool, delta_movement: DVec3) {
        self.rot_old = self.rot;
        let target = if fall_flying {
            let ratio = if delta_movement.y < 0.0 {
                // `Vec3.normalize`: a vector shorter than 1e-5 has no direction.
                let length = delta_movement.length();
                let y = if length < f64::from(1.0e-5_f32) {
                    0.0
                } else {
                    delta_movement.y / length
                };
                1.0 - (-y).powf(1.5).nearest_as::<f32>()
            } else {
                1.0
            };
            let lerp = |from: f32, to: f32| from + ratio * (to - from);
            Vec3::new(
                lerp(pi_over(12.0), pi_over(9.0)),
                0.0,
                lerp(-pi_over(12.0), -pi_over(2.0)),
            )
        } else if crouching {
            Vec3::new(
                (double::PI * 2.0 / 9.0).nearest_as::<f32>(),
                0.087_266_46,
                -pi_over(4.0),
            )
        } else {
            Vec3::new(pi_over(12.0), 0.0, -pi_over(12.0))
        };
        self.rot += (target - self.rot) * 0.3;
    }

    /// `getRotX`, `getRotY` and `getRotZ` at `partial`.
    #[must_use]
    pub fn rot(&self, partial: f32) -> Vec3 {
        self.rot_old + (self.rot - self.rot_old) * partial
    }
}

/// `ElytraModel`: the two wings.
pub struct ElytraModel {
    model: Model,
    left: PartId,
    right: PartId,
}

impl ElytraModel {
    /// `ElytraModel.createLayer`; a baby's through `BABY_TRANSFORMER`.
    #[must_use]
    pub fn new(baby: bool) -> Self {
        let mut root = PartDefinition::root();
        if baby {
            root.pose = ghast::scaling(root.pose, 0.5);
        }
        let wing = |min_x| Cube::new((22.0, 0.0), (min_x, 0.0, 0.0), (10.0, 20.0, 2.0)).grown(1.0);
        let tilt = pi_over(12.0);
        root.add_or_replace_child(
            "left_wing",
            vec![wing(-10.0)],
            Pose::offset_rotation((5.0, 0.0, 0.0), (tilt, 0.0, -tilt)),
        );
        root.add_or_replace_child(
            "right_wing",
            vec![wing(0.0).mirrored()],
            Pose::offset_rotation((-5.0, 0.0, 0.0), (tilt, 0.0, tilt)),
        );
        let model = Model::bake(&LayerDefinition::new(root, 64.0, 32.0));
        let left = model.part("left_wing");
        let right = model.part("right_wing");
        Self { model, left, right }
    }

    #[must_use]
    pub fn model(&self) -> &Model {
        &self.model
    }

    /// `ElytraModel.setupAnim`.
    #[must_use]
    pub fn pose(&self, rot: Vec3, crouching: bool) -> ModelPose {
        let mut pose = self.model.initial_pose();
        let y = if crouching { 3.0 } else { 0.0 };
        let left = &mut pose[self.left].pose;
        left.offset.y = y;
        left.rotation = rot;
        let right = &mut pose[self.right].pose;
        right.offset.y = y;
        right.rotation = Vec3::new(rot.x, -rot.y, -rot.z);
        pose
    }
}

/// A player's own texture for the wings (`WingsLayer.getPlayerElytraTexture`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayerTexture {
    Elytra,
    Cape,
}

impl PlayerTexture {
    /// `getPlayerElytraTexture`: the skin's elytra, else its cape while the cape shows.
    #[must_use]
    pub fn of(has_elytra: bool, has_cape: bool, show_cape: bool) -> Option<Self> {
        if has_elytra {
            Some(Self::Elytra)
        } else if has_cape && show_cape {
            Some(Self::Cape)
        } else {
            None
        }
    }
}

/// What one wings layer is drawn with.
#[derive(Clone, Debug, PartialEq)]
pub enum WingTexture {
    /// `textures/entity/equipment/wings/<name>`, as an asset id.
    Asset(Arc<str>),
    Player(PlayerTexture),
}

/// One layer `EquipmentLayerRenderer.renderLayers` draws for `WINGS`.
#[derive(Clone, Debug, PartialEq)]
pub struct WingLayer {
    pub texture: WingTexture,
    pub tint: [f32; 3],
    /// `armorCutoutNoCullGlint`: the first layer of a foiled item.
    pub foil: bool,
}

/// `HumanoidMobRenderer.getEquipmentIfRenderable` for the chest: worn in that slot.
#[must_use]
pub fn worn_on_chest(stack: &ItemStack) -> bool {
    !stack.is_empty()
        && stack
            .get_data_component::<EquippableImpl>()
            .is_some_and(|e| matches!(e.slot, EquipmentSlot::Chest(_)))
}

/// `WingsLayer.submit`'s layers for the chest item, `player` standing in where a layer takes
/// the player's texture.
pub fn wing_layers(chest: &ItemStack, player: Option<PlayerTexture>, out: &mut Vec<WingLayer>) {
    if !worn_on_chest(chest) {
        return;
    }
    let mut foil = crate::glint::has_foil(chest);
    equipment_asset::each_layer(chest, "wings", |texture, tint, use_player| {
        let texture = match player.filter(|_| use_player) {
            Some(own) => WingTexture::Player(own),
            None => WingTexture::Asset(texture),
        };
        out.push(WingLayer {
            texture,
            tint,
            foil,
        });
        foil = false;
    });
}

/// `CapeLayer.hasLayer` for the chest item.
#[must_use]
pub fn chest_has_layers(chest: &ItemStack, layer_type: &str) -> bool {
    worn_on_chest(chest) && equipment_asset::has_layers(chest, layer_type)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: Vec3, b: Vec3) -> bool {
        a.abs_diff_eq(b, 1e-6)
    }

    #[test]
    fn the_wings_ease_toward_the_pose() {
        let mut state = ElytraAnimationState::default();
        state.tick(false, false, DVec3::ZERO);
        let rest = Vec3::new(pi_over(12.0), 0.0, -pi_over(12.0));
        assert!(close(state.rot(1.0), rest * 0.3));
        assert!(close(state.rot(0.0), Vec3::ZERO));
        for _ in 0..200 {
            state.tick(false, false, DVec3::ZERO);
        }
        assert!(close(state.rot(0.5), rest));
        // Gliding level, the wings spread to their widest.
        for _ in 0..200 {
            state.tick(true, false, DVec3::new(1.0, 0.0, 0.0));
        }
        assert!(close(
            state.rot(1.0),
            Vec3::new(pi_over(9.0), 0.0, -pi_over(2.0))
        ));
        // Diving straight down, they fold to the resting angles.
        for _ in 0..200 {
            state.tick(true, false, DVec3::new(0.0, -1.0, 0.0));
        }
        assert!(close(state.rot(1.0), rest));
        for _ in 0..200 {
            state.tick(false, true, DVec3::ZERO);
        }
        let crouched = state.rot(1.0);
        assert!((crouched.y - 0.087_266_46).abs() < 1e-6);
        assert!((crouched.z + pi_over(4.0)).abs() < 1e-6);
    }

    #[test]
    fn the_right_wing_mirrors_the_left() {
        let model = ElytraModel::new(false);
        let rot = Vec3::new(0.3, 0.1, -0.7);
        let pose = model.pose(rot, true);
        assert_eq!(pose[model.left].pose.rotation, rot);
        assert_eq!(pose[model.right].pose.rotation, Vec3::new(0.3, -0.1, 0.7));
        assert_eq!(pose[model.right].pose.offset, Vec3::new(-5.0, 3.0, 0.0));
    }

    #[test]
    fn an_elytra_takes_the_players_texture_where_it_has_one() {
        use pumpkin_data::item::Item;
        let elytra = ItemStack::new(1, &Item::ELYTRA);
        let mut layers = Vec::new();
        wing_layers(&elytra, Some(PlayerTexture::Cape), &mut layers);
        assert_eq!(layers.len(), 1);
        assert_eq!(layers[0].texture, WingTexture::Player(PlayerTexture::Cape));
        assert!(!layers[0].foil);
        layers.clear();
        wing_layers(&elytra, None, &mut layers);
        assert_eq!(
            layers[0].texture,
            WingTexture::Asset("minecraft:entity/equipment/wings/elytra".into())
        );
        layers.clear();
        wing_layers(&ItemStack::new(1, &Item::DIAMOND), None, &mut layers);
        assert_eq!(layers, []);
    }

    #[test]
    fn a_players_elytra_wins_over_its_cape() {
        assert_eq!(
            PlayerTexture::of(true, true, false),
            Some(PlayerTexture::Elytra)
        );
        assert_eq!(
            PlayerTexture::of(false, true, true),
            Some(PlayerTexture::Cape)
        );
        assert_eq!(PlayerTexture::of(false, true, false), None);
        assert_eq!(PlayerTexture::of(false, false, true), None);
    }
}
