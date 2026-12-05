//! The world's toasts: the recipe toasts and the tutorial's hints
//! (`Tutorial`'s hooks in `Minecraft`, `MultiPlayerGameMode` and `ClientPacketListener`).

use pumpkin_data::item_stack::ItemStack;
use pumpkin_data::tag::{self, Taggable};
use pumpkin_data::{Block, BlockStateId};

use super::InWorld;
use crate::game::controls::WorldContext;
use melon_gui::toast::{self, RecipeToast};
use melon_gui::tutorial::TutorialWorld;
use melon_settings::options::TutorialStep;
use melon_world::game_mode::GameMode;
use melon_world::pick::Hit;
use melon_world::player::MoveInput;
use melon_world::recipes::book::Entry;

/// `Player.turn`'s factor, which `Tutorial.onMouse` comes before.
const TURN_FACTOR: f32 = 0.15;

/// The block a state is of, if the state is known.
fn block_of(state: u16) -> Option<&'static Block> {
    BlockStateId::new(state).map(Block::from_state_id)
}

impl InWorld {
    /// `Hud.isHidden` (F1): the toasts aren't drawn then.
    #[must_use]
    pub fn toasts_hidden(&self) -> bool {
        self.hud_hidden
    }

    /// The tutorial step set since the options were last saved.
    pub fn take_tutorial_step(&mut self) -> Option<TutorialStep> {
        self.tutorial.take_unsaved()
    }

    /// `Minecraft.tick`: `Tutorial.onLookAt`, `onInput` and `tick`.
    pub(super) fn tick_tutorial(&mut self, input: MoveInput, ui: &WorldContext) {
        let mut toasts = toast::manager();
        if let Some(Hit::Block(hit)) = self.hit_result {
            let [x, y, z] = hit.pos;
            let state = self.level.block_state(x, y, z).unwrap_or(0);
            let completes = block_of(state)
                .is_some_and(|b| b.has_tag(&tag::Block::MINECRAFT_COMPLETES_FIND_TREE_TUTORIAL));
            self.tutorial.on_look_at_block(completes, &mut toasts);
        }
        let moving = input.forward != 0.0 || input.strafe != 0.0 || input.jump;
        self.tutorial.on_input(moving);
        let world = TutorialWorld {
            saved_step: ui.config.tutorial_step,
            survival: self.game_mode.current == GameMode::Survival,
            lang: ui.lang,
            binds: &ui.config.input.binds,
            inventory: self.inventory.slots(),
        };
        self.tutorial.tick(&world, &mut toasts);
    }

    /// `Tutorial.onMouse` with the turn `Player.turn` gets.
    pub(super) fn tutorial_look(&mut self, turn_x: f32, turn_y: f32) {
        self.tutorial.on_mouse(
            f64::from(turn_x / TURN_FACTOR),
            f64::from(turn_y / TURN_FACTOR),
        );
    }

    /// `Tutorial.onDestroyBlock` for the block at `pos`.
    pub(super) fn tutorial_destroy(&mut self, [x, y, z]: [i32; 3], percent: f32) {
        let state = self.level.block_state(x, y, z).unwrap_or(0);
        let log = block_of(state).is_some_and(|b| b.has_tag(&tag::Block::MINECRAFT_LOGS));
        self.tutorial
            .on_destroy_block(log, percent, &mut toast::manager());
    }

    /// `Tutorial.onOpenInventory`.
    pub(super) fn tutorial_open_inventory(&mut self) {
        self.tutorial.on_open_inventory(&mut toast::manager());
    }

    /// `Tutorial.onGetItem`.
    pub(super) fn tutorial_get_item(&mut self, stack: &ItemStack) {
        self.tutorial.on_get_item(stack, &mut toast::manager());
    }

    /// `RecipeToast.addOrUpdate` for an unlocked recipe with the notification flag.
    pub(super) fn show_recipe_toast(entry: &Entry) {
        RecipeToast::add_display(&mut toast::manager(), &entry.display);
    }
}
