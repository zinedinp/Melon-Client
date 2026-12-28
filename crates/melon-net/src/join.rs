//! Joining a world.

use std::path::PathBuf;

use anyhow::{Context as _, Result};

use crate::login::{self, Auth, DisconnectionDetails, TransferRequest, Transferred};
use crate::play::End;
use crate::singleplayer::WorldSettings;
use crate::singleplayer::server::{self, IntegratedServer};
use crate::{ClientInfo, Identity, Session};

/// A world joined and ready to play.
pub struct Joined {
    pub session: Session,
    pub server: Option<IntegratedServer>,
    /// The server the player chose, kept over transfers; `None` in singleplayer.
    remote: Option<Remote>,
}

impl Joined {
    /// Whether this is a singleplayer world on the integrated server.
    pub fn is_integrated(&self) -> bool {
        self.server.is_some()
    }

    /// Why the session ended on its own, once: a transfer comes with the server the player
    /// chose. In singleplayer a transfer is an error, as in vanilla's `handleTransfer`.
    pub fn take_end(&mut self) -> Option<Left> {
        Some(match self.session.take_end()? {
            End::Disconnected(details) => Left::Disconnected(details),
            End::Transferred(request) => match transfer(self.remote.take(), *request) {
                Ok(transfer) => Left::Transferred(transfer),
                Err(error) => Left::Disconnected(login::after_login(&error, login::Phase::Play)),
            },
        })
    }
}

/// How the player left a world without asking to.
pub enum Left {
    Disconnected(DisconnectionDetails),
    /// The server sent the player on: this is what to join next.
    Transferred(Box<Transfer>),
}

/// A server the player chose to join (`ServerData`).
pub enum Remote {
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
}

impl Remote {
    /// `ServerData.ip`: `host[:port]`.
    #[must_use]
    pub fn address(&self) -> &str {
        match self {
            Self::Server(address) | Self::Lan(address) | Self::Realm { address, .. } => address,
        }
    }

    /// Whether a failed account check ends the login (`ServerData.isLan`).
    fn auth(&self) -> Auth {
        match self {
            Self::Lan(_) => Auth::Lan,
            Self::Server(_) | Self::Realm { .. } => Auth::Required,
        }
    }
}

/// A server another one sent the player to (`ConnectScreen.startConnecting` with a
/// `TransferState`).
pub struct Transfer {
    /// The server the player chose. Vanilla goes on under its `ServerData`: its name, its
    /// answer about resource packs and its place in reports.
    pub from: Remote,
    pub request: TransferRequest,
}

/// `handleTransfer`: `request`, sent by the server the player chose as `from`.
///
/// # Errors
///
/// In singleplayer, where there is none.
fn transfer(from: Option<Remote>, request: TransferRequest) -> Result<Box<Transfer>> {
    Ok(Box::new(Transfer {
        from: from.context("Cannot transfer to server from singleplayer")?,
        request,
    }))
}

/// Where a join goes.
pub enum Target {
    Remote(Remote),
    /// On to another server, with the cookies stored so far.
    Transfer(Box<Transfer>),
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
    /// `connect.connecting` for a server, `connect.transferring` for the one another server
    /// named, `connect.joining` for a world.
    #[must_use]
    pub fn status_key(&self) -> &'static str {
        match self {
            Target::Remote(_) => "connect.connecting",
            Target::Transfer(_) => "connect.transferring",
            Target::World { .. } => "connect.joining",
        }
    }

    /// The server the player chose, before any transfer; `None` for a world.
    #[must_use]
    pub fn remote(&self) -> Option<&Remote> {
        match self {
            Target::Remote(remote) => Some(remote),
            Target::Transfer(transfer) => Some(&transfer.from),
            Target::World { .. } => None,
        }
    }
}

/// What a join came to.
pub enum Outcome {
    Joined(Box<Joined>),
    /// The server sent the player on before letting them in: this is what to join next.
    Transferred(Box<Transfer>),
}

impl Outcome {
    /// What `session`, the login on the server chosen as `remote` or on the world's own
    /// `server`, came to.
    fn of(
        session: Result<Session>,
        server: Option<IntegratedServer>,
        remote: Option<Remote>,
    ) -> Result<Self> {
        match session {
            Ok(session) => Ok(Self::Joined(Box::new(Joined {
                session,
                server,
                remote,
            }))),
            Err(error) => {
                let Transferred(request) = error.downcast()?;
                transfer(remote, *request).map(Self::Transferred)
            }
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
) -> Result<Outcome> {
    match target {
        Target::Remote(remote) => {
            let session = match remote.auth() {
                Auth::Required => crate::join_server(remote.address(), identity, client),
                Auth::Lan => crate::join_lan_server(remote.address(), identity, client),
            };
            if let Ok(session) = &session {
                note_server(remote.address(), identity, session);
            }
            Outcome::of(session, None, Some(remote))
        }
        Target::Transfer(transfer) => {
            let Transfer { from, request } = *transfer;
            let address = format!("{}:{}", request.host, request.port);
            let session = login::join_transfer(request, from.auth(), identity, client);
            if let Ok(session) = &session {
                note_server(&address, identity, session);
            }
            Outcome::of(session, None, Some(from))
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
            let session = crate::join_stream(pipe, identity, &client, Box::new(|| {}));
            Outcome::of(session, Some(server), None)
        }
    }
}

/// The server's part of the probe's report, if one is written.
fn note_server(address: &str, identity: &Identity, session: &Session) {
    if !melon_core::probe::enabled() {
        return;
    }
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

#[cfg(test)]
mod tests;
