//! Joining a server.

use super::client_info::write_client_information;
use super::intention::{self, Intent};
use super::transfer::{Cookies, TransferRequest, Transferred};
use super::world_registries::WorldRegistries;
use super::{ClientInfo, Disconnected, Identity, Phase, failed_after_login};
use crate::play::chat::commands::CommandTree;
use crate::play::chat::{self, command_suggestions};
use crate::play::{Play, PlayListener};
use crate::{PROTOCOL_VERSION, Session, Stream, WorldEvent};
use anyhow::{Context, Result, bail};
use melon_base::util::crypto::cipher::StreamKeys;
use melon_base::util::crypto::key_exchange::{ClientKeyExchange, SessionCommonInfo};
use melon_protocol::connection::{Connection, ReadHalf, WriteHalf};
use melon_protocol::packet::Reader;
use melon_protocol::{id, packet, varint};
use melon_world::biome::Biomes;
use melon_world::dimension::DimensionTypes;
use melon_world::game_mode::GameMode;
use pumpkin_data::packet::CURRENT_MC_VERSION;
use pumpkin_data::packet::clientbound::{config, login as login_cb};
use pumpkin_data::packet::serverbound::{config as config_sb, login as login_sb};
use pumpkin_mod::channel::Agreed;
use pumpkin_mod::proto::mods::{self, Hello, ModEntry};
use pumpkin_protocol::java::client::login::{
    CEncryptionRequest, FLAG_COMPRESSION, FLAG_ENCRYPTION,
};
use pumpkin_protocol::java::server::config::{MOD_LIST_CHANNEL, ModListPayload};
use pumpkin_protocol::java::server::login::SEncryptionResponse;
use pumpkin_protocol::{ClientPacket as _, ServerPacket as _};
use pumpkin_util::identifier::Identifier;
use std::collections::BTreeMap;
use std::io::Write;
use std::net::{Shutdown, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The send side of a joined connection, shared with whatever answers the server.
pub type SharedWriter = Arc<Mutex<WriteHalf>>;

fn lock(writer: &Mutex<WriteHalf>) -> std::sync::MutexGuard<'_, WriteHalf> {
    writer
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// What the server's Play-phase `Login` packet says about the world and the player.
pub struct JoinInfo {
    pub entity_id: i32,
    /// This player's profile id, as logged in.
    pub uuid: uuid::Uuid,
    /// Hardcore hearts, and no respawning.
    pub hardcore: bool,
    /// `showDeathScreen`: off with `immediate_respawn`, dying respawns at once.
    pub show_death_screen: bool,
    pub dimension_id: i32,
    /// `Level.dimension().identifier()`, e.g.
    pub dimension_name: String,
    pub game_mode: GameMode,
    /// The mode before the current one, if any.
    pub previous_game_mode: Option<GameMode>,
    pub is_flat: bool,
    /// `chunkRadius`: the server's view distance.
    pub view_distance: i32,
    /// What the login packet says about accounts and chat.
    pub server: melon_core::bits::Bits<ServerFlag>,
    /// `minecraft:chat_type`, from the configuration phase.
    pub chat_types: chat::ChatTypes,
    /// Every registry's ids, from the configuration phase.
    pub registries: command_suggestions::Registries,
    /// The dimension types, by the index `dimension_id` is.
    pub dimension_types: DimensionTypes,
    /// The biomes, by the index chunks name them with.
    pub biomes: Biomes,
    /// The damage types' `effects`, by the id a damage event names.
    pub damage_effects: Arc<[String]>,
    /// The server's dimensions (`ClientPacketListener.levels`), for completing commands.
    pub levels: Vec<String>,
    /// [`Identity::mojang_token`], for the chat key pair. Never logged.
    pub mojang_token: Option<String>,
    /// The command tree the configuration phase sent (26.4 sends
    /// `commands` there too); `None` keeps the one the world had.
    pub commands: Option<CommandTree>,
}

melon_core::bits! {
    /// The login packet's server switches.
    pub enum ServerFlag {
        /// `onlineMode`: the server checks accounts with Mojang.
        OnlineMode,
        /// `enforcesSecureChat`: unsigned chat is refused.
        EnforcesSecureChat,
    }
}

impl std::fmt::Debug for JoinInfo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        writeln!(f, "JoinInfo {{")?;
        writeln!(f, "  entity_id: {}", self.entity_id)?;
        writeln!(f, "  dimension_id: {}", self.dimension_id)?;
        writeln!(f, "  dimension_name: {}", self.dimension_name)?;
        writeln!(f, "  game_mode: {:?}", self.game_mode)?;
        writeln!(f, "  is_flat: {}", self.is_flat)?;
        write!(f, "}}")
    }
}

/// Connects to `addr` (`host:port`) and runs Handshake -> Login ->
///
/// # Errors
///
/// When the address doesn't resolve or connect, or the login fails.
pub fn connect_and_join(
    addr: &str,
    identity: &Identity,
    client: &ClientInfo,
) -> Result<(JoinInfo, Vec<WorldEvent>)> {
    let (stream, host, port) = connect_tcp(&Destination::parse(addr)?)?;
    let opening = Opening::login(host, port, Auth::Required);
    let (_reader, _writer, _listener, info, events) =
        join_over(Connection::new(stream), opening, identity, client)?;
    Ok((info, events))
}

/// Joins the server at `addr` (`host:port`) and keeps the connection alive.
///
/// # Errors
///
/// When the address doesn't resolve or connect, or the login fails.
pub fn join_server(addr: &str, identity: &Identity, client: &ClientInfo) -> Result<Session> {
    let to = Destination::parse(addr)?;
    join_tcp(&to, identity, client, |host, port| {
        Opening::login(host, port, Auth::Required)
    })
}

/// Joins a world opened to LAN at `addr`. Like vanilla for `ServerData.isLan()`, a failed
/// `joinServer` only warns: the host checks the account, and may let the player in anyway.
///
/// # Errors
///
/// When the address doesn't resolve or connect, or the login fails.
pub fn join_lan_server(addr: &str, identity: &Identity, client: &ClientInfo) -> Result<Session> {
    let to = Destination::parse(addr)?;
    join_tcp(&to, identity, client, |host, port| {
        Opening::login(host, port, Auth::Lan)
    })
}

/// Joins the server another one sent the player to, with the cookies stored so far. `auth` is
/// the first server's: vanilla keeps its `ServerData` over transfers.
///
/// # Errors
///
/// When the address doesn't resolve or connect, or the login fails, as on a server that takes
/// no transfers.
pub fn join_transfer(
    request: TransferRequest,
    auth: Auth,
    identity: &Identity,
    client: &ClientInfo,
) -> Result<Session> {
    let TransferRequest {
        host,
        port,
        properties,
        cookies,
    } = request;
    let (host, port) =
        super::resolver::from_parts(&host, port).ok_or(crate::status::CannotResolve)?;
    let to = Destination {
        host,
        port,
        properties,
    };
    join_tcp(&to, identity, client, |host, port| Opening {
        host,
        port,
        intent: Intent::Transfer,
        auth,
        cookies,
    })
}

/// Whether a failed session check ends the login.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Auth {
    /// Any server but a LAN world: a failed `joinServer` ends the login.
    Required,
    /// A LAN world: a failed `joinServer` is logged and the login goes on.
    Lan,
}

/// Where a connection goes, before the name is resolved (`ServerAddress`).
struct Destination<'a> {
    host: &'a str,
    port: u16,
    /// What the server reads behind its host name.
    properties: BTreeMap<String, String>,
}

impl<'a> Destination<'a> {
    /// `host:port` ([`parse_address`](super::resolver::parse_address)).
    fn parse(addr: &'a str) -> Result<Self> {
        let (host, port) =
            super::resolver::parse_address(addr).ok_or(crate::status::CannotResolve)?;
        Ok(Self {
            host,
            port,
            properties: BTreeMap::new(),
        })
    }
}

/// How the client introduces itself, and what it brings along.
pub(super) struct Opening {
    /// The server's host name with the properties behind it.
    pub(super) host: String,
    pub(super) port: u16,
    pub(super) intent: Intent,
    pub(super) auth: Auth,
    pub(super) cookies: Cookies,
}

impl Opening {
    /// A server the player chose: no cookies yet.
    fn login(host: String, port: u16, auth: Auth) -> Self {
        Self {
            host,
            port,
            intent: Intent::Login,
            auth,
            cookies: Cookies::default(),
        }
    }
}

/// Connects to `to` and joins with the `opening` made of the host name and port to state.
fn join_tcp(
    to: &Destination<'_>,
    identity: &Identity,
    client: &ClientInfo,
    opening: impl FnOnce(String, u16) -> Opening,
) -> Result<Session> {
    let (stream, host, port) = connect_tcp(to)?;
    let control = stream.try_clone().context("cloning the socket")?;
    let pack_close = stream.try_clone().context("cloning the socket")?;
    melon_assets::assets::packs::server::attach(
        Arc::new(|_, _| {}),
        Some(Box::new(move || {
            let _ = pack_close.shutdown(Shutdown::Both);
        })),
    );
    let joined = join_over(
        Connection::new(stream),
        opening(host, port),
        identity,
        client,
    );
    if joined.is_err()
        && let Err(e) = control.shutdown(Shutdown::Both)
        && e.kind() != std::io::ErrorKind::NotConnected
    {
        // Dropping the connection isn't enough: the packs and dialogs may still hold its end.
        melon_base::warn!("Closing the connection to {}: {e}", to.host);
    }
    let (reader, writer, listener, info, events) = joined?;
    Session::start(
        reader,
        writer,
        listener,
        info,
        events,
        Box::new(move || {
            let _ = control.shutdown(Shutdown::Both);
        }),
    )
}

/// How long a send may wait on a server that stopped reading before the session ends.
const WRITE_TIMEOUT: Duration = Duration::from_secs(10);

/// `to` resolved and connected, with the host name and port the handshake states.
fn connect_tcp(to: &Destination<'_>) -> Result<(TcpStream, String, u16)> {
    let resolved = super::resolver::resolve(to.host, to.port)?;
    let mut failure = None;
    let stream = resolved
        .addrs
        .iter()
        .find_map(|target| {
            TcpStream::connect_timeout(target, Duration::from_secs(10))
                .map_err(|e| failure = Some(e))
                .ok()
        })
        .ok_or_else(|| match failure {
            Some(e) => anyhow::Error::from(super::disconnect::ConnectFailed(e)),
            None => crate::status::CannotResolve.into(),
        })
        .with_context(|| format!("connecting to {}:{}", to.host, to.port))?;
    stream.set_nodelay(true).ok();
    stream.set_read_timeout(Some(Duration::from_secs(30)))?;
    stream.set_write_timeout(Some(WRITE_TIMEOUT))?;
    let host = intention::host_with_properties(
        (to.host, to.port),
        (&resolved.host, resolved.port),
        to.properties.clone(),
    );
    Ok((stream, host, resolved.port))
}

/// Joins over an already open `stream`, such as the pipe to the integrated server.
///
/// # Errors
///
/// When the stream fails or the server refuses the login.
pub fn join_stream(
    stream: impl Stream + 'static,
    identity: &Identity,
    client: &ClientInfo,
    close: Box<dyn FnOnce() + Send>,
) -> Result<Session> {
    let (reader, writer, listener, info, events) = join_over(
        Connection::new(stream),
        Opening::login("localhost".to_owned(), 25565, Auth::Required),
        identity,
        client,
    )?;
    Session::start(reader, writer, listener, info, events, close)
}

pub(super) fn join_over(
    mut conn: Connection,
    opening: Opening,
    identity: &Identity,
    client: &ClientInfo,
) -> Result<(
    ReadHalf,
    SharedWriter,
    PlayListener,
    JoinInfo,
    Vec<WorldEvent>,
)> {
    let Opening {
        host,
        port,
        intent,
        auth,
        mut cookies,
    } = opening;
    conn.write_packet(id::HANDSHAKE_INTENTION, |buf| {
        intention::write(buf, &host, port, intent)
    })?;
    let channels = login(&mut conn, identity, auth, &cookies)?;
    let mod_channels = crate::play::mod_channels::agreed(channels);
    let (mut reader, writer) = conn.into_split().context("splitting the connection")?;
    let writer: SharedWriter = Arc::new(Mutex::new(writer));
    melon_assets::assets::packs::server::set_responder(pack_responder(&writer));
    crate::dialog::connection::start(custom_action_sender(&writer));
    let (chat_types, registries, world, commands) =
        configure(&mut reader, &writer, client, &mut cookies)
            .map_err(|e| failed_after_login(e, Phase::Configuration))?;
    let mut listener = PlayListener::new(world.dimension_types.clone());
    listener.set_mod_channels(mod_channels);
    listener.set_cookies(cookies);
    let (mut info, events) = play(&mut reader, &writer, &mut listener)
        .map_err(|e| failed_after_login(e, Phase::Play))?;
    info.chat_types = chat_types;
    info.registries = registries;
    info.dimension_types = world.dimension_types;
    info.damage_effects = world.damage_effects;
    info.biomes = world.biomes;
    info.commands = commands;
    info.uuid = identity.uuid();
    info.mojang_token = identity.mojang_token().map(str::to_owned);
    Ok((reader, writer, listener, info, events))
}

/// Sends a resource pack's status (`ServerboundResourcePackPacket`) to the server.
fn pack_responder(writer: &SharedWriter) -> melon_assets::assets::packs::server::Responder {
    let writer = Arc::clone(writer);
    Arc::new(move |pack, status| {
        let mut writer = lock(&writer);
        let pid = if writer.play {
            id::SB_PLAY_RESOURCE_PACK
        } else {
            id::SB_CONFIG_RESOURCE_PACK
        };
        let _ = writer.write_packet(pid, |buf| {
            packet::write_uuid(buf, &pack)?;
            varint::write_var_int(buf, status as i32)?;
            Ok(())
        });
    })
}

/// Sends `ServerboundCustomClickActionPacket` in the phase the connection
/// is in, for a dialog's or a chat link's custom action.
fn custom_action_sender(writer: &SharedWriter) -> crate::dialog::connection::Sender {
    let writer = Arc::clone(writer);
    Arc::new(move |action, payload| {
        let mut writer = lock(&writer);
        let pid = if writer.play {
            pumpkin_data::packet::serverbound::play::CUSTOM_CLICK_ACTION.0
        } else {
            pumpkin_data::packet::serverbound::config::CUSTOM_CLICK_ACTION.0
        };
        let sent = writer.write_packet(pid, |buf| {
            packet::write_string(buf, action)?;
            crate::dialog::action::write_payload(buf, payload)
                .ok_or_else(|| anyhow::anyhow!("payload too large"))
        });
        if let Err(e) = sent {
            melon_base::warn!("Custom action {action} not sent: {e:#}");
        }
    })
}

/// `ClientboundResourcePackPushPacket`, handed to the pack manager.
///
/// # Errors
///
/// When the body is malformed.
pub fn read_pack_push(body: &[u8]) -> Result<()> {
    let mut r = Reader::new(body);
    let pack = r.uuid()?;
    let url = r.string()?;
    let hash = r.string_max(40)?;
    let required = r.bool()?;
    let prompt = if r.bool()? {
        Some(r.component()?)
    } else {
        None
    };
    melon_assets::assets::packs::server::push(pack, url, &hash, required, prompt);
    Ok(())
}

/// `ClientboundResourcePackPopPacket`: one pack, or all.
///
/// # Errors
///
/// When the body is malformed.
pub fn read_pack_pop(body: &[u8]) -> Result<()> {
    let mut r = Reader::new(body);
    let pack = if r.bool()? { Some(r.uuid()?) } else { None };
    melon_assets::assets::packs::server::pop(pack);
    Ok(())
}

/// Logs in; the mod channels the `melon:mods` check agreed on.
pub(super) fn login(
    conn: &mut Connection,
    identity: &Identity,
    auth: Auth,
    cookies: &Cookies,
) -> Result<Vec<Agreed>> {
    let uuid = identity.uuid();
    let mut asked = false;
    let mut channels = Vec::new();
    let mut pending = PendingOptions::default();
    let mut exchanged = false;
    conn.write_packet(id::SB_LOGIN_HELLO, |buf| {
        packet::write_string(buf, identity.username())?;
        packet::write_uuid(buf, &uuid)
    })?;

    let options = loop {
        let (pid, body) = conn.read_packet()?;
        let mut r = Reader::new(&body);
        match pid {
            id::CB_LOGIN_DISCONNECT => {
                return Err(Disconnected::login(&mut r).into());
            }
            id::CB_LOGIN_ENCRYPTION_REQUEST => {
                if std::mem::replace(&mut exchanged, true) {
                    bail!("the server sent its key twice");
                }
                pending.keys = Some(handle_key(conn, &mut r, identity, auth)?);
            }
            id::CB_LOGIN_APPLY_OPTIONS => {
                pending.apply(conn, r.u8()?, id::SB_LOGIN_OPTIONS_APPLIED)?;
            }
            id::CB_LOGIN_COMPRESSION => pending.compression_threshold = r.var_int()?,
            id::CB_LOGIN_SUCCESS => break read_login_finished(&mut r)?,
            // `handleCustomQuery`: only the mod check is understood.
            pid if pid == login_cb::CUSTOM_QUERY.0 => {
                let transaction = r.var_int()?;
                let (answer, checked) = if r.string()? == mods::CHANNEL {
                    asked = true;
                    let (answer, checked) = answer_mods_query(r.remaining());
                    (Some(answer), checked)
                } else {
                    (None, Ok(Vec::new()))
                };
                conn.write_packet(login_sb::CUSTOM_QUERY_ANSWER.0, |buf| {
                    varint::write_var_int(buf, transaction)?;
                    packet::write_bool(buf, answer.is_some())?;
                    buf.write_all(answer.as_deref().unwrap_or_default())?;
                    Ok(())
                })?;
                // Answered first, so the server can tell what is missing too.
                channels.extend(checked?);
            }
            pid if pid == login_cb::COOKIE_REQUEST.0 => {
                let response = cookies.response(&body)?;
                conn.write_packet(login_sb::COOKIE_RESPONSE.0, |buf| {
                    buf.extend_from_slice(&response);
                    Ok(())
                })?;
            }
            other => bail!("unexpected packet {other} while logging in"),
        }
    };

    if !asked && Hello::local().mods.iter().any(ModEntry::shared) {
        melon_base::warn!(
            "the server did not check this client's mods: those that need a server side may not work"
        );
    }
    pending.apply(conn, options, id::SB_LOGIN_ACKNOWLEDGED)?;
    Ok(channels)
}

/// The answer to the server's `melon:mods` query (this client's mods), and whether the server's
/// mods fit them, checked as the server checks: a mismatch is named here too. Fitting, the mod
/// channels both use.
fn answer_mods_query(query: &[u8]) -> (Vec<u8>, Result<Vec<Agreed>>) {
    let ours = Hello::local();
    let checked = Hello::decode(query)
        .map_err(|error| anyhow::anyhow!("the server sent a broken mod list: {error}"))
        .and_then(|server| check_mods(&server, &ours));
    (ours.encode(), checked)
}

/// [`mods::compare`] from the client's side: an error naming what keeps it
/// out, else the channels both use. What only turns mods off is logged; the
/// server tells the player in the chat.
fn check_mods(server: &Hello, ours: &Hello) -> Result<Vec<Agreed>> {
    let outcome = mods::compare(server, ours);
    if !outcome.kick.is_empty() {
        bail!(mods::report(&outcome.kick));
    }
    if !outcome.warn.is_empty() {
        melon_base::warn!("{}", mods::warning(&outcome.warn));
    }
    Ok(outcome.channels)
}

/// `ClientHandshakePacketListenerImpl.handleKey`: the client's half of the key exchange, and
/// `joinServer` when the server checks accounts. The keys wait for `apply_options`.
fn handle_key(
    conn: &mut Connection,
    r: &mut Reader<'_>,
    identity: &Identity,
    auth: Auth,
) -> Result<StreamKeys> {
    let request = CEncryptionRequest::read(r.remaining(), &CURRENT_MC_VERSION)
        .context("reading the server's key")?;
    let exchange = ClientKeyExchange::new();
    let info = SessionCommonInfo {
        protocol_version: PROTOCOL_VERSION,
        salt: request.salt,
        authentication_requested: request.should_authenticate,
    };
    let keys = exchange
        .session_keys(
            info,
            request.server_id,
            request.public_key,
            identity.username(),
        )
        .context("Protocol error")?;
    let signature = keys.integrity_digest();

    if request.should_authenticate
        && let Err(e) = authenticate(identity, &keys.authentication_digest())
    {
        if auth == Auth::Required {
            return Err(e);
        }
        melon_base::warn!("Authentication failed on a LAN world, joining anyway: {e:#}");
    }

    let response = SEncryptionResponse::KeyExchange {
        client_key: exchange.public_key().into(),
        signature,
    };
    conn.write_packet(id::SB_LOGIN_ENCRYPTION_RESPONSE, |buf| {
        Ok(response.write_packet_data(buf, &CURRENT_MC_VERSION)?)
    })?;
    Ok(keys.stream_keys(&signature))
}

/// `ClientHandshakePacketListenerImpl.authenticateServer`: tells the session service the player
/// joins the server behind `digest`.
fn authenticate(identity: &Identity, digest: &str) -> Result<()> {
    let Identity::Online {
        uuid,
        access_token,
        session,
        ..
    } = identity
    else {
        bail!(
            "the server requires a signed-in account (online_mode = true), but an offline profile is selected - pick a Microsoft account or one of another sign-in service in the launcher"
        );
    };
    melon_base::auth::minecraft::join_server(
        session,
        access_token,
        &uuid.simple().to_string(),
        digest,
    )
}

/// What `ConnectionOptionsPacket`s switch on, as the server set it up.
#[derive(Default)]
struct PendingOptions {
    /// `pendingSessionKeys`, until encryption is on.
    keys: Option<StreamKeys>,
    /// `pendingCompressionThreshold`.
    compression_threshold: i32,
}

impl PendingOptions {
    /// `applyConnectionOptions`: inbound first, then the `answer` in the old outbound mode, then
    /// outbound.
    fn apply(&mut self, conn: &mut Connection, options: u8, answer: i32) -> Result<()> {
        let keys = if options & FLAG_ENCRYPTION == 0 {
            None
        } else {
            Some(self.keys.take().context("Key not initialized")?)
        };
        let compression = options & FLAG_COMPRESSION != 0;
        if let Some(keys) = &keys {
            conn.enable_inbound_encryption(&keys.inbound);
        }
        if compression {
            conn.enable_inbound_compression(self.compression_threshold);
        }
        conn.write_packet(answer, |_| Ok(()))?;
        if let Some(keys) = &keys {
            conn.enable_outbound_encryption(&keys.outbound);
        }
        if compression {
            conn.enable_outbound_compression(self.compression_threshold);
        }
        Ok(())
    }
}

/// `ClientboundLoginFinishedPacket`'s options; the profile is the one logged in with.
fn read_login_finished(r: &mut Reader<'_>) -> Result<u8> {
    let _id = r.uuid()?;
    let _name = r.string()?;
    for _ in 0..r.list_count()? {
        let _name = r.string()?;
        let _value = r.string()?;
        if r.bool()? {
            let _signature = r.string()?;
        }
    }
    let _session_id = r.uuid()?;
    r.u8()
}

/// The configuration phase; returns the chat types the server registered.
pub(super) fn configure(
    reader: &mut ReadHalf,
    writer: &SharedWriter,
    client: &ClientInfo,
    cookies: &mut Cookies,
) -> Result<Configured> {
    lock(writer).write_packet(id::SB_CONFIG_CUSTOM_PAYLOAD, |buf| {
        packet::write_string(buf, "minecraft:brand")?;
        packet::write_string(buf, "melon")
    })?;
    // 26.4 `ModListPayload.createClient`, where vanilla's map is empty: Melon reports its
    // mods for the server's records. `melon:mods` at login was the check.
    let mod_list = mod_list(&Hello::local());
    lock(writer).write_packet(id::SB_CONFIG_CUSTOM_PAYLOAD, |buf| {
        packet::write_string(buf, MOD_LIST_CHANNEL)?;
        Ok(mod_list.write(buf)?)
    })?;
    lock(writer).write_packet(id::SB_CONFIG_CLIENT_INFORMATION, |buf| {
        write_client_information(buf, client)
    })?;
    configure_loop(reader, writer, cookies)
}

/// The `minecraft:mod_list` of a client running `hello`: itself as `melon:melon` and each mod
/// as `melon:<id>` ([`pumpkin_mod::proto::mod_list`]).
fn mod_list(hello: &Hello) -> ModListPayload {
    let identifier = |text: &str| Identifier::parse(text).ok();
    let entries = pumpkin_mod::proto::mod_list::of(hello, env!("CARGO_PKG_VERSION"))
        .into_iter()
        .filter_map(|(mod_id, properties)| {
            let properties = properties
                .into_iter()
                .filter_map(|(key, value)| Some((identifier(&key)?, value)))
                .collect();
            Some((identifier(&mod_id)?, properties))
        })
        .collect();
    ModListPayload { entries }
}

/// What the configuration phase leaves: the chat types, every registry's
/// ids, the world's registries and the command tree, if one came.
pub(crate) type Configured = (
    chat::ChatTypes,
    command_suggestions::Registries,
    WorldRegistries,
    Option<CommandTree>,
);

/// The configuration phase's packets up to `FinishConfiguration`. `cookies` are the ones the
/// connection has; a transfer takes them along.
///
/// # Errors
///
/// When the stream fails, a packet is malformed or the server asks for what Melon can't give;
/// [`Transferred`] when it sends the player on to another server.
pub fn configure_loop(
    reader: &mut ReadHalf,
    writer: &SharedWriter,
    cookies: &mut Cookies,
) -> Result<Configured> {
    let mut chat_types = chat::ChatTypes::default();
    let mut registries = command_suggestions::Registries::default();
    let mut world = WorldRegistries::default();
    let mut commands = None;
    loop {
        let (pid, body) = reader.read_packet()?;
        match pid {
            id::CB_CONFIG_KEEP_ALIVE => {
                lock(writer).write_packet(id::SB_CONFIG_KEEP_ALIVE, |buf| {
                    buf.extend_from_slice(&body);
                    Ok(())
                })?;
            }
            id::CB_CONFIG_PING => {
                lock(writer).write_packet(id::SB_CONFIG_PONG, |buf| {
                    buf.extend_from_slice(&body);
                    Ok(())
                })?;
            }
            id::CB_CONFIG_CUSTOM_PAYLOAD => registries.read_payload(&body)?,
            id::CB_CONFIG_RESOURCE_PACK_PUSH => read_pack_push(&body)?,
            id::CB_CONFIG_RESOURCE_PACK_POP => read_pack_pop(&body)?,
            id::CB_CONFIG_REGISTRY_DATA => {
                crate::dialog::connection::read_registry(&body)?;
                if let Some(types) = chat::ChatTypes::from_registry_packet(&body)? {
                    chat_types = types;
                }
                registries.read_packet(&body)?;
                world.read_packet(&body)?;
            }
            id::CB_CONFIG_SELECT_KNOWN_PACKS => {
                lock(writer).write_packet(id::SB_CONFIG_SELECT_KNOWN_PACKS, |buf| {
                    Ok(varint::write_var_int(buf, 0)?)
                })?;
            }
            pid if pid == config::SHOW_DIALOG.0 => {
                crate::dialog::connection::read_show(&body, false)?;
            }
            // `handlePostEffects`: there is no player yet to give them to.
            pid if pid == config::POST_EFFECTS.0 => {
                bail!("Cannot set player post effects before the player is created.");
            }
            pid if pid == config::CLEAR_DIALOG.0 => crate::dialog::connection::clear(),
            pid if pid == config::SERVER_LINKS.0 => crate::dialog::connection::read_links(&body)?,
            pid if pid == config::UPDATE_TAGS.0 => crate::dialog::connection::read_tags(&body)?,
            // 26.4: `ClientboundCommandsPacket` is a common packet now.
            pid if pid == config::COMMANDS.0 => match CommandTree::decode(&body) {
                Ok(tree) => commands = Some(tree),
                Err(e) => melon_base::warn!("Command tree unreadable: {e:#}"),
            },
            // `ClientboundDisconnectPacket`: the server's reason, not the
            // closed socket that follows it.
            pid if pid == config::DISCONNECT.0 => {
                let reason = Reader::new(&body).component().unwrap_or_default();
                return Err(Disconnected(reason).into());
            }
            pid if pid == config::COOKIE_REQUEST.0 => {
                let response = cookies.response(&body)?;
                lock(writer).write_packet(config_sb::COOKIE_RESPONSE.0, |buf| {
                    buf.extend_from_slice(&response);
                    Ok(())
                })?;
            }
            pid if pid == config::STORE_COOKIE.0 => cookies.store(&body)?,
            pid if pid == config::TRANSFER.0 => {
                let request = TransferRequest::read(&body, std::mem::take(cookies))?;
                // `ClientConfigurationPacketListenerImpl.onDisconnect`: unlike a transfer in
                // play, one from here leaves the server's packs behind.
                melon_assets::assets::packs::server::end();
                return Err(Transferred(Box::new(request)).into());
            }
            id::CB_CONFIG_CODE_OF_CONDUCT => {
                lock(writer).write_packet(id::SB_CONFIG_ACCEPT_CODE_OF_CONDUCT, |_| Ok(()))?;
            }
            id::CB_CONFIG_FINISH => {
                let mut writer = lock(writer);
                writer.write_packet(id::SB_CONFIG_FINISH, |_| Ok(()))?;
                writer.play = true;
                // This thread reads the play packets up to the join.
                registries.install_for_codecs();
                return Ok((chat_types, registries, world, commands));
            }
            _ => {}
        }
    }
}

/// How long the join waits for the spawn and a chunk: `LevelLoadTracker.CLIENT_WAIT_TIMEOUT_MS`.
const JOIN_WAIT: Duration = Duration::from_secs(30);

/// Reads Play packets until the `Login` packet and the first position sync, or until
/// `JOIN_WAIT` after the `Login` (vanilla lets the player in anyway then).
///
/// # Errors
///
/// When the stream fails, the server disconnects, or the join doesn't finish in time.
pub fn play(
    reader: &mut ReadHalf,
    writer: &SharedWriter,
    listener: &mut PlayListener,
) -> Result<(JoinInfo, Vec<WorldEvent>)> {
    let mut join: Option<JoinInfo> = None;
    let mut events = Vec::new();
    let mut got_spawn = false;
    let mut got_chunk = false;
    let mut deadline = Instant::now() + JOIN_WAIT;

    while Instant::now() < deadline {
        let (pid, body) = reader.read_packet()?;
        if pid == id::CB_PLAY_LOGIN {
            let login = read_login(&mut Reader::new(&body))?;
            listener.enter(login.dimension_id);
            join = Some(login);
            deadline = Instant::now() + JOIN_WAIT;
            continue;
        }
        let (reply, play) = listener.handle(pid, &body)?;
        if let Some(reply) = reply {
            let mut writer = lock(writer);
            let compression = writer.compression();
            reply.send(&mut *writer, compression)?;
        }
        if join.is_none() {
            continue;
        }
        match play {
            Play::Event(event) => {
                got_spawn |= matches!(event, WorldEvent::Teleport(_));
                got_chunk |= matches!(event, WorldEvent::ChunkLoaded(_));
                events.push(event);
            }
            Play::Nothing => {}
            Play::Disconnected(reason) => {
                return Err(Disconnected(reason).into());
            }
        }

        if got_spawn && got_chunk {
            lock(writer).write_packet(id::SB_PLAY_PLAYER_LOADED, |_| Ok(()))?;
            break;
        }
    }

    let join =
        join.context("server never sent the Play-phase Login/chunk/position packets in time")?;
    Ok((join, events))
}

/// Field order and presence are `CLogin::write_packet_data` for 26.4.
///
/// # Errors
///
/// When the body is malformed.
pub fn read_login(r: &mut Reader) -> Result<JoinInfo> {
    let entity_id = r.i32_be()?;
    let hardcore = r.bool()?;
    let level_count = r.list_count()?;
    let levels = (0..level_count)
        .map(|_| r.string())
        .collect::<Result<Vec<_>>>()?;
    let _max_players = r.var_int()?;
    let view_distance = r.var_int()?;
    let _simulated_distance = r.var_int()?;
    let _reduced_debug_info = r.bool()?;
    let show_death_screen = r.bool()?;
    let _limited_crafting = r.bool()?;
    let spawn = read_spawn_info(r)?;
    let online_mode = r.bool()?;
    let enforces_secure_chat = r.bool()?;

    Ok(JoinInfo {
        entity_id,
        uuid: uuid::Uuid::nil(),
        hardcore,
        show_death_screen,
        dimension_id: spawn.dimension_id,
        dimension_name: spawn.dimension_name,
        game_mode: spawn.game_mode,
        previous_game_mode: spawn.previous_game_mode,
        is_flat: spawn.is_flat,
        view_distance,
        server: melon_core::bits::Bits::NONE
            .with(ServerFlag::OnlineMode, online_mode)
            .with(ServerFlag::EnforcesSecureChat, enforces_secure_chat),
        chat_types: chat::ChatTypes::default(),
        registries: command_suggestions::Registries::default(),
        dimension_types: DimensionTypes::default(),
        biomes: Biomes::default(),
        damage_effects: Arc::default(),
        levels,
        mojang_token: None,
        commands: None,
    })
}

/// `CommonPlayerSpawnInfo`, shared by the login and respawn packets.
pub struct SpawnInfo {
    pub dimension_id: i32,
    pub dimension_name: String,
    pub game_mode: GameMode,
    pub previous_game_mode: Option<GameMode>,
    pub is_flat: bool,
}

/// The respawn fields `Login` and `Respawn` share.
///
/// # Errors
///
/// When the body is malformed.
pub fn read_spawn_info(r: &mut Reader) -> Result<SpawnInfo> {
    let dimension_id = r.var_int()?;
    let dimension_name = r.string()?;
    let game_mode = GameMode::from_id(r.var_int()?);
    let previous_game_mode = GameMode::from_optional_id(r.var_int()? - 1);
    let is_flat = r.bool()?;
    if r.bool()? {
        let _death_dimension = r.string()?;
        let _death_pos = r.i64_be()?;
    }
    let _portal_cooldown = r.var_int()?;
    let _sea_level = r.var_int()?;
    Ok(SpawnInfo {
        dimension_id,
        dimension_name,
        game_mode,
        previous_game_mode,
        is_flat,
    })
}

#[cfg(test)]
mod tests;
