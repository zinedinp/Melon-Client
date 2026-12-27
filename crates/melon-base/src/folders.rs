//! `folders.json` in Melon's data folder: the parts of that folder kept somewhere else. The
//! settings' files and the instances each have a folder of their own once the launcher moved
//! them; everything else (caches, downloads, the clients) stays in the data folder, and the
//! assets' folder is `assets_dir` in `launcher.json`.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const FILE: &str = "folders.json";
/// The instances' folder in the data folder, where they are unless moved.
const INSTANCES: &str = "instances";

/// The files that are settings: what [`Folders::settings`] holds, and what moves with it.
pub const SETTINGS_FILES: [&str; 6] = [
    "launcher.json",
    "accounts.json",
    "accounts_alternative.json",
    "account.json",
    "instances.json",
    "launcher_instances.json",
];

/// The parts of the data folder that are elsewhere. A relative folder counts from the data
/// folder.
#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq, Eq)]
pub struct Folders {
    /// Where [`SETTINGS_FILES`] are; the data folder when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<PathBuf>,
    /// Where the instances' game folders are; `instances` in the data folder when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instances: Option<PathBuf>,
}

impl Folders {
    /// What `main/folders.json` says; nothing moved when it is missing or broken.
    #[must_use]
    pub fn load(main: &Path) -> Self {
        let file = main.join(FILE);
        if !file.exists() {
            return Self::default();
        }
        crate::json_file::load(&file).unwrap_or_else(|| {
            crate::warn!(
                "{} is unreadable: the folders in the data folder are used",
                file.display()
            );
            Self::default()
        })
    }

    /// Writes `main/folders.json`, or removes it when nothing is elsewhere.
    ///
    /// # Errors
    ///
    /// When the file can't be written or removed.
    pub fn save(&self, main: &Path) -> std::io::Result<()> {
        let file = main.join(FILE);
        if *self == Self::default() {
            return match std::fs::remove_file(&file) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            };
        }
        crate::json_file::save(&file, self)
    }

    /// The folder of [`SETTINGS_FILES`] for the data folder `main`.
    #[must_use]
    pub fn settings(&self, main: &Path) -> PathBuf {
        self.settings
            .as_ref()
            .map_or_else(|| main.to_owned(), |dir| main.join(dir))
    }

    /// The folder of the instances for the data folder `main`.
    #[must_use]
    pub fn instances(&self, main: &Path) -> PathBuf {
        main.join(self.instances.as_deref().unwrap_or(Path::new(INSTANCES)))
    }
}

/// The folder `launcher.json`, the accounts and the instances' list are in.
#[must_use]
pub fn settings_dir(main: &Path) -> PathBuf {
    Folders::load(main).settings(main)
}

/// The folder the instances' game folders are in.
#[must_use]
pub fn instances_dir(main: &Path) -> PathBuf {
    Folders::load(main).instances(main)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_stay_in_the_data_folder_until_they_are_moved() {
        let main = std::env::temp_dir().join(format!("melon-folders-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&main);
        std::fs::create_dir_all(&main).unwrap();
        assert_eq!(settings_dir(&main), main);
        assert_eq!(instances_dir(&main), main.join("instances"));

        let elsewhere = std::env::temp_dir().join("melon-folders-elsewhere");
        let moved = Folders {
            settings: Some(PathBuf::from("config")),
            instances: Some(elsewhere.clone()),
        };
        moved.save(&main).unwrap();
        assert_eq!(Folders::load(&main), moved);
        // A relative folder counts from the data folder, an absolute one stands.
        assert_eq!(settings_dir(&main), main.join("config"));
        assert_eq!(instances_dir(&main), elsewhere);

        // Nothing elsewhere: no file is kept.
        Folders::default().save(&main).unwrap();
        assert!(!main.join(FILE).exists());
        Folders::default().save(&main).unwrap();

        // A broken file moves nothing.
        std::fs::write(main.join(FILE), "{").unwrap();
        assert_eq!(Folders::load(&main), Folders::default());
        let _ = std::fs::remove_dir_all(&main);
    }
}
