//! Who joins: an offline name, or an account signed in with Microsoft or another service.

use melon_base::auth::accounts::Account;
use melon_base::auth::skin::{self, SkinSource};

/// Which identity to log in as.
pub enum Identity {
    Offline {
        username: String,
    },
    Online {
        username: String,
        uuid: uuid::Uuid,
        access_token: String,
        /// The session server joins go to: Mojang's, or the sign-in service's.
        session: String,
    },
}

impl Identity {
    /// The account the launcher selected (`accounts.json` in the game folder). Skins come from
    /// its service from now on.
    #[must_use]
    pub fn saved(game_dir: &std::path::Path) -> Self {
        Self::of(melon_base::auth::load_or_refresh(game_dir))
    }

    /// [`Self::saved`] as stored, its session not refreshed: no service is asked.
    #[must_use]
    pub fn stored(game_dir: &std::path::Path) -> Self {
        Self::of(melon_base::auth::load_selected(game_dir))
    }

    fn of(account: Option<Account>) -> Self {
        skin::set_source(match account.as_ref().and_then(Account::provider) {
            Some(provider) => SkinSource::of(provider),
            None => SkinSource::mojang(),
        });
        match account {
            Some(Account::Offline { username }) => return Identity::Offline { username },
            Some(Account::Microsoft(account)) => {
                if let Ok(uuid) = uuid::Uuid::parse_str(&account.uuid) {
                    return Identity::Online {
                        username: account.username,
                        uuid,
                        access_token: account.access_token,
                        session: melon_base::auth::minecraft::MOJANG_SESSION.to_owned(),
                    };
                }
            }
            Some(Account::Alternative(account)) => {
                if let Ok(uuid) = uuid::Uuid::parse_str(&account.uuid) {
                    return Identity::Online {
                        username: account.username,
                        uuid,
                        access_token: account.access_token,
                        session: account.provider.session_base(),
                    };
                }
            }
            None => {}
        }
        let username = std::env::var("MELON_NAME").unwrap_or_else(|_| "Player".to_string());
        Identity::Offline { username }
    }

    /// The access token of a Microsoft account, which Mojang's services take; `None`
    /// offline and for other sign-in services.
    #[must_use]
    pub fn mojang_token(&self) -> Option<&str> {
        match self {
            Identity::Online {
                access_token,
                session,
                ..
            } if session == melon_base::auth::minecraft::MOJANG_SESSION => Some(access_token),
            _ => None,
        }
    }

    #[must_use]
    pub fn username(&self) -> &str {
        match self {
            Identity::Offline { username } | Identity::Online { username, .. } => username,
        }
    }

    #[must_use]
    pub fn uuid(&self) -> uuid::Uuid {
        match self {
            Identity::Offline { username } => melon_base::auth::accounts::offline_uuid(username),
            Identity::Online { uuid, .. } => *uuid,
        }
    }
}
