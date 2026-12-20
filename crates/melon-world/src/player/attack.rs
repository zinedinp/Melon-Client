//! `Player`'s attack strength: its two tickers and the reach of an attack.

use glam::DVec3;
use pumpkin_data::data_component_impl::{
    AttackRangeImpl, MinimumAttackChargeImpl, PiercingWeaponImpl,
};
use pumpkin_data::item_stack::ItemStack;

use crate::physics::Aabb;
use miraculix::cast::Cast;

/// `Player.getCurrentItemAttackStrengthDelay` for the synced `ATTACK_SPEED`.
#[must_use]
pub fn strength_delay(attack_speed: f64) -> f32 {
    (1.0 / attack_speed * 20.0).nearest_as::<f32>()
}

/// `PiercingWeapon.makeSound`'s sound of `stack`, if it is a piercing weapon with one.
#[must_use]
pub fn piercing_sound(stack: &ItemStack) -> Option<String> {
    let weapon = stack.get_data_component::<PiercingWeaponImpl>()?;
    weapon.sound.as_ref().map(crate::player::hands::sound_name)
}

/// `Player.attackStrengthTicker`, `itemSwapTicker` and `lastItemInMainHand`.
#[derive(Clone)]
pub struct AttackStrength {
    /// Ticks since the last attack or item change: the attack's charge.
    attack_ticker: i32,
    /// Ticks since the last item change or full reset: the first-person
    /// hand's rise.
    swap_ticker: i32,
    last_main: ItemStack,
}

impl Default for AttackStrength {
    fn default() -> Self {
        Self {
            attack_ticker: 0,
            swap_ticker: 0,
            last_main: ItemStack::EMPTY.clone(),
        }
    }
}

impl AttackStrength {
    /// `Player.tick`'s part: both count up, and a new item resets them.
    pub fn tick(&mut self, main: &ItemStack) {
        self.attack_ticker += 1;
        self.swap_ticker += 1;
        let same = self.last_main.item_count == main.item_count
            && self.last_main.are_items_and_components_equal(main);
        if !same {
            if !same_item(&self.last_main, main) {
                self.reset();
            }
            self.last_main = main.clone();
        }
    }

    /// `Player.resetAttackStrengthTicker`: both tickers.
    pub const fn reset(&mut self) {
        self.attack_ticker = 0;
        self.swap_ticker = 0;
    }

    /// `Player.onAttack` (`resetOnlyAttackStrengthTicker`): the attack's
    /// charge only, the hand stays raised.
    pub const fn on_attack(&mut self) {
        self.attack_ticker = 0;
    }

    /// `Player.getAttackStrengthScale`.
    #[must_use]
    pub fn scale(&self, delay: f32, partial: f32) -> f32 {
        ((self.attack_ticker.nearest_as::<f32>() + partial) / delay).clamp(0.0, 1.0)
    }

    /// `Player.getItemSwapScale`.
    #[must_use]
    pub fn swap_scale(&self, delay: f32, partial: f32) -> f32 {
        ((self.swap_ticker.nearest_as::<f32>() + partial) / delay).clamp(0.0, 1.0)
    }

    /// `Player.cannotAttackWithItem`: `stack` asks for more charge than
    /// there is, `tolerance` ticks ahead.
    #[must_use]
    pub fn cannot_attack_with(&self, stack: &ItemStack, tolerance: i32, delay: f32) -> bool {
        let required = stack
            .get_data_component::<MinimumAttackChargeImpl>()
            .map_or(0.0, |charge| charge.charge);
        let optimistic = (self.attack_ticker + tolerance).nearest_as::<f32>() / delay;
        required > 0.0 && optimistic < required
    }
}

/// `ItemStack.isSameItem`.
fn same_item(a: &ItemStack, b: &ItemStack) -> bool {
    a.is_empty() && b.is_empty() || a.item.registry_key == b.item.registry_key
}

/// `AttackRange`: how near and how far an item reaches.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AttackRange {
    pub min: f32,
    pub max: f32,
    pub hitbox_margin: f32,
}

impl AttackRange {
    /// The stack's `ATTACK_RANGE` for a player (`effectiveMinRange` and
    /// `effectiveMaxRange`), if it has one.
    #[must_use]
    pub fn of(stack: &ItemStack, creative: bool) -> Option<Self> {
        let range = stack.get_data_component::<AttackRangeImpl>()?;
        let (min, max) = if creative {
            (range.min_creative_reach, range.max_creative_reach)
        } else {
            (range.min_reach, range.max_reach)
        };
        Some(Self {
            min,
            max,
            hitbox_margin: range.hitbox_margin,
        })
    }

    /// `isInRange` for a distance from the eye.
    fn in_range(self, distance_sq: f64, buffer: f64) -> bool {
        let distance = distance_sq.sqrt();
        let min = f64::from(self.min) - f64::from(self.hitbox_margin) - buffer;
        let max = f64::from(self.max) + f64::from(self.hitbox_margin) + buffer;
        distance >= min && distance <= max
    }

    /// `isInRange(attacker, location)`.
    #[must_use]
    pub fn reaches_point(self, eye: DVec3, location: DVec3) -> bool {
        self.in_range(location.distance_squared(eye), 0.0)
    }

    /// `isInRange(attacker, boundingBox, buffer)`.
    #[must_use]
    pub fn reaches_box(self, eye: DVec3, bounds: &Aabb, buffer: f64) -> bool {
        self.in_range(bounds.distance_squared(eye), buffer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pumpkin_data::item::Item;

    #[test]
    fn a_stab_leaves_the_hand_raised() {
        let mut strength = AttackStrength::default();
        let spear = ItemStack::new(1, &Item::DIAMOND_SWORD);
        for _ in 0..20 {
            strength.tick(&spear);
        }
        strength.on_attack();
        assert_eq!(strength.scale(5.0, 0.0), 0.0);
        assert_eq!(strength.swap_scale(5.0, 0.0), 1.0);
        strength.reset();
        assert_eq!(strength.swap_scale(5.0, 0.0), 0.0);
    }

    #[test]
    fn the_delay_comes_from_the_attack_speed() {
        assert!((strength_delay(4.0) - 5.0).abs() < 1e-6);
        assert!((strength_delay(1.6) - 12.5).abs() < 1e-5);
    }
}
