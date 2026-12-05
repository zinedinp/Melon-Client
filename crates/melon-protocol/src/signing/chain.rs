//! Signed message chains: what is signed, and who checks it (`SignedMessageChain`,
//! `SignedMessageValidator`).

use super::MessageSignature;
use super::keys::{EXPIRY_GRACE_MILLIS, ProfileKeyPair, PublicKeyData, Verifier};

/// `SignedMessageLink`: a message's place in its sender's chain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Link {
    pub index: i32,
    pub sender: uuid::Uuid,
    pub session: uuid::Uuid,
}

impl Link {
    /// `SignedMessageLink.root`.
    #[must_use]
    pub fn root(sender: uuid::Uuid, session: uuid::Uuid) -> Self {
        Self {
            index: 0,
            sender,
            session,
        }
    }

    /// `SignedMessageLink.unsigned`.
    #[must_use]
    pub fn unsigned(sender: uuid::Uuid) -> Self {
        Self::root(sender, uuid::Uuid::nil())
    }

    /// `advance`: `None` once the index would overflow.
    #[must_use]
    pub fn advance(self) -> Option<Self> {
        Some(Self {
            index: self.index.checked_add(1)?,
            ..self
        })
    }

    /// `isDescendantOf`.
    #[must_use]
    pub fn is_descendant_of(&self, other: &Self) -> bool {
        self.index > other.index && self.sender == other.sender && self.session == other.session
    }
}

/// `SignedMessageBody`: the signed part of a message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Body {
    pub content: String,
    pub timestamp_millis: i64,
    pub salt: i64,
    pub last_seen: Vec<MessageSignature>,
}

/// `PlayerChatMessage.updateSignature`: the bytes a message signature covers.
#[must_use]
pub fn signed_payload(link: &Link, body: &Body) -> Vec<u8> {
    use miraculix::cast::Cast;
    let mut out = Vec::with_capacity(64 + body.content.len() + body.last_seen.len() * 256);
    out.extend_from_slice(&1i32.to_be_bytes());
    out.extend_from_slice(link.sender.as_bytes());
    out.extend_from_slice(link.session.as_bytes());
    out.extend_from_slice(&link.index.to_be_bytes());
    out.extend_from_slice(&body.salt.to_be_bytes());
    // `Instant.getEpochSecond` floors.
    out.extend_from_slice(&body.timestamp_millis.div_euclid(1000).to_be_bytes());
    out.extend_from_slice(&body.content.len().saturating_as::<i32>().to_be_bytes());
    out.extend_from_slice(body.content.as_bytes());
    out.extend_from_slice(&body.last_seen.len().saturating_as::<i32>().to_be_bytes());
    for signature in &body.last_seen {
        out.extend_from_slice(&signature[..]);
    }
    out
}

/// `LocalChatSession` with its `SignedMessageChain.Encoder`.
#[derive(Debug)]
pub struct LocalSession {
    pub session_id: uuid::Uuid,
    keys: ProfileKeyPair,
    next_link: Option<Link>,
}

impl LocalSession {
    /// `LocalChatSession.create` and `createMessageEncoder`, with a random session id.
    #[must_use]
    pub fn new(profile: uuid::Uuid, keys: ProfileKeyPair) -> Self {
        let session_id = uuid::Uuid::new_v4();
        Self {
            session_id,
            keys,
            next_link: Some(Link::root(profile, session_id)),
        }
    }

    /// The public half for `ServerboundChatSessionUpdatePacket`.
    #[must_use]
    pub fn public_key(&self) -> &PublicKeyData {
        &self.keys.public
    }

    /// The key pair the session signs with.
    #[must_use]
    pub fn keys(&self) -> &ProfileKeyPair {
        &self.keys
    }

    /// `Encoder.pack`: signs the next link, `None` once the chain is used up.
    pub fn sign(&mut self, body: &Body) -> Option<MessageSignature> {
        let link = self.next_link?;
        self.next_link = link.advance();
        let bytes = self.keys.sign(&signed_payload(&link, body));
        Some(Box::new(bytes.try_into().ok()?))
    }
}

/// `RemoteChatSession`: another player's checked session.
#[derive(Clone, Debug)]
pub struct RemoteSession {
    pub session_id: uuid::Uuid,
    pub public: PublicKeyData,
    verifier: Verifier,
}

impl RemoteSession {
    /// `RemoteChatSession.Data.validate`'s result.
    #[must_use]
    pub fn new(session_id: uuid::Uuid, public: PublicKeyData, verifier: Verifier) -> Self {
        Self {
            session_id,
            public,
            verifier,
        }
    }

    /// `hasExpired`.
    #[must_use]
    pub fn has_expired(&self, now_millis: i64) -> bool {
        self.public.has_expired(now_millis, 0)
    }
}

/// `SignedMessageValidator`: a sender's messages, checked in order.
#[derive(Clone, Debug)]
pub enum Validator {
    /// `ACCEPT_UNSIGNED`: everything goes through, without its signature.
    AcceptUnsigned,
    /// `REJECT_ALL`: secure chat is enforced and the sender has no session.
    RejectAll,
    /// `KeyBased`.
    Keyed {
        session: Box<RemoteSession>,
        last: Option<(Link, MessageSignature)>,
        chain_valid: bool,
    },
}

/// A message that passed (`updateAndValidate`'s non-null result).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Accepted {
    pub link: Link,
    /// `None` when `ACCEPT_UNSIGNED` dropped it.
    pub signature: Option<MessageSignature>,
}

impl Validator {
    /// `PlayerInfo.fallbackMessageValidator`.
    #[must_use]
    pub fn fallback(enforces_secure_chat: bool) -> Self {
        if enforces_secure_chat {
            Self::RejectAll
        } else {
            Self::AcceptUnsigned
        }
    }

    /// `RemoteChatSession.createMessageValidator(EXPIRY_GRACE_PERIOD)`.
    #[must_use]
    pub fn keyed(session: RemoteSession) -> Self {
        Self::Keyed {
            session: Box::new(session),
            last: None,
            chain_valid: true,
        }
    }

    /// The sender's session, if they have one (`PlayerInfo.getChatSession`).
    #[must_use]
    pub fn session(&self) -> Option<&RemoteSession> {
        match self {
            Self::Keyed { session, .. } => Some(session),
            _ => None,
        }
    }

    /// `updateAndValidate`: what is shown, or `None` for `chat.validation_error`.
    pub fn update_and_validate(
        &mut self,
        link: Link,
        signature: Option<&MessageSignature>,
        body: &Body,
        now_millis: i64,
    ) -> Option<Accepted> {
        match self {
            Self::AcceptUnsigned => Some(Accepted {
                link: Link::unsigned(link.sender),
                signature: None,
            }),
            Self::RejectAll => None,
            Self::Keyed {
                session,
                last,
                chain_valid,
            } => {
                let valid = !session.public.has_expired(now_millis, EXPIRY_GRACE_MILLIS)
                    && signature.is_some_and(|signature| {
                        session
                            .verifier
                            .verify(&signed_payload(&link, body), &signature[..])
                    })
                    && last.as_ref().is_none_or(|(last_link, last_signature)| {
                        // `message.equals(lastMessage)`: the same message again.
                        Some(last_signature) == signature && *last_link == link
                            || link.is_descendant_of(last_link)
                    });
                *chain_valid = *chain_valid && valid;
                if !*chain_valid {
                    return None;
                }
                let signature = signature.cloned();
                *last = signature.clone().map(|signature| (link, signature));
                Some(Accepted { link, signature })
            }
        }
    }
}
