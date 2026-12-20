//! Upgrading a world an older version saved, after the select screen's backup prompt.
//!
//! Pumpkin's dedicated server asks on its console (upstream PR #4907); Melon asks in
//! `SelectWorldScreen` like vanilla and runs the same steps here before the server opens it.

use std::path::Path;

use pumpkin::plugin::mods::ModHost;
use pumpkin_config::chunk::AnvilChunkConfig;
use pumpkin_world::chunk::io::converter;

use super::Upgrade;

/// Backs the world up if asked, then rewrites the world in this version.
///
/// The mods are prepared first: a mod block they did not register yet would be saved as air.
///
/// # Errors
///
/// The message for the disconnect screen when the backup, a mod or the conversion fails, or
/// when a chunk is from a version Pumpkin can't read.
pub(super) fn run(
    game_dir: &Path,
    save_path: &Path,
    upgrade: Upgrade,
    mods: Option<&dyn ModHost>,
) -> Result<(), String> {
    if upgrade == Upgrade::BackUpFirst {
        let folder = save_path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .ok_or_else(|| format!("{} is not a world folder", save_path.display()))?;
        let (backup, size) = super::backup_world(game_dir, &folder)
            .map_err(|error| format!("failed to back up the world: {error}"))?;
        melon_base::info!("Backed up {folder} to {} ({size} bytes)", backup.display());
    }
    if let Some(mods) = mods {
        mods.prepare()?;
    }

    let started = std::time::Instant::now();
    let stats = converter::force_upgrade_world(save_path, &AnvilChunkConfig::default())
        .map_err(|error| format!("failed to upgrade the world: {error}"))?;
    melon_base::info!(
        "Upgraded {} chunks in {} regions in {:.1}s",
        stats.chunks_converted,
        stats.regions_converted,
        started.elapsed().as_secs_f32()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_world_without_regions_needs_nothing() {
        let dir = std::env::temp_dir().join(format!("melon-upgrade-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let result = run(&dir, &dir, Upgrade::WithoutBackup, None);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(result, Ok(()));
    }
}
