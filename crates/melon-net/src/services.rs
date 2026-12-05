//! Mojang's services as the game uses them: discovery, the services keys that vouch
//! for chat keys, and this account's chat key pair (vanilla `Minecraft.services()`,
//! `AccountProfileKeyPairManager`).

use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use melon_protocol::signing::{ProfileKeyPair, PublicKeyData, ServicesKeys, now_millis};
use melon_services::{Discovery, UserApi};

/// `AccountProfileKeyPairManager.MINIMUM_PROFILE_KEY_REFRESH_INTERVAL`: one hour.
const MIN_REFRESH_MILLIS: i64 = 60 * 60 * 1000;

static DISCOVERY: OnceLock<Arc<Discovery>> = OnceLock::new();
static SERVICES_KEYS: OnceLock<Arc<ServicesKeys>> = OnceLock::new();
/// The last pair and whose it is: vanilla's manager lives as long as the game.
static LAST_PAIR: Mutex<Option<(uuid::Uuid, ProfileKeyPair)>> = Mutex::new(None);

/// The discovery document, fetched once; offline when that failed.
#[must_use]
pub fn discovery() -> Arc<Discovery> {
    DISCOVERY
        .get_or_init(|| {
            Arc::new(Discovery::fetch().unwrap_or_else(|error| {
                melon_base::warn!("Minecraft services discovery failed: {error}");
                Discovery::offline()
            }))
        })
        .clone()
}

/// Fetches discovery and the services keys on a thread, so joins find them ready.
pub fn prefetch() {
    if SERVICES_KEYS.get().is_none() {
        std::thread::Builder::new()
            .name("services keys".into())
            .spawn(|| {
                let _ = services_keys();
            })
            .ok();
    }
}

/// `profileKeySignatureValidator`'s keys; empty when they could not be fetched.
#[must_use]
pub fn services_keys() -> Arc<ServicesKeys> {
    SERVICES_KEYS
        .get_or_init(|| {
            let set = match melon_services::fetch_services_key_set(&discovery()) {
                Ok(set) => set,
                Err(error) => {
                    melon_base::warn!("failed to request Minecraft Services public key: {error}");
                    None
                }
            };
            Arc::new(set.map_or_else(ServicesKeys::default, |set| {
                ServicesKeys::from_der(set.player_certificate_keys.iter().map(Vec::as_slice))
            }))
        })
        .clone()
}

/// The services keys if they are already known, without waiting.
#[must_use]
pub fn services_keys_ready() -> Option<Arc<ServicesKeys>> {
    SERVICES_KEYS.get().cloned()
}

/// `AccountProfileKeyPairManager`: fetches the pair on a thread, at most once an hour.
pub struct ProfileKeys {
    profile: uuid::Uuid,
    access_token: String,
    pending: Option<Receiver<Option<ProfileKeyPair>>>,
    /// `nextProfileKeyRefreshTime`.
    next_refresh_millis: i64,
    /// The last pair, kept when a refresh fails.
    current: Option<ProfileKeyPair>,
}

impl ProfileKeys {
    /// The manager of `profile`'s pair, with the pair from an earlier world if any.
    #[must_use]
    pub fn new(profile: uuid::Uuid, access_token: String) -> Self {
        let current = LAST_PAIR
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .filter(|(owner, _)| *owner == profile)
            .map(|(_, pair)| pair.clone());
        Self {
            profile,
            access_token,
            pending: None,
            next_refresh_millis: 0,
            current,
        }
    }

    /// `prepareKeyPair`: starts a fetch unless one is running.
    pub fn prepare(&mut self) {
        if self.pending.is_some() {
            return;
        }
        self.next_refresh_millis = now_millis() + MIN_REFRESH_MILLIS;
        if let Some(current) = &self.current
            && !current.due_refresh(now_millis())
        {
            let (send, receive) = mpsc::channel();
            let _ = send.send(Some(current.clone()));
            self.pending = Some(receive);
            return;
        }
        let (send, receive) = mpsc::channel();
        let token = self.access_token.clone();
        let spawned = std::thread::Builder::new()
            .name("profile keys".into())
            .spawn(move || {
                let _ = send.send(fetch(&token));
            });
        if spawned.is_ok() {
            self.pending = Some(receive);
        }
    }

    /// `shouldRefreshKeyPair`.
    #[must_use]
    pub fn should_refresh(&self) -> bool {
        self.pending.is_none()
            && now_millis() > self.next_refresh_millis
            && self
                .current
                .as_ref()
                .is_none_or(|pair| pair.due_refresh(now_millis()))
    }

    /// The fetched pair once it is there (`keyPairFuture.isDone`).
    pub fn poll(&mut self) -> Option<ProfileKeyPair> {
        let receive = self.pending.as_ref()?;
        match receive.try_recv() {
            Ok(pair) => {
                self.pending = None;
                if let Some(pair) = pair {
                    *LAST_PAIR.lock().unwrap_or_else(PoisonError::into_inner) =
                        Some((self.profile, pair.clone()));
                    self.current = Some(pair);
                }
                self.current.clone()
            }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                self.pending = None;
                None
            }
        }
    }
}

/// `fetchProfileKeyPair`: `None` when the services have none for this account.
fn fetch(access_token: &str) -> Option<ProfileKeyPair> {
    let api = UserApi::new(access_token, discovery());
    let pair = match api.key_pair() {
        Ok(pair) => pair,
        Err(error) => {
            melon_base::warn!("failed to retrieve profile key pair: {error}");
            return None;
        }
    };
    let public = PublicKeyData {
        expires_at_millis: system_millis(pair.expires_at),
        key_der: pair.public_key_der,
        key_signature: pair.public_key_signature,
    };
    ProfileKeyPair::new(
        &pair.private_key_der,
        public,
        system_millis(pair.refreshed_after),
    )
    .inspect_err(|error| melon_base::warn!("failed to read profile key pair: {error}"))
    .ok()
}

/// Milliseconds since the Unix epoch, negative before it.
fn system_millis(time: std::time::SystemTime) -> i64 {
    use miraculix::cast::Cast;
    match time.duration_since(std::time::UNIX_EPOCH) {
        Ok(after) => after.as_millis().saturating_as::<i64>(),
        Err(before) => -before.duration().as_millis().saturating_as::<i64>(),
    }
}
