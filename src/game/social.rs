//! What the social interactions and report screens see of this world, and the reporting
//! context's chat log kept in step with the chat.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use melon_assets::i18n::Lang;
use melon_gui::overlay::chat::log::Logged;
use melon_gui::screens::reporting::context::context;
use melon_gui::screens::reporting::log::LogView;
use melon_gui::screens::social::feed::{Feed, ListedPlayer, SkinRef, SocialFeed};
use melon_gui::text::StyledText;
use melon_gui::text::font::Font;
use melon_settings::options::{ChatVisibility, Config};

use super::InWorld;
use super::entity_models::PlayerModels;

/// The feed while a screen holds it, and the players seen leaving.
#[derive(Default)]
pub(super) struct Social {
    feed: Weak<RefCell<SocialFeed>>,
    /// `seenPlayers` that left the player list.
    departed: Vec<ListedPlayer>,
}

impl Social {
    /// A world joined: the reporting context's account, and a new chat log to follow.
    pub(super) fn joined(info: &melon_net::JoinInfo) -> Self {
        let mut reporting = context();
        reporting.set_account(info.mojang_token.as_deref());
        reporting.attach_log();
        Self::default()
    }
}

/// How the screens draw `id`'s skin: fetched, else the default one by id.
fn skin_ref(players: &PlayerModels, id: uuid::Uuid) -> SkinRef {
    let look = players.for_profile(id);
    SkinRef {
        texture: look.texture,
        slim: std::ptr::eq(look.model, &raw const players.slim),
    }
}

impl InWorld {
    /// The feed for a social or report screen, made on first use and filled at once.
    pub fn social_feed(&mut self, config: &Config) -> Feed {
        if let Some(feed) = self.social.feed.upgrade() {
            return feed;
        }
        let feed: Feed = Rc::new(RefCell::new(SocialFeed::default()));
        self.fill_feed(&mut feed.borrow_mut(), config);
        self.social.feed = Rc::downgrade(&feed);
        feed
    }

    /// The players, the server's name and the chat setting into `feed`.
    fn fill_feed(&mut self, feed: &mut SocialFeed, config: &Config) {
        feed.own = self.uuid;
        feed.online = self
            .players
            .iter()
            .map(|(&id, entry)| ListedPlayer {
                id,
                name: entry.name.clone(),
                verifiable: self.signing.secure.session_of(id).is_some(),
                textures: entry.textures.clone(),
            })
            .collect();
        let players = &self.players;
        self.social
            .departed
            .retain(|player| !players.contains_key(&player.id));
        feed.departed.clone_from(&self.social.departed);
        feed.server_name = match self.integrated_server() {
            Some(server) => server.motd().unwrap_or_default(),
            None => context().server_name().to_owned(),
        };
        feed.multiplayer = self.is_multiplayer_server();
        // `ChatAbilities.canReceivePlayerMessages`: chat shown in full.
        feed.receives_player_chat = config.chat.visibility == ChatVisibility::Full;
    }

    /// `isMultiplayerServer`: a remote server, or this world opened to LAN.
    pub fn is_multiplayer_server(&self) -> bool {
        self.integrated_server()
            .is_none_or(|server| server.published().is_some())
    }

    /// `ClientPacketListener.seenPlayers`: someone left the player list.
    pub(super) fn player_left(&mut self, id: uuid::Uuid) {
        let Some(entry) = self.players.get(&id) else {
            return;
        };
        let verifiable = self.signing.secure.session_of(id).is_some();
        self.social.departed.retain(|player| player.id != id);
        self.social.departed.push(ListedPlayer {
            id,
            name: entry.name.clone(),
            verifiable,
            textures: entry.textures.clone(),
        });
    }

    /// The players seen here, for the world the player goes on to (`TransferState.seenPlayers`,
    /// `CommonListenerCookie.seenPlayers`): who left the player list and who is still on it.
    pub fn take_seen_players(&mut self) -> Vec<ListedPlayer> {
        let online: Vec<_> = self
            .players
            .keys()
            .copied()
            .filter(|id| *id != self.uuid)
            .collect();
        for id in online {
            self.player_left(id);
        }
        std::mem::take(&mut self.social.departed)
    }

    /// The players seen before this world, of [`Self::take_seen_players`].
    pub fn remember_players(&mut self, seen: Vec<ListedPlayer>) {
        self.social.departed = seen;
    }

    /// Every frame: the chat's new lines into the reporting context, and the feed
    /// refreshed while a screen holds it.
    pub fn refresh_social(
        &mut self,
        players: &mut PlayerModels,
        config: &Config,
        (lang, font): (&Lang, &Font),
    ) {
        context().sync_log(&self.chat.log);
        let Some(feed) = self.social.feed.upgrade() else {
            return;
        };
        let mut feed = feed.borrow_mut();
        for message in std::mem::take(&mut feed.outbox) {
            // `addClientSystemMessage`.
            self.chat
                .add_client_message(StyledText::from_component(&message, lang), font);
        }
        self.fill_feed(&mut feed, config);
        let mut skins = std::collections::HashMap::new();
        for player in feed.online.iter().chain(&feed.departed) {
            players.request(player.id, player.textures.as_deref());
            skins.insert(player.id, skin_ref(players, player.id));
        }
        let reporting = context();
        let log = reporting.log();
        for id in log.start()..log.next_id() {
            if let Some(Logged::Player { message, .. }) = log.lookup(id) {
                let sender = message.sender();
                skins
                    .entry(sender)
                    .or_insert_with(|| skin_ref(players, sender));
            }
        }
        drop(reporting);
        feed.skins = skins;
    }
}
