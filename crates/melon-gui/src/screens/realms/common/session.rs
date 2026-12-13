//! The account's Realms session: vanilla's game-lived `RealmsClient.getOrCreate(minecraft)`,
//! `Minecraft.realmsDataFetcher()` and `RealmsAvailability.get()`, made on first use and kept
//! until the account (or its token) changes.

use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use melon_assets::i18n::Lang;
use melon_services::realms::availability::{AvailabilityResult, RealmsAvailability};
use melon_services::realms::{
    RealmsClient, RealmsDataFetcher, RealmsMessage, RealmsPersistence, RealmsSession,
};
use uuid::Uuid;

use super::util::{Pending, spawn_named};
use crate::screen::ScreenContext;

/// The game's Realms session, keyed by the account it was made for.
static SESSION: Mutex<Option<Arc<Realms>>> = Mutex::new(None);

/// One account's Realms: the client, the data fetcher and the availability check.
pub struct Realms {
    /// The profile and token the client signs in with.
    key: (Uuid, String),
    client: Arc<RealmsClient>,
    /// `Minecraft.realmsDataFetcher()`; its news manager changes, hence the lock.
    fetcher: Mutex<RealmsDataFetcher>,
    /// `RealmsAvailability`'s cached check.
    availability: Arc<RealmsAvailability>,
}

impl std::fmt::Debug for Realms {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Realms")
            .field("player", &self.key.0)
            .finish_non_exhaustive()
    }
}

/// `RealmsClient.getOrCreate`: the session of the account the launcher selected, made the first
/// time; `None` without a Microsoft account (vanilla's offline developer mode, where
/// `RealmsAvailability` answers an authentication error).
#[must_use]
pub fn session(ctx: &ScreenContext) -> Option<Arc<Realms>> {
    let identity = melon_net::Identity::stored(ctx.account_dir);
    let token = identity.mojang_token()?.to_owned();
    let key = (identity.uuid(), token);
    let mut guard = SESSION.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(realms) = guard.as_ref().filter(|realms| realms.key == key) {
        return Some(Arc::clone(realms));
    }
    let session = RealmsSession::new(identity.username(), key.0, key.1.clone());
    let client = RealmsClient::new(session)
        .with_translator(slot_translator(ctx.lang))
        .with_block_list(Arc::new(|id| melon_net::social::manager().is_blocked(id)));
    let realms = Arc::new(Realms::new(key, client, ctx.game_dir));
    *guard = Some(Arc::clone(&realms));
    Some(realms)
}

/// The slot names the service is sent (`I18n.get` of `mco.configure.world.slot(.empty)`), in
/// the language the session was made in.
fn slot_translator(lang: &Lang) -> melon_services::realms::client::Translator {
    let slot = lang.format("mco.configure.world.slot", &["{}"]);
    let empty = lang.get("mco.configure.world.slot.empty").to_owned();
    Arc::new(move |message: &RealmsMessage| match message {
        RealmsMessage::Literal(text) => text.clone(),
        RealmsMessage::Translatable { key, args } => match (key.as_str(), args.first()) {
            ("mco.configure.world.slot.empty", _) => empty.clone(),
            ("mco.configure.world.slot", Some(arg)) => slot.replacen("{}", &arg.to_string(), 1),
            _ => key.clone(),
        },
        RealmsMessage::FirstAvailable(_) => message.to_string(),
    })
}

impl Realms {
    /// A session over `client`, the news kept in `game_dir`.
    #[must_use]
    pub fn new(key: (Uuid, String), client: RealmsClient, game_dir: &Path) -> Self {
        let client = Arc::new(client);
        let fetcher = RealmsDataFetcher::new(Arc::clone(&client), RealmsPersistence::new(game_dir));
        Self {
            key,
            client,
            fetcher: Mutex::new(fetcher),
            availability: Arc::new(RealmsAvailability::new()),
        }
    }

    /// `RealmsClient.getOrCreate()`.
    #[must_use]
    pub fn client(&self) -> Arc<RealmsClient> {
        Arc::clone(&self.client)
    }

    /// `Minecraft.realmsDataFetcher()`: subscribe to its tasks, read and mark its news.
    pub fn fetcher(&self) -> MutexGuard<'_, RealmsDataFetcher> {
        self.fetcher.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The signed-in profile (`User.getProfileId`).
    #[must_use]
    pub fn local_player(&self) -> Uuid {
        self.key.0
    }

    /// `Minecraft.isLocalPlayer`.
    #[must_use]
    pub fn is_local_player(&self, id: Uuid) -> bool {
        self.key.0 == id
    }

    /// `User.getName`.
    #[must_use]
    pub fn player_name(&self) -> &str {
        &self.client.session().name
    }

    /// `RealmsMainScreen.isSnapshot()`.
    #[must_use]
    pub fn snapshot(&self) -> bool {
        self.client.version().snapshot
    }

    /// `RealmsAvailability.get()`: the check on a worker (the cached result when it has one).
    #[must_use]
    pub fn check_availability(&self) -> Pending<AvailabilityResult> {
        let availability = Arc::clone(&self.availability);
        let client = Arc::clone(&self.client);
        spawn_named("Realms availability", move || {
            Ok(availability.get(&client))
        })
    }

    /// The availability, if checked already.
    #[must_use]
    pub fn cached_availability(&self) -> Option<AvailabilityResult> {
        self.availability.cached()
    }

    /// `RealmsMainScreen.refreshServerList()`.
    pub fn refresh_server_list(&self) {
        self.fetcher().server_list_update_task.reset();
    }

    /// `RealmsMainScreen.refreshPendingInvites()`.
    pub fn refresh_pending_invites(&self) {
        self.fetcher().pending_invites_task.reset();
    }
}

#[cfg(test)]
pub(crate) mod testing {
    //! A session whose calls all fail at once, without the network.

    use super::*;
    use melon_services::realms::http::{
        HttpRequest, HttpTransport, StreamingResponse, TransportError,
    };
    use melon_services::realms::{Environment, RealmsSession};

    struct Offline;

    impl HttpTransport for Offline {
        fn open(&self, _request: HttpRequest<'_>) -> Result<StreamingResponse, TransportError> {
            Err(TransportError::Io("offline".into()))
        }
    }

    /// The local player's id in tests.
    pub(crate) const PLAYER: Uuid = Uuid::from_u128(0x1111);

    /// A session for [`PLAYER`] (`Steve`) that never reaches a service.
    pub(crate) fn realms() -> Arc<Realms> {
        let client = RealmsClient::with_transport(
            RealmsSession::new("Steve", PLAYER, "token"),
            Arc::new(Offline),
            Environment::Production,
        )
        .with_feature_flags(Vec::new());
        let dir = std::env::temp_dir().join("melon-realms-gui-tests-missing");
        Arc::new(Realms::new((PLAYER, "token".into()), client, &dir))
    }
}
