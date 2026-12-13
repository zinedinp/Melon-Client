//! Where Melon keeps launcher data: accounts, instances, prepared assets.

use std::path::{Path, PathBuf};

/// Minecraft version this client speaks.
pub const VERSION: &str = "26.4";

/// Versions whose client jar and assets Melon prepares from: [`VERSION`] alone. Another base
/// version's assets never stand in for it: their sprites, models and textures are not the ones
/// this client draws (26.3's lack what 26.4 added, and Melon would fail to start on them).
pub const VERSIONS: [&str; 1] = [VERSION];

/// `name` as one of [`VERSIONS`].
#[must_use]
pub fn known_version(name: &str) -> Option<&'static str> {
    VERSIONS.into_iter().find(|v| *v == name)
}

/// The folder that holds `launcher.json`, `instances/`
#[must_use]
pub fn dir() -> PathBuf {
    if let Some(home) = std::env::var_os("MELON_HOME") {
        return PathBuf::from(home);
    }
    if checkout().is_some() {
        return std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    }
    platform_data()
}

/// A source checkout of the client or the launcher: their `Cargo.toml` plus `src/main.rs` in the cwd.
fn checkout() -> Option<PathBuf> {
    let cwd = std::env::current_dir().ok()?;
    let manifest = std::fs::read_to_string(cwd.join("Cargo.toml")).ok()?;
    (is_melon_package(&manifest) && cwd.join("src/main.rs").is_file()).then_some(cwd)
}

/// The packages whose checkouts keep their data in the checkout.
const PACKAGES: [&str; 2] = ["melon", "melon-launcher"];

/// Whether a `Cargo.toml`'s `[package]` is named one of [`PACKAGES`].
fn is_melon_package(manifest: &str) -> bool {
    let mut in_package = false;
    for line in manifest.lines().map(str::trim) {
        if line.starts_with('[') {
            in_package = line == "[package]";
        } else if in_package
            && let Some((key, value)) = line.split_once('=')
            && key.trim() == "name"
        {
            return PACKAGES.contains(&value.trim().trim_matches(['"', '\'']));
        }
    }
    false
}

/// OS personal data folder for Melon (`%APPDATA%/melon`, XDG, Application Support).
pub(crate) fn platform_data() -> PathBuf {
    dirs_data().join("melon")
}

/// Melon's data folder outside any source checkout: `MELON_HOME`, else the
/// platform's (`~/.local/share/melon`). Downloads that every checkout and
/// install share (the Minecraft cache) go here, not into a checkout.
#[must_use]
pub fn data_home() -> PathBuf {
    std::env::var_os("MELON_HOME").map_or_else(platform_data, PathBuf::from)
}

/// Where extracted `assets/minecraft` go when settings do not pick a folder.
#[must_use]
pub fn default_assets_dir() -> PathBuf {
    if std::env::var_os("MELON_HOME").is_some() {
        dir().join("assets")
    } else {
        platform_data().join("assets")
    }
}

/// Folder name for a Minecraft version: letters, digits, `.`, `-`, `_`.
#[must_use]
pub fn version_folder(version: &str) -> Option<&str> {
    let ok = !version.is_empty()
        && version != "."
        && version != ".."
        && version
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'));
    ok.then_some(version)
}

/// `base/<version>` — the tree that holds `minecraft/` for that version.
#[must_use]
pub fn version_assets(base: &Path, version: &str) -> PathBuf {
    base.join(version_folder(version).unwrap_or(VERSION))
}

/// The version folder under `base` the client reads: the first of [`VERSIONS`] prepared there,
/// else [`VERSION`]'s.
#[must_use]
pub fn prepared_assets(base: &Path) -> PathBuf {
    VERSIONS
        .into_iter()
        .map(|version| version_assets(base, version))
        .find(|dir| is_prepared_at(dir))
        .unwrap_or_else(|| version_assets(base, VERSION))
}

/// Which of [`VERSIONS`] the assets folder `assets` is named for.
#[must_use]
pub fn assets_version(assets: &Path) -> Option<&'static str> {
    known_version(assets.file_name()?.to_str()?)
}

/// The Minecraft release a folder named `name` is for, known to Melon or not
/// (`26.3`, `1.19.1`): digits and dots, starting with a digit.
#[must_use]
pub fn release_folder(name: &str) -> Option<&str> {
    let ok = name.starts_with(|c: char| c.is_ascii_digit())
        && name.contains('.')
        && name.bytes().all(|b| b.is_ascii_digit() || b == b'.');
    ok.then_some(name)
}

/// Folder-picker result.
#[must_use]
pub fn assets_base_from_pick(path: &Path) -> PathBuf {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return path.to_owned();
    };
    let versioned = version_folder(name).is_some();
    let under_assets = path
        .parent()
        .and_then(|p| p.file_name())
        .is_some_and(|n| n == "assets");
    if versioned && (under_assets || path.join("minecraft").is_dir()) {
        path.parent().unwrap_or(path).to_owned()
    } else {
        path.to_owned()
    }
}

fn dirs_data() -> PathBuf {
    // The XDG spec ignores a relative (or empty) value.
    if let Some(xdg) = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from)
        && xdg.is_absolute()
    {
        return xdg;
    }
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map_or_else(|| PathBuf::from("."), PathBuf::from);
    if cfg!(target_os = "macos") {
        home.join("Library/Application Support")
    } else if cfg!(windows) {
        std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or(home)
    } else {
        home.join(".local/share")
    }
}

/// Prepared vanilla tree next to `home` (tests and `MELON_HOME` layouts).
#[must_use]
pub fn assets_root(home: &Path) -> PathBuf {
    home.join("assets")
}

/// Official-launcher layout for jars and the asset index.
#[must_use]
pub fn minecraft_cache(home: &Path) -> PathBuf {
    home.join("minecraft")
}

/// Marker written after a successful prepare of this assets folder.
#[must_use]
pub fn prepared_marker(assets: &Path) -> PathBuf {
    assets.join(".melon-prepared")
}

/// The vanilla pack's `pack.png` (the client jar's root) in a prepared assets folder.
#[must_use]
pub fn vanilla_icon(assets: &Path) -> PathBuf {
    assets.join("pack.png")
}

/// Whether `home/assets` is a playable `assets/minecraft` tree.
#[must_use]
pub fn is_prepared(home: &Path) -> bool {
    is_prepared_at(&assets_root(home))
}

/// Whether this assets folder already has a playable `minecraft` tree.
#[must_use]
pub fn is_prepared_at(assets: &Path) -> bool {
    let minecraft = assets.join("minecraft");
    prepared_marker(assets).is_file()
        && minecraft.join("textures").is_dir()
        && minecraft.join("lang/en_us.json").is_file()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn melon_home_wins() {
        let _env = crate::ENV_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let prev = std::env::var_os("MELON_HOME");
        // SAFETY: the test holds `ENV_LOCK`, so no other test touches the environment meanwhile.
        unsafe { std::env::set_var("MELON_HOME", "/tmp/melon-home-test") };
        assert_eq!(dir(), PathBuf::from("/tmp/melon-home-test"));
        match prev {
            // SAFETY: the test holds `ENV_LOCK`, so no other test touches the environment meanwhile.
            Some(v) => unsafe { std::env::set_var("MELON_HOME", v) },
            // SAFETY: the test holds `ENV_LOCK`, so no other test touches the environment meanwhile.
            None => unsafe { std::env::remove_var("MELON_HOME") },
        }
    }

    #[test]
    fn only_melon_checkouts_hold_the_data() {
        assert!(is_melon_package(
            "[package]\r\nname = \"melon\"\r\nversion = \"1\"\r\n"
        ));
        assert!(is_melon_package("[package]\nname='melon-launcher'\n"));
        assert!(!is_melon_package("[package]\nname = \"other-game\"\n"));
        assert!(!is_melon_package("[package]\nname = \"melon-base\"\n"));
        assert!(!is_melon_package("[workspace]\nname = \"melon\"\n"));
        assert!(!is_melon_package("[dependencies]\nmelon = \"1\"\n"));
        assert!(!is_melon_package(""));
    }

    #[test]
    fn version_is_this_client() {
        assert_eq!(VERSION, "26.4");
        assert_eq!(VERSIONS, [VERSION]);
        assert_eq!(known_version("26.4"), Some("26.4"));
        // No other base version stands in for this one.
        assert_eq!(known_version("26.3"), None);
        assert_eq!(known_version("26.2"), None);
        assert_eq!(assets_version(Path::new("/x/assets/26.4")), Some("26.4"));
        assert_eq!(assets_version(Path::new("/x/assets/26.3")), None);
        assert_eq!(assets_version(Path::new("/x/assets")), None);
        assert_eq!(release_folder("26.3"), Some("26.3"));
        assert_eq!(release_folder("1.19.1"), Some("1.19.1"));
        assert_eq!(release_folder("assets"), None);
        assert_eq!(release_folder("26.3-fabric"), None);
    }

    #[test]
    fn only_this_versions_prepared_tree_is_read() {
        let base = std::env::temp_dir().join(format!("melon-prepared-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let prepare = |version: &str| {
            let dir = version_assets(&base, version);
            std::fs::create_dir_all(dir.join("minecraft/textures")).unwrap();
            std::fs::create_dir_all(dir.join("minecraft/lang")).unwrap();
            std::fs::write(dir.join("minecraft/lang/en_us.json"), "{}").unwrap();
            std::fs::write(prepared_marker(&dir), "{}").unwrap();
        };
        assert_eq!(prepared_assets(&base), base.join(VERSION));
        // Another version's tree is no stand-in: still 26.4's folder, to prepare.
        prepare("26.3");
        assert_eq!(prepared_assets(&base), base.join("26.4"));
        prepare("26.4");
        assert_eq!(prepared_assets(&base), base.join("26.4"));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn default_assets_live_in_the_personal_folder() {
        let _env = crate::ENV_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let prev = std::env::var_os("MELON_HOME");
        // SAFETY: the test holds `ENV_LOCK`, so no other test touches the environment meanwhile.
        unsafe { std::env::remove_var("MELON_HOME") };
        let assets = default_assets_dir();
        assert_eq!(assets, platform_data().join("assets"));
        if let Some(v) = prev {
            // SAFETY: the test holds `ENV_LOCK`, so no other test touches the environment meanwhile.
            unsafe { std::env::set_var("MELON_HOME", v) }
        }
    }

    #[test]
    fn versions_are_sibling_folders() {
        let base = PathBuf::from("/tmp/melon-assets");
        assert_eq!(version_assets(&base, "26.3"), base.join("26.3"));
        assert_eq!(version_assets(&base, "26.4"), base.join("26.4"));
        assert_eq!(version_assets(&base, "1.19.1"), base.join("1.19.1"));
        assert_ne!(version_assets(&base, "26.3"), version_assets(&base, "26.4"));
        assert_eq!(version_folder(".."), None);
        assert_eq!(version_folder("a/b"), None);
        assert_eq!(version_folder("26.3-0.19.5"), Some("26.3-0.19.5"));
    }

    #[test]
    fn picking_a_version_folder_uses_the_assets_base() {
        let versioned = PathBuf::from("/tmp/melon/assets/26.3");
        assert_eq!(
            assets_base_from_pick(&versioned),
            PathBuf::from("/tmp/melon/assets")
        );
        let base = PathBuf::from("/data/minecraft-assets");
        assert_eq!(assets_base_from_pick(&base), base);
    }
}
