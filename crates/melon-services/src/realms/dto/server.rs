//! A Realm: `RealmsServer`, `RealmsServerList`, `PlayerInfo`, `RealmsSlot`,
//! `RealmsWorldOptions`, `RealmsSetting`, and the bodies that change them.

use super::region::RegionSelectionPreferenceDto;
use crate::realms::message::RealmsMessage;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::cmp::Ordering;
use std::collections::BTreeMap;
use uuid::Uuid;

/// `RealmsServer.State`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum State {
    /// `CLOSED`.
    #[default]
    Closed,
    /// `OPEN`.
    Open,
    /// `UNINITIALIZED`: bought but no world yet.
    Uninitialized,
}

/// `RealmsServer.WorldType`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum WorldType {
    /// `NORMAL`.
    #[default]
    Normal,
    /// `MINIGAME`.
    Minigame,
    /// `ADVENTUREMAP`.
    Adventuremap,
    /// `EXPERIENCE`.
    Experience,
    /// `INSPIRATION`.
    Inspiration,
    /// `UNKNOWN`.
    Unknown,
}

impl WorldType {
    /// `toString()`: the constant's name, as `fetchWorldTemplates` puts it in the URL.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Normal => "NORMAL",
            Self::Minigame => "MINIGAME",
            Self::Adventuremap => "ADVENTUREMAP",
            Self::Experience => "EXPERIENCE",
            Self::Inspiration => "INSPIRATION",
            Self::Unknown => "UNKNOWN",
        }
    }

    /// `getDisplayName`'s key: `mco.backup.entry.worldType.<type>`.
    #[must_use]
    pub fn display_name_key(self) -> &'static str {
        match self {
            Self::Normal => "mco.backup.entry.worldType.normal",
            Self::Minigame => "mco.backup.entry.worldType.minigame",
            Self::Adventuremap => "mco.backup.entry.worldType.adventureMap",
            Self::Experience => "mco.backup.entry.worldType.experience",
            Self::Inspiration => "mco.backup.entry.worldType.inspiration",
            Self::Unknown => "mco.backup.entry.worldType.unknown",
        }
    }
}

/// `RealmsServer.Compatibility`: the Realm's world version against this client's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Compatibility {
    /// `UNVERIFIABLE`.
    #[default]
    Unverifiable,
    /// `INCOMPATIBLE`.
    Incompatible,
    /// `RELEASE_TYPE_INCOMPATIBLE`.
    ReleaseTypeIncompatible,
    /// `NEEDS_DOWNGRADE`.
    NeedsDowngrade,
    /// `NEEDS_UPGRADE`.
    NeedsUpgrade,
    /// `COMPATIBLE`.
    Compatible,
}

impl Compatibility {
    /// `isCompatible`.
    #[must_use]
    pub fn is_compatible(self) -> bool {
        self == Self::Compatible
    }

    /// `needsUpgrade`.
    #[must_use]
    pub fn needs_upgrade(self) -> bool {
        self == Self::NeedsUpgrade
    }

    /// `needsDowngrade`.
    #[must_use]
    pub fn needs_downgrade(self) -> bool {
        self == Self::NeedsDowngrade
    }
}

/// `UUIDTypeAdapter` on read: dashed or undashed; missing or `null` is the nil UUID.
fn uuid_or_nil<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Uuid, D::Error> {
    match Option::<String>::deserialize(deserializer)? {
        Some(text) => Uuid::parse_str(&text).map_err(D::Error::custom),
        None => Ok(Uuid::nil()),
    }
}

/// `PlayerInfo`: an invited player.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PlayerInfo {
    /// `name`.
    #[serde(default, deserialize_with = "crate::json::nullable")]
    pub name: String,
    /// `uuid`.
    #[serde(
        default,
        serialize_with = "crate::json::uuid_undashed::serialize",
        deserialize_with = "uuid_or_nil"
    )]
    pub uuid: Uuid,
    /// `operator`.
    #[serde(default, deserialize_with = "crate::json::nullable")]
    pub operator: bool,
    /// `accepted`: whether the invite was accepted.
    #[serde(default, deserialize_with = "crate::json::nullable")]
    pub accepted: bool,
    /// `online`.
    #[serde(default, deserialize_with = "crate::json::nullable")]
    pub online: bool,
}

/// `RealmsSetting`: a named slot setting (only `hardcore` today).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RealmsSetting {
    /// `name`.
    #[serde(default, deserialize_with = "crate::json::nullable")]
    pub name: String,
    /// `value`.
    #[serde(default, deserialize_with = "crate::json::nullable")]
    pub value: String,
}

impl RealmsSetting {
    /// `hardcoreSetting`.
    #[must_use]
    pub fn hardcore_setting(hardcore: bool) -> Self {
        Self {
            name: "hardcore".to_owned(),
            value: hardcore.to_string(),
        }
    }

    /// `isHardcore`: the first `hardcore` setting's value (`Boolean.parseBoolean`).
    #[must_use]
    pub fn is_hardcore(settings: &[Self]) -> bool {
        settings
            .iter()
            .find(|setting| setting.name == "hardcore")
            .is_some_and(|setting| setting.value.eq_ignore_ascii_case("true"))
    }
}

/// `RealmsWorldOptions`: one slot's world settings.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize)]
pub struct RealmsWorldOptions {
    /// `spawnProtection`.
    #[serde(rename = "spawnProtection")]
    pub spawn_protection: i32,
    /// `forceGameMode`.
    #[serde(rename = "forceGameMode")]
    pub force_game_mode: bool,
    /// `difficulty`: `Difficulty.getId`.
    pub difficulty: i32,
    /// `gameMode`: `GameType.getId`.
    #[serde(rename = "gameMode")]
    pub game_mode: i32,
    /// `slotName`: blank shows [`Self::slot_name`]'s defaults.
    #[serde(rename = "slotName")]
    pub raw_slot_name: String,
    /// `version`: the world's game version.
    pub version: String,
    /// `compatibility`.
    pub compatibility: Compatibility,
    /// `worldTemplateId`.
    #[serde(rename = "worldTemplateId")]
    pub template_id: i64,
    /// `worldTemplateImage`.
    #[serde(rename = "worldTemplateImage", skip_serializing_if = "Option::is_none")]
    pub template_image: Option<String>,
    /// `empty` (`@Exclude`): an unused slot's placeholder options.
    #[serde(skip)]
    pub empty: bool,
}

/// `RealmsWorldOptions` as Gson reads it: everything nullable.
#[derive(Default, Deserialize)]
#[serde(default)]
struct RawWorldOptions {
    #[serde(rename = "spawnProtection")]
    spawn_protection: Option<i32>,
    #[serde(rename = "forceGameMode")]
    force_game_mode: Option<bool>,
    difficulty: Option<i32>,
    #[serde(rename = "gameMode")]
    game_mode: Option<i32>,
    #[serde(rename = "slotName")]
    slot_name: Option<String>,
    version: Option<String>,
    #[serde(deserialize_with = "crate::realms::json::lenient_enum")]
    compatibility: Option<Compatibility>,
    #[serde(rename = "worldTemplateId")]
    template_id: Option<i64>,
    #[serde(rename = "worldTemplateImage")]
    template_image: Option<String>,
}

impl Default for RealmsWorldOptions {
    /// `createDefaults`.
    fn default() -> Self {
        Self {
            spawn_protection: 0,
            force_game_mode: false,
            difficulty: 2,
            game_mode: 0,
            raw_slot_name: String::new(),
            version: String::new(),
            compatibility: Compatibility::Unverifiable,
            template_id: -1,
            template_image: None,
            empty: false,
        }
    }
}

impl RealmsWorldOptions {
    /// `new RealmsWorldOptions(spawnProtection, difficulty, gameMode, forceGameMode, slotName,
    /// version, compatibility)`.
    #[must_use]
    pub fn new(
        spawn_protection: i32,
        difficulty: i32,
        game_mode: i32,
        force_game_mode: bool,
        slot_name: impl Into<String>,
        version: impl Into<String>,
        compatibility: Compatibility,
    ) -> Self {
        Self {
            spawn_protection,
            force_game_mode,
            difficulty,
            game_mode,
            raw_slot_name: slot_name.into(),
            version: version.into(),
            compatibility,
            ..Self::default()
        }
    }

    /// `createDefaultsWith(gameMode, difficulty, hardcore, version, worldName)` (hardcore is
    /// a slot setting, not an option).
    #[must_use]
    pub fn create_defaults_with(
        game_mode: i32,
        difficulty: i32,
        version: impl Into<String>,
        world_name: impl Into<String>,
    ) -> Self {
        Self {
            difficulty,
            game_mode,
            raw_slot_name: world_name.into(),
            version: version.into(),
            ..Self::default()
        }
    }

    /// `createEmptyDefaults`.
    #[must_use]
    pub fn create_empty_defaults() -> Self {
        Self {
            empty: true,
            ..Self::default()
        }
    }

    /// `parse` + `finalize`: `null` text is the defaults, `null` fields their defaults.
    ///
    /// # Errors
    ///
    /// When the text isn't such JSON.
    pub fn parse(json: &str) -> Result<Self, serde_json::Error> {
        let raw: Option<RawWorldOptions> = serde_json::from_str(json)?;
        Ok(raw.map_or_else(Self::default, Self::from_raw))
    }

    fn from_raw(raw: RawWorldOptions) -> Self {
        let defaults = Self::default();
        Self {
            spawn_protection: raw.spawn_protection.unwrap_or(defaults.spawn_protection),
            force_game_mode: raw.force_game_mode.unwrap_or(defaults.force_game_mode),
            difficulty: raw.difficulty.unwrap_or(defaults.difficulty),
            game_mode: raw.game_mode.unwrap_or(defaults.game_mode),
            raw_slot_name: raw.slot_name.unwrap_or_default(),
            version: raw.version.unwrap_or_default(),
            compatibility: raw.compatibility.unwrap_or_default(),
            template_id: raw.template_id.unwrap_or(defaults.template_id),
            template_image: raw.template_image,
            empty: false,
        }
    }

    /// `getSlotName(i)`: the name, else `mco.configure.world.slot.empty` for an empty slot,
    /// else [`Self::default_slot_name`].
    #[must_use]
    pub fn slot_name(&self, slot: i32) -> RealmsMessage {
        if self.raw_slot_name.trim().is_empty() {
            if self.empty {
                RealmsMessage::translatable("mco.configure.world.slot.empty")
            } else {
                Self::default_slot_name(slot)
            }
        } else {
            RealmsMessage::literal(self.raw_slot_name.clone())
        }
    }

    /// `getDefaultSlotName(i)`: `mco.configure.world.slot` with the slot number.
    #[must_use]
    pub fn default_slot_name(slot: i32) -> RealmsMessage {
        RealmsMessage::translatable_with(
            "mco.configure.world.slot",
            vec![RealmsMessage::literal(slot.to_string())],
        )
    }

    /// `copy`: the constructor's fields only; the template and `empty` are dropped.
    #[must_use]
    pub fn copy(&self) -> Self {
        Self::new(
            self.spawn_protection,
            self.difficulty,
            self.game_mode,
            self.force_game_mode,
            self.raw_slot_name.clone(),
            self.version.clone(),
            self.compatibility,
        )
    }
}

/// `RealmsSlot`: a world slot (1 to 3).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct RealmsSlot {
    /// `slotId`.
    pub slot_id: i32,
    /// `options`.
    pub options: RealmsWorldOptions,
    /// `settings`.
    pub settings: Vec<RealmsSetting>,
}

impl RealmsSlot {
    /// `defaults(slotId)`: empty options, not hardcore.
    #[must_use]
    pub fn defaults(slot_id: i32) -> Self {
        Self {
            slot_id,
            options: RealmsWorldOptions::create_empty_defaults(),
            settings: vec![RealmsSetting::hardcore_setting(false)],
        }
    }

    /// `copy`.
    #[must_use]
    pub fn copy(&self) -> Self {
        Self {
            slot_id: self.slot_id,
            options: self.options.copy(),
            settings: self.settings.clone(),
        }
    }

    /// `isHardcore`.
    #[must_use]
    pub fn is_hardcore(&self) -> bool {
        RealmsSetting::is_hardcore(&self.settings)
    }
}

impl Serialize for RealmsSlot {
    /// The options as an embedded object (`RealmsWorldOptionsJsonAdapter.write`).
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Out<'a> {
            #[serde(rename = "slotId")]
            slot_id: i32,
            options: &'a RealmsWorldOptions,
            settings: &'a [RealmsSetting],
        }
        Out {
            slot_id: self.slot_id,
            options: &self.options,
            settings: &self.settings,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for RealmsSlot {
    /// The options as a JSON string of their own (`RealmsWorldOptionsJsonAdapter.read`); an
    /// embedded object is read too.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Raw {
            #[serde(rename = "slotId", default)]
            slot_id: Option<i32>,
            #[serde(default)]
            options: Option<serde_json::Value>,
            #[serde(default)]
            settings: Option<Vec<RealmsSetting>>,
        }
        let raw = Raw::deserialize(deserializer)?;
        let options = match raw.options {
            None | Some(serde_json::Value::Null) => RealmsWorldOptions::default(),
            Some(serde_json::Value::String(json)) => {
                RealmsWorldOptions::parse(&json).map_err(D::Error::custom)?
            }
            Some(object @ serde_json::Value::Object(_)) => {
                RealmsWorldOptions::parse(&object.to_string()).map_err(D::Error::custom)?
            }
            Some(other) => return Err(D::Error::custom(format!("Invalid slot options {other}"))),
        };
        Ok(Self {
            slot_id: raw.slot_id.unwrap_or(0),
            options,
            settings: raw.settings.unwrap_or_default(),
        })
    }
}

/// `RealmsServer`: a Realm as the service lists it, after `finalize`.
///
/// Equality is vanilla's `equals`: the id, name, description, state, owner and expiry only.
#[derive(Clone, Debug, Serialize)]
pub struct RealmsServer {
    /// `id`; -1 when unknown.
    pub id: i64,
    /// `remoteSubscriptionId`.
    #[serde(
        rename = "remoteSubscriptionId",
        skip_serializing_if = "Option::is_none"
    )]
    pub remote_subscription_id: Option<String>,
    /// `name`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// `motd`: the description.
    pub motd: String,
    /// `state`.
    pub state: State,
    /// `owner`: the owner's name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    /// `ownerUUID`.
    #[serde(
        rename = "ownerUUID",
        serialize_with = "crate::json::uuid_undashed::serialize"
    )]
    pub owner_uuid: Uuid,
    /// `players`: invited players, accepted first, then by name.
    pub players: Vec<PlayerInfo>,
    /// `slots` as listed (`slotList`).
    #[serde(rename = "slots")]
    pub slot_list: Vec<RealmsSlot>,
    /// `slots` (`@Exclude`): by slot id, 1 to 3 always present.
    #[serde(skip)]
    pub slots: BTreeMap<i32, RealmsSlot>,
    /// `expired`.
    pub expired: bool,
    /// `expiredTrial`.
    #[serde(rename = "expiredTrial")]
    pub expired_trial: bool,
    /// `daysLeft`.
    #[serde(rename = "daysLeft")]
    pub days_left: i32,
    /// `worldType`.
    #[serde(rename = "worldType")]
    pub world_type: WorldType,
    /// `isHardcore`.
    #[serde(rename = "isHardcore")]
    pub is_hardcore: bool,
    /// `gameMode`; -1 when unknown.
    #[serde(rename = "gameMode")]
    pub game_mode: i32,
    /// `activeSlot`; -1 when unknown.
    #[serde(rename = "activeSlot")]
    pub active_slot: i32,
    /// `minigameName`.
    #[serde(rename = "minigameName", skip_serializing_if = "Option::is_none")]
    pub minigame_name: Option<String>,
    /// `minigameId`; -1 when none.
    #[serde(rename = "minigameId")]
    pub minigame_id: i32,
    /// `minigameImage`: base64 PNG.
    #[serde(rename = "minigameImage", skip_serializing_if = "Option::is_none")]
    pub minigame_image: Option<String>,
    /// `parentWorldId` (`parentRealmId`); -1 unless this is a snapshot Realm.
    #[serde(rename = "parentWorldId")]
    pub parent_realm_id: i64,
    /// `parentWorldName`.
    #[serde(rename = "parentWorldName", skip_serializing_if = "Option::is_none")]
    pub parent_world_name: Option<String>,
    /// `activeVersion`.
    #[serde(rename = "activeVersion")]
    pub active_version: String,
    /// `compatibility`.
    pub compatibility: Compatibility,
    /// `regionSelectionPreference`.
    #[serde(rename = "regionSelectionPreference")]
    pub region_selection_preference: RegionSelectionPreferenceDto,
}

/// `RealmsServer` as Gson reads it: everything nullable, `finalize` fills the gaps.
#[derive(Default, Deserialize)]
#[serde(default)]
struct RawServer {
    id: Option<i64>,
    #[serde(rename = "remoteSubscriptionId")]
    remote_subscription_id: Option<String>,
    name: Option<String>,
    motd: Option<String>,
    #[serde(deserialize_with = "crate::realms::json::lenient_enum")]
    state: Option<State>,
    owner: Option<String>,
    #[serde(rename = "ownerUUID", deserialize_with = "uuid_option")]
    owner_uuid: Option<Uuid>,
    players: Option<Vec<PlayerInfo>>,
    slots: Option<Vec<RealmsSlot>>,
    expired: Option<bool>,
    #[serde(rename = "expiredTrial")]
    expired_trial: Option<bool>,
    #[serde(rename = "daysLeft")]
    days_left: Option<i32>,
    #[serde(
        rename = "worldType",
        deserialize_with = "crate::realms::json::lenient_enum"
    )]
    world_type: Option<WorldType>,
    #[serde(rename = "isHardcore")]
    is_hardcore: Option<bool>,
    #[serde(rename = "gameMode")]
    game_mode: Option<i32>,
    #[serde(rename = "activeSlot")]
    active_slot: Option<i32>,
    #[serde(rename = "minigameName")]
    minigame_name: Option<String>,
    #[serde(rename = "minigameId")]
    minigame_id: Option<i32>,
    #[serde(rename = "minigameImage")]
    minigame_image: Option<String>,
    #[serde(rename = "parentWorldId")]
    parent_realm_id: Option<i64>,
    #[serde(rename = "parentWorldName")]
    parent_world_name: Option<String>,
    #[serde(rename = "activeVersion")]
    active_version: Option<String>,
    #[serde(deserialize_with = "crate::realms::json::lenient_enum")]
    compatibility: Option<Compatibility>,
    #[serde(rename = "regionSelectionPreference")]
    region_selection_preference: Option<RegionSelectionPreferenceDto>,
}

fn uuid_option<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Uuid>, D::Error> {
    crate::json::uuid_undashed::deserialize_option(deserializer)
}

impl Default for RealmsServer {
    /// `new RealmsServer()`: what a failed parse returns (no `finalize`, so no slot map).
    fn default() -> Self {
        Self {
            id: -1,
            remote_subscription_id: None,
            name: None,
            motd: String::new(),
            state: State::Closed,
            owner: None,
            owner_uuid: Uuid::nil(),
            players: Vec::new(),
            slot_list: create_empty_slots(),
            slots: BTreeMap::new(),
            expired: false,
            expired_trial: false,
            days_left: 0,
            world_type: WorldType::Normal,
            is_hardcore: false,
            game_mode: -1,
            active_slot: -1,
            minigame_name: None,
            minigame_id: -1,
            minigame_image: None,
            parent_realm_id: -1,
            parent_world_name: None,
            active_version: String::new(),
            compatibility: Compatibility::Unverifiable,
            region_selection_preference: RegionSelectionPreferenceDto::DEFAULT,
        }
    }
}

/// `createEmptySlots`.
fn create_empty_slots() -> Vec<RealmsSlot> {
    (1..=3).map(RealmsSlot::defaults).collect()
}

impl PartialEq for RealmsServer {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
            && self.name == other.name
            && self.motd == other.motd
            && self.state == other.state
            && self.owner == other.owner
            && self.expired == other.expired
    }
}

impl Eq for RealmsServer {}

impl std::hash::Hash for RealmsServer {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        (
            self.id,
            &self.name,
            &self.motd,
            self.state,
            &self.owner,
            self.expired,
        )
            .hash(state);
    }
}

impl<'de> Deserialize<'de> for RealmsServer {
    /// Gson's read plus `finalize`.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(Self::finalize(RawServer::deserialize(deserializer)?))
    }
}

impl RealmsServer {
    /// `RealmsServer.parse`: [`Self::default`] (logged) when the text isn't a server.
    #[must_use]
    pub fn parse(json: &str) -> Self {
        match crate::realms::json::gson_from_str::<Self>(json) {
            Ok(Some(server)) => server,
            Ok(None) => {
                melon_base::warn!("Could not parse McoServer: {json}");
                Self::default()
            }
            Err(error) => {
                melon_base::warn!("Could not parse McoServer: {error}");
                Self::default()
            }
        }
    }

    /// `finalize`: defaults for the missing fields, players sorted, the slot map filled.
    fn finalize(raw: RawServer) -> Self {
        let defaults = Self::default();
        let mut server = Self {
            id: raw.id.unwrap_or(defaults.id),
            remote_subscription_id: raw.remote_subscription_id,
            name: raw.name,
            motd: raw.motd.unwrap_or_default(),
            state: raw.state.unwrap_or_default(),
            owner: raw.owner,
            owner_uuid: raw.owner_uuid.unwrap_or_else(Uuid::nil),
            players: raw.players.unwrap_or_default(),
            slot_list: raw.slots.unwrap_or_else(create_empty_slots),
            slots: BTreeMap::new(),
            expired: raw.expired.unwrap_or_default(),
            expired_trial: raw.expired_trial.unwrap_or_default(),
            days_left: raw.days_left.unwrap_or_default(),
            world_type: raw.world_type.unwrap_or_default(),
            is_hardcore: raw.is_hardcore.unwrap_or_default(),
            game_mode: raw.game_mode.unwrap_or(defaults.game_mode),
            active_slot: raw.active_slot.unwrap_or(defaults.active_slot),
            minigame_name: raw.minigame_name,
            minigame_id: raw.minigame_id.unwrap_or(defaults.minigame_id),
            minigame_image: raw.minigame_image,
            parent_realm_id: raw.parent_realm_id.unwrap_or(defaults.parent_realm_id),
            parent_world_name: raw.parent_world_name,
            active_version: raw.active_version.unwrap_or_default(),
            compatibility: raw.compatibility.unwrap_or_default(),
            region_selection_preference: raw.region_selection_preference.unwrap_or_default(),
        };
        server.sort_invited();
        server.finalize_slots();
        server
    }

    /// `sortInvited`: accepted first, then by lowercase name.
    fn sort_invited(&mut self) {
        self.players.sort_by(|a, b| {
            b.accepted
                .cmp(&a.accepted)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
    }

    /// `finalizeSlots`.
    fn finalize_slots(&mut self) {
        for slot in &self.slot_list {
            self.slots.insert(slot.slot_id, slot.clone());
        }
        for id in 1..=3 {
            self.slots
                .entry(id)
                .or_insert_with(|| RealmsSlot::defaults(id));
        }
    }

    /// `isCompatible`.
    #[must_use]
    pub fn is_compatible(&self) -> bool {
        self.compatibility.is_compatible()
    }

    /// `needsUpgrade`.
    #[must_use]
    pub fn needs_upgrade(&self) -> bool {
        self.compatibility.needs_upgrade()
    }

    /// `needsDowngrade`.
    #[must_use]
    pub fn needs_downgrade(&self) -> bool {
        self.compatibility.needs_downgrade()
    }

    /// `shouldPlayButtonBeActive`: open, not expired, and compatible, upgradable or owned by
    /// `local_player` (`isSelfOwnedServer`).
    #[must_use]
    pub fn should_play_button_be_active(&self, local_player: Uuid) -> bool {
        let active = !self.expired && self.state == State::Open;
        active && (self.is_compatible() || self.needs_upgrade() || self.owner_uuid == local_player)
    }

    /// `isSnapshotRealm`.
    #[must_use]
    pub fn is_snapshot_realm(&self) -> bool {
        self.parent_realm_id != -1
    }

    /// `isMinigameActive`.
    #[must_use]
    pub fn is_minigame_active(&self) -> bool {
        self.world_type == WorldType::Minigame
    }

    /// The slot, or its defaults when the map lacks it (a [`Self::default`] server).
    #[must_use]
    pub fn slot(&self, slot_id: i32) -> RealmsSlot {
        self.slots
            .get(&slot_id)
            .cloned()
            .unwrap_or_else(|| RealmsSlot::defaults(slot_id))
    }

    /// `getWorldName(slotId)`: the slot's name, after the Realm's as `name (slot)` when it has
    /// one; `resolve` turns the slot name into text (`I18n.get`).
    #[must_use]
    pub fn world_name(&self, slot_id: i32, resolve: &dyn Fn(&RealmsMessage) -> String) -> String {
        let slot_name = resolve(&self.slot(slot_id).options.slot_name(slot_id));
        match &self.name {
            None => slot_name,
            Some(name) => format!("{name} ({slot_name})"),
        }
    }

    /// `copy`: slots through [`RealmsSlot::copy`] / `cloneSlots`.
    #[must_use]
    pub fn copy(&self) -> Self {
        let mut copy = self.clone();
        copy.slot_list = self.slot_list.iter().map(RealmsSlot::copy).collect();
        copy.slots = self
            .slots
            .iter()
            .map(|(id, slot)| {
                (
                    *id,
                    RealmsSlot {
                        slot_id: *id,
                        options: slot.options.copy(),
                        settings: slot.settings.clone(),
                    },
                )
            })
            .collect();
        copy
    }

    /// `McoServerComparator(owner).compare`: snapshot Realms, uninitialized, expired trials,
    /// `ref_owner`'s, unexpired, open first; then by id.
    #[must_use]
    pub fn mco_compare(a: &Self, b: &Self, ref_owner: &str) -> Ordering {
        let true_first = |x: bool, y: bool| y.cmp(&x);
        let owned = |server: &Self| server.owner.as_deref() == Some(ref_owner);
        true_first(a.is_snapshot_realm(), b.is_snapshot_realm())
            .then_with(|| {
                true_first(
                    a.state == State::Uninitialized,
                    b.state == State::Uninitialized,
                )
            })
            .then_with(|| true_first(a.expired_trial, b.expired_trial))
            .then_with(|| true_first(owned(a), owned(b)))
            .then_with(|| a.expired.cmp(&b.expired))
            .then_with(|| true_first(a.state == State::Open, b.state == State::Open))
            .then_with(|| a.id.cmp(&b.id))
    }
}

/// `RealmsServerList`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RealmsServerList {
    /// `servers`.
    #[serde(default, deserialize_with = "crate::json::nullable")]
    pub servers: Vec<RealmsServer>,
}

impl RealmsServerList {
    /// `RealmsServerList.parse`: empty (logged) when the text isn't a list.
    #[must_use]
    pub fn parse(json: &str) -> Self {
        match crate::realms::json::gson_from_str::<Self>(json) {
            Ok(Some(list)) => list,
            Ok(None) => {
                melon_base::warn!("Could not parse McoServerList: {json}");
                Self::default()
            }
            Err(error) => {
                melon_base::warn!("Could not parse McoServerList: {error}");
                Self::default()
            }
        }
    }
}

/// `OutboundPlayer`: whom `invite` invites.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct OutboundPlayer {
    /// `name`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// `uuid`.
    #[serde(
        serialize_with = "crate::json::uuid_undashed::serialize",
        skip_serializing_if = "Option::is_none"
    )]
    pub uuid: Option<Uuid>,
}

/// `RealmsDescriptionDto`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RealmsDescriptionDto {
    /// `name`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// `description`.
    pub description: String,
}

/// `RealmsSlotUpdateDto`: a slot's options as `updateSlot` sends them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RealmsSlotUpdateDto {
    /// `slotId`.
    #[serde(rename = "slotId")]
    pub slot_id: i32,
    /// `spawnProtection`.
    #[serde(rename = "spawnProtection")]
    pub spawn_protection: i32,
    /// `forceGameMode`.
    #[serde(rename = "forceGameMode")]
    pub force_game_mode: bool,
    /// `difficulty`.
    pub difficulty: i32,
    /// `gameMode`.
    #[serde(rename = "gameMode")]
    pub game_mode: i32,
    /// `slotName`: `getSlotName(slotId)`, resolved to text.
    #[serde(rename = "slotName")]
    pub slot_name: String,
    /// `version`.
    pub version: String,
    /// `compatibility`.
    pub compatibility: Compatibility,
    /// `worldTemplateId`.
    #[serde(rename = "worldTemplateId")]
    pub template_id: i64,
    /// `worldTemplateImage`.
    #[serde(rename = "worldTemplateImage", skip_serializing_if = "Option::is_none")]
    pub template_image: Option<String>,
    /// `hardcore`.
    pub hardcore: bool,
}

impl RealmsSlotUpdateDto {
    /// `new RealmsSlotUpdateDto(slotId, options, hardcore)`; `resolve` turns the slot name
    /// into text (`I18n.get`).
    #[must_use]
    pub fn new(
        slot_id: i32,
        options: &RealmsWorldOptions,
        hardcore: bool,
        resolve: &dyn Fn(&RealmsMessage) -> String,
    ) -> Self {
        Self {
            slot_id,
            spawn_protection: options.spawn_protection,
            force_game_mode: options.force_game_mode,
            difficulty: options.difficulty,
            game_mode: options.game_mode,
            slot_name: resolve(&options.slot_name(slot_id)),
            version: options.version.clone(),
            compatibility: options.compatibility,
            template_id: options.template_id,
            template_image: options.template_image.clone(),
            hardcore,
        }
    }
}

/// `RealmsConfigurationDto`: what `updateConfiguration` posts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RealmsConfigurationDto {
    /// `options`.
    pub options: RealmsSlotUpdateDto,
    /// `settings`.
    pub settings: Vec<RealmsSetting>,
    /// `regionSelectionPreference`.
    #[serde(
        rename = "regionSelectionPreference",
        skip_serializing_if = "Option::is_none"
    )]
    pub region_selection_preference: Option<RegionSelectionPreferenceDto>,
    /// `description`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<RealmsDescriptionDto>,
}

/// `RealmsWorldResetDto`: what `resetWorldWithTemplate` posts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RealmsWorldResetDto {
    /// `seed`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seed: Option<String>,
    /// `worldTemplateId`.
    #[serde(rename = "worldTemplateId")]
    pub world_template_id: i64,
    /// `levelType`.
    #[serde(rename = "levelType")]
    pub level_type: i32,
    /// `generateStructures`.
    #[serde(rename = "generateStructures")]
    pub generate_structures: bool,
    /// `experiments`.
    pub experiments: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    const SERVER: &str = r#"{
        "id": 42, "remoteSubscriptionId": "sub", "owner": "Owner",
        "ownerUUID": "0123456789abcdef0123456789abcdef", "name": "My Realm",
        "motd": null, "state": "OPEN", "daysLeft": 12, "expired": false,
        "expiredTrial": false, "worldType": "NORMAL", "isHardcore": null,
        "players": [
            {"name": "zed", "uuid": "11111111222233334444555555555555", "operator": false, "accepted": true, "online": false},
            {"name": "Bob", "uuid": "11111111-2222-3333-4444-666666666666", "operator": true, "accepted": false, "online": true},
            {"name": "amy", "uuid": "11111111222233334444777777777777", "accepted": true}
        ],
        "minigameName": null, "minigameId": null, "minigameImage": null,
        "activeSlot": 2,
        "slots": [
            {"slotId": 1, "options": "{\"slotName\":\"Survival\",\"gameMode\":0,\"difficulty\":3,\"version\":\"26.4\",\"compatibility\":\"COMPATIBLE\",\"worldTemplateId\":-1}", "settings": [{"name":"hardcore","value":"true"}]},
            {"slotId": 2, "options": "{\"slotName\":\"\",\"compatibility\":\"BOGUS\"}", "settings": []}
        ],
        "activeVersion": "26.4", "compatibility": "NEEDS_UPGRADE",
        "regionSelectionPreference": {"regionSelectionPreference": 2, "preferredRegion": "NorthEurope"},
        "parentWorldId": null, "unknownField": [1, 2, 3]
    }"#;

    #[test]
    fn parses_and_finalizes_a_server() {
        let server = RealmsServer::parse(SERVER);
        assert_eq!(server.id, 42);
        assert_eq!(server.name.as_deref(), Some("My Realm"));
        assert_eq!(server.motd, "");
        assert_eq!(server.state, State::Open);
        assert_eq!(
            server.owner_uuid.simple().to_string(),
            "0123456789abcdef0123456789abcdef"
        );
        assert_eq!(server.minigame_id, -1);
        assert_eq!(server.parent_realm_id, -1);
        assert!(!server.is_snapshot_realm());
        assert!(server.needs_upgrade());
        let names: Vec<_> = server.players.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["amy", "zed", "Bob"]);
        assert_eq!(server.slots.len(), 3);
        let slot1 = &server.slots[&1];
        assert!(slot1.is_hardcore());
        assert_eq!(slot1.options.difficulty, 3);
        assert_eq!(slot1.options.compatibility, Compatibility::Compatible);
        assert_eq!(
            slot1.options.slot_name(1),
            RealmsMessage::literal("Survival")
        );
        let slot2 = &server.slots[&2];
        assert_eq!(slot2.options.compatibility, Compatibility::Unverifiable);
        assert_eq!(slot2.options.difficulty, 2);
        assert_eq!(
            slot2.options.slot_name(2),
            RealmsWorldOptions::default_slot_name(2)
        );
        // Slot 3 was filled with empty defaults.
        assert!(server.slots[&3].options.empty);
        assert_eq!(
            server.slots[&3].options.slot_name(3),
            RealmsMessage::translatable("mco.configure.world.slot.empty")
        );
        assert_eq!(
            server.region_selection_preference,
            RegionSelectionPreferenceDto::new(
                super::super::RegionSelectionPreference::Manual,
                Some(super::super::RealmsRegion::NorthEurope)
            )
        );
        let english = |m: &RealmsMessage| match m {
            RealmsMessage::Literal(text) => text.clone(),
            other => format!("<{other}>"),
        };
        assert_eq!(server.world_name(1, &english), "My Realm (Survival)");
        let local = Uuid::parse_str("0123456789abcdef0123456789abcdef").unwrap();
        assert!(server.should_play_button_be_active(local));
        assert!(server.should_play_button_be_active(Uuid::nil()));
    }

    #[test]
    fn missing_fields_take_vanilla_defaults() {
        let server = RealmsServer::parse(r#"{"id": 7, "state": "SLEEPING", "worldType": null}"#);
        assert_eq!(server.id, 7);
        assert_eq!(server.state, State::Closed);
        assert_eq!(server.world_type, WorldType::Normal);
        assert_eq!(server.game_mode, -1);
        assert_eq!(server.active_slot, -1);
        assert_eq!(server.slot_list.len(), 3);
        assert_eq!(server.slots.len(), 3);
        assert_eq!(
            server.region_selection_preference,
            RegionSelectionPreferenceDto::DEFAULT
        );
        // Not a server at all: `new RealmsServer()`.
        let broken = RealmsServer::parse("[1]");
        assert_eq!(broken.id, -1);
        assert_eq!(broken.slots.len(), 0);
        assert_eq!(RealmsServer::parse("null").id, -1);
    }

    #[test]
    fn server_list() {
        let list = RealmsServerList::parse(&format!(r#"{{"servers":[{SERVER},{{"id":1}}]}}"#));
        assert_eq!(list.servers.len(), 2);
        assert_eq!(list.servers[1].slots.len(), 3);
        assert_eq!(
            RealmsServerList::parse(r#"{"servers":null}"#).servers.len(),
            0
        );
        assert_eq!(RealmsServerList::parse("garbage").servers.len(), 0);
        // One malformed server fails the list, as Gson's read does.
        assert_eq!(
            RealmsServerList::parse(r#"{"servers":[{"id":"x"}]}"#)
                .servers
                .len(),
            0
        );
    }

    #[test]
    fn comparator_orders_like_mco_server_comparator() {
        let server = |id: i64, owner: &str, state: State, parent: i64| RealmsServer {
            id,
            owner: Some(owner.into()),
            state,
            parent_realm_id: parent,
            ..RealmsServer::default()
        };
        let mut servers = [
            server(5, "other", State::Open, -1),
            server(4, "me", State::Closed, -1),
            server(3, "other", State::Closed, -1),
            server(2, "other", State::Uninitialized, -1),
            server(9, "other", State::Open, 1),
        ];
        servers.sort_by(|a, b| RealmsServer::mco_compare(a, b, "me"));
        let ids: Vec<_> = servers.iter().map(|s| s.id).collect();
        assert_eq!(ids, [9, 2, 4, 5, 3]);
    }

    #[test]
    fn update_bodies_serialize_like_gson() {
        let options = RealmsWorldOptions::create_defaults_with(1, 3, "26.4", "");
        let resolve = |m: &RealmsMessage| match m {
            RealmsMessage::Translatable { args, .. } => format!("World {}", args[0]),
            other => other.to_string(),
        };
        let dto = RealmsConfigurationDto {
            options: RealmsSlotUpdateDto::new(2, &options, true, &resolve),
            settings: vec![RealmsSetting::hardcore_setting(true)],
            region_selection_preference: Some(RegionSelectionPreferenceDto::DEFAULT),
            description: Some(RealmsDescriptionDto {
                name: Some("Name".into()),
                description: "Desc".into(),
            }),
        };
        assert_eq!(
            serde_json::to_string(&dto).unwrap(),
            r#"{"options":{"slotId":2,"spawnProtection":0,"forceGameMode":false,"difficulty":3,"gameMode":1,"slotName":"World 2","version":"26.4","compatibility":"UNVERIFIABLE","worldTemplateId":-1,"hardcore":true},"settings":[{"name":"hardcore","value":"true"}],"regionSelectionPreference":{"regionSelectionPreference":1},"description":{"name":"Name","description":"Desc"}}"#
        );
        let reset = RealmsWorldResetDto {
            seed: None,
            world_template_id: 12,
            level_type: -1,
            generate_structures: false,
            experiments: Vec::new(),
        };
        assert_eq!(
            serde_json::to_string(&reset).unwrap(),
            r#"{"worldTemplateId":12,"levelType":-1,"generateStructures":false,"experiments":[]}"#
        );
        assert_eq!(
            serde_json::to_string(&OutboundPlayer {
                name: Some("Steve".into()),
                uuid: None
            })
            .unwrap(),
            r#"{"name":"Steve"}"#
        );
        let slot = RealmsSlot::defaults(1);
        let json = serde_json::to_string(&slot).unwrap();
        assert!(
            json.starts_with(r#"{"slotId":1,"options":{"spawnProtection":0"#),
            "{json}"
        );
    }
}
