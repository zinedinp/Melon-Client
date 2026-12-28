//! Vanilla `Minecraft.handleKeybinds` for attack, use and pick.

use pumpkin_data::item_stack::ItemStack;
use pumpkin_data::{Block, BlockStateId};

use super::command_blocks::Clicked;
use super::{InWorld, sounds};
use crate::game::controls::WorldContext;
use crate::game::keys::KeyFlag;
use melon_audio::SoundInstance;
use melon_audio::block_sounds::BlockSound;
use melon_audio::source::SoundSource;
use melon_core::bits::Bits;
use melon_gui::overlay::container::ContainerOverlay;
use melon_gui::overlay::{ChatExit, OverlayKind};
use melon_net::play::SWAP_CHANNEL;
use melon_net::play::game::PlayerAction;
use melon_world::entity::interact::TargetFlag;
use melon_world::entity::interact::{self as entity_interact, EntityUse, Holder};
use melon_world::entity::kind::EntityKind;
use melon_world::game_mode::GameMode;
use melon_world::inventory::{ClickType, OFFHAND_SLOT, empty};
use melon_world::pick::{self, BlockHit, EntityHit, Hit};
use melon_world::player::cooldowns::use_cooldown_ticks;
use melon_world::player::hands::{Hand, ItemUse, Swing, UseAnimation, UsingItem};
use melon_world::player::mining::{Miner, breaks_blocks_in_creative, enchantment_level};
use melon_world::{block_placement, block_use, use_on};
use miraculix::cast::Cast;

/// `TridentItem.releaseUsing`: the least ticks held for a throw or a spin.
const TRIDENT_MIN_HOLD: i32 = 10;

/// `InventoryMenu`'s helmet slot, for Aqua Affinity.
const HEAD_SLOT: usize = 5;

/// `MultiPlayerGameMode.destroyDelay` after a creative break or a finished one.
pub(super) const DESTROY_DELAY: i32 = 5;
/// `Minecraft.rightClickDelay` after each use.
const RIGHT_CLICK_DELAY: i32 = 4;
/// `Minecraft.missTime` after punching at nothing.
pub(super) const MISS_TIME: i32 = 10;
/// `Minecraft.missTime` while a screen is open: no attack starts until the
/// key is let go (`continueAttack(false)` clears it).
pub(super) const SCREEN_MISS_TIME: i32 = 10_000;

/// The attack and use keys' state between ticks: `Minecraft`'s delays and
/// `MultiPlayerGameMode`'s block breaking.
#[derive(Default)]
pub(super) struct Interaction {
    /// `MultiPlayerGameMode.isDestroying` with the block and its progress.
    pub(super) destroying: Option<DestroyTarget>,
    /// `MultiPlayerGameMode.destroyDelay`.
    pub(super) destroy_delay: i32,
    /// `Minecraft.missTime`: after a punch at nothing, the attack key rests.
    pub(super) miss_time: i32,
    /// `Minecraft.rightClickDelay`.
    pub(super) right_click_delay: i32,
    /// `MultiPlayerGameMode.carriedIndex`: the hotbar slot the server last heard of.
    pub(super) carried_index: u8,
}

/// What a hand's try at a right click came to (`InteractionResult`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum UseOutcome {
    /// Nothing happened: the next try goes on.
    Pass,
    /// Something happened, or it failed for good: the click is over.
    Done { swing: bool, used: bool },
}

pub(super) struct DestroyTarget {
    pos: [i32; 3],
    face: u8,
    progress: f32,
    item: ItemStack,
}

impl InWorld {
    /// How far the player broke the block at `pos`, 0 to 1, while breaking it.
    pub(super) fn break_progress(&self, pos: [i32; 3]) -> Option<f32> {
        self.interaction
            .destroying
            .as_ref()
            .filter(|target| target.pos == pos)
            .map(|target| target.progress.clamp(0.0, 1.0))
    }

    pub(super) fn next_sequence(&mut self) -> i32 {
        self.predictions.start_predicting()
    }

    /// Opens or closes the overlay for [`Self::open_container`] once a tick.
    pub(super) fn apply_pending_container_overlay(&mut self, ui: &WorldContext) {
        if self.menus.pending_container_close {
            self.menus.pending_container_close = false;
            if matches!(
                self.overlay_kind(),
                Some(OverlayKind::Inventory | OverlayKind::Creative | OverlayKind::Container)
            ) {
                self.finish_overlay(ChatExit::Interrupted, ui, false);
            }
            self.menus.open_container = None;
        }
        if !self.menus.pending_container_overlay {
            return;
        }
        self.menus.pending_container_overlay = false;
        let Some(kind) = self.menus.open_container.as_ref().map(|menu| menu.kind) else {
            return;
        };
        if self.overlay_kind() == Some(OverlayKind::Container) {
            self.keys.clear_clicks();
            let overlay = ContainerOverlay::new(ui.size.0, ui.size.1, kind);
            self.overlay = Some(Box::new(overlay));
            let (x, y) = self.keys.mouse;
            self.with_overlay(ui, |overlay, ctx| overlay.mouse_moved(x, y, false, ctx));
            return;
        }
        let was_open = self.overlay.is_some();
        if was_open {
            self.finish_overlay(ChatExit::Interrupted, ui, false);
        }
        let overlay = ContainerOverlay::new(ui.size.0, ui.size.1, kind);
        self.open_overlay_with(Box::new(overlay), !was_open, ui);
    }

    /// `Minecraft.handleKeybinds` for attack, use and pick.
    pub(super) fn handle_keybinds(&mut self, _ui: &WorldContext) {
        self.hit_result = self.pick_hit(self.player.tick_eye(), 1.0);
        let mut instant = false;
        if self.hands.using.is_some() {
            if !self.keys.flags.on(KeyFlag::UseItem) {
                self.release_using_item();
            }
            while self.keys.consume_attack() {}
            while self.keys.consume_use() {}
            while self.keys.consume_pick() {}
        } else {
            if self.try_swap() {
                return;
            }
            while self.keys.consume_attack() {
                instant |= self.start_attack();
            }
            while self.keys.consume_use() {
                self.start_use_item();
            }
            while self.keys.consume_pick() {
                self.pick_block();
            }
        }
        if self.keys.flags.on(KeyFlag::UseItem)
            && self.interaction.right_click_delay == 0
            && self.hands.using.is_none()
        {
            self.start_use_item();
        }
        self.continue_attack(self.keys.flags.on(KeyFlag::Attack) && !instant);
    }

    /// `MultiPlayerGameMode.getDestroyStage` into `destroyBlockProgress`.
    pub(super) fn update_own_crack(&mut self) {
        let own = self.joined.session.info.entity_id;
        match &self.interaction.destroying {
            Some(target) => {
                let stage = if target.progress > 0.0 {
                    (target.progress * 10.0).saturating_as::<i32>()
                } else {
                    -1
                };
                self.cracks.set(own, target.pos, stage, self.ticks);
            }
            None => self.cracks.set(own, [0; 3], -1, self.ticks),
        }
    }

    /// `MultiPlayerGameMode.releaseUsingItem`.
    pub(super) fn release_using_item(&mut self) {
        if let Some(using) = self.hands.using.take() {
            self.predict_riptide(&using);
            // `SpyglassItem.releaseUsing`'s `stopUsing`.
            if self.hand_stack(using.hand).item.registry_key == "spyglass" {
                self.play_as_player(SoundInstance::of("item.spyglass.stop_using"));
            }
            self.ensure_has_sent_carried_item();
            self.joined
                .session
                .send_player_action(PlayerAction::ReleaseUseItem);
        }
    }

    /// `LocalPlayer.cancelUsingItem`: the use ends without its
    /// release, as when the game is paused mid-draw.
    pub(crate) fn cancel_using_item(&mut self) {
        if self.hands.using.take().is_some() {
            self.joined
                .session
                .send_player_action(PlayerAction::CancelUseItem);
        }
    }

    /// `TridentItem.releaseUsing` on the client.
    fn predict_riptide(&mut self, using: &UsingItem) {
        if using.item_use.animation != UseAnimation::Trident
            || using.item_use.duration - using.remaining < TRIDENT_MIN_HOLD
            || !self.player.in_water()
            || self.player.riding()
        {
            return;
        }
        let level = enchantment_level(self.hand_stack(using.hand), "minecraft:riptide");
        if level > 0 {
            self.player
                .start_riptide(&self.level, level.wrapping_as::<u32>());
        }
    }

    /// `LocalPlayer.onSyncedDataUpdated` for the living flags.
    pub(super) fn sync_using_item(&mut self, living: u8) {
        use melon_net::play::game::{LIVING_OFF_HAND, LIVING_USING_ITEM};
        let using = living & LIVING_USING_ITEM != 0;
        if !using {
            self.hands.using = None;
            return;
        }
        if self.hands.using.is_some() {
            return;
        }
        let hand = if living & LIVING_OFF_HAND != 0 {
            Hand::Off
        } else {
            Hand::Main
        };
        if let Some(item_use) = ItemUse::of(self.hand_stack(hand)) {
            self.hands.using = Some(UsingItem {
                hand,
                item_use,
                remaining: item_use.duration,
                overrun: 0,
            });
        }
    }

    /// The stack in `hand`.
    pub(super) fn hand_stack(&self, hand: Hand) -> &ItemStack {
        match hand {
            Hand::Main => self.inventory.selected_stack(),
            Hand::Off => &self.inventory.slots()[OFFHAND_SLOT],
        }
    }

    /// Swings `hand` as its item does, faster with Haste and slower with Mining Fatigue.
    pub(super) fn swing(&mut self, hand: Hand) {
        let mut swing = Swing::of(self.hand_stack(hand));
        swing.duration = self.mining_effects.swing_duration(swing.duration);
        self.hands.swing.start_if_able(hand, swing);
    }

    /// What breaking speed depends on.
    fn miner(&self) -> Miner<'_> {
        Miner {
            held: self.inventory.selected_stack(),
            helmet: &self.inventory.slots()[HEAD_SLOT],
            effects: self.mining_effects,
            efficiency: self.player.attributes().mining_efficiency(),
            break_speed: self.player.attributes().block_break_speed(),
            eye_in_water: melon_world::physics::eye_in_water(&self.level, self.player.tick_eye()),
            on_ground: self.player.on_ground(),
        }
    }

    pub(super) fn abort_destroy(&mut self) {
        if let Some(target) = self.interaction.destroying.take() {
            self.tutorial_destroy(target.pos, -1.0);
            self.joined.session.send_player_action_at(
                PlayerAction::AbortDestroyBlock,
                target.pos,
                pick::FACE_DOWN,
                0,
            );
        }
    }

    /// The block looked at this tick, unless an entity is in front of it.
    pub(super) fn hit_block(&self) -> Option<BlockHit> {
        match self.hit_result {
            Some(Hit::Block(hit)) => Some(hit),
            _ => None,
        }
    }

    /// The entity looked at this tick.
    pub(super) fn hit_entity(&self) -> Option<EntityHit> {
        match self.hit_result {
            Some(Hit::Entity(hit)) => Some(hit),
            _ => None,
        }
    }

    /// `Minecraft.continueAttack`.
    fn continue_attack(&mut self, down: bool) {
        if !down {
            self.interaction.miss_time = 0;
        }
        if self.interaction.miss_time > 0 || self.hands.using.is_some() {
            return;
        }
        let hit = self
            .hit_block()
            .filter(|hit| down && !self.is_air(hit.pos) && !self.game_mode.current.is_spectator());
        match hit {
            Some(hit) => {
                self.continue_destroy(hit.pos, hit.face);
                self.swing(Hand::Main);
                self.joined.session.send_punch();
            }
            None => self.abort_destroy(),
        }
    }

    /// `MultiPlayerGameMode.destroyBlock` in creative.
    fn destroy_block_in_creative(&mut self, pos: [i32; 3]) {
        if breaks_blocks_in_creative(self.inventory.selected_stack()) {
            self.destroy_block(pos);
        }
    }

    pub(super) fn start_destroy(&mut self, pos: [i32; 3], face: u8) {
        if self.game_mode.current.has_infinite_materials() {
            self.tutorial_destroy(pos, 1.0);
            let sequence = self.next_sequence();
            self.destroy_block_in_creative(pos);
            self.joined.session.send_player_action_at(
                PlayerAction::StartDestroyBlock,
                pos,
                face,
                sequence,
            );
            self.interaction.destroy_delay = DESTROY_DELAY;
            return;
        }
        if self.same_destroy_target(pos) {
            return;
        }
        if let Some(old) = self.interaction.destroying.take() {
            self.joined.session.send_player_action_at(
                PlayerAction::AbortDestroyBlock,
                old.pos,
                face,
                0,
            );
        }
        self.tutorial_destroy(pos, 0.0);
        let progress = self.miner().destroy_progress(self.block_at(pos));
        let sequence = self.next_sequence();
        if progress >= 1.0 {
            self.destroy_block(pos);
        } else if !self.is_air(pos) {
            self.interaction.destroying = Some(DestroyTarget {
                pos,
                face,
                progress: 0.0,
                item: ItemStack::clone(self.inventory.selected_stack()),
            });
            // `addBreakingBlockEffects(pos, face, true)`: the first hit.
            let state = self.block_at(pos);
            self.queue_block_sound(state, BlockSound::Hit, sounds::block_center(pos));
            let side = melon_world::block::direction::Direction::ALL[usize::from(face.min(5))];
            self.mining_particles(pos, side);
        }
        self.joined.session.send_player_action_at(
            PlayerAction::StartDestroyBlock,
            pos,
            face,
            sequence,
        );
    }

    fn continue_destroy(&mut self, pos: [i32; 3], face: u8) {
        self.ensure_has_sent_carried_item();
        if self.interaction.destroy_delay > 0 {
            self.interaction.destroy_delay -= 1;
            return;
        }
        if self.game_mode.current.has_infinite_materials() {
            self.interaction.destroy_delay = DESTROY_DELAY;
            self.tutorial_destroy(pos, 1.0);
            let sequence = self.next_sequence();
            self.destroy_block_in_creative(pos);
            self.joined.session.send_player_action_at(
                PlayerAction::StartDestroyBlock,
                pos,
                face,
                sequence,
            );
            return;
        }
        if !self.same_destroy_target(pos) {
            self.start_destroy(pos, face);
            return;
        }
        if self.is_air(pos) {
            self.interaction.destroying = None;
            return;
        }
        let progress = self.miner().destroy_progress(self.block_at(pos));
        let (face_changed, finished) = {
            let Some(target) = self.interaction.destroying.as_mut() else {
                return;
            };
            target.progress += progress;
            let face_changed = target.face != face;
            if face_changed {
                target.face = face;
            }
            (face_changed, target.progress >= 1.0)
        };
        let total = self
            .interaction
            .destroying
            .as_ref()
            .map_or(1.0, |t| t.progress);
        self.tutorial_destroy(pos, total.clamp(0.0, 1.0));
        // `continueDestroyBlock` cracks and hits nothing itself: the server's
        // level events 2019 and 2020 do, for the miner too.
        if finished {
            let sequence = self.next_sequence();
            self.destroy_block(pos);
            self.joined.session.send_player_action_at(
                PlayerAction::StopDestroyBlock,
                pos,
                face,
                sequence,
            );
            self.interaction.destroying = None;
            self.interaction.destroy_delay = DESTROY_DELAY;
        } else if face_changed {
            self.joined.session.send_player_action_at(
                PlayerAction::ChangeDestroyDirection,
                pos,
                face,
                0,
            );
        }
    }

    /// Melon's block swap: attack and use land on the same block this tick
    /// (clicked, or held and due). The block breaks and the held one takes
    /// its spot in one step (`melon:swap`), so what rests on it stays. Only
    /// for instant breaks (creative, instant mining) and a server that
    /// registered the channel; elsewhere both run as usual.
    fn try_swap(&mut self) -> bool {
        let attack = self.keys.attack_clicked()
            || self.keys.flags.on(KeyFlag::Attack)
                && self.interaction.destroy_delay == 0
                && self.interaction.miss_time == 0;
        let use_due = self.keys.use_clicked()
            || self.keys.flags.on(KeyFlag::UseItem) && self.interaction.right_click_delay == 0;
        if !attack
            || !use_due
            || self.interaction.destroying.is_some()
            || self.game_mode.current.is_spectator()
            || self.hit_entity().is_some()
            || !self.server_channels.iter().any(|c| c == SWAP_CHANNEL)
        {
            return false;
        }
        let Some(hit) = self.hit_block().filter(|hit| !self.is_air(hit.pos)) else {
            return false;
        };
        let Some(hand) = Hand::ALL.into_iter().find(|&hand| {
            let stack = self.hand_stack(hand);
            !stack.is_empty() && Block::from_registry_key(stack.item.registry_key).is_some()
        }) else {
            return false;
        };
        let instant = if self.game_mode.current.has_infinite_materials() {
            breaks_blocks_in_creative(self.inventory.selected_stack())
        } else {
            self.miner().destroy_progress(self.block_at(hit.pos)) >= 1.0
        };
        if !instant {
            return false;
        }
        while self.keys.consume_attack() {}
        while self.keys.consume_use() {}
        self.ensure_has_sent_carried_item();
        let sequence = self.next_sequence();
        self.destroy_block(hit.pos);
        let placed = self.predict_place(hand, &hit);
        self.joined.session.send_swap_block(
            hand,
            hit.pos,
            hit.face,
            hit.cursor(),
            hit.inside,
            sequence,
        );
        self.swing(Hand::Main);
        self.joined.session.send_punch();
        if placed {
            self.swing(hand);
            self.hands.item_used(hand);
        }
        self.interaction.destroy_delay = DESTROY_DELAY;
        self.interaction.right_click_delay = RIGHT_CLICK_DELAY;
        true
    }

    /// `MultiPlayerGameMode.sameDestroyTarget`.
    fn same_destroy_target(&self, pos: [i32; 3]) -> bool {
        self.interaction.destroying.as_ref().is_some_and(|target| {
            target.pos == pos
                && target
                    .item
                    .are_items_and_components_equal(self.inventory.selected_stack())
        })
    }

    fn destroy_block(&mut self, pos: [i32; 3]) {
        let state = self.block_at(pos);
        // `Block.playerWillDestroy`: level event 2001 for every block, fire
        // included since 26.4.
        self.queue_block_sound(state, BlockSound::Break, sounds::block_center(pos));
        self.own_break_particles(pos, state);
        self.predict_block(pos, 0);
    }

    /// `Minecraft.startUseItem`.
    fn start_use_item(&mut self) {
        if self.interaction.destroying.is_some() {
            return;
        }
        self.interaction.right_click_delay = RIGHT_CLICK_DELAY;
        if self.hands.busy {
            return;
        }
        let hit = self.hit_block();
        let entity = self.hit_entity();
        if self.game_mode.current.is_spectator() {
            if let Some(entity) = entity {
                self.interact(entity, Hand::Main);
                return;
            }
            if let Some(hit) = hit {
                self.ensure_has_sent_carried_item();
                let sequence = self.next_sequence();
                self.joined.session.send_use_item_on(
                    Hand::Main,
                    hit.pos,
                    hit.face,
                    hit.cursor(),
                    hit.inside,
                    sequence,
                );
            }
            return;
        }
        for hand in Hand::ALL {
            // A two-handed mod item leaves the off hand unusable, as the server holds it.
            if hand == Hand::Off
                && pumpkin_data::extra::item_traits(self.hand_stack(Hand::Main).item).two_handed
            {
                break;
            }
            if let Some(entity) = entity {
                match self.interact(entity, hand) {
                    EntityUse::Pass => {}
                    EntityUse::Swing => {
                        self.swing(hand);
                        return;
                    }
                    EntityUse::Quiet => return,
                }
            }
            if let Some(hit) = &hit {
                self.ensure_has_sent_carried_item();
                let sequence = self.next_sequence();
                self.joined.session.send_use_item_on(
                    hand,
                    hit.pos,
                    hit.face,
                    hit.cursor(),
                    hit.inside,
                    sequence,
                );
                if let UseOutcome::Done { swing, used } = self.use_item_on(hand, hit) {
                    if swing {
                        self.swing(hand);
                        if used {
                            self.hands.item_used(hand);
                        }
                    }
                    return;
                }
            }
            if self.hand_stack(hand).is_empty() {
                continue;
            }
            self.ensure_has_sent_carried_item();
            let sequence = self.next_sequence();
            let yaw = self.player.y_rot();
            let pitch = self.player.pitch();
            self.joined
                .session
                .send_use_item(hand, sequence, yaw, pitch);
            if let UseOutcome::Done { swing, .. } = self.use_item(hand, hit.is_some()) {
                if swing {
                    self.swing(hand);
                }
                self.hands.item_used(hand);
                return;
            }
        }
    }

    /// `MultiPlayerGameMode.interact`.
    fn interact(&mut self, hit: EntityHit, hand: Hand) -> EntityUse {
        self.ensure_has_sent_carried_item();
        let Some(entity) = self.entities.get(hit.id) else {
            return EntityUse::Pass;
        };
        let location = (hit.location - entity.tick_pos()).to_array();
        let own = self.joined.session.info.entity_id;
        let leashed_to = entity.leash_holder.and_then(|holder| {
            if holder == own {
                return Some(Holder::Me);
            }
            let holder = self.entities.get(holder)?;
            Some(if holder.kind == EntityKind::Player {
                Holder::Player
            } else {
                Holder::Other
            })
        });
        let commands = entity.command_block.is_some();
        let target = entity_interact::Target {
            kind: entity.kind,
            appearance: &entity.appearance,
            flags: Bits::NONE
                .with(TargetFlag::Saddled, entity.equipment.saddled)
                .with(TargetFlag::HoldsLeash, self.entities.holds_leash(hit.id))
                .with(TargetFlag::Occupied, !entity.passengers.is_empty())
                .with(
                    TargetFlag::Container,
                    entity.ty.resource_name.contains("chest")
                        || entity.ty.resource_name.contains("hopper"),
                )
                .with(
                    TargetFlag::Response,
                    entity.interaction.is_some_and(|b| b.response),
                )
                .with(TargetFlag::Commands, commands)
                .with(TargetFlag::GameMaster, self.may_edit_commands()),
            leashed_to,
        };
        let sneaking = self.keys.flags.on(KeyFlag::Sneak);
        self.joined
            .session
            .send_interact(hit.id, hand, location, sneaking);
        if self.game_mode.current.is_spectator()
            || self.item_cooldowns.is_on_cooldown(self.hand_stack(hand))
        {
            return EntityUse::Pass;
        }
        let used = entity_interact::predict(target, self.hand_stack(hand), sneaking);
        if commands && used == EntityUse::Swing {
            self.menus.clicked_command = Some(Clicked::Minecart(hit.id));
        }
        used
    }

    /// `MultiPlayerGameMode.performUseItemOn`: the block's steps (see
    /// [`use_on`]), then the held block placed or the item's `useOn`.
    fn use_item_on(&mut self, hand: Hand, hit: &BlockHit) -> UseOutcome {
        let Some(face) = block_placement::Dir::from_face(hit.face) else {
            return UseOutcome::Pass;
        };
        let (main, off) = (self.hand_stack(Hand::Main), self.hand_stack(Hand::Off));
        let suppress_block =
            self.keys.flags.on(KeyFlag::Sneak) && !(main.is_empty() && off.is_empty());
        let corner = glam::DVec3::from_array(hit.pos.map(f64::from));
        let click = use_on::Click {
            state: self.block_at(hit.pos),
            face,
            at: hit.location - corner,
            above_air: self.is_air([hit.pos[0], hit.pos[1] + 1, hit.pos[2]]),
            main_hand: hand == Hand::Main,
            hands: [main, off],
            waxed: self.level.sign(hit.pos).is_some_and(|sign| sign.waxed),
            player: self.clicker(),
        };
        if !suppress_block
            && let use_on::BlockStep::Taken {
                swing,
                without_item,
            } = use_on::block_steps(&click)
        {
            if without_item {
                self.predict_block_use(hit.pos);
                self.click_command_block(hit.pos);
                self.click_operator_block(hit.pos);
            }
            return UseOutcome::Done { swing, used: false };
        }
        let stack = self.hand_stack(hand);
        if stack.is_empty() || self.item_cooldowns.is_on_cooldown(stack) {
            return UseOutcome::Pass;
        }
        if Block::from_registry_key(stack.item.registry_key).is_some() {
            let placed = self.predict_place(hand, hit);
            return UseOutcome::Done {
                swing: placed,
                used: placed,
            };
        }
        let reply = use_on::use_on(&click);
        // `BlockTransformer` and `ShearsItem.useOn`: `Level.playSound(player, pos, ..)`.
        if let Some(sound) = use_on::use_on_sound(&click, self.keys.flags.on(KeyFlag::Sneak)) {
            let sound = SoundInstance::of(sound).on(SoundSource::Blocks);
            self.queue_use_sound(sound.at(sounds::block_center(hit.pos)));
        }
        match reply {
            // `startUseItem`: `itemUsed` only when the count changed, which
            // the client's `useOn` never does, or with infinite materials.
            use_on::Reply::Taken { swing } => UseOutcome::Done {
                swing,
                used: swing && self.game_mode.current.has_infinite_materials(),
            },
            use_on::Reply::Fail => UseOutcome::Done {
                swing: false,
                used: false,
            },
            use_on::Reply::Pass | use_on::Reply::TryEmptyHand => UseOutcome::Pass,
        }
    }

    /// `Player.canUseGameMasterBlocks`.
    pub(super) fn may_edit_commands(&self) -> bool {
        self.game_mode.current == GameMode::Creative
            && self.permission_level >= super::GAMEMASTER_LEVEL
    }

    /// What the player may do, as the blocks it clicks ask.
    fn clicker(&self) -> use_on::Player {
        let mode = self.game_mode.current;
        use_on::Player::NONE
            .with(
                use_on::Ability::MayBuild,
                matches!(mode, GameMode::Survival | GameMode::Creative),
            )
            .with(
                use_on::Ability::CanEat,
                self.status.food < 20 || mode.has_infinite_materials() || mode.is_spectator(),
            )
            .with(use_on::Ability::GameMaster, self.may_edit_commands())
            .with(use_on::Ability::FallFlying, self.player.gliding())
    }

    /// The change `useWithoutItem` makes to a door, trapdoor, fence gate or
    /// button, which the client makes itself, and its sound.
    fn predict_block_use(&mut self, pos: [i32; 3]) {
        let level = &self.level;
        let blocks = |[x, y, z]: [i32; 3]| level.block_state(x, y, z).unwrap_or(0);
        let yaw = self.player.y_rot();
        // The pitches roll from `level.getRandom()`.
        let random = &mut self.randoms.level;
        let Some(used) =
            block_use::use_without_item(&blocks, pos, yaw, &mut || random.next_float())
        else {
            return;
        };
        for &(at, state) in &used.changes {
            self.predict_block(at, state);
        }
        if let Some((event, pitch)) = used.sound {
            self.queue_use_sound(
                SoundInstance::of(event)
                    .on(SoundSource::Blocks)
                    .pitch(pitch)
                    .at(sounds::block_center(pos)),
            );
        }
    }

    /// `Item.use`.
    fn use_item(&mut self, hand: Hand, at_block: bool) -> UseOutcome {
        let stack = self.hand_stack(hand).clone();
        if self.item_cooldowns.is_on_cooldown(&stack) {
            return UseOutcome::Pass;
        }
        let key = stack.item.registry_key;
        if let Some(item_use) = ItemUse::of(&stack) {
            let creative = self.game_mode.current.has_infinite_materials();
            let ready = ItemUse::can_start(&stack, self.status.food)
                && (key != "bow" || creative || self.has_arrows());
            if !ready {
                return UseOutcome::Pass;
            }
            self.hands.using = Some(UsingItem {
                hand,
                item_use,
                remaining: item_use.duration,
                overrun: 0,
            });
            if key == "goat_horn" {
                // `InstrumentItem.use`: as long as the horn sounds.
                self.play_instrument(&stack);
                self.item_cooldowns.add_for(&stack, item_use.duration);
            } else if key == "spyglass" {
                // `SpyglassItem.use`: `player.playSound`.
                self.play_as_player(SoundInstance::of("item.spyglass.use"));
            }
            // `KineticWeapon.makeSound`, heard by the user alone.
            if let Some(sound) = melon_world::player::hands::kinetic_sound(&stack, false) {
                let feet = self.player.feet().to_array();
                self.queue_use_sound(SoundInstance::of(sound).on(SoundSource::Players).at(feet));
            }
            return UseOutcome::Done {
                swing: false,
                used: true,
            };
        }
        if matches!(key, "bucket" | "glass_bottle") {
            return if self.fill_from_source(key) {
                UseOutcome::Done {
                    swing: true,
                    used: true,
                }
            } else {
                UseOutcome::Pass
            };
        }
        // `FireworkRocketItem.use`: a boost while gliding.
        let boosts = key == "firework_rocket" && self.player.gliding();
        let pours = at_block && is_placed_from_bucket(key);
        if pours {
            self.pour_bucket_sound(key);
        }
        if is_thrown(key) || boosts || pours {
            // `ItemStack.use` of an instant use: `applyAfterUseComponentSideEffects`.
            if let Some(ticks) = use_cooldown_ticks(&stack) {
                self.item_cooldowns.add_for(&stack, ticks);
            }
            UseOutcome::Done {
                swing: true,
                used: true,
            }
        } else {
            UseOutcome::Pass
        }
    }

    /// Arrows anywhere in the inventory, for a bow to draw.
    fn has_arrows(&self) -> bool {
        self.inventory
            .slots()
            .iter()
            .any(|stack| !stack.is_empty() && stack.item.registry_key.ends_with("arrow"))
    }

    /// Places `hand`'s block where the click would, as the server will;
    fn predict_place(&mut self, hand: Hand, hit: &BlockHit) -> bool {
        let held = self.hand_stack(hand);
        let Some(block) = Block::from_registry_key(held.item.registry_key) else {
            return false;
        };
        let Some(face) = block_placement::Dir::from_face(hit.face) else {
            return false;
        };
        let blocks = |p: [i32; 3]| self.block_at(p);
        let input = block_placement::PlaceInput {
            blocks: &blocks,
            hit_pos: hit.pos,
            face,
            location: hit.location,
            yaw: self.player.y_rot(),
            pitch: self.player.pitch(),
            sneaking: self.keys.flags.on(KeyFlag::Sneak),
        };
        let Some(placement) = block_placement::place(block, &input) else {
            return false;
        };
        let (target, state) = (placement.pos, placement.state);
        if self.placement_obstructed(target, state) {
            return false;
        }
        self.predict_block(target, state);
        for &(pos, state) in &placement.also {
            self.predict_block(pos, state);
        }
        self.queue_block_sound(state, BlockSound::Place, sounds::block_center(target));
        if !self.game_mode.current.has_infinite_materials() {
            let slot = match hand {
                Hand::Main => self.inventory.selected_slot(),
                Hand::Off => OFFHAND_SLOT,
            };
            let stack = &mut self.inventory.slots_mut()[slot];
            if stack.item_count <= 1 {
                *stack = empty().into();
            } else {
                stack.item_count -= 1;
            }
        }
        true
    }

    /// `Level.isUnobstructed`.
    fn placement_obstructed(&self, pos: [i32; 3], state: u16) -> bool {
        let Some(id) = BlockStateId::new(state) else {
            return false;
        };
        let origin = glam::DVec3::new(f64::from(pos[0]), f64::from(pos[1]), f64::from(pos[2]));
        let shapes: Vec<melon_world::physics::Aabb> = id
            .to_state()
            .get_block_collision_shapes()
            .map(|b| melon_world::physics::Aabb {
                min: origin + glam::DVec3::new(b.min.x, b.min.y, b.min.z),
                max: origin + glam::DVec3::new(b.max.x, b.max.y, b.max.z),
            })
            .collect();
        if shapes.is_empty() {
            return false;
        }
        if !self.game_mode.current.is_spectator() {
            let own = self.player.collision_box();
            if shapes.iter().any(|s| s.intersects(&own)) {
                return true;
            }
        }
        self.entities.iter().any(|e| {
            if e.id == self.entities.own_id() || !e.blocks_building() {
                return false;
            }
            let (w, h) = e.size();
            let bounds =
                melon_world::physics::Aabb::at_feet(e.pos(1.0), f64::from(w), f64::from(h));
            shapes.iter().any(|s| s.intersects(&bounds))
        })
    }

    fn pick_block(&mut self) {
        let Some(hit) = self.hit_block() else {
            return;
        };
        self.joined
            .session
            .send_pick_item_from_block(hit.pos, self.keys.flags.on(KeyFlag::Sprint));
    }

    pub(super) fn is_air(&self, pos: [i32; 3]) -> bool {
        is_air_state(self.block_at(pos))
    }

    fn block_at(&self, [x, y, z]: [i32; 3]) -> u16 {
        self.level.block_state(x, y, z).unwrap_or(0)
    }

    /// A click in a server-opened menu, or the player's own (`container` 0).
    pub fn click_menu(&mut self, container: i32, slot: i16, button: i8, kind: ClickType) {
        if container == 0 {
            self.click_inventory(slot, button, kind);
            return;
        }
        let clicker = melon_world::inventory::Clicker {
            // `Player.hasInfiniteMaterials`: `Abilities.instabuild`.
            infinite_materials: self
                .player
                .abilities()
                .flags
                .on(melon_world::game_mode::Ability::Instabuild),
            experience_level: self.status.experience_level,
        };
        let click = {
            let Some(menu) = self.menus.open_container.as_mut() else {
                return;
            };
            if menu.id != container {
                return;
            }
            menu.click(slot, button, kind, clicker, self.inventory.carried_mut())
        };
        if let Some(menu) = &self.menus.open_container {
            menu.copy_player_into(&mut self.inventory);
        }
        self.play_bundle_sound(click.sound);
        let Some(menu) = &self.menus.open_container else {
            return;
        };
        let changed: Vec<_> = click
            .changed
            .iter()
            .filter_map(|&i| {
                usize::try_from(i)
                    .ok()
                    .and_then(|index| menu.slots.get(index))
                    .map(|stack| (i, &**stack))
            })
            .collect();
        self.joined.session.send_container_click(
            container,
            menu.state_id,
            &click,
            &changed,
            self.inventory.carried(),
        );
    }
}

fn is_air_state(state: u16) -> bool {
    state == 0 || BlockStateId::new(state).is_some_and(|id| id.to_state().is_air())
}

/// Items `use` throws (`ProjectileItem`s and the fishing rod).
fn is_thrown(item: &str) -> bool {
    matches!(
        item,
        "snowball"
            | "ice_ball"
            | "egg"
            | "blue_egg"
            | "brown_egg"
            | "ender_pearl"
            | "experience_bottle"
            | "splash_potion"
            | "lingering_potion"
            | "wind_charge"
            | "fishing_rod"
    )
}

/// Buckets `use` empties onto the block looked at.
fn is_placed_from_bucket(item: &str) -> bool {
    item.ends_with("_bucket") && item != "milk_bucket"
}
