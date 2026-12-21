//! Joining a world.

use std::path::PathBuf;

use anyhow::Result;

use crate::singleplayer::WorldSettings;
use crate::singleplayer::server::{self, IntegratedServer};
use crate::{ClientInfo, Identity, Session};

/// A world joined and ready to play.
pub struct Joined {
    pub session: Session,
    pub server: Option<IntegratedServer>,
}

impl Joined {
    /// Whether this is a singleplayer world on the integrated server.
    pub fn is_integrated(&self) -> bool {
        self.server.is_some()
    }
}

/// Where a join goes.
pub enum Target {
    /// A server by address, `host[:port]`.
    Server(String),
    /// A world opened to LAN, by address: a failed account check only warns.
    Lan(String),
    /// A Realm at the address the Realms service gave (`RealmsConnect.connect`): joined as a
    /// server is, but never remembered as the last server nor looked up in the server list.
    Realm {
        /// `RealmsJoinInformation.address`: `host:port`.
        address: String,
        /// `RealmsServer.id`, for the report environment (`ReportEnvironment.realm`).
        realm_id: i64,
        /// `RealmsServer.activeSlot`.
        slot_id: i32,
        /// `RealmsServer.name` (`toServerData`'s name), for the social screen.
        name: String,
    },
    /// A singleplayer world, run on the integrated server.
    World {
        save_path: PathBuf,
        game_dir: PathBuf,
        settings: WorldSettings,
        /// The backup prompt's answer for a world an older version saved.
        upgrade: Option<crate::singleplayer::Upgrade>,
    },
}

impl Target {
    /// `connect.connecting` for a server, `connect.joining` for a world.
    #[must_use]
    pub fn status_key(&self) -> &'static str {
        match self {
            Target::Server(_) | Target::Lan(_) | Target::Realm { .. } => "connect.connecting",
            Target::World { .. } => "connect.joining",
        }
    }
}

/// Connects and logs in, telling the server about the options in `client`.
///
/// # Errors
///
/// When the server can't be reached or the login fails.
pub fn join(
    target: Target,
    identity: &Identity,
    client: &ClientInfo,
    simulation_distance: u8,
) -> Result<Joined> {
    match target {
        Target::Server(_) | Target::Lan(_) | Target::Realm { .. } => {
            let (address, join): (_, fn(&str, &Identity, &ClientInfo) -> Result<_>) = match target {
                Target::Lan(address) => (address, crate::join_lan_server),
                Target::Server(address) | Target::Realm { address, .. } => {
                    (address, crate::join_server)
                }
                Target::World { .. } => unreachable!(),
            };
            let session = join(&address, identity, client)?;
            if melon_core::probe::enabled() {
                let info = &session.info;
                melon_core::probe::section(
                    "Server",
                    format!(
                        "- address `{address}`\n- player `{}` entity {}\n- dimension `{}`, game mode {:?}\n- online mode {}, hardcore {}, flat {}",
                        identity.username(),
                        info.entity_id,
                        info.dimension_name,
                        info.game_mode,
                        info.server.on(crate::login::ServerFlag::OnlineMode),
                        info.hardcore,
                        info.is_flat
                    ),
                );
            }
            Ok(Joined {
                session,
                server: None,
            })
        }
        Target::World {
            save_path,
            game_dir,
            settings,
            upgrade,
        } => {
            let (server, pipe) = server::start(server::Options {
                save_path,
                game_dir,
                settings,
                upgrade,
                view_distance: client.view_distance,
                simulation_distance,
                host: server::Host {
                    uuid: identity.uuid(),
                    name: identity.username().to_owned(),
                    online: matches!(identity, Identity::Online { .. }),
                },
            })?;
            let client = ClientInfo {
                unsigned_view: true,
                ..client.clone()
            };
            let session = crate::join_stream(pipe, identity, &client, Box::new(|| {}))?;
            Ok(Joined {
                session,
                server: Some(server),
            })
        }
    }
}
