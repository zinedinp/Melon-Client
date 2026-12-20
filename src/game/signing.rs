//! Secure chat on this connection: the sessions, this account's key pair and the
//! lock in the chat input (vanilla `ClientPacketListener`'s chat state and
//! `ProfileKeyPairManager`).

use melon_core::bits::Bits;
use melon_gui::overlay::chat::sprites::Lock;
use melon_net::login::ServerFlag;
use melon_net::play::chat::secure::{Outgoing, SecureChat};
use melon_net::services::{self, ProfileKeys};

melon_core::bits! {
    /// What a connection's chat state keeps track of.
    enum SigningFlag {
        /// Signing is on: the Melon setting was on at the join or turned on since, or the
        /// player agreed for this connection.
        ///
        /// Melon only, off by default. Turning it off takes effect at the next join,
        /// since a server refuses unsigned messages once it knows a session.
        Enabled,
        /// A server elsewhere, not the integrated one.
        Remote,
        /// The services keys weren't there at the join.
        ServicesPending,
    }
}

/// Why this client can't sign where the server asks for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Obstacle {
    /// Signing is off; the player can turn it on.
    TurnedOff,
    /// Signing is on, its key isn't there yet.
    KeyPending,
    /// This account gets no chat key.
    NoKeys,
}

/// The chat state of one connection.
pub(super) struct Signing {
    pub(super) secure: SecureChat,
    /// `None` offline, for other sign-in services, on offline-mode servers and on the
    /// integrated server.
    ///
    /// Vanilla fetches keys for every Microsoft account and server; Melon leaves out
    /// offline-mode servers, which can't check them, and its own integrated server.
    keys: Option<ProfileKeys>,
    flags: Bits<SigningFlag>,
}

impl Signing {
    /// The state at the login; signing starts once [`Self::set_enabled`] turns it on.
    /// The social manager goes online or offline with it (`prepareForMultiplayer`,
    /// and `disconnect`'s `stopOnlineMode`).
    pub(super) fn new(info: &melon_net::JoinInfo, integrated: bool) -> Self {
        let mut social = melon_net::social::manager();
        if integrated {
            social.stop_online_mode();
        } else {
            social.set_account(info.mojang_token.as_deref());
            social.start_online_mode();
        }
        drop(social);
        let services = services::services_keys_ready();
        let flags = Bits::NONE
            .with(SigningFlag::Remote, !integrated)
            .with(SigningFlag::ServicesPending, services.is_none());
        let secure = SecureChat::new(
            info.uuid,
            info.server.on(ServerFlag::EnforcesSecureChat),
            services.unwrap_or_default(),
        );
        let keys = info
            .mojang_token
            .clone()
            .filter(|_| !integrated && info.server.on(ServerFlag::OnlineMode))
            .map(|token| ProfileKeys::new(info.uuid, token));
        Self {
            secure,
            keys,
            flags,
        }
    }

    /// The Melon setting or this connection's answer changed; only turning it on acts now.
    pub(super) fn set_enabled(&mut self, enabled: bool) {
        if enabled && !self.flags.on(SigningFlag::Enabled) {
            self.flags.set(SigningFlag::Enabled, true);
            if let Some(keys) = &mut self.keys {
                // `handleLogin`: `prepareKeyPair`.
                keys.prepare();
            }
        }
    }

    /// `ClientPacketListener.tick`'s key refresh, and services keys that came late:
    /// the packets to send.
    pub(super) fn tick(&mut self) -> Option<Outgoing> {
        if self.flags.on(SigningFlag::ServicesPending)
            && let Some(services) = services::services_keys_ready()
        {
            self.flags.set(SigningFlag::ServicesPending, false);
            self.secure.set_services(services);
        }
        let enabled = self.flags.on(SigningFlag::Enabled);
        let keys = self.keys.as_mut().filter(|_| enabled)?;
        if keys.should_refresh() {
            keys.prepare();
        }
        let pair = keys.poll()?;
        self.secure
            .set_keys(pair)
            .inspect_err(|error| melon_base::warn!("failed to write the chat session: {error}"))
            .ok()
            .flatten()
    }

    /// The server refuses unsigned chat and this client can't sign it.
    pub(super) fn blocks_unsigned(&self) -> bool {
        self.secure.server_enforces() && !self.secure.signs()
    }

    /// What stands between the player and writing on a server that refuses unsigned chat;
    /// `None` when nothing does.
    pub(super) fn obstacle(&self) -> Option<Obstacle> {
        if !self.flags.on(SigningFlag::Remote) || !self.blocks_unsigned() {
            None
        } else if self.keys.is_none() {
            Some(Obstacle::NoKeys)
        } else if self.flags.on(SigningFlag::Enabled) {
            Some(Obstacle::KeyPending)
        } else {
            Some(Obstacle::TurnedOff)
        }
    }

    /// The lock to show in the chat input: none on the integrated server.
    pub(super) fn lock(&self) -> Option<Lock> {
        if !self.flags.on(SigningFlag::Remote) {
            None
        } else if self.secure.signs() {
            Some(Lock::Signed)
        } else if self.blocks_unsigned() {
            Some(Lock::Required)
        } else {
            Some(Lock::Unsigned)
        }
    }

    /// `handleLogin`'s `UNSECURE_SERVER_WARNING` toast, once per connection: a remote
    /// server that doesn't enforce secure chat.
    pub(super) fn warn_insecure(&self, seen: &mut bool, lang: &melon_assets::i18n::Lang) {
        if *seen || !self.flags.on(SigningFlag::Remote) || self.secure.enforces() {
            return;
        }
        *seen = true;
        let text = |key| melon_gui::text::StyledText::plain(lang.get(key));
        melon_gui::toast::manager().add(melon_gui::toast::SystemToast::new(
            melon_gui::toast::SystemToastId::UnsecureServerWarning,
            text("multiplayer.unsecureserver.toast.title"),
            Some(text("multiplayer.unsecureserver.toast")),
        ));
    }
}
