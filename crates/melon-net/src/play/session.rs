//! A joined session.

use super::level::chunk;
use super::level::chunk_batch::ChunkBatchSizeCalculator;
use super::mod_channels::ModChannel;
use super::stats::NetStats;
use super::{chat, game};
use crate::login::{self, ClientInfo, DisconnectionDetails, JoinInfo, write_client_information};
use anyhow::{Context, Result};
use melon_protocol::component::Component;
use melon_protocol::connection::{ReadHalf, WriteHalf};
use melon_protocol::packet::{self, Reader, write_packet};
use melon_protocol::{id, varint};
use melon_world::dimension::{DimensionTypes, Height};
use melon_world::player::hands::Hand;
use melon_world::sign::{self, SignSide};
use miraculix::cast::Cast;
use pumpkin_data::packet::clientbound::play as cb;
use std::io::Write;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread;

/// Something the connection thread received that the game loop acts on.
pub enum WorldEvent {
    ChunkLoaded(melon_world::chunk::Chunk),
    /// `ClientboundForgetLevelChunkPacket`: chunk `(x, z)` left view distance.
    ChunkUnloaded(i32, i32),
    /// `ClientboundChunksBiomesPacket`.
    BiomesChanged(Vec<(i32, i32, melon_world::biome::ChunkBiomes)>),
    /// `ClientboundLightUpdatePacket`: sky/block light for one column.
    LightUpdated {
        x: i32,
        z: i32,
        update: melon_world::chunk::LightUpdate,
    },
    /// `ClientboundPlayerPositionPacket`: the server moved the player.
    Teleport(Teleport),
    /// `melon:movement` from the server: allowed states, others' starts.
    Movement(pumpkin_mod::proto::movement::MovementPayload),
    /// `minecraft:register` from the server: the plugin channels it takes.
    ServerChannels(Vec<String>),
    /// `melon:look` from the server: an answer for the look panel.
    Look(Vec<u8>),
    /// A packet on a mod channel agreed on at login, for the client
    /// modules of the channel's mod.
    ModPacket {
        channel: String,
        packet: pumpkin_mod::channel::Packet,
    },
    /// `ClientboundPingPacket` in play.
    Ping(i32),
    /// `ClientboundPostEffectsPacket`: the chains the player's frames run.
    PostEffects(Vec<String>),
    Game(game::GameEvent),
    /// `ClientboundStartConfigurationPacket`.
    Reconfiguring,
    /// The configuration ended and a new `Login` came.
    Rejoined(Box<JoinInfo>, Vec<WorldEvent>),
}

/// `ClientboundPostEffectsPacket`: a list of identifiers (`Identifier.STREAM_CODEC`).
pub(crate) fn read_post_effects(body: &[u8]) -> Result<Vec<String>> {
    let mut r = Reader::new(body);
    let count = r.list_count()?;
    let mut ids = Vec::with_capacity(count.min(64));
    for _ in 0..count {
        ids.push(identifier(&r.string()?)?);
    }
    Ok(ids)
}

/// `Identifier.parse`: `minecraft` without a namespace, vanilla's characters only.
fn identifier(text: &str) -> Result<String> {
    let (namespace, path) = text.split_once(':').unwrap_or(("minecraft", text));
    let namespace = if namespace.is_empty() {
        "minecraft"
    } else {
        namespace
    };
    let plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || "_-.".contains(c);
    anyhow::ensure!(
        namespace.chars().all(plain) && path.chars().all(|c| plain(c) || c == '/'),
        "not an identifier: {text}"
    );
    Ok(format!("{namespace}:{path}"))
}

/// `ClientboundPlayerPositionPacket`'s position, velocity and rotation.
#[derive(Clone, Copy, Debug)]
pub struct Teleport {
    /// Echoed in `ServerboundAcceptTeleportationPacket`.
    pub id: i32,
    pub pos: (f64, f64, f64),
    pub delta: [f64; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub relative: i32,
    /// Already answered while joining, before the game loop exists.
    pub acked: bool,
}

impl Teleport {
    pub const X: i32 = 1 << 0;
    pub const Y: i32 = 1 << 1;
    pub const Z: i32 = 1 << 2;
    pub const YAW: i32 = 1 << 3;
    pub const PITCH: i32 = 1 << 4;
    pub const DELTA_X: i32 = 1 << 5;
    pub const DELTA_Y: i32 = 1 << 6;
    pub const DELTA_Z: i32 = 1 << 7;
    /// The player's own motion turns with the change of look first.
    pub const ROTATE_DELTA: i32 = 1 << 8;

    /// `PositionMoveRotation.calculateAbsolute` for one value.
    #[must_use]
    pub fn resolve(&self, flag: i32, current: f64, new: f64) -> f64 {
        if self.relative & flag != 0 {
            current + new
        } else {
            new
        }
    }
}

/// What the connection thread hands the game loop.
pub(super) enum Incoming {
    One(WorldEvent),
    /// `ClientboundBundlePacket`: events the game applies together.
    Bundle(Vec<WorldEvent>),
}

/// The connection thread's end of the game loop's queue.
pub(super) type Outbox = mpsc::Sender<Result<Incoming, DisconnectionDetails>>;

/// `BundlerInfo.BUNDLE_SIZE_LIMIT`.
const BUNDLE_SIZE_LIMIT: usize = 4096;

/// A joined server.
pub struct Session {
    pub info: JoinInfo,
    /// What arrived while joining, handed out by the first [`Session::poll`].
    joining: Vec<WorldEvent>,
    events: Receiver<Result<Incoming, DisconnectionDetails>>,
    pub writer: Arc<Mutex<WriteHalf>>,
    pub end_reason: Option<DisconnectionDetails>,
    pub close: Option<Box<dyn FnOnce() + Send>>,
    /// Why a [`send`](Self::send) cut the stream off, for [`poll`](Self::poll) to end on.
    send_failed: std::sync::OnceLock<anyhow::Error>,
    stats: Arc<NetStats>,
    /// `seenInsecureChatWarning`: kept over reconfigurations, like vanilla's cookie.
    pub seen_insecure_chat_warning: bool,
    /// Melon only: whether to sign chat until this connection ends, once asked.
    pub signing_answer: Option<bool>,
    /// The mod channels agreed on at login.
    mod_channels: Arc<[ModChannel]>,
}

impl Session {
    /// Starts the session on its own connection thread.
    ///
    /// # Errors
    ///
    /// When a thread can't be spawned.
    pub fn start(
        mut reader: ReadHalf,
        writer: Arc<Mutex<WriteHalf>>,
        mut listener: PlayListener,
        info: JoinInfo,
        joining: Vec<WorldEvent>,
        close: Box<dyn FnOnce() + Send>,
    ) -> Result<Self> {
        let (tx, events) = mpsc::channel();
        let stats = Arc::new(NetStats::default());
        listener.ack_teleports = false;
        let mod_channels = Arc::clone(&listener.mod_channels);
        thread::Builder::new()
            .name("server-connection".to_owned())
            .spawn({
                let writer = Arc::clone(&writer);
                let stats = Arc::clone(&stats);
                let uuid = info.uuid;
                let codec_registries = info.registries.codec_registries();
                move || {
                    pumpkin_protocol::codec::registry_ids::install(Some(codec_registries));
                    let details =
                        match read_loop(&mut reader, &mut listener, &writer, &tx, &stats, uuid) {
                            Ok(reason) => reason.into(),
                            Err(e) => login::after_login(&e, login::Phase::Play),
                        };
                    let _ = tx.send(Err(details));
                }
            })
            .context("spawning the connection thread")?;
        Ok(Self {
            info,
            joining,
            events,
            writer,
            end_reason: None,
            close: Some(close),
            send_failed: std::sync::OnceLock::new(),
            stats,
            seen_insecure_chat_warning: false,
            signing_answer: None,
            mod_channels,
        })
    }

    /// The mod channels agreed on at login; the same over reconfigurations.
    #[must_use]
    pub fn mod_channels(&self) -> &Arc<[ModChannel]> {
        &self.mod_channels
    }

    /// `packet` on the agreed mod channel `channel`.
    ///
    /// # Errors
    /// When the channel was not agreed on or the packet does not fit it.
    pub fn send_mod_packet(
        &self,
        channel: &str,
        packet: &pumpkin_mod::channel::Packet,
    ) -> Result<(), String> {
        let found = self
            .mod_channels
            .iter()
            .find(|c| c.agreed.name == channel)
            .ok_or_else(|| format!("channel {channel} is not active"))?;
        let bytes = found.encode(packet)?;
        self.send_custom_payload(channel, &bytes);
        Ok(())
    }

    /// What the connection thread took in so far.
    pub fn stats(&self) -> &NetStats {
        &self.stats
    }

    /// Everything received since the last call, in order.
    pub fn poll(&mut self) -> Vec<WorldEvent> {
        let mut out = std::mem::take(&mut self.joining);
        let joining = out.len();
        while self.end_reason.is_none() {
            match self.events.try_recv() {
                Ok(Ok(Incoming::One(event))) => out.push(event),
                Ok(Ok(Incoming::Bundle(events))) => out.extend(events),
                Ok(Err(reason)) => self.end_reason = Some(reason),
                Err(TryRecvError::Disconnected) => {
                    self.end_reason = Some(Component::from("connection thread stopped").into());
                }
                Err(TryRecvError::Empty) => break,
            }
        }
        if self.end_reason.is_none() {
            self.end_reason = self
                .send_failed
                .get()
                .map(|failure| login::after_login(failure, login::Phase::Play));
        }
        self.stats.taken(out.len() - joining);
        out
    }

    /// Why the connection ended, once [`poll`](Self::poll) has seen it end.
    pub fn ended(&self) -> Option<&DisconnectionDetails> {
        self.end_reason.as_ref()
    }

    /// `ServerboundMovePlayerPacket.PosRot`.
    pub fn send_accept_teleport(&self, id: i32, pos: (f64, f64, f64), yaw: f32, pitch: f32) {
        if melon_core::probe::enabled() {
            melon_core::probe::trace_io(
                true,
                "accept_teleportation",
                format!(
                    "id={id} pos=({:.5},{:.5},{:.5}) yaw={yaw:.3} pitch={pitch:.3} handler=game-thread after apply",
                    pos.0, pos.1, pos.2
                ),
            );
        }
        self.send(id::SB_PLAY_CONFIRM_TELEPORT, |buf| {
            write_accept_teleport(buf, id, pos, yaw, pitch)
        });
    }

    /// `ServerboundCustomPayloadPacket` on `channel`.
    pub fn send_custom_payload(&self, channel: &str, data: &[u8]) {
        self.send(id::SB_PLAY_CUSTOM_PAYLOAD, |buf| {
            packet::write_string(buf, channel)?;
            buf.write_all(data)?;
            Ok(())
        });
    }

    /// `minecraft:register`: the plugin channels Melon listens on.
    pub fn send_register(&self, channels: &[&str]) {
        self.send_custom_payload("minecraft:register", channels.join("\0").as_bytes());
    }

    /// `ServerboundPongPacket`: the same number the ping carried.
    pub fn send_pong(&self, ping_id: i32) {
        if melon_core::probe::enabled() {
            melon_core::probe::trace_io(
                true,
                "pong",
                format!("id={ping_id} handler=game-thread in packet order"),
            );
        }
        self.send(id::SB_PLAY_PONG, |buf| {
            buf.write_all(&ping_id.to_be_bytes())?;
            Ok(())
        });
    }

    /// `ServerboundBlockEntityTagQueryPacket` (`DebugQueryHandler`).
    pub fn send_block_entity_tag_query(&self, transaction: i32, pos: [i32; 3]) {
        self.send(game::id::SB_BLOCK_ENTITY_TAG_QUERY, |buf| {
            varint::write_var_int(buf, transaction)?;
            buf.write_all(&melon_protocol::reader::pack_block_pos(pos).to_be_bytes())?;
            Ok(())
        });
    }

    /// `ServerboundEntityTagQueryPacket` (`DebugQueryHandler`).
    pub fn send_entity_tag_query(&self, transaction: i32, entity: i32) {
        self.send(game::id::SB_ENTITY_TAG_QUERY, |buf| {
            varint::write_var_int(buf, transaction)?;
            varint::write_var_int(buf, entity)?;
            Ok(())
        });
    }

    /// `ServerboundPingRequestPacket` (`PingDebugMonitor.tick`): `Util.getMillis`.
    pub fn send_ping_request(&self, millis: i64) {
        self.send(game::id::SB_PING_REQUEST, |buf| {
            buf.write_all(&millis.to_be_bytes())?;
            Ok(())
        });
    }

    /// `ServerboundDebugSubscriptionRequestPacket`: the set of
    /// `DebugSubscriptions` ids; only `DEDICATED_SERVER_TICK_TIME` (0),
    /// while the FPS charts show.
    pub fn send_debug_subscriptions(&self, tick_time: bool) {
        self.send(game::id::SB_DEBUG_SUBSCRIPTION_REQUEST, |buf| {
            varint::write_var_int(buf, i32::from(tick_time))?;
            if tick_time {
                varint::write_var_int(buf, 0)?;
            }
            Ok(())
        });
    }

    pub fn send_position(
        &self,
        pos: (f64, f64, f64),
        yaw: f32,
        pitch: f32,
        on_ground: bool,
        horizontal_collision: bool,
    ) {
        if melon_core::probe::enabled() {
            melon_core::probe::trace_io(
                true,
                "move_player_pos_rot",
                format!(
                    "pos=({:.5},{:.5},{:.5}) yaw={yaw:.3} pitch={pitch:.3} ground={on_ground} wall={horizontal_collision}",
                    pos.0, pos.1, pos.2
                ),
            );
        }
        self.send(id::SB_PLAY_MOVE_PLAYER_POS_ROT, |buf| {
            for v in [pos.0, pos.1, pos.2] {
                buf.write_all(&v.to_be_bytes())?;
            }
            packet::write_f32_be(buf, yaw)?;
            packet::write_f32_be(buf, pitch)?;
            buf.write_all(&[u8::from(on_ground) | (u8::from(horizontal_collision) << 1)])?;
            Ok(())
        });
    }

    /// `ServerboundMovePlayerPacket.Pos`.
    pub fn send_position_only(&self, pos: (f64, f64, f64), on_ground: bool, wall: bool) {
        if melon_core::probe::enabled() {
            melon_core::probe::trace_io(
                true,
                "move_player_pos",
                format!(
                    "pos=({:.5},{:.5},{:.5}) ground={on_ground} wall={wall}",
                    pos.0, pos.1, pos.2
                ),
            );
        }
        self.send(game::id::SB_MOVE_PLAYER_POS, |buf| {
            for v in [pos.0, pos.1, pos.2] {
                buf.write_all(&v.to_be_bytes())?;
            }
            buf.write_all(&[u8::from(on_ground) | (u8::from(wall) << 1)])?;
            Ok(())
        });
    }

    /// `ServerboundMovePlayerPacket.StatusOnly`.
    pub fn send_status_only(&self, on_ground: bool, wall: bool) {
        if melon_core::probe::enabled() {
            melon_core::probe::trace_io(
                true,
                "move_player_status_only",
                format!("ground={on_ground} wall={wall}"),
            );
        }
        self.send(game::id::SB_MOVE_PLAYER_STATUS_ONLY, |buf| {
            buf.write_all(&[u8::from(on_ground) | (u8::from(wall) << 1)])?;
            Ok(())
        });
    }

    /// `ServerboundSetCarriedItemPacket`: the selected hotbar slot (0-8).
    pub fn send_carried_item(&self, slot: u8) {
        self.send(game::id::SB_SET_CARRIED_ITEM, |buf| {
            buf.write_all(&i16::from(slot).to_be_bytes())?;
            Ok(())
        });
    }

    /// `ServerboundContainerClickPacket`, see [`game::write_container_click`].
    pub fn send_container_click(
        &self,
        container: i32,
        state_id: i32,
        click: &melon_world::inventory::Click,
        changed: &[(i16, &pumpkin_data::item_stack::ItemStack)],
        carried: &pumpkin_data::item_stack::ItemStack,
    ) {
        self.send(game::id::SB_CONTAINER_CLICK, |buf| {
            game::write_container_click(buf, container, state_id, click, changed, carried)
        });
    }

    /// `ServerboundContainerClosePacket`.
    pub fn send_container_close(&self, container: i32) {
        self.send(game::id::SB_CONTAINER_CLOSE, |buf| {
            Ok(varint::write_var_int(buf, container)?)
        });
    }

    /// `ServerboundContainerButtonClickPacket`.
    pub fn send_container_button(&self, container: i32, button: i32) {
        self.send(game::id::SB_CONTAINER_BUTTON_CLICK, |buf| {
            varint::write_var_int(buf, container)?;
            Ok(varint::write_var_int(buf, button)?)
        });
    }

    /// `ServerboundPlaceRecipePacket`.
    pub fn send_place_recipe(&self, container: i32, recipe: i32, use_max: bool) {
        self.send(crate::play::game::id::SB_PLACE_RECIPE, |buf| {
            varint::write_var_int(buf, container)?;
            varint::write_var_int(buf, recipe)?;
            packet::write_bool(buf, use_max)
        });
    }

    /// `ServerboundRecipeBookChangeSettingsPacket`.
    pub fn send_recipe_book_settings(&self, book: i32, open: bool, filtering: bool) {
        self.send(
            crate::play::game::id::SB_RECIPE_BOOK_CHANGE_SETTINGS,
            |buf| {
                varint::write_var_int(buf, book)?;
                packet::write_bool(buf, open)?;
                packet::write_bool(buf, filtering)
            },
        );
    }

    /// `ServerboundRecipeBookSeenRecipePacket`: the new-recipe mark was seen.
    pub fn send_recipe_seen(&self, recipe: i32) {
        self.send(crate::play::game::id::SB_RECIPE_BOOK_SEEN_RECIPE, |buf| {
            Ok(varint::write_var_int(buf, recipe)?)
        });
    }

    /// `ServerboundRenameItemPacket`: the anvil's name field.
    pub fn send_rename_item(&self, name: &str) {
        self.send(game::id::SB_RENAME_ITEM, |buf| {
            packet::write_string(buf, name)
        });
    }

    /// `ServerboundSelectTradePacket`: the villager's offer at `index`.
    pub fn send_select_trade(&self, index: i32) {
        self.send(game::id::SB_SELECT_TRADE, |buf| {
            Ok(varint::write_var_int(buf, index)?)
        });
    }

    /// `ServerboundSetBeaconPacket`: the chosen effects, by `MobEffect`
    pub fn send_set_beacon(&self, primary: Option<i32>, secondary: Option<i32>) {
        self.send(game::id::SB_SET_BEACON, |buf| {
            for effect in [primary, secondary] {
                packet::write_bool(buf, effect.is_some())?;
                if let Some(id) = effect {
                    varint::write_var_int(buf, id)?;
                }
            }
            Ok(())
        });
    }

    /// `ServerboundClientCommandPacket.Action.PERFORM_RESPAWN`.
    pub fn send_respawn(&self) {
        self.send(game::id::SB_CLIENT_COMMAND, |buf| {
            Ok(varint::write_var_int(buf, 0)?)
        });
    }

    /// `ServerboundPlayerActionPacket` `DROP_ALL_ITEMS`/`DROP_ITEM`: throws the held stack or one item.
    pub fn send_drop(&self, whole_stack: bool) {
        self.send_player_action(if whole_stack {
            game::PlayerAction::DropAllItems
        } else {
            game::PlayerAction::DropItem
        });
    }

    /// `ServerboundPlayerActionPacket` for an action without a block.
    pub fn send_player_action(&self, action: game::PlayerAction) {
        self.send_player_action_at(action, [0, 0, 0], 0, 0);
    }

    /// `ServerboundPlayerActionPacket` targeting a block.
    pub fn send_player_action_at(
        &self,
        action: game::PlayerAction,
        pos: [i32; 3],
        face: u8,
        sequence: i32,
    ) {
        self.send(game::id::SB_PLAYER_ACTION, |buf| {
            varint::write_var_int(buf, action as i32)?;
            buf.write_all(&packet::pack_block_pos(pos).to_be_bytes())?;
            buf.write_all(&[face])?;
            Ok(varint::write_var_int(buf, sequence)?)
        });
    }

    /// `ServerboundAttackPacket`: hits the entity `entity_id`.
    pub fn send_attack(&self, entity_id: i32) {
        self.send(game::id::SB_ATTACK, |buf| {
            varint::write_var_int(buf, entity_id)?;
            Ok(())
        });
    }

    /// `ServerboundInteractPacket`: a right click on the entity `entity_id`
    pub fn send_interact(&self, entity_id: i32, hand: Hand, location: [f64; 3], sneaking: bool) {
        self.send(game::id::SB_INTERACT, |buf| {
            varint::write_var_int(buf, entity_id)?;
            varint::write_var_int(buf, hand.id())?;
            packet::write_lp_vec3(buf, location)?;
            packet::write_bool(buf, sneaking)
        });
    }

    /// `ServerboundSpectatorActionPacket`.
    pub fn send_spectate(&self, entity: Option<i32>) {
        let value = entity.map_or(0, |id| id.wrapping_add(1));
        self.send(game::id::SB_SPECTATOR_ACTION, |buf| {
            varint::write_var_int(buf, value)?;
            Ok(())
        });
    }

    /// `ServerboundSignUpdatePacket`: what one side of a sign says now.
    pub fn send_sign_update(&self, pos: [i32; 3], lines: &[String; sign::LINES], side: SignSide) {
        self.send(game::id::SB_SIGN_UPDATE, |buf| {
            game::write_sign_update(buf, pos, lines, side)
        });
    }

    /// `ServerboundPunchPacket`.
    pub fn send_punch(&self) {
        self.send(game::id::SB_PUNCH, |_| Ok(()));
    }

    /// `ServerboundUseItemPacket`.
    pub fn send_use_item(&self, hand: Hand, sequence: i32, yaw: f32, pitch: f32) {
        self.send(game::id::SB_USE_ITEM, |buf| {
            varint::write_var_int(buf, hand.id())?;
            varint::write_var_int(buf, sequence)?;
            packet::write_f32_be(buf, yaw)?;
            packet::write_f32_be(buf, pitch)
        });
    }

    /// `ServerboundUseItemOnPacket`: right-click a block.
    pub fn send_use_item_on(
        &self,
        hand: Hand,
        pos: [i32; 3],
        face: u8,
        cursor: [f32; 3],
        inside: bool,
        sequence: i32,
    ) {
        self.send(game::id::SB_USE_ITEM_ON, |buf| {
            write_use_item_on(buf, hand, pos, face, cursor, inside, sequence)
        });
    }

    /// `melon:swap`: break the block at `pos` and place `hand`'s block in
    /// its spot as one change; the body is a use-item-on.
    pub fn send_swap_block(
        &self,
        hand: Hand,
        pos: [i32; 3],
        face: u8,
        cursor: [f32; 3],
        inside: bool,
        sequence: i32,
    ) {
        self.send(id::SB_PLAY_CUSTOM_PAYLOAD, |buf| {
            packet::write_string(buf, SWAP_CHANNEL)?;
            write_use_item_on(buf, hand, pos, face, cursor, inside, sequence)
        });
    }

    /// `ServerboundPickItemFromBlockPacket`.
    pub fn send_pick_item_from_block(&self, pos: [i32; 3], include_data: bool) {
        self.send(game::id::SB_PICK_ITEM_FROM_BLOCK, |buf| {
            buf.write_all(&packet::pack_block_pos(pos).to_be_bytes())?;
            packet::write_bool(buf, include_data)
        });
    }

    /// `ServerboundPlayerCommandPacket`, for this player.
    pub fn send_player_command(&self, command: game::PlayerCommand) {
        self.send_player_command_with(command, 0);
    }

    /// The same with its data: how hard a ridden horse jumps (0-100).
    pub fn send_player_command_with(&self, command: game::PlayerCommand, data: i32) {
        if melon_core::probe::enabled() {
            melon_core::probe::trace_io(
                true,
                "player_command",
                format!("command={} data={data}", command as i32),
            );
        }
        let entity_id = self.info.entity_id;
        self.send(game::id::SB_PLAYER_COMMAND, |buf| {
            varint::write_var_int(buf, entity_id)?;
            varint::write_var_int(buf, command as i32)?;
            Ok(varint::write_var_int(buf, data)?)
        });
    }

    /// `ServerboundMovePlayerPacket.Rot`.
    pub fn send_rotation(&self, yaw: f32, pitch: f32, on_ground: bool, horizontal: bool) {
        if melon_core::probe::enabled() {
            melon_core::probe::trace_io(
                true,
                "move_player_rot",
                format!("yaw={yaw:.3} pitch={pitch:.3} ground={on_ground} wall={horizontal}"),
            );
        }
        self.send(game::id::SB_MOVE_PLAYER_ROT, |buf| {
            packet::write_f32_be(buf, yaw)?;
            packet::write_f32_be(buf, pitch)?;
            buf.write_all(&[u8::from(on_ground) | (u8::from(horizontal) << 1)])?;
            Ok(())
        });
    }

    /// `ServerboundMoveVehiclePacket`: where the vehicle the player steers is.
    pub fn send_move_vehicle(&self, pos: [f64; 3], yaw: f32, pitch: f32, on_ground: bool) {
        self.send(game::id::SB_MOVE_VEHICLE, |buf| {
            for v in pos {
                buf.write_all(&v.to_be_bytes())?;
            }
            packet::write_f32_be(buf, yaw)?;
            packet::write_f32_be(buf, pitch)?;
            packet::write_bool(buf, on_ground)
        });
    }

    /// `ServerboundPaddleBoatPacket`: which paddles are in the water.
    pub fn send_paddle_boat(&self, left: bool, right: bool) {
        self.send(game::id::SB_PADDLE_BOAT, |buf| {
            packet::write_bool(buf, left)?;
            packet::write_bool(buf, right)
        });
    }

    /// `ServerboundPlayerInputPacket`.
    pub fn send_player_input(&self, input: game::PlayerInput) {
        if melon_core::probe::enabled() {
            melon_core::probe::trace_io(
                true,
                "player_input",
                format!("bits={:#04x}", input.bits()),
            );
        }
        self.send(game::id::SB_PLAYER_INPUT, |buf| {
            buf.write_all(&[input.bits()])?;
            Ok(())
        });
    }

    /// `ServerboundClientInformationPacket` in play: the options changed.
    pub fn send_client_tick_end(&self) {
        if melon_core::probe::enabled() {
            melon_core::probe::trace_io(true, "client_tick_end", "handler=end of client tick");
        }
        self.send(game::id::SB_CLIENT_TICK_END, |_| Ok(()));
    }

    pub fn send_client_information(&self, info: &ClientInfo) {
        self.send(game::id::SB_CLIENT_INFORMATION, |buf| {
            write_client_information(buf, info)
        });
    }

    /// A chat packet [`crate::play::chat::secure::SecureChat`] built.
    pub fn send_prepared(&self, (id, body): crate::play::chat::secure::Outgoing) {
        self.send(id, |buf| {
            buf.extend_from_slice(&body);
            Ok(())
        });
    }

    /// `ServerboundChatCommandPacket`: `command` without its slash.
    pub fn send_command(&self, command: &str) {
        self.send(chat::id::SB_CHAT_COMMAND, |buf| {
            chat::write_command(buf, command)
        });
    }

    /// `ServerboundCommandSuggestionPacket`.
    pub fn send_command_suggestion(&self, transaction: i32, text: &str) {
        self.send(chat::id::SB_COMMAND_SUGGESTION, |buf| {
            chat::write_suggestion_request(buf, transaction, text)
        });
    }

    /// `ServerboundChangeGameModePacket`: the game mode switcher's choice.
    pub fn send_change_game_mode(&self, mode: melon_world::game_mode::GameMode) {
        self.send(game::id::SB_CHANGE_GAME_MODE, |buf| {
            buf.write_all(&[mode.id()])?;
            Ok(())
        });
    }

    /// `ServerboundChangeDifficultyPacket`: the difficulty's id (0 peaceful .. 3 hard).
    pub fn send_change_difficulty(&self, difficulty: u8) {
        self.send(game::id::SB_CHANGE_DIFFICULTY, |buf| {
            varint::write_var_int(buf, i32::from(difficulty))?;
            Ok(())
        });
    }

    /// `ServerboundLockDifficultyPacket`.
    pub fn send_lock_difficulty(&self, locked: bool) {
        self.send(game::id::SB_LOCK_DIFFICULTY, |buf| {
            buf.write_all(&[u8::from(locked)])?;
            Ok(())
        });
    }

    /// `ServerboundPlayerAbilitiesPacket`: started or stopped flying.
    pub fn send_player_abilities(&self, flags: u8) {
        self.send(game::id::SB_PLAYER_ABILITIES, |buf| {
            buf.write_all(&[flags])?;
            Ok(())
        });
    }

    /// `ServerboundSetCreativeModeSlotPacket`.
    pub fn send_creative_slot(&self, slot: i16, stack: &pumpkin_data::item_stack::ItemStack) {
        self.send(game::id::SB_SET_CREATIVE_MODE_SLOT, |buf| {
            game::write_creative_slot(buf, slot, stack)
        });
    }

    /// `ServerboundPlayerLoadedPacket`.
    pub fn send_player_loaded(&self) {
        if melon_core::probe::enabled() {
            melon_core::probe::trace_io(
                true,
                "player_loaded",
                "handler=game-thread after LevelLoadTracker; server starts accepting moves",
            );
        }
        self.send(id::SB_PLAY_PLAYER_LOADED, |_| Ok(()));
    }

    /// `ServerboundTeleportToEntityPacket`: a spectator jumps to a player.
    pub fn send_teleport_to_entity(&self, target: uuid::Uuid) {
        self.send(game::id::SB_TELEPORT_TO_ENTITY, |buf| {
            packet::write_uuid(buf, &target)
        });
    }

    /// A new world on the same connection ([`WorldEvent::Rejoined`]).
    pub fn rejoined(&mut self, mut info: JoinInfo, events: Vec<WorldEvent>) {
        // The account stays the same over a reconfiguration.
        info.mojang_token = self.info.mojang_token.take();
        self.info = info;
        self.joining = events;
    }

    /// Writes one packet; a write that fails or times out ends the session.
    pub fn send(&self, id: i32, body: impl FnOnce(&mut Vec<u8>) -> Result<()>) {
        let mut writer = self
            .writer
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !writer.play {
            return;
        }
        melon_core::probe::trace_sent(id);
        let _ = writer.write_packet(id, body);
        if let Some(kind) = writer.failed() {
            let failure = timed_out(std::io::Error::from(kind).into());
            let _ = self.send_failed.set(failure);
            return;
        }
        self.stats.transmitted();
    }

    /// Disconnects. The server sees the connection close and saves the player.
    pub fn close(&mut self) {
        if let Some(close) = self.close.take() {
            close();
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.close();
    }
}

/// An answer the client owes the server: packet ID and body.
pub struct Reply {
    pub id: i32,
    pub body: Vec<u8>,
}

impl Reply {
    pub fn send(self, stream: &mut impl Write, compression: Option<i32>) -> Result<()> {
        write_packet(stream, compression, self.id, |buf| {
            buf.extend_from_slice(&self.body);
            Ok(())
        })
    }
}

/// What a Play packet means for the game.
pub enum Play {
    Event(WorldEvent),
    Disconnected(Component),
    Nothing,
}

/// `ClientPacketListener`'s part Melon implements, shared by the join and the session.
pub struct PlayListener {
    batches: ChunkBatchSizeCalculator,
    /// The dimension types the server registered.
    dimensions: DimensionTypes,
    /// How tall the level is whose chunks arrive.
    height: Height,
    /// Join has no game loop yet, so spawn teleports are acked here.
    ack_teleports: bool,
    /// `MELON_PACKET_DEBUG`: reports the packets nothing resolves.
    debug: super::debug::PacketDebug,
    /// The mod channels agreed on at login, whose payloads are read here.
    mod_channels: Arc<[ModChannel]>,
}

impl Default for PlayListener {
    fn default() -> Self {
        Self::new(DimensionTypes::default())
    }
}

impl PlayListener {
    #[must_use]
    pub fn new(dimensions: DimensionTypes) -> Self {
        Self {
            batches: ChunkBatchSizeCalculator::default(),
            height: Height::OVERWORLD,
            dimensions,
            ack_teleports: true,
            debug: super::debug::PacketDebug::from_env(),
            mod_channels: Arc::from([]),
        }
    }

    /// The mod channels agreed on at login.
    pub fn set_mod_channels(&mut self, channels: Arc<[ModChannel]>) {
        self.mod_channels = channels;
    }

    /// The level the login put the player in: dimension type `id`.
    pub fn enter(&mut self, id: i32) {
        self.height = self.dimensions.get(id).height;
    }

    /// Replaces the packet debugger (a replay sets its own).
    pub(crate) fn set_debug(&mut self, debug: super::debug::PacketDebug) {
        self.debug = debug;
    }

    /// Handles one Play packet: the reply to send, and what the game is told.
    ///
    /// # Errors
    ///
    /// When the packet is malformed.
    pub fn handle(&mut self, pid: i32, body: &[u8]) -> Result<(Option<Reply>, Play)> {
        self.debug.received(pid, body);
        handle_play_packet(pid, body, self)
    }
}

/// What a Play packet makes: the reply to send, and what the game is told.
type Handled = (Option<Reply>, Play);

fn handle_play_packet(pid: i32, body: &[u8], listener: &mut PlayListener) -> Result<Handled> {
    let mut r = Reader::new(body);
    if let Some(handled) = level_packet(pid, body, &mut r, listener)? {
        return Ok(handled);
    }
    if let Some(handled) = connection_packet(pid, body, &mut r, &listener.mod_channels)? {
        return Ok(handled);
    }
    Ok(match pid {
        id::CB_PLAY_KEEP_ALIVE => (
            Some(Reply {
                id: id::SB_PLAY_KEEP_ALIVE,
                body: body.to_vec(),
            }),
            Play::Nothing,
        ),
        id::CB_PLAY_PING => ping(body, listener.ack_teleports),
        id::CB_PLAY_PLAYER_POSITION => player_position(&mut r, listener.ack_teleports)?,
        game::id::CB_RESPAWN => {
            let spawn = login::read_spawn_info(&mut r)?;
            let data_to_keep = r.u8()?;
            listener.enter(spawn.dimension_id);
            let event = game::GameEvent::Respawn {
                dimension_id: spawn.dimension_id,
                dimension_name: spawn.dimension_name,
                game_mode: spawn.game_mode,
                previous_game_mode: spawn.previous_game_mode,
                keep_entity_data: data_to_keep & game::KEEP_ENTITY_DATA != 0,
                keep_attributes: data_to_keep & game::KEEP_ATTRIBUTE_MODIFIERS != 0,
            };
            (None, Play::Event(WorldEvent::Game(event)))
        }
        id::CB_PLAY_LOGIN => {
            let join = login::read_login(&mut r)?;
            listener.enter(join.dimension_id);
            let event = game::GameEvent::Login {
                entity_id: join.entity_id,
                view_distance: join.view_distance,
                show_death_screen: join.show_death_screen,
                dimension_id: join.dimension_id,
                dimension_name: join.dimension_name,
                game_mode: join.game_mode,
                previous_game_mode: join.previous_game_mode,
            };
            (None, Play::Event(WorldEvent::Game(event)))
        }
        id::CB_PLAY_DISCONNECT => (
            None,
            Play::Disconnected(Reader::new(body).component().unwrap_or_default()),
        ),
        pid if IGNORED.contains(&pid) => (None, Play::Nothing),
        _ => {
            let decoded = game::decode(pid, body);
            match &decoded {
                Ok(None) => listener.debug.unresolved(pid, body, None),
                Err(e) => listener.debug.unresolved(pid, body, Some(format!("{e:#}"))),
                Ok(Some(_)) => {}
            }
            (
                None,
                decoded?.map_or(Play::Nothing, |e| Play::Event(WorldEvent::Game(e))),
            )
        }
    })
}

/// The chunk packets: `None` when `pid` isn't one of them.
fn level_packet(
    pid: i32,
    body: &[u8],
    r: &mut Reader<'_>,
    listener: &mut PlayListener,
) -> Result<Option<Handled>> {
    let batches = &mut listener.batches;
    Ok(Some(match pid {
        id::CB_PLAY_CHUNK_BATCH_START => {
            batches.on_batch_start();
            (None, Play::Nothing)
        }
        id::CB_PLAY_CHUNK_BATCH_FINISHED => {
            batches.on_batch_finished(r.var_int()?);
            let mut reply = Vec::new();
            packet::write_f32_be(&mut reply, batches.desired_chunks_per_tick())?;
            (
                Some(Reply {
                    id: id::SB_PLAY_CHUNK_BATCH_RECEIVED,
                    body: reply,
                }),
                Play::Nothing,
            )
        }
        id::CB_PLAY_LEVEL_CHUNK_WITH_LIGHT => (
            None,
            Play::Event(WorldEvent::ChunkLoaded(chunk::decode(
                body,
                listener.height,
            )?)),
        ),
        id::CB_PLAY_LIGHT_UPDATE => {
            let x = r.var_int()?;
            let z = r.var_int()?;
            let update = chunk::decode_light(r)?;
            (None, Play::Event(WorldEvent::LightUpdated { x, z, update }))
        }
        id::CB_PLAY_CHUNKS_BIOMES => {
            let columns = chunk::decode_biomes(body, listener.height)?;
            (None, Play::Event(WorldEvent::BiomesChanged(columns)))
        }
        id::CB_PLAY_FORGET_LEVEL_CHUNK => {
            let key = r.i64_be()?;
            let event = WorldEvent::ChunkUnloaded(key.wrapping_as::<i32>(), (key >> 32) as i32);
            (None, Play::Event(event))
        }
        _ => return Ok(None),
    }))
}

/// Packs, dialogs, links, tags, payloads and cookies: `None` when `pid` isn't one of them.
fn connection_packet(
    pid: i32,
    body: &[u8],
    r: &mut Reader<'_>,
    mod_channels: &[ModChannel],
) -> Result<Option<Handled>> {
    Ok(Some(match pid {
        id::CB_PLAY_RESOURCE_PACK_PUSH => {
            login::read_pack_push(body)?;
            (None, Play::Nothing)
        }
        id::CB_PLAY_RESOURCE_PACK_POP => {
            login::read_pack_pop(body)?;
            (None, Play::Nothing)
        }
        pid if pid == cb::POST_EFFECTS.0 => (
            None,
            Play::Event(WorldEvent::PostEffects(read_post_effects(body)?)),
        ),
        pid if pid == cb::SHOW_DIALOG.0 => {
            crate::dialog::connection::read_show(body, true)?;
            (None, Play::Nothing)
        }
        pid if pid == cb::CLEAR_DIALOG.0 => {
            crate::dialog::connection::clear();
            (None, Play::Nothing)
        }
        pid if pid == cb::SERVER_LINKS.0 => {
            crate::dialog::connection::read_links(body)?;
            (None, Play::Nothing)
        }
        pid if pid == cb::UPDATE_TAGS.0 => {
            crate::dialog::connection::read_tags(body)?;
            (None, Play::Nothing)
        }
        pid if pid == cb::CUSTOM_PAYLOAD.0 => (None, read_custom_payload(r, mod_channels)?),
        pid if pid == cb::COOKIE_REQUEST.0 => (Some(cookie_response(r)?), Play::Nothing),
        _ => return Ok(None),
    }))
}

/// `ClientboundPingPacket`: answered here while joining, else by the game thread.
fn ping(body: &[u8], answer_here: bool) -> Handled {
    let ping_id = i32::from_be_bytes(body.try_into().unwrap_or([0; 4]));
    if melon_core::probe::enabled() {
        let handler = if answer_here {
            "net-thread pong (join, no game loop)"
        } else {
            "queued for game-thread pong"
        };
        melon_core::probe::trace_io(false, "ping", format!("id={ping_id} handler={handler}"));
    }
    if answer_here {
        (
            Some(Reply {
                id: id::SB_PLAY_PONG,
                body: body.to_vec(),
            }),
            Play::Nothing,
        )
    } else {
        (None, Play::Event(WorldEvent::Ping(ping_id)))
    }
}

/// `ClientboundPlayerPositionPacket`: accepted here while joining, else by the game thread.
fn player_position(r: &mut Reader<'_>, accept_here: bool) -> Result<Handled> {
    let mut teleport = read_player_position(r)?;
    teleport.acked = accept_here;
    if melon_core::probe::enabled() {
        let handler = if accept_here {
            "net-thread accept (join)"
        } else {
            "queued for game-thread apply+accept"
        };
        melon_core::probe::trace_io(
            false,
            "player_position",
            format!(
                "id={} pos=({:.5},{:.5},{:.5}) delta={:?} yaw={} pitch={} {} handler={handler}",
                teleport.id,
                teleport.pos.0,
                teleport.pos.1,
                teleport.pos.2,
                teleport.delta,
                teleport.yaw,
                teleport.pitch,
                melon_core::probe::relative_flags(teleport.relative),
            ),
        );
    }
    let reply = if accept_here {
        Some(confirm_teleport(
            teleport.id,
            teleport.pos,
            teleport.yaw,
            teleport.pitch,
        )?)
    } else {
        None
    };
    Ok((reply, Play::Event(WorldEvent::Teleport(teleport))))
}

/// The session's packet loop.
pub(super) fn read_loop(
    reader: &mut ReadHalf,
    listener: &mut PlayListener,
    writer: &login::SharedWriter,
    events: &Outbox,
    stats: &NetStats,
    uuid: uuid::Uuid,
) -> Result<Component> {
    // `PacketBundlePacker`: the open bundle's events and its packet count.
    let mut bundle: Option<(Vec<WorldEvent>, usize)> = None;
    loop {
        let (pid, body) = reader.read_packet().map_err(timed_out)?;
        if pid == cb::BUNDLE_DELIMITER.0 {
            let Some((bundled, _)) = bundle.take() else {
                bundle = Some((Vec::new(), 0));
                continue;
            };
            if events.send(Ok(Incoming::Bundle(bundled))).is_err() {
                return Ok("left the world".into());
            }
            continue;
        }
        if let Some((_, packets)) = &mut bundle {
            *packets += 1;
            anyhow::ensure!(
                *packets <= BUNDLE_SIZE_LIMIT,
                "Too many packets in a bundle"
            );
        }
        if pid == id::CB_PLAY_START_CONFIGURATION {
            let rejoined = reconfigure(reader, listener, writer, events, uuid)?;
            if events.send(Ok(Incoming::One(rejoined))).is_err() {
                return Ok("left the world".into());
            }
            continue;
        }
        let started = std::time::Instant::now();
        let (reply, play) = listener.handle(pid, &body)?;
        stats.packet(
            pid,
            body.len(),
            started.elapsed().as_nanos().wrapping_as::<u64>(),
        );
        stats.set_nanos_per_chunk(listener.batches.nanos_per_chunk());
        if let Some(reply) = reply {
            let mut writer = writer
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let compression = writer.compression();
            reply.send(&mut *writer, compression).map_err(timed_out)?;
        }
        let event = match play {
            Play::Event(event) => event,
            Play::Disconnected(reason) => {
                return Ok(reason);
            }
            Play::Nothing => continue,
        };
        stats.sent(matches!(event, WorldEvent::ChunkLoaded(_)));
        if let Some((bundled, _)) = &mut bundle {
            bundled.push(event);
            continue;
        }
        if events.send(Ok(Incoming::One(event))).is_err() {
            return Ok("left the world".into());
        }
    }
}

/// `ClientPacketListener.handleConfigurationStart`.
fn reconfigure(
    reader: &mut ReadHalf,
    listener: &mut PlayListener,
    writer: &login::SharedWriter,
    events: &Outbox,
    uuid: uuid::Uuid,
) -> Result<WorldEvent> {
    {
        let mut writer = writer
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        writer.write_packet(id::SB_PLAY_CONFIGURATION_ACKNOWLEDGED, |_| Ok(()))?;
        writer.play = false;
    }
    let _ = events.send(Ok(Incoming::One(WorldEvent::Reconfiguring)));
    let (chat_types, registries, world, commands) = login::configure_loop(reader, writer)
        .map_err(|e| login::failed_after_login(&timed_out(e), login::Phase::Configuration))?;
    let debug = std::mem::take(&mut listener.debug);
    let mod_channels = Arc::clone(&listener.mod_channels);
    *listener = PlayListener::new(world.dimension_types.clone());
    listener.debug = debug;
    listener.mod_channels = mod_channels;
    let (mut info, joined) = login::play(reader, writer, listener).map_err(timed_out)?;
    listener.ack_teleports = false;
    info.chat_types = chat_types;
    info.registries = registries;
    info.dimension_types = world.dimension_types;
    info.damage_effects = world.damage_effects;
    info.biomes = world.biomes;
    info.commands = commands;
    info.uuid = uuid;
    Ok(WorldEvent::Rejoined(Box::new(info), joined))
}

/// What a read or write that waited longer than the socket's timeout turns into.
fn timed_out(e: anyhow::Error) -> anyhow::Error {
    let timeout = e.chain().any(|cause| {
        cause.downcast_ref::<std::io::Error>().is_some_and(|io| {
            matches!(
                io.kind(),
                std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
            )
        })
    });
    if timeout {
        login::Disconnected(Component::translatable(TIMEOUT_REASON, Vec::new())).into()
    } else {
        e
    }
}

/// The end reason of a connection that timed out.
const TIMEOUT_REASON: &str = "disconnect.timeout";

/// `ClientboundPlayerPositionPacket`.
pub(super) fn read_player_position(r: &mut Reader) -> Result<Teleport> {
    let id = r.var_int()?;
    let [x, y, z] = r.vec3_f64()?;
    let delta = r.vec3_f64()?;
    let yaw = r.f32_be()?;
    let pitch = r.f32_be()?;
    let relative = r.i32_be()?;
    Ok(Teleport {
        id,
        pos: (x, y, z),
        delta,
        yaw,
        pitch,
        relative,
        acked: false,
    })
}

/// 26.3 `ServerboundAcceptTeleportationPacket`.
pub(super) fn confirm_teleport(
    teleport_id: i32,
    pos: (f64, f64, f64),
    yaw: f32,
    pitch: f32,
) -> Result<Reply> {
    let mut buf = Vec::new();
    write_accept_teleport(&mut buf, teleport_id, pos, yaw, pitch)?;
    Ok(Reply {
        id: id::SB_PLAY_CONFIRM_TELEPORT,
        body: buf,
    })
}

fn write_accept_teleport(
    buf: &mut Vec<u8>,
    teleport_id: i32,
    pos: (f64, f64, f64),
    yaw: f32,
    pitch: f32,
) -> Result<()> {
    varint::write_var_int(buf, teleport_id)?;
    for v in [pos.0, pos.1, pos.2] {
        buf.write_all(&v.to_be_bytes())?;
    }
    packet::write_f32_be(buf, yaw)?;
    packet::write_f32_be(buf, pitch)?;
    Ok(())
}

/// `ClientboundCustomPayloadPacket`: Melon's channels and the mods' agreed
/// ones; a broken payload is dropped like an unknown channel.
fn read_custom_payload(r: &mut Reader, mod_channels: &[ModChannel]) -> Result<Play> {
    use pumpkin_mod::proto::movement::{CHANNEL, MovementPayload};
    let channel = r.string()?;
    if let Some(read) = super::mod_channels::read(mod_channels, &channel, r.remaining()) {
        return Ok(match read {
            Ok(packet) => Play::Event(WorldEvent::ModPacket { channel, packet }),
            Err(e) => {
                melon_base::warn!("Mod channel {channel}: dropped a payload: {e}");
                Play::Nothing
            }
        });
    }
    Ok(match channel.as_str() {
        CHANNEL => MovementPayload::decode(r.remaining()).map_or(Play::Nothing, |payload| {
            Play::Event(WorldEvent::Movement(payload))
        }),
        melon_world::look::server::CHANNEL => Play::Event(WorldEvent::Look(r.remaining().to_vec())),
        "minecraft:register" => Play::Event(WorldEvent::ServerChannels(
            String::from_utf8_lossy(r.remaining())
                .split('\0')
                .filter(|channel| !channel.is_empty())
                .map(str::to_owned)
                .collect(),
        )),
        _ => Play::Nothing,
    })
}

/// `ClientCommonPacketListenerImpl.handleRequestCookie`, with no payload: Melon stores no cookies.
fn cookie_response(r: &mut Reader) -> Result<Reply> {
    let key = r.string()?;
    let mut body = Vec::new();
    packet::write_string(&mut body, &key)?;
    packet::write_bool(&mut body, false)?;
    Ok(Reply {
        id: pumpkin_data::packet::serverbound::play::COOKIE_RESPONSE.0,
        body,
    })
}

/// The server's `melon:swap` ([`pumpkin_mod::proto::swap`]).
pub const SWAP_CHANNEL: &str = pumpkin_mod::proto::swap::CHANNEL;

/// The body of `ServerboundUseItemOnPacket`.
fn write_use_item_on(
    buf: &mut Vec<u8>,
    hand: Hand,
    pos: [i32; 3],
    face: u8,
    cursor: [f32; 3],
    inside: bool,
    sequence: i32,
) -> Result<()> {
    varint::write_var_int(buf, hand.id())?;
    buf.write_all(&packet::pack_block_pos(pos).to_be_bytes())?;
    varint::write_var_int(buf, i32::from(face))?;
    packet::write_f32_be(buf, cursor[0])?;
    packet::write_f32_be(buf, cursor[1])?;
    packet::write_f32_be(buf, cursor[2])?;
    packet::write_bool(buf, inside)?;
    packet::write_bool(buf, false)?;
    Ok(varint::write_var_int(buf, sequence)?)
}

/// Packets Melon knows and has no use for.
const IGNORED: [i32; 3] = [cb::BUNDLE_DELIMITER.0, cb::STOP_SOUND.0, cb::SERVER_DATA.0];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn post_effects_are_identifiers_with_minecraft_as_default() {
        let mut body = Vec::new();
        varint::write_var_int(&mut body, 2).unwrap();
        packet::write_string(&mut body, "creeper").unwrap();
        packet::write_string(&mut body, "lumiere:fx/portal").unwrap();
        assert_eq!(
            read_post_effects(&body).unwrap(),
            ["minecraft:creeper", "lumiere:fx/portal"]
        );
        let mut bad = Vec::new();
        varint::write_var_int(&mut bad, 1).unwrap();
        packet::write_string(&mut bad, "Not Valid").unwrap();
        assert!(read_post_effects(&bad).is_err());
    }

    #[test]
    fn a_read_that_waited_too_long_is_a_timeout() {
        let wait = std::io::Error::from(std::io::ErrorKind::WouldBlock);
        let e = timed_out(anyhow::Error::new(wait).context("packet length"));
        assert_eq!(e.to_string(), TIMEOUT_REASON);
        let other = timed_out(anyhow::anyhow!("implausible packet length 9"));
        assert_ne!(other.to_string(), TIMEOUT_REASON);
    }

    #[test]
    fn a_ping_is_answered_with_the_same_number() {
        let mut listener = PlayListener::default();
        let (reply, play) = listener
            .handle(id::CB_PLAY_PING, &7_i32.to_be_bytes())
            .unwrap();
        let reply = reply.expect("a pong");
        assert_eq!(reply.id, id::SB_PLAY_PONG);
        assert_eq!(reply.body, 7_i32.to_be_bytes());
        assert!(matches!(play, Play::Nothing));
    }

    #[test]
    fn a_play_cookie_request_is_answered_without_a_cookie() {
        let mut listener = PlayListener {
            ack_teleports: false,
            ..PlayListener::default()
        };
        let mut body = Vec::new();
        packet::write_string(&mut body, "minecraft:token").unwrap();
        let (reply, play) = listener.handle(cb::COOKIE_REQUEST.0, &body).unwrap();
        let reply = reply.expect("a cookie response");
        assert_eq!(
            reply.id,
            pumpkin_data::packet::serverbound::play::COOKIE_RESPONSE.0
        );
        body.push(0);
        assert_eq!(reply.body, body);
        assert!(matches!(play, Play::Nothing));
    }

    #[test]
    fn a_payload_on_an_agreed_mod_channel_is_a_mod_packet() {
        use crate::play::mod_channels::tests::{echo, pong};
        let echo = echo();
        let data = pumpkin_mod::channel::encode(
            &echo.spec,
            &pong("hello"),
            echo.features,
            pumpkin_mod::channel::Sender::Server,
        )
        .unwrap();
        let mut listener = PlayListener::default();
        let payload = |channel: &str| {
            let mut body = Vec::new();
            packet::write_string(&mut body, channel).unwrap();
            body.extend_from_slice(&data);
            body
        };
        // Not agreed on: nothing.
        let (_, play) = listener
            .handle(cb::CUSTOM_PAYLOAD.0, &payload("net_test:echo"))
            .unwrap();
        assert!(matches!(play, Play::Nothing));
        listener.set_mod_channels(Arc::from([echo]));
        let (reply, play) = listener
            .handle(cb::CUSTOM_PAYLOAD.0, &payload("net_test:echo"))
            .unwrap();
        assert!(reply.is_none());
        let Play::Event(WorldEvent::ModPacket { channel, packet }) = play else {
            panic!("not a mod packet");
        };
        assert_eq!(channel, "net_test:echo");
        assert_eq!(packet, pong("hello"));
        // A payload that does not read is dropped, the connection stays.
        let mut broken = Vec::new();
        packet::write_string(&mut broken, "net_test:echo").unwrap();
        broken.push(0xFF);
        let (_, play) = listener.handle(cb::CUSTOM_PAYLOAD.0, &broken).unwrap();
        assert!(matches!(play, Play::Nothing));
    }

    #[test]
    fn a_play_ping_waits_for_the_game_loop() {
        let mut listener = PlayListener {
            ack_teleports: false,
            ..PlayListener::default()
        };
        let (reply, play) = listener
            .handle(id::CB_PLAY_PING, &7_i32.to_be_bytes())
            .unwrap();
        assert!(reply.is_none());
        assert!(matches!(play, Play::Event(WorldEvent::Ping(7))));
    }

    #[test]
    fn a_play_teleport_is_confirmed_after_it_is_applied() {
        let mut listener = PlayListener {
            ack_teleports: false,
            ..PlayListener::default()
        };
        let mut body = Vec::new();
        varint::write_var_int(&mut body, 3).unwrap();
        for v in [8.5_f64, 64.0, -12.25] {
            body.extend_from_slice(&v.to_be_bytes());
        }
        for v in [0.0_f64, 0.0, 0.0] {
            body.extend_from_slice(&v.to_be_bytes());
        }
        body.extend_from_slice(&0.0_f32.to_be_bytes());
        body.extend_from_slice(&0.0_f32.to_be_bytes());
        body.extend_from_slice(&0_i32.to_be_bytes());
        let (reply, play) = listener.handle(id::CB_PLAY_PLAYER_POSITION, &body).unwrap();
        assert!(reply.is_none());
        let Play::Event(WorldEvent::Teleport(teleport)) = play else {
            panic!("queued teleport");
        };
        assert_eq!(teleport.id, 3);
        assert!(!teleport.acked);
    }

    #[test]
    fn accept_teleportation_echoes_the_id_and_resolved_feet() {
        let reply = confirm_teleport(3, (10.0, 64.0, -3.5), 90.0, 15.0).unwrap();
        assert_eq!(reply.id, id::SB_PLAY_CONFIRM_TELEPORT);
        let mut r = Reader::new(&reply.body);
        assert_eq!(r.var_int().unwrap(), 3);
        assert_eq!(r.vec3_f64().unwrap(), [10.0, 64.0, -3.5]);
        assert_eq!(r.f32_be().unwrap(), 90.0);
        assert_eq!(r.f32_be().unwrap(), 15.0);
        assert_eq!(*r.remaining(), [] as [u8; 0]);
    }

    #[test]
    fn player_position_starts_with_the_teleport_id() {
        let mut body = Vec::new();
        varint::write_var_int(&mut body, 3).unwrap();
        for v in [8.5_f64, 64.0, -12.25] {
            body.extend_from_slice(&v.to_be_bytes());
        }
        for v in [0.0_f64, 0.0, 0.0] {
            body.extend_from_slice(&v.to_be_bytes());
        }
        body.extend_from_slice(&0.0_f32.to_be_bytes());
        body.extend_from_slice(&0.0_f32.to_be_bytes());
        body.extend_from_slice(&0_i32.to_be_bytes());
        let teleport = read_player_position(&mut Reader::new(&body)).unwrap();
        assert_eq!(teleport.id, 3);
        assert_eq!(teleport.pos, (8.5, 64.0, -12.25));
        assert!(!teleport.acked);
    }
}
