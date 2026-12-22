//! What modules ask the game to do, done as the recipe book, the cheat
//! buttons and JEI would do it.

use melon_gui::overlay::OverlayKind;
use pumpkin_data::item_stack::ItemStack;

use crate::game::InWorld;

impl InWorld {
    /// Does what modules asked for, as the recipe book and cheat buttons would.
    pub(super) fn apply_mod_actions(&mut self) {
        use melon_mods::Action;
        for action in self.mods.take_actions() {
            match action {
                Action::PlaceRecipe {
                    container,
                    recipe,
                    max,
                } => {
                    self.menus.ghost_recipe = None;
                    self.joined
                        .session
                        .send_place_recipe(container, recipe, max);
                }
                Action::Ghost { container, slots } => {
                    self.menus.ghost_recipe = Some((
                        container,
                        melon_gui::overlay::recipe_book::Ghost::Slots(slots),
                    ));
                }
                Action::CreativeSlot { slot, stack } => {
                    if self.game_mode.current.has_infinite_materials() {
                        self.joined.session.send_creative_slot(slot, &stack);
                    }
                }
                Action::Carry(stack) => self.carry_mod_stack(stack),
                Action::ClearCarried => self.clear_mod_carried(),
                Action::Payload { channel, data } => {
                    self.joined.session.send_custom_payload(&channel, &data);
                }
                Action::Command(command) => self.joined.session.send_command(&command),
                Action::Sound(event) => self.audio.push(melon_audio::SoundInstance::for_ui(event)),
            }
        }
    }

    /// JEI's delete by clicking the list: the creative menu's carried
    /// stack is gone, as its destroy slot does it (the server never had it).
    fn clear_mod_carried(&mut self) {
        let creative = self
            .overlay
            .as_deref()
            .is_some_and(|overlay| overlay.kind() == OverlayKind::Creative);
        if creative && self.game_mode.current.has_infinite_materials() {
            self.inventory.set_carried(melon_world::inventory::empty());
        }
    }

    /// JEI's `mousePickupItemStack` in the creative menu: onto a carried
    /// stack of the same item up to its most, else in the cursor's place.
    /// The creative menu sends its packets once the stack is placed or dropped.
    fn carry_mod_stack(&mut self, stack: ItemStack) {
        let creative = self
            .overlay
            .as_deref()
            .is_some_and(|overlay| overlay.kind() == OverlayKind::Creative);
        if !creative || !self.game_mode.current.has_infinite_materials() {
            return;
        }
        let carried = self.inventory.carried_mut();
        if !carried.is_empty() && carried.are_items_and_components_equal(&stack) {
            let most = carried.get_max_stack_size();
            carried.item_count = carried
                .item_count
                .saturating_add(stack.item_count)
                .min(most);
        } else {
            self.inventory.set_carried(stack);
        }
    }
}
