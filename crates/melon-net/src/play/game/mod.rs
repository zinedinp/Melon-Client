//! The player's own state the server keeps authoritative.

pub mod boss;
mod decode;
mod merchant;
pub use melon_world::particle::wire as particle;
pub mod recipes;
pub mod scores;
mod serverbound;
pub mod sound;

pub use decode::{Feedback, GameEvent, LookAt, PlayerInfoUpdate, decode};

/// `ClientboundRespawnPacket.KEEP_ATTRIBUTE_MODIFIERS`.
pub const KEEP_ATTRIBUTE_MODIFIERS: u8 = 1;
/// `ClientboundRespawnPacket.KEEP_ENTITY_DATA`.
pub const KEEP_ENTITY_DATA: u8 = 2;
pub use melon_world::entity::wire::{
    ATTRIBUTE_ARMOR, ATTRIBUTE_BELOW_NAME_DISTANCE, ATTRIBUTE_JUMP_STRENGTH, ATTRIBUTE_MAX_HEALTH,
    ATTRIBUTE_MOVEMENT_SPEED, ATTRIBUTE_NAME_TAG_DISTANCE, ATTRIBUTE_SCALE, ATTRIBUTE_STEP_HEIGHT,
    AddEntity, AttributeSnapshot, DataValue, EVENT_DEATH, EntityFlags, EntityPacket, EquipmentSlot,
    FLAG_ON_FIRE, LIVING_OFF_HAND, LIVING_USING_ITEM, MoveEntity, NAUSEA_ID, SetPosition, relative,
};
pub use serverbound::{
    InputKey, PlayerAction, PlayerCommand, PlayerInput, write_container_click, write_creative_slot,
    write_sign_update,
};

pub mod id {
    pub(crate) const CB_BLOCK_ENTITY_DATA: i32 = cb::BLOCK_ENTITY_DATA.0;
    pub(crate) const CB_OPEN_SIGN_EDITOR: i32 = cb::OPEN_SIGN_EDITOR.0;
    pub(crate) const CB_BLOCK_EVENT: i32 = cb::BLOCK_EVENT.0;
    pub(crate) const CB_BLOCK_UPDATE: i32 = cb::BLOCK_UPDATE.0;
    pub(crate) const CB_CONTAINER_CLOSE: i32 = cb::CONTAINER_CLOSE.0;
    pub(crate) const CB_CONTAINER_SET_CONTENT: i32 = cb::CONTAINER_SET_CONTENT.0;
    pub(crate) const CB_CONTAINER_SET_DATA: i32 = cb::CONTAINER_SET_DATA.0;
    pub(crate) const CB_MERCHANT_OFFERS: i32 = cb::MERCHANT_OFFERS.0;
    pub(crate) const CB_CONTAINER_SET_SLOT: i32 = cb::CONTAINER_SET_SLOT.0;
    pub(crate) const CB_ADD_ENTITY_MOTION: i32 = cb::ADD_ENTITY_MOTION.0;
    pub(crate) const CB_EXPLODE: i32 = cb::EXPLODE.0;
    pub(crate) const CB_BOSS_EVENT: i32 = cb::BOSS_EVENT.0;
    pub(crate) const CB_GAME_EVENT: i32 = cb::GAME_EVENT.0;
    pub(crate) const CB_RESPAWN: i32 = cb::RESPAWN.0;
    pub(crate) const CB_SECTION_BLOCKS_UPDATE: i32 = cb::SECTION_BLOCKS_UPDATE.0;
    pub(crate) const CB_SET_CURSOR_ITEM: i32 = cb::SET_CURSOR_ITEM.0;
    pub(crate) const CB_SET_ENTITY_MOTION: i32 = cb::SET_ENTITY_MOTION.0;
    pub(crate) const CB_SET_EXPERIENCE: i32 = cb::SET_EXPERIENCE.0;
    pub(crate) const CB_WAYPOINT: i32 = cb::WAYPOINT.0;
    pub(crate) const CB_SET_HEALTH: i32 = cb::SET_HEALTH.0;
    pub(crate) const CB_SET_HELD_SLOT: i32 = cb::SET_HELD_SLOT.0;
    pub(crate) const CB_COOLDOWN: i32 = cb::COOLDOWN.0;
    pub(crate) const CB_SET_PLAYER_INVENTORY: i32 = cb::SET_PLAYER_INVENTORY.0;

    pub(crate) const SB_CLIENT_COMMAND: i32 = sb::CLIENT_COMMAND.0;
    pub(crate) const SB_CLIENT_TICK_END: i32 = sb::CLIENT_TICK_END.0;
    pub(crate) const SB_CLIENT_INFORMATION: i32 = sb::CLIENT_INFORMATION.0;
    pub(crate) const SB_CONTAINER_CLICK: i32 = sb::CONTAINER_CLICK.0;
    pub(crate) const SB_CONTAINER_CLOSE: i32 = sb::CONTAINER_CLOSE.0;
    pub(crate) const SB_CONTAINER_BUTTON_CLICK: i32 = sb::CONTAINER_BUTTON_CLICK.0;
    pub(crate) const SB_RENAME_ITEM: i32 = sb::RENAME_ITEM.0;
    pub(crate) const SB_PLACE_RECIPE: i32 = sb::PLACE_RECIPE.0;
    pub(crate) const SB_RECIPE_BOOK_CHANGE_SETTINGS: i32 = sb::RECIPE_BOOK_CHANGE_SETTINGS.0;
    pub(crate) const SB_RECIPE_BOOK_SEEN_RECIPE: i32 = sb::RECIPE_BOOK_SEEN_RECIPE.0;
    pub(crate) const SB_SELECT_TRADE: i32 = sb::SELECT_TRADE.0;
    pub(crate) const SB_SIGN_UPDATE: i32 = sb::SIGN_UPDATE.0;
    pub(crate) const SB_SET_COMMAND_BLOCK: i32 = sb::SET_COMMAND_BLOCK.0;
    pub(crate) const SB_SET_COMMAND_MINECART: i32 = sb::SET_COMMAND_MINECART.0;
    pub(crate) const SB_SET_STRUCTURE_BLOCK: i32 = sb::SET_STRUCTURE_BLOCK.0;
    pub(crate) const SB_SET_JIGSAW_BLOCK: i32 = sb::SET_JIGSAW_BLOCK.0;
    pub(crate) const SB_JIGSAW_GENERATE: i32 = sb::JIGSAW_GENERATE.0;
    pub(crate) const SB_SET_BEACON: i32 = sb::SET_BEACON.0;
    pub(crate) const SB_PLAYER_ACTION: i32 = sb::PLAYER_ACTION.0;
    pub(crate) const SB_PLAYER_COMMAND: i32 = sb::PLAYER_COMMAND.0;
    pub(crate) const SB_PLAYER_INPUT: i32 = sb::PLAYER_INPUT.0;
    pub(crate) const SB_MOVE_PLAYER_POS: i32 = sb::MOVE_PLAYER_POS.0;
    pub(crate) const SB_MOVE_PLAYER_STATUS_ONLY: i32 = sb::MOVE_PLAYER_STATUS_ONLY.0;
    pub(crate) const SB_MOVE_PLAYER_ROT: i32 = sb::MOVE_PLAYER_ROT.0;
    pub(crate) const CB_MOVE_VEHICLE: i32 = cb::MOVE_VEHICLE.0;
    pub(crate) const SB_MOVE_VEHICLE: i32 = sb::MOVE_VEHICLE.0;
    pub(crate) const SB_PADDLE_BOAT: i32 = sb::PADDLE_BOAT.0;
    pub(crate) const SB_SET_CARRIED_ITEM: i32 = sb::SET_CARRIED_ITEM.0;
    pub(crate) const SB_USE_ITEM_ON: i32 = sb::USE_ITEM_ON.0;
    pub(crate) const SB_PICK_ITEM_FROM_BLOCK: i32 = sb::PICK_ITEM_FROM_BLOCK.0;
    pub(crate) const SB_PUNCH: i32 = sb::PUNCH.0;
    pub(crate) const SB_ATTACK: i32 = sb::ATTACK.0;
    pub(crate) const SB_INTERACT: i32 = sb::INTERACT.0;
    pub(crate) const SB_SPECTATOR_ACTION: i32 = sb::SPECTATOR_ACTION.0;
    pub(crate) const SB_USE_ITEM: i32 = sb::USE_ITEM.0;
    pub(crate) const CB_OPEN_SCREEN: i32 = cb::OPEN_SCREEN.0;
    pub(crate) const CB_OPEN_MOUNT_SCREEN: i32 = cb::MOUNT_SCREEN_OPEN.0;
    pub(crate) const CB_BLOCK_CHANGED_ACK: i32 = cb::BLOCK_CHANGED_ACK.0;
    pub(crate) const CB_INITIALIZE_BORDER: i32 = cb::INITIALIZE_BORDER.0;
    pub(crate) const CB_SET_BORDER_CENTER: i32 = cb::SET_BORDER_CENTER.0;
    pub(crate) const CB_SET_BORDER_LERP_SIZE: i32 = cb::SET_BORDER_LERP_SIZE.0;
    pub(crate) const CB_SET_BORDER_SIZE: i32 = cb::SET_BORDER_SIZE.0;
    pub(crate) const CB_SET_BORDER_WARNING_DELAY: i32 = cb::SET_BORDER_WARNING_DELAY.0;
    pub(crate) const CB_SET_BORDER_WARNING_DISTANCE: i32 = cb::SET_BORDER_WARNING_DISTANCE.0;
    pub(crate) const CB_CHANGE_DIFFICULTY: i32 = cb::CHANGE_DIFFICULTY.0;
    pub(crate) const CB_SET_DEFAULT_SPAWN_POSITION: i32 = cb::SET_DEFAULT_SPAWN_POSITION.0;
    pub(crate) const CB_SET_CHUNK_CACHE_CENTER: i32 = cb::SET_CHUNK_CACHE_CENTER.0;
    pub(crate) const CB_SET_CHUNK_CACHE_RADIUS: i32 = cb::SET_CHUNK_CACHE_RADIUS.0;
    pub(crate) const CB_SET_SIMULATION_DISTANCE: i32 = cb::SET_SIMULATION_DISTANCE.0;
    pub(crate) const CB_TICKING_STATE: i32 = cb::TICKING_STATE.0;
    pub(crate) const CB_TICKING_STEP: i32 = cb::TICKING_STEP.0;
    pub(crate) const CB_PONG_RESPONSE: i32 = cb::PONG_RESPONSE.0;
    pub(crate) const CB_DEBUG_SAMPLE: i32 = cb::DEBUG_SAMPLE.0;
    pub(crate) const SB_PING_REQUEST: i32 = sb::PING_REQUEST.0;
    pub(crate) const CB_TAG_QUERY: i32 = cb::TAG_QUERY.0;
    pub(crate) const SB_BLOCK_ENTITY_TAG_QUERY: i32 = sb::BLOCK_ENTITY_TAG_QUERY.0;
    pub(crate) const SB_ENTITY_TAG_QUERY: i32 = sb::ENTITY_TAG_QUERY.0;
    pub(crate) const SB_DEBUG_SUBSCRIPTION_REQUEST: i32 = sb::DEBUG_SUBSCRIPTION_REQUEST.0;

    use pumpkin_data::packet::{clientbound::play as cb, serverbound::play as sb};
    pub(crate) const CB_ENTITY_EVENT: i32 = cb::ENTITY_EVENT.0;
    pub(crate) const CB_BLOCK_DESTRUCTION: i32 = cb::BLOCK_DESTRUCTION.0;
    pub(crate) const CB_LEVEL_EVENT: i32 = cb::LEVEL_EVENT.0;
    pub(crate) const CB_LEVEL_PARTICLES: i32 = cb::LEVEL_PARTICLES.0;
    pub(crate) const CB_ANIMATE: i32 = cb::ANIMATE.0;
    pub(crate) const CB_SOUND: i32 = cb::SOUND.0;
    pub(crate) const CB_SOUND_ENTITY: i32 = cb::SOUND_ENTITY.0;
    pub(crate) const CB_PLAYER_ABILITIES: i32 = cb::PLAYER_ABILITIES.0;
    pub(crate) const CB_PLAYER_ROTATION: i32 = cb::PLAYER_ROTATION.0;
    pub(crate) const CB_PLAYER_LOOK_AT: i32 = cb::PLAYER_LOOK_AT.0;
    pub(crate) const CB_SET_CAMERA: i32 = cb::SET_CAMERA.0;
    pub(crate) const CB_PLAYER_INFO_REMOVE: i32 = cb::PLAYER_INFO_REMOVE.0;
    pub(crate) const CB_PLAYER_INFO_UPDATE: i32 = cb::PLAYER_INFO_UPDATE.0;
    pub(crate) const CB_SET_TIME: i32 = cb::SET_TIME.0;
    #[cfg(test)]
    pub(crate) const CB_SET_ENTITY_DATA: i32 = cb::SET_ENTITY_DATA.0;
    pub(crate) const CB_UPDATE_MOB_EFFECT: i32 = cb::UPDATE_MOB_EFFECT.0;
    pub(crate) const CB_REMOVE_MOB_EFFECT: i32 = cb::REMOVE_MOB_EFFECT.0;
    pub(crate) const SB_CHANGE_GAME_MODE: i32 = sb::CHANGE_GAME_MODE.0;
    pub(crate) const SB_CHANGE_DIFFICULTY: i32 = sb::CHANGE_DIFFICULTY.0;
    pub(crate) const SB_LOCK_DIFFICULTY: i32 = sb::LOCK_DIFFICULTY.0;
    pub(crate) const SB_PLAYER_ABILITIES: i32 = sb::PLAYER_ABILITIES.0;
    pub(crate) const SB_SET_CREATIVE_MODE_SLOT: i32 = sb::SET_CREATIVE_MODE_SLOT.0;
    pub(crate) const SB_TELEPORT_TO_ENTITY: i32 = sb::TELEPORT_TO_ENTITY.0;
}
