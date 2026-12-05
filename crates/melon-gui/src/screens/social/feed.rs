//! What the social and report screens read of the world, which the game refreshes every
//! frame while one of them is open (vanilla reads `ClientPacketListener` directly).

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use melon_base::gfx::TextureId;
use melon_protocol::component::Component;
use uuid::Uuid;

use crate::overlay::chat::log::Logged;
use crate::screens::reporting::log::LogView;

/// A player of the player list (`PlayerInfo`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListedPlayer {
    pub id: Uuid,
    /// `getProfile().name()`.
    pub name: String,
    /// `hasVerifiableChat`: a chat session is known.
    pub verifiable: bool,
    /// The `textures` property, for a skin report's address.
    pub textures: Option<Box<str>>,
}

/// A player's skin as the screens draw it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SkinRef {
    pub texture: TextureId,
    pub slim: bool,
}

/// The world as the social screens see it.
#[derive(Default)]
pub struct SocialFeed {
    /// This player.
    pub own: Uuid,
    /// `getOnlinePlayerIds` with their `PlayerInfo`.
    pub online: Vec<ListedPlayer>,
    /// `getSeenPlayers` no longer online.
    pub departed: Vec<ListedPlayer>,
    /// Every known player's skin.
    pub skins: HashMap<Uuid, SkinRef>,
    /// The skin of a player not in [`Self::skins`]: Steve's.
    pub fallback_skin: Option<SkinRef>,
    /// The server's name, or the integrated server's MOTD.
    pub server_name: String,
    /// `isMultiplayerServer`: a remote server, or a world opened to LAN.
    pub multiplayer: bool,
    /// `chatAbilities().canReceivePlayerMessages()`.
    pub receives_player_chat: bool,
    /// `addClientSystemMessage`s for the game to put in the chat.
    pub outbox: Vec<Component>,
}

/// The shared handle screens keep.
pub type Feed = Rc<RefCell<SocialFeed>>;

impl SocialFeed {
    /// The skin to draw for `id`.
    #[must_use]
    pub fn skin(&self, id: Uuid) -> Option<SkinRef> {
        self.skins.get(&id).copied().or(self.fallback_skin)
    }

    /// `getPlayerInfo`.
    #[must_use]
    pub fn online_player(&self, id: Uuid) -> Option<&ListedPlayer> {
        self.online.iter().find(|player| player.id == id)
    }

    /// A player online or seen before.
    #[must_use]
    pub fn seen_player(&self, id: Uuid) -> Option<&ListedPlayer> {
        self.online_player(id)
            .or_else(|| self.departed.iter().find(|player| player.id == id))
    }

    /// `collectProfilesFromChatLog`: senders of signed messages in `log`, newest first.
    #[must_use]
    pub fn chat_profiles(log: &impl LogView) -> Vec<(Uuid, String)> {
        let mut out: Vec<(Uuid, String)> = Vec::new();
        for id in (log.start()..log.next_id()).rev() {
            if let Some(Logged::Player { name, message, .. }) = log.lookup(id)
                && message.signature.is_some()
            {
                let sender = message.sender();
                match out.iter_mut().find(|(known, _)| *known == sender) {
                    // `Object2ObjectLinkedOpenHashMap.put`: the place stays, the value changes.
                    Some(entry) => entry.1.clone_from(name),
                    None => out.push((sender, name.clone())),
                }
            }
        }
        out
    }

    /// `PauseScreen`: in singleplayer, whether anyone else was ever here to report.
    #[must_use]
    pub fn anyone_to_report(&self) -> bool {
        self.online
            .iter()
            .chain(&self.departed)
            .any(|player| player.id != self.own)
    }
}
