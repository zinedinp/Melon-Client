//! The player-state packets the server sends, decoded into [`GameEvent`]s.

use anyhow::Result;
use pumpkin_data::Block;
use pumpkin_data::item::Item;
use pumpkin_data::item_stack::ItemStack;

use super::id;
use melon_protocol::packet::Reader;
use melon_protocol::reader::initial_capacity;
use melon_world::border::BorderUpdate;
use melon_world::clock::ClockUpdate;
use melon_world::game_mode::GameMode;
use melon_world::inventory::merchant::{Offer, Offers};
use melon_world::level_settings::{LevelSetting, SpawnPoint};
use melon_world::operator_block::{Kind, OperatorBlock};
use melon_world::sign::{Sign, SignSide};
use melon_world::waypoint::WaypointUpdate;
use miraculix::cast::Cast;

/// `ClientboundGameEventPacket` type ids.
const GAME_EVENT_NO_RESPAWN_BLOCK: u8 = 0;
/// Tells the client to skip the death screen's delay; the screen has none.
const GAME_EVENT_IMMEDIATE_RESPAWN: u8 = 11;
const GAME_EVENT_LEVEL_CHUNKS_LOAD_START: u8 = 13;
/// Win game, demo, limited crafting: not shown.
const GAME_EVENT_UNSHOWN: [u8; 3] = [4, 5, 12];
const GAME_EVENT_ARROW_HIT_PLAYER: u8 = 6;
const GAME_EVENT_PUFFER_FISH_STING: u8 = 9;
const GAME_EVENT_GUARDIAN_ELDER_EFFECT: u8 = 10;
const GAME_EVENT_START_RAINING: u8 = 1;
const GAME_EVENT_STOP_RAINING: u8 = 2;
const GAME_EVENT_CHANGE_GAME_MODE: u8 = 3;
const GAME_EVENT_RAIN_LEVEL_CHANGE: u8 = 7;
const GAME_EVENT_THUNDER_LEVEL_CHANGE: u8 = 8;

/// `ClientboundPlayerLookAtPacket`: turn the player to face a point or an entity.
pub struct LookAt {
    /// `EntityAnchorArgument.Anchor.EYES` rather than `FEET` for the player's end.
    pub from_eyes: bool,
    pub target: [f64; 3],
    /// The entity looked at and whether at its eyes; `target` stands in while it isn't known.
    pub entity: Option<(i32, bool)>,
}

/// `ClientboundPlayerLookAtPacket`'s fields.
fn read_look_at(r: &mut Reader<'_>) -> Result<LookAt> {
    let from_eyes = r.var_int()? == ANCHOR_EYES;
    let target = [r.f64_be()?, r.f64_be()?, r.f64_be()?];
    let entity = if r.bool()? {
        Some((r.var_int()?, r.var_int()? == ANCHOR_EYES))
    } else {
        None
    };
    Ok(LookAt {
        from_eyes,
        target,
        entity,
    })
}

/// `EntityAnchorArgument.Anchor.EYES`'s ordinal (`FEET` is 0).
const ANCHOR_EYES: i32 = 1;

/// The player-state packets, decoded.
pub enum GameEvent {
    /// `ClientboundSetHealthPacket`.
    Health {
        health: f32,
        food: i32,
        saturation: f32,
    },
    /// `ClientboundSetExperiencePacket`.
    Experience {
        progress: f32,
        level: i32,
        total: i32,
    },
    /// `ClientboundContainerSetContentPacket`: every slot of a menu.
    ContainerContent {
        container: i32,
        state_id: i32,
        slots: Vec<ItemStack>,
        carried: ItemStack,
    },
    /// `ClientboundContainerSetSlotPacket`.
    ContainerSlot {
        container: i32,
        state_id: i32,
        slot: i16,
        item: ItemStack,
    },
    /// `ClientboundContainerSetDataPacket`.
    ContainerData {
        container: i32,
        id: i16,
        value: i16,
    },
    /// `ClientboundMerchantOffersPacket`: a trader's offers for the menu.
    MerchantOffers {
        container: i32,
        offers: Offers,
    },
    /// `ClientboundSetCursorItemPacket`: the stack held by the mouse.
    CursorItem(ItemStack),
    /// `ClientboundSetPlayerInventoryPacket`, by `Inventory` index.
    PlayerInventorySlot {
        slot: i32,
        item: ItemStack,
    },
    /// `ClientboundSetHeldSlotPacket`.
    HeldSlot(i32),
    /// `ClientboundCooldownPacket`: an item cooldown group starts, or ends at 0 ticks.
    Cooldown {
        group: String,
        ticks: i32,
    },
    /// `ClientboundMoveVehiclePacket`: the server puts the vehicle the
    /// player steers back where it has it.
    MoveVehicle {
        pos: [f64; 3],
        yaw: f32,
        pitch: f32,
    },
    /// `ClientboundPlayerRotationPacket`: the look, each axis absolute or relative.
    PlayerRotation {
        yaw: f32,
        relative_yaw: bool,
        pitch: f32,
        relative_pitch: bool,
    },
    /// `ClientboundPlayerLookAtPacket`.
    LookAt(LookAt),
    /// `ClientboundSetCameraPacket`: the entity id the view follows.
    SetCamera(i32),
    /// `ClientboundGameEventPacket` `NO_RESPAWN_BLOCK_AVAILABLE`.
    NoRespawnBlock,
    /// `ClientboundGameEventPacket` `IMMEDIATE_RESPAWN`: whether dying shows the death
    /// screen (`setShowDeathScreen(value == 0)`).
    ShowDeathScreen(bool),
    /// `ClientboundGameEventPacket` `PLAY_ARROW_HIT_SOUND`, `PUFFER_FISH_STING`
    /// and `GUARDIAN_ELDER_EFFECT`: what hit the local player.
    Feedback(Feedback),
    /// A packet Melon reads and has no use for yet.
    Ignored,
    /// `ClientboundBossEventPacket`.
    Boss(super::boss::BossEvent),
    /// The world border's packets.
    Border(BorderUpdate),
    /// The recipe packets: the book, the machines' item sets, the ghost.
    Recipes(super::recipes::RecipeEvent),
    /// Difficulty, spawn, distances and tick rate.
    Level(LevelSetting),
    GameMode(GameMode),
    /// `ClientboundSetEntityMotionPacket`.
    EntityMotion {
        entity_id: i32,
        velocity: [f64; 3],
    },
    /// `ClientboundAddEntityMotionPacket` (26.4): an impulse added to the
    /// entity's motion, the own player's included. Explosions push with it.
    AddEntityMotion {
        entity_id: i32,
        impulse: [f64; 3],
    },
    /// `ClientboundSoundPacket` and `ClientboundSoundEntityPacket`.
    Sound(super::sound::ServerSound),
    /// `ClientboundLevelEventPacket`.
    LevelEvent(super::sound::LevelEvent),
    /// `ClientboundExplodePacket`.
    Explosion(super::sound::Explosion),
    /// `ClientboundLevelParticlesPacket`.
    Particles(melon_world::particle::server::LevelParticles),
    /// `ClientboundAnimatePacket`.
    Animate {
        entity: i32,
        action: u8,
    },
    /// `ClientboundBlockUpdatePacket` and `ClientboundSectionBlocksUpdatePacket`.
    BlocksChanged(Vec<([i32; 3], u16)>),
    /// `ClientboundBlockChangedAckPacket`.
    BlockChangedAck(i32),
    /// `ClientboundBlockEventPacket`.
    BlockEvent {
        pos: [i32; 3],
        action: u8,
        param: u8,
    },
    /// `ClientboundBlockEntityDataPacket`.
    BlockEntityData {
        pos: [i32; 3],
        head: Option<melon_world::head_profile::HeadProfile>,
        /// The tag read as a sign's, for when a sign is at `pos`.
        sign: Sign,
        /// The tag read as a vault's: its `shared_data`, if it has one.
        vault: Option<melon_world::ticker::VaultShared>,
        /// The tag read as a spawner's or trial spawner's.
        spawner: Option<melon_world::spawner::SpawnerTag>,
        /// The tag of a command block, which only comes for its edit screen.
        command_block: Option<Box<melon_world::command_block::CommandBlockTag>>,
        /// The tag of a structure or jigsaw block.
        operator_block: Option<Box<OperatorBlock>>,
    },
    /// `ClientboundOpenSignEditorPacket`.
    OpenSignEditor {
        pos: [i32; 3],
        side: SignSide,
    },
    /// `ClientboundBlockDestructionPacket`.
    BlockDestruction {
        breaker: i32,
        pos: [i32; 3],
        stage: i32,
    },
    /// `ClientboundRespawnPacket`, after death or a dimension change.
    Respawn {
        /// The dimension type's index in the registry.
        dimension_id: i32,
        dimension_name: String,
        game_mode: GameMode,
        previous_game_mode: Option<GameMode>,
        /// `ClientboundRespawnPacket.KEEP_ENTITY_DATA`: the new player takes
        /// the old one's synced data (frozen ticks, air...).
        keep_entity_data: bool,
        /// `KEEP_ATTRIBUTE_MODIFIERS`: the attributes keep their modifiers,
        /// not only their base values.
        keep_attributes: bool,
    },
    /// A `Login` packet in the middle of play (a server that moves its players).
    Login {
        entity_id: i32,
        /// `chunkRadius`: the server's view distance.
        view_distance: i32,
        /// `showDeathScreen`.
        show_death_screen: bool,
        dimension_id: i32,
        dimension_name: String,
        game_mode: GameMode,
        previous_game_mode: Option<GameMode>,
    },
    /// `ClientboundPlayerAbilitiesPacket`.
    Abilities {
        flags: u8,
        flying_speed: f32,
        walking_speed: f32,
    },
    /// `ClientboundEntityEventPacket` 24-28 for this player.
    PermissionLevel {
        entity_id: i32,
        level: u8,
    },
    /// `ClientboundPlayerInfoUpdatePacket`.
    PlayerInfo(Vec<PlayerInfoUpdate>),
    /// `ClientboundPlayerInfoRemovePacket`.
    PlayersRemoved(Vec<uuid::Uuid>),
    /// The scoreboard and the tab list's header and footer.
    Scores(super::scores::ScorePacket),
    Chat(crate::play::chat::ChatEvent),
    /// `ClientboundCommandsPacket`: the commands this player may run.
    Commands(crate::play::chat::commands::CommandTree),
    /// `ClientboundSetTimePacket`: game time and the 26.3 world clocks.
    Time {
        game_time: i64,
        clocks: Vec<ClockUpdate>,
    },
    /// `ClientboundGameEventPacket` rain/thunder.
    RainLevel(f32),
    ThunderLevel(f32),
    /// Spawning, moving, data, equipment and animations of any entity.
    Entity(melon_world::entity::wire::EntityPacket),
    /// `ClientboundUpdateMobEffectPacket`.
    MobEffect {
        entity_id: i32,
        effect: i32,
        amplifier: i32,
        /// Ticks left; `-1` never ends.
        duration: i32,
        /// Ambient (1), visible (2), icon (4), blend (8).
        flags: u8,
    },
    /// `ClientboundTrackedWaypointPacket`.
    Waypoint(WaypointUpdate),
    /// `ClientboundTagQueryPacket`: the answer to the query `transaction`,
    /// `None` without a tag.
    TagQuery {
        transaction: i32,
        tag: Option<pumpkin_nbt::compound::NbtCompound>,
    },
    /// `ClientboundPongResponsePacket`: the time the ping carried, in ms.
    Pong(i64),
    /// `ClientboundDebugSamplePacket` of `RemoteDebugSampleType.TICK_TIME`:
    /// one tick's `TpsDebugDimensions`, in ns.
    TickTimeSample(Vec<i64>),
    /// `ClientboundRemoveMobEffectPacket`.
    RemoveMobEffect {
        entity_id: i32,
        effect: i32,
    },
    /// `ClientboundMountScreenOpenPacket`.
    OpenMount {
        container: i32,
        columns: i32,
        entity_id: i32,
    },
    /// `ClientboundOpenScreenPacket`.
    OpenScreen {
        container: i32,
        window_type: i32,
        title: melon_protocol::component::Component,
    },
    /// `ClientboundContainerClosePacket`.
    ContainerClose {
        container: i32,
    },
}

/// One player's entry of `ClientboundPlayerInfoUpdatePacket`; each field is set only by its
/// action.
#[derive(Clone, Debug, Default)]
pub struct PlayerInfoUpdate {
    pub uuid: uuid::Uuid,
    pub name: Option<String>,
    pub game_mode: Option<GameMode>,
    pub listed: Option<bool>,
    /// Milliseconds the server measured; negative while unknown.
    pub latency: Option<i32>,
    pub display_name: Option<Option<melon_protocol::component::Component>>,
    /// `tabListOrder`: higher comes first.
    pub list_order: Option<i32>,
    /// The face in the list shows the skin's hat layer.
    pub show_hat: Option<bool>,
    /// The profile's `textures` property (Base64), which names its skin.
    pub textures: Option<Box<str>>,
    /// `INITIALIZE_CHAT`: the chat session id and key, `Some(None)` when cleared.
    pub chat_session: Option<Option<(uuid::Uuid, melon_protocol::signing::PublicKeyData)>>,
}

/// `ClientboundPlayerInfoUpdatePacket.Action`, in wire order.
mod player_info {
    pub(super) const ADD_PLAYER: u8 = 1 << 0;
    pub(super) const INITIALIZE_CHAT: u8 = 1 << 1;
    pub(super) const UPDATE_GAME_MODE: u8 = 1 << 2;
    pub(super) const UPDATE_LISTED: u8 = 1 << 3;
    pub(super) const UPDATE_LATENCY: u8 = 1 << 4;
    pub(super) const UPDATE_DISPLAY_NAME: u8 = 1 << 5;
    pub(super) const UPDATE_LIST_ORDER: u8 = 1 << 6;
    pub(super) const UPDATE_HAT: u8 = 1 << 7;
}

fn read_player_info(r: &mut Reader) -> Result<Vec<PlayerInfoUpdate>> {
    use player_info::{
        ADD_PLAYER, INITIALIZE_CHAT, UPDATE_DISPLAY_NAME, UPDATE_GAME_MODE, UPDATE_HAT,
        UPDATE_LATENCY, UPDATE_LIST_ORDER, UPDATE_LISTED,
    };
    let actions = r.u8()?;
    let count = r.list_count()?;
    let mut players = Vec::with_capacity(initial_capacity(count));
    for _ in 0..count {
        let mut update = PlayerInfoUpdate {
            uuid: r.uuid()?,
            ..Default::default()
        };
        if actions & ADD_PLAYER != 0 {
            update.name = Some(r.string()?);
            for _ in 0..r.count(16)? {
                let name = r.string()?;
                let value = r.string()?;
                if r.bool()? {
                    let _signature = r.string()?;
                }
                if name == "textures" {
                    update.textures = Some(value.into());
                }
            }
        }
        if actions & INITIALIZE_CHAT != 0 {
            update.chat_session = Some(if r.bool()? {
                let session = r.uuid()?;
                Some((session, melon_protocol::signing::PublicKeyData::read(r)?))
            } else {
                None
            });
        }
        if actions & UPDATE_GAME_MODE != 0 {
            update.game_mode = Some(GameMode::from_id(r.var_int()?));
        }
        if actions & UPDATE_LISTED != 0 {
            update.listed = Some(r.bool()?);
        }
        if actions & UPDATE_LATENCY != 0 {
            update.latency = Some(r.var_int()?);
        }
        if actions & UPDATE_DISPLAY_NAME != 0 {
            update.display_name = Some(if r.bool()? {
                Some(r.component()?)
            } else {
                None
            });
        }
        if actions & UPDATE_LIST_ORDER != 0 {
            update.list_order = Some(r.var_int()?);
        }
        if actions & UPDATE_HAT != 0 {
            update.show_hat = Some(r.bool()?);
        }
        players.push(update);
    }
    Ok(players)
}

/// `ClientboundTagQueryPacket`: the transaction, then `readNbt`.
fn tag_query(r: &mut Reader) -> Result<GameEvent> {
    use pumpkin_protocol::ser::NetworkReadSliceExt;
    let transaction = r.var_int()?;
    let tag = r
        .remaining()
        .get_nbt(&pumpkin_data::packet::CURRENT_MC_VERSION)
        .map_err(|e| anyhow::anyhow!("tag query NBT: {e}"))?;
    let tag = match tag {
        Some(pumpkin_nbt::tag::NbtTag::Compound(compound)) => Some(compound),
        _ => None,
    };
    Ok(GameEvent::TagQuery { transaction, tag })
}

/// `ClientboundDebugSamplePacket`: `readLongArray`, then the
/// `RemoteDebugSampleType`; only `TICK_TIME` (0) exists.
fn debug_sample(r: &mut Reader) -> Result<GameEvent> {
    let max = r.remaining().len() / 8;
    let len = r.count(max)?;
    let sample = (0..len).map(|_| r.i64_be()).collect::<Result<Vec<_>>>()?;
    Ok(match r.var_int()? {
        0 => GameEvent::TickTimeSample(sample),
        _ => GameEvent::Ignored,
    })
}

/// Decodes `pid` if it is one of the packets above.
///
/// # Errors
///
/// When the body is malformed.
pub fn decode(pid: i32, body: &[u8]) -> Result<Option<GameEvent>> {
    let mut r = Reader::new(body);
    if let Some(packet) = melon_world::entity::wire::decode(pid, &mut r)? {
        return Ok(Some(GameEvent::Entity(packet)));
    }
    if let Some(event) = super::recipes::decode(pid, &mut r)? {
        return Ok(Some(GameEvent::Recipes(event)));
    }
    let groups: [Group; 3] = [player_state, level_state, world_change];
    for group in groups {
        if let Some(event) = group(pid, &mut r)? {
            return Ok(Some(event));
        }
    }
    Ok(match pid {
        id::CB_GAME_EVENT => game_event(&mut r)?,
        id::CB_PLAYER_INFO_UPDATE => match read_player_info(&mut r) {
            Ok(players) => Some(GameEvent::PlayerInfo(players)),
            Err(e) => {
                melon_base::warn!("Player list unreadable: {e:#}");
                None
            }
        },
        crate::play::chat::commands::CB_COMMANDS => {
            match crate::play::chat::commands::CommandTree::decode(body) {
                Ok(tree) => Some(GameEvent::Commands(tree)),
                Err(e) => {
                    melon_base::warn!("Command tree unreadable: {e:#}");
                    None
                }
            }
        }
        _ => scores_or_chat(pid, body),
    })
}

/// A group of packets: `None` when `pid` isn't one of them.
type Group = fn(i32, &mut Reader<'_>) -> Result<Option<GameEvent>>;

/// The player's health, inventory, screens and effects.
fn player_state(pid: i32, r: &mut Reader<'_>) -> Result<Option<GameEvent>> {
    Ok(Some(match pid {
        id::CB_SET_HEALTH => GameEvent::Health {
            health: r.f32_be()?,
            food: r.var_int()?,
            saturation: r.f32_be()?,
        },
        id::CB_SET_EXPERIENCE => GameEvent::Experience {
            progress: r.f32_be()?,
            level: r.var_int()?,
            total: r.var_int()?,
        },
        id::CB_CONTAINER_SET_CONTENT => container_content(r)?,
        id::CB_OPEN_MOUNT_SCREEN => GameEvent::OpenMount {
            container: i32::from(r.u8()?),
            columns: r.var_int()?,
            entity_id: r.i32_be()?,
        },
        id::CB_OPEN_SCREEN => GameEvent::OpenScreen {
            container: r.var_int()?,
            window_type: r.var_int()?,
            title: r.component()?,
        },
        id::CB_CONTAINER_CLOSE => GameEvent::ContainerClose {
            container: r.var_int()?,
        },
        id::CB_CONTAINER_SET_SLOT => GameEvent::ContainerSlot {
            container: r.var_int()?,
            state_id: r.var_int()?,
            slot: r.i16_be()?,
            item: r.item_stack()?,
        },
        id::CB_CONTAINER_SET_DATA => GameEvent::ContainerData {
            container: r.var_int()?,
            id: r.i16_be()?,
            value: r.i16_be()?,
        },
        id::CB_MERCHANT_OFFERS => GameEvent::MerchantOffers {
            container: r.var_int()?,
            offers: merchant_offers(r)?,
        },
        id::CB_SET_CURSOR_ITEM => GameEvent::CursorItem(r.item_stack()?),
        id::CB_SET_PLAYER_INVENTORY => GameEvent::PlayerInventorySlot {
            slot: r.var_int()?,
            item: r.item_stack()?,
        },
        id::CB_SET_HELD_SLOT => GameEvent::HeldSlot(r.var_int()?),
        id::CB_COOLDOWN => GameEvent::Cooldown {
            group: r.string()?,
            ticks: r.var_int()?,
        },
        id::CB_PLAYER_ROTATION => GameEvent::PlayerRotation {
            yaw: r.f32_be()?,
            relative_yaw: r.bool()?,
            pitch: r.f32_be()?,
            relative_pitch: r.bool()?,
        },
        id::CB_PLAYER_LOOK_AT => GameEvent::LookAt(read_look_at(r)?),
        id::CB_SET_CAMERA => GameEvent::SetCamera(r.var_int()?),
        id::CB_PLAYER_ABILITIES => GameEvent::Abilities {
            flags: r.u8()?,
            flying_speed: r.f32_be()?,
            walking_speed: r.f32_be()?,
        },
        id::CB_UPDATE_MOB_EFFECT => {
            let (entity_id, effect, amplifier, duration, flags) =
                melon_world::entity::wire::read_update_effect(r)?;
            GameEvent::MobEffect {
                entity_id,
                effect,
                amplifier,
                duration,
                flags,
            }
        }
        id::CB_REMOVE_MOB_EFFECT => {
            let (entity_id, effect) = melon_world::entity::wire::read_remove_effect(r)?;
            GameEvent::RemoveMobEffect { entity_id, effect }
        }
        id::CB_ENTITY_EVENT => entity_event(r)?,
        _ => return Ok(None),
    }))
}

/// The border, level settings, boss bars, clocks and the player's vehicle.
fn level_state(pid: i32, r: &mut Reader<'_>) -> Result<Option<GameEvent>> {
    Ok(Some(match pid {
        id::CB_MOVE_VEHICLE => GameEvent::MoveVehicle {
            pos: [r.f64_be()?, r.f64_be()?, r.f64_be()?],
            yaw: r.f32_be()?,
            pitch: r.f32_be()?,
        },
        id::CB_INITIALIZE_BORDER => GameEvent::Border(BorderUpdate::Initialize {
            center: (r.f64_be()?, r.f64_be()?),
            from: r.f64_be()?,
            to: r.f64_be()?,
            ticks: r.var_long()?,
            absolute_max: r.var_int()?,
            warning_blocks: r.var_int()?,
            warning_time: r.var_int()?,
        }),
        id::CB_SET_BORDER_CENTER => {
            GameEvent::Border(BorderUpdate::Center(r.f64_be()?, r.f64_be()?))
        }
        id::CB_SET_BORDER_LERP_SIZE => GameEvent::Border(BorderUpdate::Lerp {
            from: r.f64_be()?,
            to: r.f64_be()?,
            ticks: r.var_long()?,
        }),
        id::CB_SET_BORDER_SIZE => GameEvent::Border(BorderUpdate::Size(r.f64_be()?)),
        id::CB_SET_BORDER_WARNING_DELAY => {
            GameEvent::Border(BorderUpdate::WarningTime(r.var_int()?))
        }
        id::CB_SET_BORDER_WARNING_DISTANCE => {
            GameEvent::Border(BorderUpdate::WarningBlocks(r.var_int()?))
        }
        id::CB_CHANGE_DIFFICULTY => GameEvent::Level(LevelSetting::Difficulty {
            difficulty: r.u8()?,
            locked: r.bool()?,
        }),
        id::CB_SET_DEFAULT_SPAWN_POSITION => {
            GameEvent::Level(LevelSetting::DefaultSpawn(SpawnPoint {
                dimension: r.string()?,
                pos: r.block_pos()?,
                yaw: r.f32_be()?,
                pitch: r.f32_be()?,
            }))
        }
        id::CB_SET_CHUNK_CACHE_CENTER => GameEvent::Level(LevelSetting::ChunkCenter {
            x: r.var_int()?,
            z: r.var_int()?,
        }),
        id::CB_SET_CHUNK_CACHE_RADIUS => GameEvent::Level(LevelSetting::ChunkRadius(r.var_int()?)),
        id::CB_SET_SIMULATION_DISTANCE => {
            GameEvent::Level(LevelSetting::SimulationDistance(r.var_int()?))
        }
        id::CB_TICKING_STATE => GameEvent::Level(LevelSetting::TickingState {
            rate: r.f32_be()?,
            frozen: r.bool()?,
        }),
        id::CB_TICKING_STEP => GameEvent::Level(LevelSetting::TickingStep(r.var_int()?)),
        id::CB_BOSS_EVENT => GameEvent::Boss(super::boss::decode(r)?),
        id::CB_SET_TIME => time(r)?,
        id::CB_WAYPOINT => GameEvent::Waypoint(WaypointUpdate::read(r)?),
        id::CB_PONG_RESPONSE => GameEvent::Pong(r.i64_be()?),
        id::CB_TAG_QUERY => tag_query(r)?,
        id::CB_DEBUG_SAMPLE => debug_sample(r)?,
        _ => return Ok(None),
    }))
}

/// Blocks, sounds, particles and what entities do in the world.
fn world_change(pid: i32, r: &mut Reader<'_>) -> Result<Option<GameEvent>> {
    Ok(Some(match pid {
        id::CB_SET_ENTITY_MOTION => {
            let entity_id = r.var_int()?;
            GameEvent::EntityMotion {
                entity_id,
                velocity: r.lp_vec3()?,
            }
        }
        id::CB_ADD_ENTITY_MOTION => {
            let entity_id = r.var_int()?;
            GameEvent::AddEntityMotion {
                entity_id,
                impulse: r.lp_vec3()?,
            }
        }
        id::CB_EXPLODE => GameEvent::Explosion(super::sound::read_explosion(r)?),
        id::CB_LEVEL_PARTICLES => GameEvent::Particles(super::particle::read_level_particles(r)?),
        id::CB_ANIMATE => GameEvent::Animate {
            entity: r.var_int()?,
            action: r.u8()?,
        },
        id::CB_SOUND => GameEvent::Sound(super::sound::read_sound(r)?),
        id::CB_SOUND_ENTITY => GameEvent::Sound(super::sound::read_entity_sound(r)?),
        id::CB_LEVEL_EVENT => GameEvent::LevelEvent(super::sound::read_level_event(r)?),
        id::CB_BLOCK_CHANGED_ACK => GameEvent::BlockChangedAck(r.var_int()?),
        id::CB_BLOCK_UPDATE => {
            let pos = r.block_pos()?;
            GameEvent::BlocksChanged(vec![(pos, (r.var_int()?).wrapping_as::<u16>())])
        }
        id::CB_SECTION_BLOCKS_UPDATE => section_blocks(r)?,
        id::CB_BLOCK_DESTRUCTION => GameEvent::BlockDestruction {
            breaker: r.var_int()?,
            pos: r.block_pos()?,
            stage: i32::from((r.u8()?).wrapping_as::<i8>()),
        },
        id::CB_BLOCK_ENTITY_DATA => block_entity_data(r)?,
        id::CB_OPEN_SIGN_EDITOR => GameEvent::OpenSignEditor {
            pos: r.block_pos()?,
            side: SignSide::from_id(r.var_int()?),
        },
        id::CB_BLOCK_EVENT => GameEvent::BlockEvent {
            pos: r.block_pos()?,
            action: r.u8()?,
            param: r.u8()?,
        },
        id::CB_PLAYER_INFO_REMOVE => {
            let count = r.list_count()?;
            let mut removed = Vec::with_capacity(initial_capacity(count));
            for _ in 0..count {
                removed.push(r.uuid()?);
            }
            GameEvent::PlayersRemoved(removed)
        }
        _ => return Ok(None),
    }))
}

/// `ClientboundContainerSetContentPacket`.
fn container_content(r: &mut Reader<'_>) -> Result<GameEvent> {
    let container = r.var_int()?;
    let state_id = r.var_int()?;
    let count = r.list_count()?;
    let mut slots = Vec::with_capacity(initial_capacity(count));
    for _ in 0..count {
        slots.push(r.item_stack()?);
    }
    Ok(GameEvent::ContainerContent {
        container,
        state_id,
        slots,
        carried: r.item_stack()?,
    })
}

/// `ClientboundEntityEventPacket`: events 24 to 28 set the permission level.
fn entity_event(r: &mut Reader<'_>) -> Result<GameEvent> {
    let entity_id = r.i32_be()?;
    let event = r.u8()?;
    Ok(if (24..=28).contains(&event) {
        GameEvent::PermissionLevel {
            entity_id,
            level: event - 24,
        }
    } else {
        GameEvent::Entity(melon_world::entity::wire::EntityPacket::Event {
            id: entity_id,
            event,
        })
    })
}

/// `ClientboundSetTimePacket`.
fn time(r: &mut Reader<'_>) -> Result<GameEvent> {
    let game_time = r.i64_be()?;
    let count = r.list_count()?;
    let mut clocks = Vec::with_capacity(initial_capacity(count));
    for _ in 0..count {
        clocks.push(ClockUpdate {
            id: r.var_int()?,
            total_ticks: r.var_long()?,
            partial_tick: r.f32_be()?,
            rate: r.f32_be()?,
        });
    }
    Ok(GameEvent::Time { game_time, clocks })
}

/// `ClientboundSectionBlocksUpdatePacket`.
fn section_blocks(r: &mut Reader<'_>) -> Result<GameEvent> {
    let section = r.i64_be()?;
    let origin = [
        (section >> 42) as i32 * 16,
        (section << 44 >> 44) as i32 * 16,
        (section << 22 >> 42) as i32 * 16,
    ];
    let count = r.list_count()?;
    let mut changes = Vec::with_capacity(count.min(4096));
    for _ in 0..count {
        let entry = r.var_long()?;
        let local = entry & 0xFFF;
        let pos = [
            origin[0] + (local >> 8 & 15) as i32,
            origin[1] + (local & 15) as i32,
            origin[2] + (local >> 4 & 15) as i32,
        ];
        changes.push((pos, (entry >> 12).wrapping_as::<u16>()));
    }
    Ok(GameEvent::BlocksChanged(changes))
}

/// `ClientboundBlockEntityDataPacket`.
fn block_entity_data(r: &mut Reader<'_>) -> Result<GameEvent> {
    use pumpkin_protocol::ser::NetworkReadSliceExt;
    let pos = r.block_pos()?;
    let kind = r.var_int()?;
    let tag = r
        .remaining()
        .get_nbt(&pumpkin_data::packet::CURRENT_MC_VERSION)
        .map_err(|e| anyhow::anyhow!("block entity NBT: {e}"))?;
    Ok(GameEvent::BlockEntityData {
        pos,
        head: tag
            .as_ref()
            .and_then(crate::play::level::chunk::head_of_tag),
        sign: tag.as_ref().map_or_default(Sign::from_nbt),
        vault: tag.as_ref().and_then(melon_world::ticker::vault_shared),
        spawner: tag
            .as_ref()
            .and_then(melon_world::spawner::SpawnerTag::from_nbt),
        command_block: tag
            .as_ref()
            .filter(|_| kind == i32::from(Block::COMMAND_BLOCK.block_entity_type))
            .and_then(melon_world::command_block::CommandBlockTag::from_nbt)
            .map(Box::new),
        operator_block: Kind::of_block_entity(kind)
            .zip(tag.as_ref())
            .and_then(|(kind, tag)| OperatorBlock::from_nbt(kind, tag))
            .map(Box::new),
    })
}

/// A game event about the local player itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Feedback {
    /// The player's arrow hit a player.
    ArrowHit,
    PufferFishSting,
    /// An elder guardian's curse; `curse` with its sound.
    ElderGuardian {
        curse: bool,
    },
}

/// `ClientboundGameEventPacket`: `None` for an unknown event.
fn game_event(r: &mut Reader<'_>) -> Result<Option<GameEvent>> {
    let event = r.u8()?;
    let value = r.f32_be()?;
    Ok(Some(match event {
        GAME_EVENT_NO_RESPAWN_BLOCK => GameEvent::NoRespawnBlock,
        GAME_EVENT_IMMEDIATE_RESPAWN => GameEvent::ShowDeathScreen(value == 0.0),
        GAME_EVENT_LEVEL_CHUNKS_LOAD_START => GameEvent::Ignored,
        e if GAME_EVENT_UNSHOWN.contains(&e) => GameEvent::Ignored,
        GAME_EVENT_ARROW_HIT_PLAYER => GameEvent::Feedback(Feedback::ArrowHit),
        GAME_EVENT_PUFFER_FISH_STING => GameEvent::Feedback(Feedback::PufferFishSting),
        // `Mth.floor(value + 0.5) == 1`: with the curse's sound.
        GAME_EVENT_GUARDIAN_ELDER_EFFECT => GameEvent::Feedback(Feedback::ElderGuardian {
            curse: (value + 0.5).floor().saturating_as::<i32>() == 1,
        }),
        GAME_EVENT_START_RAINING => GameEvent::RainLevel(0.0),
        GAME_EVENT_STOP_RAINING => GameEvent::RainLevel(1.0),
        GAME_EVENT_CHANGE_GAME_MODE => {
            GameEvent::GameMode(GameMode::from_id(value.saturating_as::<i32>()))
        }
        GAME_EVENT_RAIN_LEVEL_CHANGE => GameEvent::RainLevel(value),
        GAME_EVENT_THUNDER_LEVEL_CHANGE => GameEvent::ThunderLevel(value),
        _ => return Ok(None),
    }))
}

/// A scoreboard or chat packet; an unreadable one is logged and dropped.
fn scores_or_chat(pid: i32, body: &[u8]) -> Option<GameEvent> {
    match super::scores::decode(pid, body) {
        Ok(Some(packet)) => return Some(GameEvent::Scores(packet)),
        Ok(None) => {}
        Err(e) => {
            melon_base::warn!("Scoreboard packet {pid} unreadable: {e:#}");
            melon_core::probe::note("decode.error", format!("scoreboard packet {pid}"), || {
                format!("{e:#}")
            });
            return None;
        }
    }
    match crate::play::chat::decode(pid, body) {
        Ok(event) => event.map(GameEvent::Chat),
        Err(e) => {
            melon_base::warn!("Chat packet {pid} unreadable: {e:#}");
            melon_core::probe::note("decode.error", format!("chat packet {pid}"), || {
                format!("{e:#}")
            });
            None
        }
    }
}

/// The offers of `ClientboundMerchantOffersPacket`.
fn merchant_offers(r: &mut Reader<'_>) -> Result<Offers> {
    let count = r.list_count()?;
    let mut offers = Vec::with_capacity(initial_capacity(count));
    for _ in 0..count {
        let base_cost_a = item_cost(r)?;
        let result = r.item_stack()?;
        let cost_b = if r.bool()? {
            item_cost(r)?
        } else {
            melon_world::inventory::empty()
        };
        let out_of_stock = r.bool()?;
        let uses = r.i32_be()?;
        let max_uses = r.i32_be()?;
        let xp = r.i32_be()?;
        let special_price_diff = r.i32_be()?;
        let price_multiplier = r.f32_be()?;
        let demand = r.i32_be()?;
        offers.push(Offer {
            base_cost_a,
            cost_b,
            result,
            out_of_stock,
            uses,
            max_uses,
            xp,
            special_price_diff,
            price_multiplier,
            demand,
        });
    }
    Ok(Offers {
        offers,
        level: r.var_int()?,
        xp: r.var_int()?,
        show_progress: r.bool()?,
        can_restock: r.bool()?,
    })
}

/// `ItemCost.STREAM_CODEC`.
fn item_cost(r: &mut Reader<'_>) -> Result<ItemStack> {
    let id = r.var_int()?;
    let count = r.var_int()?.clamp(1, 99);
    anyhow::ensure!(r.var_int()? == 0, "item cost with components");
    let item = u16::try_from(id)
        .ok()
        .and_then(Item::from_id)
        .ok_or_else(|| anyhow::anyhow!("unknown item {id}"))?;
    Ok(ItemStack::new(count.wrapping_as::<u8>(), item))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pumpkin_protocol::codec::lp_vector_3d::LpVector3d;
    use pumpkin_util::math::vector3::Vector3;

    /// Pumpkin's writer, read back.
    #[test]
    fn packed_velocities_round_trip() {
        for velocity in [[0.0, 0.0, 0.0], [0.4, 0.36, -0.1], [-7.5, 2.0, 12.25]] {
            let mut bytes = Vec::new();
            LpVector3d(Vector3::new(velocity[0], velocity[1], velocity[2]))
                .write(&mut bytes)
                .unwrap();
            let mut r = Reader::new(&bytes);
            let read = r.lp_vec3().unwrap();
            assert!(r.remaining().is_empty(), "{velocity:?} left bytes over");
            for (a, b) in read.iter().zip(velocity) {
                assert!(
                    (a - b).abs() < 1.0e-3 * b.abs().max(1.0),
                    "{read:?} vs {velocity:?}"
                );
            }
        }
    }

    /// `IMMEDIATE_RESPAWN`'s value turns the death screen off at 1 and on at 0.
    #[test]
    fn immediate_respawn_turns_the_death_screen_off() {
        let read = |value: f32| {
            let mut body = vec![GAME_EVENT_IMMEDIATE_RESPAWN];
            body.extend_from_slice(&value.to_be_bytes());
            game_event(&mut Reader::new(&body)).unwrap()
        };
        assert!(matches!(read(1.0), Some(GameEvent::ShowDeathScreen(false))));
        assert!(matches!(read(0.0), Some(GameEvent::ShowDeathScreen(true))));
    }

    /// `GUARDIAN_ELDER_EFFECT` curses aloud only at `floor(value + 0.5) == 1`.
    #[test]
    fn the_elder_guardian_curses_aloud_at_one() {
        let read = |value: f32| {
            let mut body = vec![GAME_EVENT_GUARDIAN_ELDER_EFFECT];
            body.extend_from_slice(&value.to_be_bytes());
            game_event(&mut Reader::new(&body)).unwrap()
        };
        let curse = |value| match read(value) {
            Some(GameEvent::Feedback(Feedback::ElderGuardian { curse })) => Some(curse),
            _ => None,
        };
        assert_eq!(curse(1.0), Some(true));
        assert_eq!(curse(0.6), Some(true));
        assert_eq!(curse(0.0), Some(false));
        assert_eq!(curse(2.0), Some(false));
    }

    /// `HugoSMP` auction items put Latin-1 umlauts in protocol strings.
    #[test]
    fn an_item_stack_with_latin1_in_a_protocol_string_still_decodes() {
        let mut body = vec![1, 1, 1, 0, 17, 0, 0, 1];
        let mut text = vec![b'x'; 65];
        text.push(0xE4);
        text.extend_from_slice(b"ufer");
        body.push(text.len().wrapping_as::<u8>());
        body.extend_from_slice(&text);
        body.push(0);
        let mut r = Reader::new(&body);
        let stack = r.item_stack().expect("vanilla replaces invalid UTF-8");
        assert!(!stack.is_empty());
    }
}

#[cfg(test)]
mod block_packet_tests {
    use super::*;

    #[test]
    fn decodes_the_borders_and_the_levels_settings() {
        let mut body = Vec::new();
        for value in [1.0_f64, 2.0, 100.0, 200.0] {
            body.extend(value.to_be_bytes());
        }
        body.extend([40, 0x90, 0xdc, 0xdf, 0x0e, 5, 15]);
        let Some(GameEvent::Border(BorderUpdate::Initialize {
            center,
            to,
            ticks,
            warning_blocks,
            warning_time,
            ..
        })) = decode(id::CB_INITIALIZE_BORDER, &body).unwrap()
        else {
            panic!("not a border");
        };
        assert_eq!((center, to, ticks), ((1.0, 2.0), 200.0, 40));
        assert_eq!((warning_blocks, warning_time), (5, 15));

        let mut state = 20.0_f32.to_be_bytes().to_vec();
        state.push(1);
        assert!(matches!(
            decode(id::CB_TICKING_STATE, &state).unwrap(),
            Some(GameEvent::Level(LevelSetting::TickingState {
                frozen: true,
                ..
            }))
        ));
        assert!(matches!(
            decode(id::CB_CHANGE_DIFFICULTY, &[3, 0]).unwrap(),
            Some(GameEvent::Level(LevelSetting::Difficulty {
                difficulty: 3,
                locked: false
            }))
        ));
    }

    #[test]
    fn decodes_set_camera() {
        let Some(GameEvent::SetCamera(id)) = decode(id::CB_SET_CAMERA, &[42]).unwrap() else {
            panic!("not a set camera");
        };
        assert_eq!(id, 42);
        assert_eq!(id::CB_SET_CAMERA, 96);
    }

    #[test]
    fn decodes_container_close() {
        let Some(GameEvent::ContainerClose { container }) =
            decode(id::CB_CONTAINER_CLOSE, &[1]).unwrap()
        else {
            panic!("not a container close");
        };
        assert_eq!(container, 1);
        assert_eq!(id::CB_CONTAINER_CLOSE, 18);
    }

    #[test]
    fn decodes_pumpkins_block_positions_and_section_updates() {
        use pumpkin_util::math::position::BlockPos;
        use pumpkin_util::math::vector3::Vector3;
        let pos = BlockPos(Vector3::new(-1234, -60, 98765));
        assert_eq!(
            melon_protocol::reader::unpack_block_pos(pos.as_long()),
            [-1234, -60, 98765]
        );

        let section: i64 =
            ((-2i64 & 0x003F_FFFF) << 42) | ((3i64 & 0x003F_FFFF) << 20) | (-4i64 & 0xFFFFF);
        let mut body = section.to_be_bytes().to_vec();
        body.push(1);
        let entry: i64 = (42 << 12) | (2 << 8) | (7 << 4) | 5;
        let mut v = entry.wrapping_as::<u64>();
        loop {
            let byte = (v & 0x7F) as u8;
            v >>= 7;
            if v == 0 {
                body.push(byte);
                break;
            }
            body.push(byte | 0x80);
        }
        let Some(GameEvent::BlocksChanged(changes)) =
            decode(id::CB_SECTION_BLOCKS_UPDATE, &body).unwrap()
        else {
            panic!("not a block change");
        };
        assert_eq!(changes, vec![([-32 + 2, -64 + 5, 48 + 7], 42)]);
    }

    #[test]
    fn decodes_set_time_clock_updates() {
        let mut body = 1234i64.to_be_bytes().to_vec();
        body.push(1);
        body.push(0);
        let mut ticks = 6000u64;
        loop {
            let byte = (ticks & 0x7F) as u8;
            ticks >>= 7;
            if ticks == 0 {
                body.push(byte);
                break;
            }
            body.push(byte | 0x80);
        }
        body.extend_from_slice(&0.0f32.to_be_bytes());
        body.extend_from_slice(&1.0f32.to_be_bytes());
        let Some(GameEvent::Time { game_time, clocks }) = decode(id::CB_SET_TIME, &body).unwrap()
        else {
            panic!("not a time packet");
        };
        assert_eq!(game_time, 1234);
        assert_eq!(clocks.len(), 1);
        assert_eq!(clocks[0].id, 0);
        assert_eq!(clocks[0].total_ticks, 6000);
        assert_eq!(clocks[0].rate, 1.0);
    }

    #[test]
    fn start_and_stop_raining_match_vanilla_client() {
        let start = decode(id::CB_GAME_EVENT, &[1, 0, 0, 0, 0]).unwrap();
        let stop = decode(id::CB_GAME_EVENT, &[2, 0, 0, 0, 0]).unwrap();
        assert!(matches!(start, Some(GameEvent::RainLevel(v)) if v.to_bits() == 0.0f32.to_bits()));
        assert!(matches!(stop, Some(GameEvent::RainLevel(v)) if v.to_bits() == 1.0f32.to_bits()));
        let mut rain = vec![7];
        rain.extend_from_slice(&0.5f32.to_be_bytes());
        assert!(matches!(
            decode(id::CB_GAME_EVENT, &rain).unwrap(),
            Some(GameEvent::RainLevel(v)) if v.to_bits() == 0.5f32.to_bits()
        ));
    }

    #[test]
    fn shared_flags_packet_reads_the_local_fire_bit() {
        use melon_world::entity::wire::{EntityFlags, EntityPacket};
        let mut body = vec![1];
        body.extend_from_slice(&[0, 0, 1, 0xFF]);
        let Some(GameEvent::Entity(EntityPacket::Data { id, values })) =
            decode(id::CB_SET_ENTITY_DATA, &body).unwrap()
        else {
            panic!("not entity data");
        };
        assert_eq!(id, 1);
        assert_eq!(EntityFlags::of(&values).shared.unwrap() & 1, 1);
    }
}
