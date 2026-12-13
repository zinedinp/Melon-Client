//! The friends options of `Options` (Online Options' Friends List section).

use super::Cycle;

/// `PresenceSharing`: what friends see of where this player is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PresenceSharing {
    /// `NONE`: always offline.
    None,
    /// `LIMITED`: online, not where.
    Limited,
    /// `ALL`: what is being played.
    #[default]
    All,
}

impl PresenceSharing {
    /// `getSerializedName`: the `options.txt` value.
    #[must_use]
    pub fn id(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Limited => "limited",
            Self::All => "all",
        }
    }

    #[must_use]
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|v| v.id() == id)
    }

    /// `getTranslation`.
    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Self::None => "options.sharePresence.none",
            Self::Limited => "options.sharePresence.limited",
            Self::All => "options.sharePresence.all",
        }
    }

    /// `getTooltip`'s first line: the name.
    #[must_use]
    pub fn name_key(self) -> &'static str {
        match self {
            Self::None => "options.sharePresence.none.name",
            Self::Limited => "options.sharePresence.limited.name",
            Self::All => "options.sharePresence.all.name",
        }
    }

    /// `getTooltip`'s second line, gray: what friends see.
    #[must_use]
    pub fn description_key(self) -> &'static str {
        match self {
            Self::None => "options.sharePresence.none.description",
            Self::Limited => "options.sharePresence.limited.description",
            Self::All => "options.sharePresence.all.description",
        }
    }

    /// `getSprites`: `friends/presence_<name>`, 16 pixels.
    #[must_use]
    pub fn sprite(self) -> &'static str {
        match self {
            Self::None => "friends/presence_none",
            Self::Limited => "friends/presence_limited",
            Self::All => "friends/presence_all",
        }
    }
}

impl Cycle for PresenceSharing {
    const ALL: &'static [Self] = &[Self::None, Self::Limited, Self::All];
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_round_trip_and_cycle_in_vanillas_order() {
        for &sharing in PresenceSharing::ALL {
            assert_eq!(PresenceSharing::from_id(sharing.id()), Some(sharing));
        }
        assert_eq!(PresenceSharing::default(), PresenceSharing::All);
        assert_eq!(PresenceSharing::All.next(), PresenceSharing::None);
    }
}
