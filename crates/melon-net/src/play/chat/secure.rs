//! Secure chat on one connection: this client's chat session, the other players'
//! sessions, and the last-seen and signature-cache state (vanilla
//! `ClientPacketListener`'s chat fields and `PlayerInfo`'s validators).

use std::collections::HashMap;
use std::sync::Arc;

use anyhow::Result;
use melon_protocol::signing::{
    Body, LastSeenTracker, Link, LocalSession, MessageSignature, PackedSignature, ProfileKeyPair,
    PublicKeyData, RemoteSession, ServicesKeys, SignatureCache, Validator, now_millis,
};

use super::{BoundChatType, FilterMask, PlayerChat};
use melon_protocol::component::Component;

/// `ClientPacketListener.markMessageAsProcessed`: acknowledge once more than this many are pending.
const ACK_THRESHOLD: i32 = 64;

/// A player message that passed its sender's validator.
#[derive(Clone, Debug)]
pub struct VerifiedChat {
    pub link: Link,
    /// `None` when unsigned, or when the server doesn't enforce and the sender has no session.
    pub signature: Option<MessageSignature>,
    pub body: Body,
    pub unsigned_content: Option<Component>,
    pub filter: FilterMask,
    pub bound: BoundChatType,
}

impl VerifiedChat {
    /// `PlayerChatMessage.sender`.
    #[must_use]
    pub fn sender(&self) -> uuid::Uuid {
        self.link.sender
    }
}

/// What `handlePlayerChat` makes of a packet.
#[derive(Clone, Debug)]
pub enum Received {
    /// `ChatListener.handlePlayerChatMessage`.
    Message(Box<VerifiedChat>),
    /// `handleChatMessageError`: shown as `chat.validation_error`.
    Error {
        sender: uuid::Uuid,
        signature: Option<MessageSignature>,
        bound: BoundChatType,
    },
}

/// The chat state of one connection.
#[derive(Debug)]
pub struct SecureChat {
    profile: uuid::Uuid,
    /// `serverEnforcesSecureChat`, from the login packet.
    server_enforces: bool,
    services: Arc<ServicesKeys>,
    local: Option<LocalSession>,
    tracker: LastSeenTracker,
    cache: SignatureCache,
    /// `nextChatIndex`.
    next_global_index: i32,
    /// `PlayerInfo.messageValidator` of everyone in the player list.
    validators: HashMap<uuid::Uuid, Validator>,
}

/// A packet ready to send: its id and body.
pub type Outgoing = (i32, Vec<u8>);

impl SecureChat {
    #[must_use]
    pub fn new(profile: uuid::Uuid, server_enforces: bool, services: Arc<ServicesKeys>) -> Self {
        Self {
            profile,
            server_enforces,
            services,
            local: None,
            tracker: LastSeenTracker::default(),
            cache: SignatureCache::default(),
            next_global_index: 0,
            validators: HashMap::new(),
        }
    }

    /// `ClientPacketListener.enforcesSecureChat`: the server enforces it and the
    /// services keys are known.
    #[must_use]
    pub fn enforces(&self) -> bool {
        !self.services.is_empty() && self.server_enforces
    }

    /// The server enforces secure chat, whatever this client can check.
    #[must_use]
    pub fn server_enforces(&self) -> bool {
        self.server_enforces
    }

    /// Messages from here are signed.
    #[must_use]
    pub fn signs(&self) -> bool {
        self.local.is_some()
    }

    /// This client's session, for reports.
    #[must_use]
    pub fn local_session(&self) -> Option<&LocalSession> {
        self.local.as_ref()
    }

    /// The services keys arrived after the connection started.
    pub fn set_services(&mut self, services: Arc<ServicesKeys>) {
        self.services = services;
    }

    /// `setKeyPair`: a new session for a new pair, as `ServerboundChatSessionUpdatePacket`.
    ///
    /// # Errors
    ///
    /// When writing fails.
    pub fn set_keys(&mut self, keys: ProfileKeyPair) -> Result<Option<Outgoing>> {
        if self
            .local
            .as_ref()
            .is_some_and(|local| local.public_key() == &keys.public)
        {
            return Ok(None);
        }
        let local = LocalSession::new(self.profile, keys);
        let mut body = Vec::new();
        super::write_session_update(&mut body, local.session_id, local.public_key())?;
        self.local = Some(local);
        Ok(Some((super::id::SB_CHAT_SESSION_UPDATE, body)))
    }

    /// The pair the session signs with, to see whether it is due a refresh.
    #[must_use]
    pub fn keys(&self) -> Option<&ProfileKeyPair> {
        self.local.as_ref().map(LocalSession::keys)
    }

    /// A new `PlayerInfo`: its validator until a session comes.
    pub fn add_player(&mut self, player: uuid::Uuid) {
        let enforces = self.enforces();
        self.validators
            .entry(player)
            .or_insert_with(|| Validator::fallback(enforces));
    }

    /// `handlePlayerInfoRemove`.
    pub fn remove_player(&mut self, player: uuid::Uuid) {
        self.validators.remove(&player);
    }

    /// `initializeChatSession`: a session the services vouch for, or none.
    pub fn init_session(
        &mut self,
        player: uuid::Uuid,
        session: Option<(uuid::Uuid, PublicKeyData)>,
    ) {
        let enforces = self.enforces();
        let Some(validator) = self.validators.get_mut(&player) else {
            return;
        };
        *validator = match session {
            _ if self.services.is_empty() => {
                melon_base::warn!("ignoring the chat session of {player}: no services public key");
                Validator::fallback(enforces)
            }
            Some((session_id, key)) => match key.validate(&self.services, player) {
                Ok(verifier) => Validator::keyed(RemoteSession::new(session_id, key, verifier)),
                Err(error) => {
                    melon_base::warn!("failed to validate the profile key of {player}: {error}");
                    Validator::fallback(enforces)
                }
            },
            None => Validator::fallback(enforces),
        };
    }

    /// `PlayerInfo.getChatSession`.
    #[must_use]
    pub fn session_of(&self, player: uuid::Uuid) -> Option<&RemoteSession> {
        self.validators.get(&player)?.session()
    }

    /// `handlePlayerChat`. A wrong global index or an unknown cached signature
    /// disconnects in vanilla; Melon logs it and shows the message as an error.
    pub fn receive(&mut self, chat: PlayerChat) -> Received {
        let expected = self.next_global_index;
        self.next_global_index = self.next_global_index.wrapping_add(1);
        let error = |chat: PlayerChat| Received::Error {
            sender: chat.sender,
            signature: chat.signature,
            bound: chat.bound,
        };
        if chat.global_index != expected {
            melon_base::warn!(
                "missing or out-of-order chat message from server, expected index {expected} but got {}",
                chat.global_index
            );
            return error(chat);
        }
        let Some(last_seen) = chat
            .last_seen
            .iter()
            .map(|packed| packed.unpack(&self.cache))
            .collect::<Option<Vec<_>>>()
        else {
            melon_base::warn!(
                "message from {} referenced an unknown signature id",
                chat.sender
            );
            return error(chat);
        };
        self.cache.push(&last_seen, chat.signature.as_ref());
        let body = Body {
            content: chat.content,
            timestamp_millis: chat.timestamp_millis,
            salt: chat.salt,
            last_seen,
        };
        let Some(validator) = self.validators.get_mut(&chat.sender) else {
            melon_base::warn!("player chat from unknown player {}", chat.sender);
            return Received::Error {
                sender: chat.sender,
                signature: chat.signature,
                bound: chat.bound,
            };
        };
        let link = validator.session().map_or_else(
            || Link::unsigned(chat.sender),
            |session| Link {
                index: chat.index,
                sender: chat.sender,
                session: session.session_id,
            },
        );
        match validator.update_and_validate(link, chat.signature.as_ref(), &body, now_millis()) {
            Some(accepted) => Received::Message(Box::new(VerifiedChat {
                link: accepted.link,
                signature: accepted.signature,
                body,
                unsigned_content: chat.unsigned_content,
                filter: chat.filter,
                bound: chat.bound,
            })),
            None => Received::Error {
                sender: chat.sender,
                signature: chat.signature,
                bound: chat.bound,
            },
        }
    }

    /// `handleDeleteChat`: the signature to delete, `None` for an unknown id.
    pub fn delete(&mut self, packed: &PackedSignature) -> Option<MessageSignature> {
        let signature = packed.unpack(&self.cache)?;
        self.tracker.ignore_pending(&signature);
        Some(signature)
    }

    /// `markMessageAsProcessed`: an acknowledgement to send once enough are pending.
    pub fn mark_processed(
        &mut self,
        signature: &MessageSignature,
        was_shown: bool,
    ) -> Option<Outgoing> {
        if self.tracker.add_pending(signature, was_shown) && self.tracker.offset() > ACK_THRESHOLD {
            return self.acknowledgement();
        }
        None
    }

    /// `sendChatAcknowledgement`: `ServerboundChatAckPacket` if anything is pending.
    pub fn acknowledgement(&mut self) -> Option<Outgoing> {
        let offset = self.tracker.take_offset();
        let mut body = Vec::new();
        (offset > 0 && super::write_ack(&mut body, offset).is_ok())
            .then_some((super::id::SB_CHAT_ACK, body))
    }

    /// `sendChat`: `ServerboundChatPacket`, signed when there is a session.
    ///
    /// # Errors
    ///
    /// When the message is longer than 256.
    pub fn chat(&mut self, content: &str) -> Result<Outgoing> {
        let timestamp_millis = now_millis();
        let salt = rand::random::<i64>();
        let update = self.tracker.update();
        let body = Body {
            content: content.to_owned(),
            timestamp_millis,
            salt,
            last_seen: update.last_seen.clone(),
        };
        let signature = self.local.as_mut().and_then(|local| local.sign(&body));
        let mut buf = Vec::new();
        super::write_chat(
            &mut buf,
            content,
            timestamp_millis,
            salt,
            signature.as_ref(),
            &update,
        )?;
        Ok((super::id::SB_CHAT, buf))
    }

    /// `sendCommand`: `signable` are the `message` arguments and their text.
    ///
    /// # Errors
    ///
    /// When writing fails.
    pub fn command(&mut self, command: &str, signable: &[(Box<str>, String)]) -> Result<Outgoing> {
        let mut buf = Vec::new();
        if signable.is_empty() {
            super::write_command(&mut buf, command)?;
            return Ok((super::id::SB_CHAT_COMMAND, buf));
        }
        let timestamp_millis = now_millis();
        let salt = rand::random::<i64>();
        let update = self.tracker.update();
        let arguments: Vec<(Box<str>, MessageSignature)> = signable
            .iter()
            .filter_map(|(name, value)| {
                let body = Body {
                    content: value.clone(),
                    timestamp_millis,
                    salt,
                    last_seen: update.last_seen.clone(),
                };
                let signature = self.local.as_mut()?.sign(&body)?;
                Some((name.clone(), signature))
            })
            .collect();
        super::write_signed_command(
            &mut buf,
            command,
            timestamp_millis,
            salt,
            &arguments,
            &update,
        )?;
        Ok((super::id::SB_CHAT_COMMAND_SIGNED, buf))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use melon_protocol::component::Component;

    fn bound() -> BoundChatType {
        BoundChatType {
            chat_type: 1,
            sender_name: Component::text("Alex"),
            target_name: None,
        }
    }

    fn chat(global_index: i32, sender: uuid::Uuid, signature: Option<u8>) -> PlayerChat {
        PlayerChat {
            global_index,
            sender,
            index: 0,
            signature: signature.map(|byte| Box::new([byte; 256])),
            content: "hi".to_owned(),
            timestamp_millis: now_millis(),
            salt: 1,
            last_seen: Vec::new(),
            unsigned_content: None,
            filter: FilterMask::PassThrough,
            bound: bound(),
        }
    }

    #[test]
    fn unsigned_servers_drop_signatures_of_sessionless_players() {
        let alex = uuid::Uuid::new_v4();
        let mut secure = SecureChat::new(uuid::Uuid::new_v4(), false, Arc::default());
        secure.add_player(alex);
        let Received::Message(message) = secure.receive(chat(0, alex, Some(3))) else {
            panic!("not accepted");
        };
        assert_eq!(message.signature, None);
        assert_eq!(message.body.content, "hi");
        // The signature still went into the cache the server packs against.
        assert_eq!(
            PackedSignature::Id(0).unpack(&secure.cache),
            Some(Box::new([3; 256]))
        );
    }

    #[test]
    fn a_skipped_global_index_is_an_error() {
        let alex = uuid::Uuid::new_v4();
        let mut secure = SecureChat::new(uuid::Uuid::new_v4(), false, Arc::default());
        secure.add_player(alex);
        assert!(matches!(
            secure.receive(chat(1, alex, None)),
            Received::Error { .. }
        ));
        assert!(matches!(
            secure.receive(chat(1, alex, None)),
            Received::Message(_)
        ));
    }

    #[test]
    fn acknowledgements_wait_for_more_than_64() {
        let mut secure = SecureChat::new(uuid::Uuid::new_v4(), false, Arc::default());
        for i in 0..64u8 {
            assert!(secure.mark_processed(&Box::new([i; 256]), true).is_none());
        }
        let (id, body) = secure.mark_processed(&Box::new([200; 256]), true).unwrap();
        assert_eq!(id, super::super::id::SB_CHAT_ACK);
        assert_eq!(body, [65]);
        assert!(secure.acknowledgement().is_none());
    }

    #[test]
    fn unsigned_chat_still_acknowledges_what_was_seen() {
        let mut secure = SecureChat::new(uuid::Uuid::new_v4(), false, Arc::default());
        secure.mark_processed(&Box::new([9; 256]), true);
        let (id, body) = secure.chat("hello").unwrap();
        assert_eq!(id, super::super::id::SB_CHAT);
        // No signature, then offset 1, the newest of 20 slots, and the checksum.
        let tail = &body[body.len() - 6..];
        assert_eq!(tail[0], 0);
        assert_eq!(&tail[1..5], &[1, 0, 0, 8]);
    }
}
