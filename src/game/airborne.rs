//! The game's side of the glide, the firework boost and the riptide spin.

use super::InWorld;
use melon_net::play::game::PlayerCommand;
use melon_world::entity::kind::EntityKind;
use melon_world::inventory::OFFHAND_SLOT;
use melon_world::item_model::next_damage_will_break;
use pumpkin_data::data_component_impl::{EquipmentSlot, EquippableImpl, GliderImpl};
use pumpkin_data::item_stack::ItemStack;

/// `InventoryMenu`'s armor slots: head, chest, legs, feet.
const HEAD_SLOT: usize = 5;
const CHEST_SLOT: usize = 6;
const LEGS_SLOT: usize = 7;
const FEET_SLOT: usize = 8;

/// `LivingEntity.canGlideUsing`: a glider equippable in `slot`, not about to break.
fn glides_in(stack: &ItemStack, slot: &EquipmentSlot) -> bool {
    stack.get_data_component::<GliderImpl>().is_some()
        && stack
            .get_data_component::<EquippableImpl>()
            .is_some_and(|equippable| {
                std::mem::discriminant(equippable.slot) == std::mem::discriminant(slot)
            })
        && !next_damage_will_break(stack)
}

impl InWorld {
    /// Whether any of the player's `EquipmentSlot.VALUES` lets it glide.
    pub(super) fn glider_worn(&self) -> bool {
        let slots = self.inventory.slots();
        let in_slot = |index: usize, slot: EquipmentSlot| {
            slots
                .get(index)
                .is_some_and(|stack| glides_in(stack, &slot))
        };
        glides_in(self.inventory.selected_stack(), &EquipmentSlot::MAIN_HAND)
            || in_slot(OFFHAND_SLOT, EquipmentSlot::OFF_HAND)
            || in_slot(FEET_SLOT, EquipmentSlot::FEET)
            || in_slot(LEGS_SLOT, EquipmentSlot::LEGS)
            || in_slot(CHEST_SLOT, EquipmentSlot::CHEST)
            || in_slot(HEAD_SLOT, EquipmentSlot::HEAD)
    }

    /// After the player's tick.
    pub(super) fn after_airborne_tick(&mut self) {
        if self.player.take_glide_start() {
            self.joined
                .session
                .send_player_command(PlayerCommand::StartFallFlying);
        }
        if let Some(sweep) = self.player.take_spin_sweep() {
            let hit = self.entities.any_living_in(&sweep);
            self.player.resolve_spin_attack(hit);
        }
    }

    /// `FireworkRocketEntity.tick` of each rocket attached to the player,
    /// after the player's own tick as the entities tick after it.
    pub(super) fn boost_by_rockets(&mut self) {
        let own = self.entities.own_id();
        let rockets = self
            .entities
            .iter()
            .filter(|e| {
                e.kind == EntityKind::FireworkRocket && e.appearance.thing.attached_to == Some(own)
            })
            .count();
        for _ in 0..rockets {
            self.player.boost_by_rocket();
        }
    }
}
