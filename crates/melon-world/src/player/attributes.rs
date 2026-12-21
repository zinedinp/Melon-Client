//! The attributes the server sets on the local player and how movement reads them.

use miraculix::cast::Cast;
use pumpkin_data::attributes::Attributes as A;

/// `LivingEntity.SPEED_MODIFIER_SPRINTING_ID`.
const SPRINTING_MODIFIER: &str = "minecraft:sprinting";

/// One modifier: `(id, amount, operation)`.
type Modifier = (String, f64, i8);

#[derive(Clone, Debug, Default)]
struct Instance {
    base: f64,
    modifiers: Vec<Modifier>,
}

impl Instance {
    /// `AttributeInstance.calculateValue`, before clamping.
    fn value(&self, extra: Option<&Modifier>) -> f64 {
        let all = || self.modifiers.iter().chain(extra);
        let sum = |op: i8| -> f64 { all().filter(|m| m.2 == op).map(|m| m.1).sum() };
        let base = self.base + sum(0);
        let mut value = base + base * sum(1);
        for m in all().filter(|m| m.2 == 2) {
            value *= 1.0 + m.1;
        }
        value
    }
}

/// What the server set.
#[derive(Clone, Debug, Default)]
pub struct PlayerAttributes {
    instances: Vec<(u8, Instance)>,
    /// `MOVEMENT_SPEED` holds `SPEED_MODIFIER_SPRINTING`: added and removed
    /// by `LivingEntity.setSprinting`, or as the server's snapshot says,
    /// apart from the synced sprint flag.
    sprint_modifier: bool,
}

/// `Attribute.sanitizeValue`'s range for the attributes movement reads.
fn range(id: u8) -> (f64, f64) {
    match id {
        x if x == A::STEP_HEIGHT.id => (0.0, 10.0),
        x if x == A::JUMP_STRENGTH.id => (0.0, 32.0),
        x if x == A::GRAVITY.id => (-1.0, 1.0),
        x if x == A::SCALE.id => (0.0625, 16.0),
        x if x == A::CAMERA_DISTANCE.id => (0.0, 32.0),
        x if x == A::SNEAKING_SPEED.id => (0.0, 1.0),
        x if x == A::WATER_MOVEMENT_EFFICIENCY.id || x == A::MOVEMENT_EFFICIENCY.id => (0.0, 1.0),
        x if x == A::AIR_DRAG_MODIFIER.id || x == A::FRICTION_MODIFIER.id => (0.0, 2048.0),
        x if x == A::FLYING_SPEED.id => (0.0, 1024.0),
        x if x == A::MAX_HEALTH.id => (1.0, 1024.0),
        x if x == A::ARMOR.id => (0.0, 30.0),
        x if x == A::BLOCK_INTERACTION_RANGE.id || x == A::ENTITY_INTERACTION_RANGE.id => {
            (0.0, 64.0)
        }
        _ => (0.0, 1024.0),
    }
}

impl PlayerAttributes {
    /// `AttributeMap.assignBaseValues`: the same base values, no modifiers.
    pub(crate) fn base_only(&self) -> Self {
        Self {
            instances: self
                .instances
                .iter()
                .map(|(id, instance)| {
                    (
                        *id,
                        Instance {
                            base: instance.base,
                            modifiers: Vec::new(),
                        },
                    )
                })
                .collect(),
            sprint_modifier: false,
        }
    }

    /// A snapshot from the server replaces the attribute whole
    /// (`handleUpdateAttributes`), the sprint modifier included.
    pub fn set(&mut self, attribute: u8, base: f64, mut modifiers: Vec<Modifier>) {
        if attribute == A::MOVEMENT_SPEED.id {
            let before = modifiers.len();
            modifiers.retain(|m| m.0 != SPRINTING_MODIFIER);
            self.sprint_modifier = modifiers.len() != before;
        }
        let instance = Instance { base, modifiers };
        match self.instances.iter_mut().find(|(id, _)| *id == attribute) {
            Some((_, old)) => *old = instance,
            None => self.instances.push((attribute, instance)),
        }
    }

    /// Whether the server has set this attribute.
    #[must_use]
    pub fn has(&self, attribute: u8) -> bool {
        self.instances.iter().any(|(id, _)| *id == attribute)
    }

    /// `AttributeInstance.getValue` clamped, or `default` when unset.
    #[must_use]
    pub fn value(&self, attribute: u8, default: f64) -> f64 {
        self.value_with(attribute, default, None)
    }

    fn value_with(&self, attribute: u8, default: f64, extra: Option<&Modifier>) -> f64 {
        let (min, max) = range(attribute);
        let raw = match self.instances.iter().find(|(id, _)| *id == attribute) {
            Some((_, instance)) => instance.value(extra),
            None => Instance {
                base: default,
                modifiers: Vec::new(),
            }
            .value(extra),
        };
        if raw.is_nan() {
            min
        } else {
            raw.clamp(min, max)
        }
    }

    /// `LivingEntity.setSprinting`'s half on the attribute: the sprint
    /// modifier added or removed.
    pub(crate) fn set_sprint_modifier(&mut self, on: bool) {
        self.sprint_modifier = on;
    }

    /// Whether `MOVEMENT_SPEED` holds the sprint modifier.
    pub(crate) fn sprint_modifier(&self) -> bool {
        self.sprint_modifier
    }

    /// `Attributes.MOVEMENT_SPEED`, the sprint modifier counted when it is held.
    pub(crate) fn movement_speed(&self) -> Option<f32> {
        let id = A::MOVEMENT_SPEED.id;
        let (_, instance) = self.instances.iter().find(|(i, _)| *i == id)?;
        let sprint = (SPRINTING_MODIFIER.to_owned(), f64::from(0.3_f32), 2);
        let value = instance.value(self.sprint_modifier.then_some(&sprint));
        let (min, max) = range(id);
        Some(value.clamp(min, max).nearest_as::<f32>())
    }

    /// `Player.blockInteractionRange`.
    #[must_use]
    pub fn block_interaction_range(&self) -> f64 {
        self.value(
            A::BLOCK_INTERACTION_RANGE.id,
            A::BLOCK_INTERACTION_RANGE.default_value,
        )
    }

    /// `Player.entityInteractionRange`.
    #[must_use]
    pub fn entity_interaction_range(&self) -> f64 {
        self.value(
            A::ENTITY_INTERACTION_RANGE.id,
            A::ENTITY_INTERACTION_RANGE.default_value,
        )
    }

    /// `Attributes.ATTACK_SPEED`.
    #[must_use]
    pub fn attack_speed(&self) -> f64 {
        self.value(A::ATTACK_SPEED.id, A::ATTACK_SPEED.default_value)
    }

    /// `MINING_EFFICIENCY` once the server sent it (Efficiency and tool
    /// modifiers); before that the miner reads the enchantment itself.
    #[must_use]
    pub fn mining_efficiency(&self) -> Option<f32> {
        let id = A::MINING_EFFICIENCY.id;
        self.has(id)
            .then(|| self.value(id, 0.0).nearest_as::<f32>())
    }

    /// `BLOCK_BREAK_SPEED`: a factor on the whole destroy speed.
    #[must_use]
    pub fn block_break_speed(&self) -> f32 {
        self.value(A::BLOCK_BREAK_SPEED.id, A::BLOCK_BREAK_SPEED.default_value)
            .nearest_as::<f32>()
    }

    #[must_use]
    /// `LivingEntity.maxUpStep`: a float.
    pub fn step_height(&self) -> f64 {
        f64::from(self.value(A::STEP_HEIGHT.id, 0.6).nearest_as::<f32>())
    }
    pub(crate) fn jump_strength(&self) -> f32 {
        self.value(A::JUMP_STRENGTH.id, f64::from(0.42_f32))
            .nearest_as::<f32>()
    }
    #[must_use]
    pub fn gravity(&self) -> f64 {
        self.value(A::GRAVITY.id, 0.08)
    }
    #[must_use]
    pub fn scale(&self) -> f64 {
        self.value(A::SCALE.id, 1.0)
    }
    /// `Attributes.CAMERA_DISTANCE`: how far back the third-person view goes.
    #[must_use]
    pub fn camera_distance(&self) -> f64 {
        self.value(A::CAMERA_DISTANCE.id, A::CAMERA_DISTANCE.default_value)
    }
    /// `Attributes.SNEAKING_SPEED`.
    pub(crate) fn sneaking_speed(&self) -> f32 {
        self.value(A::SNEAKING_SPEED.id, 0.3).nearest_as::<f32>()
    }
    pub(crate) fn water_movement_efficiency(&self) -> f32 {
        self.value(A::WATER_MOVEMENT_EFFICIENCY.id, 0.0)
            .nearest_as::<f32>()
    }
    pub(crate) fn movement_efficiency(&self) -> f32 {
        self.value(A::MOVEMENT_EFFICIENCY.id, 0.0)
            .nearest_as::<f32>()
    }
    pub(crate) fn air_drag_modifier(&self) -> f32 {
        self.value(A::AIR_DRAG_MODIFIER.id, 1.0).nearest_as::<f32>()
    }
    pub(crate) fn friction_modifier(&self) -> f32 {
        self.value(A::FRICTION_MODIFIER.id, 1.0).nearest_as::<f32>()
    }
    /// `LivingEntity.getMaxHealth`.
    #[must_use]
    pub fn max_health(&self) -> f32 {
        self.value(A::MAX_HEALTH.id, A::MAX_HEALTH.default_value)
            .nearest_as::<f32>()
    }

    /// `LivingEntity.getArmorValue`: the attribute, floored.
    #[must_use]
    pub fn armor(&self) -> i32 {
        self.value(A::ARMOR.id, A::ARMOR.default_value)
            .floor()
            .saturating_as::<i32>()
    }

    /// `Attributes.SAFE_FALL_DISTANCE`.
    #[must_use]
    pub fn safe_fall_distance(&self) -> f64 {
        self.value(A::SAFE_FALL_DISTANCE.id, 3.0)
    }
    /// `Attributes.FALL_DAMAGE_MULTIPLIER`.
    #[must_use]
    pub fn fall_damage_multiplier(&self) -> f64 {
        self.value(A::FALL_DAMAGE_MULTIPLIER.id, 1.0)
    }
}

/// `LivingEntity.computeModifiedFriction`.
pub(super) fn modified_friction(friction: f32, modifier: f32) -> f32 {
    (1.0 - (1.0 - friction) * modifier).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bars_read_max_health_and_floored_armor() {
        let mut a = PlayerAttributes::default();
        assert_eq!((a.max_health(), a.armor()), (20.0, 0));
        a.set(
            A::ARMOR.id,
            0.0,
            vec![("minecraft:armor.chest".into(), 7.9, 0)],
        );
        a.set(A::MAX_HEALTH.id, 20.0, vec![("plugin:more".into(), 4.0, 0)]);
        assert_eq!((a.max_health(), a.armor()), (24.0, 7));
        // A respawn without `KEEP_ATTRIBUTE_MODIFIERS`: back to the bases.
        let fresh = a.base_only();
        assert_eq!((fresh.max_health(), fresh.armor()), (20.0, 0));
        a.set(A::ARMOR.id, 0.0, vec![("x".into(), 99.0, 0)]);
        assert_eq!(a.armor(), 30);
    }

    #[test]
    fn base_only_drops_the_modifiers_as_assign_base_values_does() {
        let mut a = PlayerAttributes::default();
        a.set(A::GRAVITY.id, 0.08, vec![("plugin:low".into(), -0.04, 0)]);
        assert!((a.gravity() - 0.04).abs() < 1e-12);
        let base = a.base_only();
        assert_eq!(base.gravity(), 0.08);
        assert!(base.has(A::GRAVITY.id));
    }

    #[test]
    fn unset_attributes_read_as_vanilla_defaults() {
        let a = PlayerAttributes::default();
        assert_eq!(a.step_height(), f64::from(0.6_f32));
        assert_eq!(a.gravity(), 0.08);
        assert_eq!(a.scale(), 1.0);
        assert!(a.movement_speed().is_none());
        assert_eq!(a.block_interaction_range(), 4.5);
        assert_eq!(a.entity_interaction_range(), 3.0);
    }

    #[test]
    fn the_sprint_modifier_follows_the_last_to_set_it() {
        let mut a = PlayerAttributes::default();
        let id = A::MOVEMENT_SPEED.id;
        a.set(id, 0.1, vec![(SPRINTING_MODIFIER.to_owned(), 0.3, 2)]);
        assert!((a.movement_speed().unwrap() - 0.13).abs() < 1e-6);
        a.set_sprint_modifier(false);
        assert!((a.movement_speed().unwrap() - 0.1).abs() < 1e-6);
        a.set_sprint_modifier(true);
        a.set(id, 0.1, vec![]);
        assert!((a.movement_speed().unwrap() - 0.1).abs() < 1e-6);
    }

    #[test]
    fn reach_reads_the_servers_attributes() {
        let mut a = PlayerAttributes::default();
        a.set(
            A::ENTITY_INTERACTION_RANGE.id,
            3.0,
            vec![("minecraft:creative_mode_entity_range".into(), 2.0, 0)],
        );
        assert_eq!(a.entity_interaction_range(), 5.0);
        assert_eq!(a.block_interaction_range(), 4.5);
    }

    #[test]
    fn values_are_clamped_and_modifiers_apply_in_order() {
        let mut a = PlayerAttributes::default();
        a.set(A::SCALE.id, 100.0, vec![]);
        assert_eq!(a.scale(), 16.0);
        a.set(
            A::STEP_HEIGHT.id,
            0.6,
            vec![("x:y".into(), 0.4, 0), ("x:z".into(), 1.0, 1)],
        );
        assert!((a.step_height() - 2.0).abs() < 1e-9);
    }

    #[test]
    fn friction_modifier_pulls_toward_one() {
        assert_eq!(modified_friction(0.6, 1.0), 0.6);
        assert_eq!(modified_friction(0.6, 0.0), 1.0);
        assert_eq!(modified_friction(0.6, 3.0), 0.0);
    }
}
