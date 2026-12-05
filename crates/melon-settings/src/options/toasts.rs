//! The toast options: which toasts show, for how long, and where the tutorial is.

use super::Cycle;

/// Which toasts show (Melon's own option).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ToastSetting {
    /// None at all.
    Off,
    /// All but the recipe toasts and the tutorial hints.
    #[default]
    Restricted,
    /// All of them, as vanilla.
    All,
}

impl ToastSetting {
    /// The `options.txt` value.
    #[must_use]
    pub fn id(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Restricted => "restricted",
            Self::All => "all",
        }
    }

    #[must_use]
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|v| v.id() == id)
    }

    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Self::Off => "melon.options.toasts.off",
            Self::Restricted => "melon.options.toasts.restricted",
            Self::All => "melon.options.toasts.all",
        }
    }
}

impl Cycle for ToastSetting {
    const ALL: &'static [Self] = &[Self::Off, Self::Restricted, Self::All];
}

/// `TutorialSteps`: the tutorial hint the player is at.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TutorialStep {
    #[default]
    Movement,
    FindTree,
    PunchTree,
    OpenInventory,
    CraftPlanks,
    /// Done or skipped: no more hints.
    None,
}

impl TutorialStep {
    pub const ALL: [Self; 6] = [
        Self::Movement,
        Self::FindTree,
        Self::PunchTree,
        Self::OpenInventory,
        Self::CraftPlanks,
        Self::None,
    ];

    /// `TutorialSteps.getName`, the `options.txt` value.
    #[must_use]
    pub fn id(self) -> &'static str {
        match self {
            Self::Movement => "movement",
            Self::FindTree => "find_tree",
            Self::PunchTree => "punch_tree",
            Self::OpenInventory => "open_inventory",
            Self::CraftPlanks => "craft_planks",
            Self::None => "none",
        }
    }

    /// `TutorialSteps.getByName`: an unknown name is [`Self::None`].
    #[must_use]
    pub fn from_id(id: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|step| step.id() == id)
            .unwrap_or(Self::None)
    }
}

/// `Options.notificationDisplayTime`'s range and default, a multiplier.
pub const NOTIFICATION_TIME_RANGE: (f64, f64) = (0.5, 10.0);
pub(crate) const NOTIFICATION_TIME_DEFAULT: f64 = 1.0;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_round_trip() {
        for v in ToastSetting::ALL {
            assert_eq!(ToastSetting::from_id(v.id()), Some(*v));
        }
        for step in TutorialStep::ALL {
            assert_eq!(TutorialStep::from_id(step.id()), step);
        }
        assert_eq!(TutorialStep::from_id("bundle"), TutorialStep::None);
        assert_eq!(ToastSetting::default(), ToastSetting::Restricted);
    }
}
