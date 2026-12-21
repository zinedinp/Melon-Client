//! The integrated server.

use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::num::NonZero;
use std::path::PathBuf;
use std::sync::mpsc::sync_channel;
use std::sync::{Arc, RwLock};
use std::thread::{self, JoinHandle};

use anyhow::{Context, Result, anyhow};
use arc_swap::ArcSwap;
use pumpkin::PumpkinServer;
use pumpkin::data::VanillaData;
use pumpkin::net::java::pending::PendingConnection;
use pumpkin::net::lan_broadcast::LANBroadcast;
use pumpkin::net::{DisconnectReason, GameProfile, PacketRateLimiter};
use pumpkin::plugin::loader::PluginLoader;
use pumpkin::plugin::mods::ModHost;
use pumpkin::serve_java_connection;
use pumpkin::server::Server;
use pumpkin_config::{
    AdvancedConfiguration, BasicConfiguration, MAX_VIEW_DISTANCE, TelemetryConfig,
};
use pumpkin_data::translation::{bedrock, java};
use pumpkin_util::text::TextComponent;
use pumpkin_util::threads::{self, ThreadRole};
use pumpkin_util::world_seed::Seed;
use pumpkin_util::{Difficulty, GameMode, PermissionLvl};
use tokio::runtime::{Builder, Handle, Runtime};
use tokio_util::io::SyncIoBridge;
use tokio_util::io::simplex;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

use crate::singleplayer;
use miraculix::cast::Cast;

/// The protocol the integrated server speaks.
#[cfg(test)]
pub(crate) const PROTOCOL: i32 = pumpkin_data::packet::CURRENT_MC_VERSION.protocol_version();

/// What the server reports as the player's address. Nothing dials it.
const CLIENT_ADDRESS: SocketAddr = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0));

/// Room for a chunk batch in flight toward the client.
const TO_CLIENT_BYTES: usize = 1024 * 1024;
const TO_SERVER_BYTES: usize = 256 * 1024;

/// `IntegratedServer.getMaxPlayers`.
const MAX_PLAYERS: u32 = 8;

/// The account the world is played with: the server's owner.
#[derive(Clone, Debug)]
pub struct Host {
    pub uuid: uuid::Uuid,
    pub name: String,
    /// Signed in: its skin is looked up for the guests to see.
    pub online: bool,
}

/// Bedrock's own default port, where its clients look first.
pub const BEDROCK_PORT: u16 = 19132;

/// How the world is opened to others.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Publish {
    pub port: u16,
    /// Guests are verified with Mojang (Java) or Xbox (Bedrock).
    pub online_mode: bool,
    /// The port Bedrock clients may join at too (`NetherNet`, UDP and TCP).
    pub bedrock: Option<u16>,
}

/// Everything the integrated server needs to open one world.
pub struct Options {
    /// The world's folder, `saves/<folder>/`.
    pub save_path: PathBuf,
    /// Instance folder: `mods/`, `plugins/`, `saves/`.
    pub game_dir: PathBuf,
    /// Game mode, difficulty, cheats, and the seed a new world is generated from.
    pub settings: singleplayer::WorldSettings,
    /// The most chunks the server streams around a player.
    pub view_distance: u8,
    /// Chunk radius the server ticks (`Options.simulationDistance`).
    pub simulation_distance: u8,
    /// Who plays it.
    pub host: Host,
    /// Set when the select screen's backup prompt agreed to upgrade an older world.
    pub upgrade: Option<singleplayer::Upgrade>,
}

/// A running world.
pub struct IntegratedServer {
    cancel: CancellationToken,
    thread: Option<JoinHandle<()>>,
    /// Pumpkin's server, for its tick time; gone once it stopped.
    pumpkin: std::sync::Weak<pumpkin::server::Server>,
    /// The world's folder.
    save_path: PathBuf,
    /// The server's runtime, for its listeners.
    handle: Option<Handle>,
    /// Every connection's task, which the shutdown waits for.
    tasks: TaskTracker,
    host: Host,
    /// While open to others.
    published: Option<Published>,
}

struct Published {
    publish: Publish,
    /// Ends the listeners and the LAN broadcast.
    stop: CancellationToken,
}

impl IntegratedServer {
    /// The world's folder, `saves/<folder>/`.
    #[must_use]
    pub fn save_path(&self) -> &std::path::Path {
        &self.save_path
    }

    /// Pumpkin's average time per tick over the last 100 ticks, in ms.
    #[must_use]
    pub fn mspt(&self) -> Option<f64> {
        self.pumpkin.upgrade().map(|server| server.get_mspt())
    }

    /// `IntegratedServer.getTickTimeLogger`: the ticks finished since
    /// `seen`, each as `TpsDebugDimensions` (full tick, tick method,
    /// tasks, idle) in ns, as Pumpkin sends them in `ClientboundDebugSamplePacket`.
    /// Pumpkin counts a tick before it stores its time, so the newest waits
    /// for the next call.
    #[must_use]
    pub fn tick_samples(&self, seen: &mut i32) -> Vec<[i64; 4]> {
        let Some(server) = self.pumpkin.upgrade() else {
            return Vec::new();
        };
        let done = server
            .tick_count
            .load(std::sync::atomic::Ordering::Relaxed)
            .saturating_sub(1);
        let from = (*seen).max(done.saturating_sub(100));
        *seen = done.max(*seen);
        let target = server.tick_rate_manager.nanoseconds_per_tick();
        let times = server
            .tick_times_nanos
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        (from..done)
            .map(|tick| {
                let took = times[tick.rem_euclid(100).unsigned_abs().wrapping_as::<usize>()];
                [took.max(target), took, 0, target.saturating_sub(took)]
            })
            .collect()
    }

    /// Pumpkin's world of `dimension` (e.g. `minecraft:overworld`), for the
    /// F3 entries vanilla reads off its integrated server.
    #[must_use]
    pub fn world(&self, dimension: &str) -> Option<Arc<pumpkin::world::World>> {
        let server = self.pumpkin.upgrade()?;
        let worlds = server.worlds.load();
        worlds
            .iter()
            .find(|w| w.dimension.minecraft_name == dimension)
            .cloned()
    }

    /// `/save-all` in the background; whether the server still ran.
    #[must_use]
    pub fn save_all(&self) -> bool {
        let Some(server) = self.pumpkin.upgrade() else {
            return false;
        };
        let saving = Arc::clone(&server);
        server.spawn_task(async move {
            if let Err(e) = saving.save_all().await {
                melon_base::warn!("The world could not be saved: {e}");
            }
        });
        true
    }

    /// Whether the server has stopped, by itself (`/stop`) or after a close.
    pub fn is_finished(&self) -> bool {
        self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }

    /// The host's game is paused (`Minecraft.isPaused`): the server stands
    /// still too, but never while it is open to others.
    pub fn set_paused(&self, paused: bool) {
        if let Some(server) = self.pumpkin.upgrade() {
            server.host.set_paused(paused && self.published.is_none());
        }
    }

    /// `MinecraftServer.getMotd`: `"<host> - <level name>"`, while the server runs.
    #[must_use]
    pub fn motd(&self) -> Option<String> {
        self.pumpkin
            .upgrade()
            .map(|server| server.advanced_config.networking.java.motd.clone())
    }

    /// How the world is open to others, while it is.
    #[must_use]
    pub fn published(&self) -> Option<Publish> {
        self.published.as_ref().map(|p| p.publish)
    }

    /// `IntegratedServer.publishServer`: listens on `publish.port` for Java
    /// clients (and on `publish.bedrock` for Bedrock ones), and says so on the
    /// LAN. The game no longer pauses after this.
    ///
    /// # Errors
    ///
    /// When the server isn't running or a port can't be listened on.
    pub fn publish(&mut self, publish: Publish) -> Result<()> {
        if self.published.is_some() {
            return Err(anyhow!("already published"));
        }
        let server = self
            .pumpkin
            .upgrade()
            .ok_or_else(|| anyhow!("the integrated server stopped"))?;
        let handle = self
            .handle
            .clone()
            .ok_or_else(|| anyhow!("the integrated server is not running"))?;
        server.host.set_online_mode(publish.online_mode);
        let stop = self.cancel.child_token();
        let address = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, publish.port));
        let listener = handle
            .block_on(tokio::net::TcpListener::bind(address))
            .with_context(|| format!("listening on port {}", publish.port))?;
        if let Some(port) = publish.bedrock {
            let bedrock = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, port));
            handle
                .block_on(pumpkin::listen_bedrock(
                    Arc::clone(&server),
                    bedrock,
                    stop.clone(),
                    Arc::new(self.tasks.clone()),
                ))
                .with_context(|| format!("listening for Bedrock on port {port}"))?;
        }
        handle.spawn(accept_java(
            Arc::clone(&server),
            listener,
            stop.clone(),
            self.tasks.clone(),
        ));
        let motd = server.advanced_config.networking.java.motd.clone();
        let broadcast = LANBroadcast::new(&server.advanced_config.networking.lan_broadcast, &motd);
        let broadcast_stop = stop.clone();
        let broadcast_server = Arc::clone(&server);
        handle.spawn(async move {
            tokio::select! {
                () = broadcast_stop.cancelled() => {}
                () = broadcast.start(broadcast_server, address) => {}
            }
        });
        server.host.set_published(true);
        server.enforce_game_mode();
        melon_base::info!("Published LAN server on port {}", publish.port);
        self.published = Some(Published { publish, stop });
        Ok(())
    }

    /// `IntegratedServer.unpublishServer`: the listeners close and the guests
    /// are sent off. Whether it was published.
    pub fn unpublish(&mut self) -> bool {
        let Some(published) = self.published.take() else {
            return false;
        };
        melon_base::info!(
            "Unpublishing integrated server (was on port {})",
            published.publish.port
        );
        published.stop.cancel();
        if let Some(server) = self.pumpkin.upgrade() {
            server.host.set_published(false);
            // The macro needs Pumpkin's own crate paths; the keys are its constants.
            #[expect(deprecated)]
            let reason = TextComponent::translate_cross(
                java::MULTIPLAYER_DISCONNECT_SERVER_SHUTDOWN,
                bedrock::DISCONNECTIONSCREEN_DISCONNECTED,
                [],
            );
            for player in server.get_all_players() {
                if !server.host.is_owner(&player.gameprofile.name) {
                    player.kick(DisconnectReason::Shutdown, &reason);
                }
            }
        }
        true
    }

    /// `IntegratedServer.tickServer` and `getScaledTrackingDistance`: the render and simulation
    /// distance, and `Options.entityDistanceScaling`, as the options have them now.
    pub fn set_distances(&self, view: u8, simulation: u8, entity_distance: f32) {
        if let Some(server) = self.pumpkin.upgrade() {
            server.set_view_distance(view.into());
            server.set_simulation_distance(simulation.into());
            server.set_entity_broadcast_range(
                (entity_distance * 100.0).round().saturating_as::<u32>(),
            );
        }
    }

    /// The world's "Allow Commands".
    #[must_use]
    pub fn allow_commands(&self) -> bool {
        self.pumpkin
            .upgrade()
            .is_some_and(|server| server.host.allow_commands())
    }

    /// `setWorldAllowCommands`.
    pub fn set_allow_commands(&self, allow: bool) {
        if let Some(server) = self.pumpkin.upgrade() {
            server.host.set_allow_commands(allow);
            server.enforce_game_mode();
            server.refresh_permissions();
        }
    }

    /// `getGuestCommandAccess`.
    #[must_use]
    pub fn guest_command_access(&self) -> bool {
        self.pumpkin
            .upgrade()
            .is_some_and(|server| server.host.guest_command_access())
    }

    /// `setGuestCommandAccess`.
    pub fn set_guest_command_access(&self, access: bool) {
        if let Some(server) = self.pumpkin.upgrade() {
            server.host.set_guest_command_access(access);
            server.refresh_permissions();
            server.enforce_game_mode();
        }
    }

    /// `forceGameMode`.
    #[must_use]
    pub fn force_game_mode(&self) -> bool {
        self.pumpkin
            .upgrade()
            .is_none_or(|server| server.host.force_game_mode())
    }

    /// `setForceGameMode`.
    pub fn set_force_game_mode(&self, force: bool) {
        if let Some(server) = self.pumpkin.upgrade() {
            server.host.set_force_game_mode(force);
            server.enforce_game_mode();
        }
    }

    /// The world's game mode, which new players start in.
    #[must_use]
    pub fn default_game_mode(&self) -> Option<GameMode> {
        self.pumpkin
            .upgrade()
            .map(|server| server.default_game_mode())
    }

    /// `setWorldGameType`.
    pub fn set_default_game_mode(&self, mode: GameMode) {
        if let Some(server) = self.pumpkin.upgrade() {
            server.set_default_game_mode(mode);
        }
    }

    /// `getPersonalGameMode`: the host's own.
    #[must_use]
    pub fn personal_game_mode(&self) -> Option<GameMode> {
        let server = self.pumpkin.upgrade()?;
        let player = server.get_player_by_uuid(self.host.uuid)?;
        Some(player.gamemode.load())
    }

    /// `setPersonalGameType`.
    pub fn set_personal_game_mode(&self, mode: GameMode) {
        if let Some(server) = self.pumpkin.upgrade()
            && let Some(player) = server.get_player_by_uuid(self.host.uuid)
        {
            let _ = player.set_gamemode(mode);
        }
    }
}

/// How long the host's skin waits for its player to be on the server.
const SKIN_WAIT: std::time::Duration = std::time::Duration::from_secs(60);

/// `getSingleplayerProfile`'s properties: the host logs in over its pipe
/// without them, so its signed `textures` are fetched on a thread and put on
/// its player once it is there, for guests to see its skin.
fn give_host_its_skin(server: std::sync::Weak<Server>, uuid: uuid::Uuid) {
    let spawned = thread::Builder::new()
        .name("host-skin".to_owned())
        .spawn(move || {
            let properties =
                match melon_base::auth::skin::fetch_signed_properties(&uuid.to_string()) {
                    Ok(properties) => properties,
                    Err(error) => {
                        melon_base::warn!("The host's skin not fetched: {error:#}");
                        return;
                    }
                };
            let properties: Vec<pumpkin_protocol::Property> = properties
                .into_iter()
                .map(|p| pumpkin_protocol::Property {
                    name: p.name.into(),
                    value: p.value.into(),
                    signature: p.signature.map(Into::into),
                })
                .collect();
            let started = std::time::Instant::now();
            while started.elapsed() < SKIN_WAIT {
                let Some(server) = server.upgrade() else {
                    return;
                };
                if let Some(player) = server.get_player_by_uuid(uuid) {
                    player.gameprofile.properties.store(Arc::new(properties));
                    return;
                }
                drop(server);
                thread::sleep(std::time::Duration::from_millis(200));
            }
        });
    if let Err(error) = spawned {
        melon_base::warn!("No thread for the host's skin: {error}");
    }
}

/// Takes in the Java clients of a published world until `stop`.
async fn accept_java(
    server: Arc<Server>,
    listener: tokio::net::TcpListener,
    stop: CancellationToken,
    tasks: TaskTracker,
) {
    // The host's pipe is connection 0.
    let mut next_id = 1;
    loop {
        tokio::select! {
            () = stop.cancelled() => break,
            accepted = listener.accept() => match accepted {
                Ok((stream, address)) => {
                    if let Err(error) = stream.set_nodelay(true) {
                        melon_base::warn!("LAN connection without TCP_NODELAY: {error}");
                    }
                    let limiter = PacketRateLimiter::from_config(
                        &server.advanced_config.networking.java.packet_limiter,
                    );
                    let pending = PendingConnection::new(
                        stream,
                        address,
                        next_id,
                        limiter,
                        Arc::downgrade(&server),
                    );
                    next_id += 1;
                    tasks.spawn(serve_java_connection(Arc::clone(&server), pending));
                }
                Err(error) => {
                    melon_base::warn!("LAN connection not accepted: {error}");
                    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                }
            },
        }
    }
}

impl Drop for IntegratedServer {
    fn drop(&mut self) {
        self.cancel.cancel();
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            melon_base::warn!("The integrated server crashed");
        }
    }
}

/// The client's end of the pipe.
pub struct ClientPipe {
    rx: SyncIoBridge<simplex::Receiver>,
    tx: SyncIoBridge<simplex::Sender>,
}

impl crate::Stream for ClientPipe {
    fn split(self: Box<Self>) -> io::Result<(Box<dyn Read + Send>, Box<dyn Write + Send>)> {
        Ok((Box::new(self.rx), Box::new(self.tx)))
    }
}

impl Read for ClientPipe {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.rx.read(buf)
    }
}

impl Write for ClientPipe {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.tx.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.tx.flush()
    }
}

/// Opens the world and returns once the server is up and waiting for the client.
///
/// # Errors
///
/// When the server thread can't start or the world fails to open.
pub fn start(options: Options) -> Result<(IntegratedServer, ClientPipe)> {
    melon_core::instances::ensure_dirs(&options.game_dir);
    pumpkin::data::set_data_dir(melon_base::home::dir().join("cache").join("server"));
    rank_server_threads();
    if let Err(error) = migrate_offline_host(&options.save_path, &options.host) {
        melon_base::warn!("The host's player data not moved to its account: {error}");
    }
    let host_online = options.host.online;
    let (server_tx, client_rx) = simplex::new(TO_CLIENT_BYTES);
    let (client_tx, server_rx) = simplex::new(TO_SERVER_BYTES);

    let save_path = options.save_path.clone();
    let host = options.host.clone();
    let cancel = CancellationToken::new();
    let (started, ready) = sync_channel::<Started>(1);
    let thread = thread::Builder::new()
        .name("integrated-server".to_owned())
        .spawn({
            let cancel = cancel.clone();
            move || {
                let runtime = match runtime() {
                    Ok(runtime) => runtime,
                    Err(error) => {
                        let _ = started.send(Err(error));
                        return;
                    }
                };
                runtime.block_on(serve(
                    options,
                    Box::new(server_rx),
                    Box::new(server_tx),
                    &cancel,
                    &started,
                ));
            }
        })
        .context("spawning the integrated server thread")?;
    let mut server = IntegratedServer {
        cancel,
        thread: Some(thread),
        pumpkin: std::sync::Weak::new(),
        save_path,
        handle: None,
        tasks: TaskTracker::new(),
        host,
        published: None,
    };

    let (handle, pumpkin, tasks) = ready
        .recv()
        .map_err(|_| anyhow!("the integrated server stopped while starting"))?
        .map_err(|error| anyhow!(error))?;
    server.pumpkin = pumpkin;
    server.handle = Some(handle.clone());
    server.tasks = tasks;
    if host_online {
        give_host_its_skin(server.pumpkin.clone(), server.host.uuid);
    }
    let pipe = ClientPipe {
        rx: SyncIoBridge::new_with_handle(client_rx, handle.clone()),
        tx: SyncIoBridge::new_with_handle(client_tx, handle),
    };
    Ok((server, pipe))
}

/// Pumpkin's worker threads: half the machine.
fn runtime() -> Result<Runtime, String> {
    let available = thread::available_parallelism().map_or(2, NonZero::get);
    Builder::new_multi_thread()
        .worker_threads((available / 2).max(1))
        .thread_name("server-worker")
        .enable_all()
        .build()
        .map_err(|error| format!("failed to start the server runtime: {error}"))
}

/// What the server thread reports once it is up.
type Started = Result<(Handle, std::sync::Weak<Server>, TaskTracker), String>;

/// The server's threads under the client's: the tick as the client's own
/// work, generation and IO below it (see `platform::lower_thread_priority`).
/// The global Rayon pool (Pumpkin's region IO) is built here for that, once.
fn rank_server_threads() {
    threads::set_start_hook(|role| match role {
        ThreadRole::Tick => {}
        ThreadRole::Background => melon_base::platform::lower_thread_priority(),
    });
    let _ = rayon::ThreadPoolBuilder::new()
        .thread_name(|i| format!("Rayon-Worker-{i}"))
        .start_handler(|_| melon_base::platform::lower_thread_priority())
        .build_global();
}

/// Pumpkin used to log the host in offline: its data is under the
/// offline UUID of its name. Moved to the account's, once, where the
/// account has none yet.
fn migrate_offline_host(save_path: &std::path::Path, host: &Host) -> io::Result<()> {
    let offline = pumpkin::net::offline_uuid(&host.name);
    if offline == host.uuid {
        return Ok(());
    }
    let players = save_path.join("players");
    let Ok(folders) = std::fs::read_dir(&players) else {
        return Ok(());
    };
    let (from, to) = (offline.to_string(), host.uuid.to_string());
    for folder in folders.flatten() {
        let Ok(files) = std::fs::read_dir(folder.path()) else {
            continue;
        };
        for file in files.flatten() {
            let name = file.file_name();
            let Some(rest) = name.to_str().and_then(|n| n.strip_prefix(&from)) else {
                continue;
            };
            let target = folder.path().join(format!("{to}{rest}"));
            if !target.exists() {
                std::fs::rename(file.path(), &target)?;
                melon_base::info!("Moved {} to the account's UUID", file.path().display());
            }
        }
    }
    Ok(())
}

async fn serve(
    options: Options,
    read: pumpkin::net::java::JavaReadHalf,
    write: pumpkin::net::java::JavaWriteHalf,
    cancel: &CancellationToken,
    started: &std::sync::mpsc::SyncSender<Started>,
) {
    let (loaders, mod_host) = plugin_loaders(&options);
    if let Some(upgrade) = options.upgrade {
        let game_dir = options.game_dir.clone();
        let save_path = options.save_path.clone();
        let mods = mod_host.clone();
        let upgraded = tokio::task::spawn_blocking(move || {
            singleplayer::upgrade::run(&game_dir, &save_path, upgrade, mods.as_deref())
        })
        .await
        .unwrap_or_else(|error| Err(format!("the world upgrade stopped: {error}")));
        if let Err(error) = upgraded {
            let _ = started.send(Err(error));
            return;
        }
    }
    let opened = PumpkinServer::new(
        basic_config(&options),
        advanced_config(&options),
        TelemetryConfig {
            enabled: false,
            ..TelemetryConfig::default()
        },
        vanilla_data(),
        loaders,
        mod_host,
        false,
    )
    .await;
    let pumpkin = match opened {
        Ok(pumpkin) => pumpkin,
        Err(error) => {
            let _ = started.send(Err(format!("failed to open the world: {error}")));
            return;
        }
    };
    pumpkin.init_plugins().await;
    pumpkin.start_mods().await;
    let server = Arc::clone(&pumpkin.server);
    server.host.embed(
        &options.host.name,
        options.settings.allow_cheats && !is_hardcore(&options),
    );

    let tasks = TaskTracker::new();
    let pending = PendingConnection::local(
        read,
        write,
        CLIENT_ADDRESS,
        PacketRateLimiter::from_config(&server.advanced_config.networking.java.packet_limiter),
        Arc::downgrade(&server),
        GameProfile {
            id: options.host.uuid,
            name: options.host.name.clone(),
            properties: ArcSwap::default(),
            profile_actions: None,
        },
    );
    tasks.spawn(serve_java_connection(Arc::clone(&server), pending));

    let _ = started.send(Ok((
        Handle::current(),
        Arc::downgrade(&server),
        tasks.clone(),
    )));

    tokio::select! {
        () = cancel.cancelled() => {},
        () = server.stop_token.cancelled() => {},
    }
    server.stop();
    pumpkin.shutdown(&tasks).await;
}

fn is_hardcore(options: &Options) -> bool {
    options.settings.game_mode == singleplayer::WorldCreationMode::Hardcore
}

fn basic_config(options: &Options) -> BasicConfiguration {
    let hardcore = is_hardcore(options);
    BasicConfiguration {
        seed: Seed(
            singleplayer::parse_seed(&options.settings.seed)
                .unwrap_or_else(singleplayer::random_seed)
                .wrapping_as::<u64>(),
        ),
        default_difficulty: if hardcore {
            Difficulty::Hard
        } else {
            match options.settings.difficulty {
                singleplayer::Difficulty::Peaceful => Difficulty::Peaceful,
                singleplayer::Difficulty::Easy => Difficulty::Easy,
                singleplayer::Difficulty::Normal => Difficulty::Normal,
                singleplayer::Difficulty::Hard => Difficulty::Hard,
            }
        },
        hardcore,
        default_gamemode: match options.settings.game_mode {
            singleplayer::WorldCreationMode::Creative => GameMode::Creative,
            singleplayer::WorldCreationMode::Adventure => GameMode::Adventure,
            singleplayer::WorldCreationMode::Survival
            | singleplayer::WorldCreationMode::Hardcore => GameMode::Survival,
        },
        default_level_name: options.save_path.to_string_lossy().into_owned(),
        spawn_protection: 0,
        white_list: false,
        use_favicon: false,
        allow_chat_reports: false,
        accepts_transfers: false,
        // `IntegratedServer.initServer`: `setFlightAllowed(true)`.
        allow_flight: true,
        // A new world's packs and experiments (`WorldDataConfiguration`);
        // Pumpkin derives the feature flags from them.
        initial_enabled_packs: singleplayer::data_packs::enabled_ids(&options.settings.data_packs),
        ..BasicConfiguration::default()
    }
}

fn advanced_config(options: &Options) -> AdvancedConfiguration {
    let mut config = AdvancedConfiguration::default();
    let networking = &mut config.networking;

    networking.java.enabled = false;
    networking.bedrock.enabled = false;
    networking.management.enabled = false;
    networking.query.enabled = false;
    networking.lan_broadcast.enabled = false;
    // What a LAN guest gets: the host's own pipe skips all three.
    networking.java.online_mode = true;
    networking.java.encryption = true;
    networking.java.compression.enabled = true;
    networking.java.max_players = MAX_PLAYERS;
    // `IntegratedServer.initServer`'s MOTD, for the server list and the LAN broadcast.
    networking.java.motd = motd(options);
    networking.bedrock.online_mode = true;
    let distance = |chunks: u8| NonZero::new(chunks.max(2)).unwrap_or(NonZero::<u8>::MIN);
    // As far as this Pumpkin goes; `Server::set_view_distance` clamps the same.
    networking.java.view_distance = distance(options.view_distance.min(MAX_VIEW_DISTANCE));
    networking.java.simulation_distance = distance(options.simulation_distance);

    config.commands.use_console = false;
    config.commands.use_tty = false;
    // The host's level comes from `Host::permission_level`, the guests' too.
    config.commands.default_op_level = PermissionLvl::Zero;
    config.plugins.enabled = true;
    config.plugins.hot_reload = false;
    let plugins = options.game_dir.join("plugins");
    config.plugins.dir = plugins.to_string_lossy().into_owned();
    config
}

/// `"<host> - <level name>"`.
fn motd(options: &Options) -> String {
    format!("{} - {}", options.host.name, options.settings.name)
}

/// The plugin loaders, and the host of the zip mods' server modules.
type Loaders = (Vec<Arc<dyn PluginLoader>>, Option<Arc<dyn ModHost>>);

/// The integrated server's loaders: WASM plugins only, and the mod host.
#[cfg(feature = "mods")]
fn plugin_loaders(options: &Options) -> Loaders {
    let verify = AdvancedConfiguration::default().plugins.verify_signatures;
    let wasm = pumpkin_wasm_host::WasmPluginLoader::new(verify);
    let mod_host: Arc<dyn ModHost> = Arc::new(wasm.mod_host(mods_config(options)));
    (vec![Arc::new(wasm)], Some(mod_host))
}

/// The game folder's `mods/`, built from source when a mod has no library for this machine.
#[cfg(feature = "mods")]
fn mods_config(options: &Options) -> pumpkin_wasm_host::ModsConfig {
    pumpkin_wasm_host::ModsConfig {
        enabled: true,
        dir: options.game_dir.join("mods"),
        compile_source: true,
    }
}

/// Without `mods` the integrated server loads no plugins and no modules; the client has
/// registered the mods' blocks and items already.
#[cfg(not(feature = "mods"))]
fn plugin_loaders(_options: &Options) -> Loaders {
    (Vec::new(), None)
}

/// Pumpkin's ban, whitelist and operator lists, kept in memory.
fn vanilla_data() -> VanillaData {
    VanillaData {
        banned_ip_list: RwLock::default(),
        banned_player_list: RwLock::default(),
        operator_config: RwLock::default(),
        user_cache: RwLock::default(),
        whitelist_config: RwLock::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options(game_mode: singleplayer::WorldCreationMode) -> Options {
        Options {
            save_path: PathBuf::from("saves/world"),
            game_dir: PathBuf::from("."),
            settings: singleplayer::WorldSettings {
                name: "World".to_owned(),
                game_mode,
                seed: "42".to_owned(),
                difficulty: singleplayer::Difficulty::Easy,
                allow_cheats: true,
                ..Default::default()
            },
            view_distance: 4,
            simulation_distance: 4,
            host: Host {
                uuid: uuid::Uuid::from_u128(7),
                name: "Steve".to_owned(),
                online: false,
            },
            upgrade: None,
        }
    }

    #[test]
    fn speaks_the_clients_protocol() {
        assert_eq!(PROTOCOL, crate::PROTOCOL_VERSION);
    }

    #[test]
    fn world_settings_reach_the_pumpkin_config() {
        let options = options(singleplayer::WorldCreationMode::Creative);
        let basic = basic_config(&options);
        assert_eq!(basic.default_gamemode, GameMode::Creative);
        assert_eq!(basic.seed.0, 42);
        assert_eq!(basic.default_difficulty, Difficulty::Easy);
        assert_eq!(basic.default_level_name, "saves/world");
        assert_eq!(basic.spawn_protection, 0);
        assert!(!basic.hardcore);
        assert!(basic.allow_flight);
        assert_eq!(basic.initial_enabled_packs, ["vanilla"]);

        let advanced = advanced_config(&options);
        // Nothing listens until the world is published.
        assert!(!advanced.networking.java.enabled);
        assert!(!advanced.networking.bedrock.enabled);
        assert!(advanced.networking.java.online_mode);
        assert_eq!(advanced.networking.java.max_players, MAX_PLAYERS);
        assert_eq!(advanced.networking.java.motd, "Steve - World");
        // The host's and the guests' levels come from the host's rules.
        assert_eq!(advanced.commands.default_op_level, PermissionLvl::Zero);
        assert!(advanced.plugins.dir.ends_with("plugins"));
        #[cfg(feature = "mods")]
        assert_eq!(mods_config(&options).dir, options.game_dir.join("mods"));
    }

    #[test]
    fn hardcore_is_hard_survival_without_cheats() {
        let options = options(singleplayer::WorldCreationMode::Hardcore);
        let basic = basic_config(&options);
        assert!(basic.hardcore);
        assert_eq!(basic.default_gamemode, GameMode::Survival);
        assert_eq!(basic.default_difficulty, Difficulty::Hard);
    }

    #[test]
    fn the_hosts_offline_data_moves_to_its_account() {
        let dir = std::env::temp_dir().join(format!("melon-migrate-{}", std::process::id()));
        let host = Host {
            uuid: uuid::Uuid::from_u128(0x1234),
            name: "Steve".to_owned(),
            online: true,
        };
        let offline = pumpkin::net::offline_uuid("Steve");
        let data = dir.join("players").join("data");
        let advancements = dir.join("players").join("advancements");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::create_dir_all(&advancements).unwrap();
        std::fs::write(data.join(format!("{offline}.dat")), b"old").unwrap();
        std::fs::write(advancements.join(format!("{offline}.json")), b"{}").unwrap();
        // The account's own data stays.
        std::fs::write(advancements.join(format!("{}.json", host.uuid)), b"new").unwrap();
        migrate_offline_host(&dir, &host).unwrap();
        assert_eq!(
            std::fs::read(data.join(format!("{}.dat", host.uuid))).unwrap(),
            b"old"
        );
        assert!(!data.join(format!("{offline}.dat")).exists());
        assert_eq!(
            std::fs::read(advancements.join(format!("{}.json", host.uuid))).unwrap(),
            b"new"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
