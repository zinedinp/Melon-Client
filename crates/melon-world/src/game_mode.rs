//! Vanilla `GameType` and `Abilities`.

use melon_core::bits::Bits;

/// `GameType`, by its network id.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum GameMode {
    #[default]
    Survival = 0,
    Creative = 1,
    Adventure = 2,
    Spectator = 3,
}

impl GameMode {
    pub const ALL: [GameMode; 4] = [
        GameMode::Survival,
        GameMode::Creative,
        GameMode::Adventure,
        GameMode::Spectator,
    ];

    /// `GameType.byId`: unknown ids are survival.
    #[must_use]
    pub fn from_id(id: i32) -> Self {
        match id {
            1 => Self::Creative,
            2 => Self::Adventure,
            3 => Self::Spectator,
            _ => Self::Survival,
        }
    }

    /// `GameType.OPTIONAL_STREAM_CODEC`'s `-1` is "none".
    #[must_use]
    pub fn from_optional_id(id: i32) -> Option<Self> {
        (0..=3).contains(&id).then(|| Self::from_id(id))
    }

    #[must_use]
    pub fn id(self) -> u8 {
        self as u8
    }

    /// `gameMode.<name>`, the translated name.
    #[must_use]
    pub fn translation_key(self) -> &'static str {
        match self {
            Self::Survival => "gameMode.survival",
            Self::Creative => "gameMode.creative",
            Self::Adventure => "gameMode.adventure",
            Self::Spectator => "gameMode.spectator",
        }
    }

    /// `MultiPlayerGameMode.canHurtPlayer`.
    #[must_use]
    pub fn can_hurt(self) -> bool {
        matches!(self, Self::Survival | Self::Adventure)
    }

    /// `Player.hasInfiniteMaterials`: creative's item picker and clone.
    #[must_use]
    pub fn has_infinite_materials(self) -> bool {
        self == Self::Creative
    }

    #[must_use]
    pub fn is_spectator(self) -> bool {
        self == Self::Spectator
    }

    /// `GameType.updatePlayerAbilities`.
    #[must_use]
    pub fn abilities(self, previous: Abilities) -> Abilities {
        let (may_fly, instabuild, invulnerable) = match self {
            Self::Creative => (true, true, true),
            Self::Spectator => (true, false, true),
            Self::Survival | Self::Adventure => (false, false, false),
        };
        Abilities {
            flags: previous
                .flags
                .with(Ability::MayFly, may_fly)
                .with(Ability::Instabuild, instabuild)
                .with(Ability::Invulnerable, invulnerable)
                .with(
                    Ability::Flying,
                    match self {
                        Self::Creative => previous.flags.on(Ability::Flying),
                        Self::Spectator => true,
                        Self::Survival | Self::Adventure => false,
                    },
                )
                .with(
                    Ability::MayBuild,
                    self != Self::Adventure && self != Self::Spectator,
                ),

            ..previous
        }
    }
}

melon_core::bits! {
    /// [`Abilities`]'s on/off fields.
    pub enum Ability {
        Invulnerable,
        Flying,
        MayFly,
        /// Creative's instant breaking and infinite blocks.
        Instabuild,
        MayBuild,
    }
}

/// `Abilities`: the flags and speeds `ClientboundPlayerAbilitiesPacket`
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Abilities {
    /// The [`Ability`]s that are on.
    pub flags: Bits<Ability>,
    /// Blocks per tick of acceleration while flying (0.05 by default).
    pub flying_speed: f32,
    /// The movement speed attribute's base (0.1 by default).
    pub walking_speed: f32,
}

impl Default for Abilities {
    fn default() -> Self {
        Self {
            flags: Bits::of(&[Ability::MayBuild]),

            flying_speed: 0.05,
            walking_speed: 0.1,
        }
    }
}

impl Abilities {
    /// `ClientboundPlayerAbilitiesPacket`'s flag bits.
    pub(crate) const INVULNERABLE: u8 = 0x01;
    pub(crate) const FLYING: u8 = 0x02;
    pub(crate) const MAY_FLY: u8 = 0x04;
    pub(crate) const INSTABUILD: u8 = 0x08;

    /// The abilities a packet sets; `may_build` is not sent and stays.
    pub(crate) fn with_packet(&self, flags: u8, flying_speed: f32, walking_speed: f32) -> Self {
        Self {
            flags: Bits::NONE
                .with(Ability::Invulnerable, flags & Self::INVULNERABLE != 0)
                .with(Ability::Flying, flags & Self::FLYING != 0)
                .with(Ability::MayFly, flags & Self::MAY_FLY != 0)
                .with(Ability::Instabuild, flags & Self::INSTABUILD != 0)
                .with(Ability::MayBuild, self.flags.on(Ability::MayBuild)),

            flying_speed,
            walking_speed,
        }
    }

    /// `ServerboundPlayerAbilitiesPacket`: only the flying bit is read.
    #[must_use]
    pub fn packet_flags(&self) -> u8 {
        if self.flags.on(Ability::Flying) {
            Self::FLYING
        } else {
            0
        }
    }
}

/// `MultiPlayerGameMode`'s local mode.
#[derive(Clone, Copy, Debug, Default)]
pub struct LocalGameMode {
    pub current: GameMode,
    pub previous: Option<GameMode>,
}

impl LocalGameMode {
    /// `MultiPlayerGameMode.setLocalMode(GameType)`.
    pub fn set(&mut self, mode: GameMode) {
        if mode != self.current {
            self.previous = Some(self.current);
        }
        self.current = mode;
    }

    /// `setLocalMode(GameType, GameType)`, from a login or respawn.
    pub fn set_both(&mut self, mode: GameMode, previous: Option<GameMode>) {
        self.current = mode;
        self.previous = previous;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changing_mode_remembers_the_previous_one() {
        let mut mode = LocalGameMode::default();
        mode.set(GameMode::Creative);
        mode.set(GameMode::Creative);
        assert_eq!(mode.previous, Some(GameMode::Survival));
        mode.set(GameMode::Spectator);
        assert_eq!(mode.previous, Some(GameMode::Creative));
    }

    #[test]
    fn ability_flags_round_trip() {
        let abilities = Abilities::default().with_packet(0x0F, 0.05, 0.1);
        assert!(
            abilities.flags.on(Ability::Flying)
                && abilities.flags.on(Ability::MayFly)
                && abilities.flags.on(Ability::Instabuild)
        );
        assert_eq!(abilities.packet_flags(), Abilities::FLYING);
    }
}
