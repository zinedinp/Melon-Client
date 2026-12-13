//! What `RealmsConfigureWorldScreen` decides without drawing: the messages its sub-screens leave
//! it, the region map, and what `saveSlotSettings` and `saveSettings` send and keep.

use melon_services::realms::dto::{
    PlayerInfo, PreferredRegionsDto, RealmsRegion, RealmsServer, RealmsSlot,
    RegionSelectionPreference, RegionSelectionPreferenceDto, ServiceQuality, State,
};
use melon_services::realms::{RealmsClient, RealmsError, RealmsServiceError};

/// What a screen over the configure screen asks of it, read when it is the top again
/// (vanilla's calls back into `configurationScreen`).
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// `stateChanged()`.
    StateChanged,
    /// `getNewScreen()`: the realm fetched again.
    Refetch,
    /// `invitePlayer`'s answer: the realm's players now.
    Players(Vec<PlayerInfo>),
    /// `RealmsSlotOptionsScreen.saveSettings`: `saveSlotSettings(slot)`.
    SaveSlot(RealmsSlot),
    /// `RealmsPlayersTab.PlayerEntry.uninvite`'s confirm: player `index`, whose UUID is `player`.
    Uninvite { index: usize, player: uuid::Uuid },
    /// `RealmsSubscriptionTab.deleteRealm`.
    DeleteRealm,
    /// The close popup's Continue: `if (save()) closeTheWorld()`.
    CloseWorld,
    /// `RealmsPreferredRegionSelectionScreen.onDone`: `applyRegionPreferenceSelection`.
    Region(RegionSelection),
    /// `OpenServerTask` or `CloseServerTask` done: the realm's state now.
    ServerState(State),
}

/// `RealmsSettingsTab.RegionSelection`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RegionSelection {
    pub preference: RegionSelectionPreference,
    pub region: Option<RealmsRegion>,
}

impl RegionSelection {
    /// `new RegionSelection(preference, region)`.
    #[must_use]
    pub fn new(preference: RegionSelectionPreference, region: Option<RealmsRegion>) -> Self {
        Self { preference, region }
    }

    /// The selection a realm has.
    #[must_use]
    pub fn of(dto: &RegionSelectionPreferenceDto) -> Self {
        Self::new(dto.region_selection_preference, dto.preferred_region)
    }

    /// `RealmsSettingsTab.getTranslatableFromPreference` and the region list's entry names:
    /// the region's key when manual with one, else the preference's (empty for manual).
    #[must_use]
    pub fn name_key(&self) -> &'static str {
        match (self.preference, self.region) {
            (RegionSelectionPreference::Manual, Some(region)) => region.translation_key(),
            (preference, _) => preference.translation_key(),
        }
    }
}

/// `regionServiceQuality`: each valid region of `regions` with its quality, in order; a
/// region listed again keeps its place and takes the later quality (`LinkedHashMap.put`).
#[must_use]
pub fn region_service_quality(
    regions: &PreferredRegionsDto,
) -> Vec<(RealmsRegion, ServiceQuality)> {
    let mut map: Vec<(RealmsRegion, ServiceQuality)> = Vec::new();
    for data in &regions.region_data {
        if data.region == RealmsRegion::InvalidRegion {
            continue;
        }
        match map.iter_mut().find(|(region, _)| *region == data.region) {
            Some(entry) => entry.1 = data.service_quality,
            None => map.push((data.region, data.service_quality)),
        }
    }
    map
}

/// `regionServiceQuality.get(region)`, if the map has it.
#[must_use]
pub fn quality_of(
    qualities: &[(RealmsRegion, ServiceQuality)],
    region: Option<RealmsRegion>,
) -> Option<ServiceQuality> {
    let region = region?;
    qualities
        .iter()
        .find(|(r, _)| *r == region)
        .map(|(_, quality)| *quality)
}

/// `saveSlotSettings`' first half: the template of the active slot kept, and a slot that isn't
/// the active one refused (`RealmsError.CustomError.configurationError()`).
///
/// # Errors
///
/// When `slot` isn't the realm's active slot.
pub fn prepare_slot(
    server: &RealmsServer,
    mut slot: RealmsSlot,
) -> Result<RealmsSlot, RealmsServiceError> {
    let old = server.slot(server.active_slot);
    slot.options.template_id = old.options.template_id;
    slot.options.template_image = old.options.template_image;
    if server.active_slot != slot.slot_id {
        return Err(RealmsServiceError::new(RealmsError::configuration_error()));
    }
    Ok(slot)
}

/// `saveSlotSettings`' second half, once `client.updateSlot` answered: the slot kept; whether
/// the server list must be refreshed (the game mode or hardcore changed).
pub fn apply_slot(server: &mut RealmsServer, slot: RealmsSlot) -> bool {
    let old = server.slot(server.active_slot);
    let refresh =
        slot.options.game_mode != old.options.game_mode || slot.is_hardcore() != old.is_hardcore();
    server.slots.insert(server.active_slot, slot);
    refresh
}

/// What `saveSettings` sends.
#[derive(Clone, Debug, PartialEq)]
pub struct SettingsSave {
    pub realm_id: i64,
    /// `finalName`, `description`.
    pub name: String,
    pub description: String,
    /// `regionSelectionPreference`: the region only with a manual preference.
    pub region: RegionSelectionPreferenceDto,
    /// `configurationChanged`: the name, description or region differ from the realm's.
    pub configuration_changed: bool,
    pub render_distance: Option<i32>,
    pub simulation_distance: Option<i32>,
    /// The active slot, sent with the configuration.
    pub slot: RealmsSlot,
}

/// `saveSettings(name, desc, preference, region, renderDistance, simulationDistance)`'s check:
/// `None` when there is nothing to send (vanilla returns true at once).
#[must_use]
pub fn settings_save(
    server: &RealmsServer,
    name: &str,
    description: &str,
    selection: RegionSelection,
    render_distance: Option<i32>,
    simulation_distance: Option<i32>,
) -> Option<SettingsSave> {
    let description = if description.trim().is_empty() {
        ""
    } else {
        description
    };
    let name = if name.trim().is_empty() { "" } else { name };
    let region = match selection.preference {
        RegionSelectionPreference::Manual => selection.region,
        _ => None,
    };
    let current = &server.region_selection_preference;
    let configuration_changed = server.name.as_deref() != Some(name)
        || description != server.motd
        || selection.preference != current.region_selection_preference
        || region != current.preferred_region;
    if !configuration_changed && render_distance.is_none() && simulation_distance.is_none() {
        return None;
    }
    Some(SettingsSave {
        realm_id: server.id,
        name: name.to_owned(),
        description: description.to_owned(),
        region: RegionSelectionPreferenceDto::new(selection.preference, region),
        configuration_changed,
        render_distance,
        simulation_distance,
        slot: server.slot(server.active_slot),
    })
}

impl SettingsSave {
    /// The calls, on a worker.
    ///
    /// # Errors
    ///
    /// The first call that fails.
    pub fn send(&self, client: &RealmsClient) -> Result<(), RealmsServiceError> {
        if self.configuration_changed {
            client.update_configuration(
                self.realm_id,
                &self.name,
                &self.description,
                Some(self.region),
                self.slot.slot_id,
                &self.slot.options,
                &self.slot.settings,
            )?;
        }
        if let Some(distance) = self.render_distance {
            client.update_render_distance(self.realm_id, distance)?;
        }
        if let Some(distance) = self.simulation_distance {
            client.update_simulation_distance(self.realm_id, distance)?;
        }
        Ok(())
    }

    /// The realm as saved.
    pub fn apply(&self, server: &mut RealmsServer) {
        if self.configuration_changed {
            server.region_selection_preference = self.region;
            server.name = Some(self.name.clone());
            server.motd.clone_from(&self.description);
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use melon_services::realms::dto::{RealmsSetting, RegionDataDto};

    pub(crate) fn server() -> RealmsServer {
        let mut server = RealmsServer::parse("{}");
        for slot in 1..=3 {
            server.slots.insert(slot, RealmsSlot::defaults(slot));
        }
        server.id = 7;
        server.active_slot = 1;
        server.name = Some("Realm".into());
        server.motd = "Hi".into();
        server
    }

    #[test]
    fn regions_skip_the_invalid_and_keep_their_order() {
        let data = |region, service_quality| RegionDataDto {
            region,
            service_quality,
        };
        let regions = PreferredRegionsDto {
            region_data: vec![
                data(RealmsRegion::EastUs, ServiceQuality::Good),
                data(RealmsRegion::InvalidRegion, ServiceQuality::Great),
                data(RealmsRegion::NorthEurope, ServiceQuality::Poor),
                data(RealmsRegion::EastUs, ServiceQuality::Great),
            ],
        };
        let map = region_service_quality(&regions);
        assert_eq!(
            map,
            vec![
                (RealmsRegion::EastUs, ServiceQuality::Great),
                (RealmsRegion::NorthEurope, ServiceQuality::Poor),
            ]
        );
        assert_eq!(
            quality_of(&map, Some(RealmsRegion::NorthEurope)),
            Some(ServiceQuality::Poor)
        );
        assert_eq!(quality_of(&map, Some(RealmsRegion::JapanEast)), None);
        assert_eq!(quality_of(&map, None), None);
    }

    #[test]
    fn region_names_follow_the_preference() {
        let manual = RegionSelection::new(
            RegionSelectionPreference::Manual,
            Some(RealmsRegion::EastUs),
        );
        assert_eq!(manual.name_key(), RealmsRegion::EastUs.translation_key());
        let automatic = RegionSelection::new(
            RegionSelectionPreference::AutomaticOwner,
            Some(RealmsRegion::EastUs),
        );
        assert_eq!(
            automatic.name_key(),
            "realms.configuration.region_preference.automatic_owner"
        );
        assert_eq!(
            RegionSelection::new(RegionSelectionPreference::Manual, None).name_key(),
            ""
        );
    }

    #[test]
    fn slots_save_only_as_the_active_one_with_its_template() {
        let mut server = server();
        let mut active = server.slot(1);
        active.options.template_id = 42;
        active.options.template_image = Some("img".into());
        server.slots.insert(1, active);
        let mut edited = server.slot(1).copy();
        edited.options.game_mode = 1;
        let prepared = prepare_slot(&server, edited).expect("the active slot");
        assert_eq!(prepared.options.template_id, 42);
        assert_eq!(prepared.options.template_image.as_deref(), Some("img"));
        assert!(apply_slot(&mut server, prepared), "the game mode changed");
        assert_eq!(server.slot(1).options.game_mode, 1);
        let same = server.slot(1);
        assert!(!apply_slot(&mut server, same));
        let mut hardcore = server.slot(1);
        hardcore.settings = vec![RealmsSetting::hardcore_setting(true)];
        assert!(apply_slot(&mut server, hardcore));

        let other = server.slot(2);
        let error = prepare_slot(&server, other).expect_err("not the active slot");
        assert_eq!(
            error.error_message(),
            RealmsServiceError::new(RealmsError::configuration_error()).error_message()
        );
    }

    #[test]
    fn settings_save_only_what_changed() {
        let mut server = server();
        server.region_selection_preference =
            RegionSelectionPreferenceDto::new(RegionSelectionPreference::AutomaticOwner, None);
        let owner = RegionSelection::new(RegionSelectionPreference::AutomaticOwner, None);
        assert_eq!(
            settings_save(&server, "Realm", "Hi", owner, None, None),
            None
        );
        let distance = settings_save(&server, "Realm", "Hi", owner, Some(12), None)
            .expect("a distance changed");
        assert!(!distance.configuration_changed);
        assert_eq!(distance.render_distance, Some(12));

        // A region only goes with a manual preference.
        let automatic = RegionSelection::new(
            RegionSelectionPreference::AutomaticOwner,
            Some(RealmsRegion::EastUs),
        );
        assert_eq!(
            settings_save(&server, "Realm", "Hi", automatic, None, None),
            None
        );
        let manual = RegionSelection::new(
            RegionSelectionPreference::Manual,
            Some(RealmsRegion::EastUs),
        );
        let save = settings_save(&server, "Realm", "Hi", manual, None, None).expect("changed");
        assert!(save.configuration_changed);
        assert_eq!(save.region.preferred_region, Some(RealmsRegion::EastUs));

        // Blank texts are sent empty.
        let renamed = settings_save(&server, "  ", " ", owner, None, None).expect("changed");
        assert_eq!(
            (renamed.name.as_str(), renamed.description.as_str()),
            ("", "")
        );
        renamed.apply(&mut server);
        assert_eq!(server.name.as_deref(), Some(""));
        assert_eq!(server.motd, "");
        distance.apply(&mut server);
        assert_eq!(
            server.name.as_deref(),
            Some(""),
            "only the distance was sent"
        );
    }
}
