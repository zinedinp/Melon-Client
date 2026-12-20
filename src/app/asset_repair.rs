//! The sounds, languages and panoramas a prepare left out (a download that
//! stopped half way), added while the game runs. The launcher does it before
//! it starts the game; a game started without it (`cargo run`) needs this.
//! `prepare::complete` only adds files, so nothing the game reads changes
//! under it.

use melon_base::{home, prepare};
use melon_core::instances::LauncherSettings;
use std::path::Path;
use std::sync::mpsc::{self, Receiver};

/// The completion running in the background, if one was needed.
#[derive(Default)]
pub(super) struct AssetRepair {
    done: Option<Receiver<()>>,
}

impl AssetRepair {
    /// Starts completing the tree at `root` when its marker says files are missing.
    pub(super) fn start(root: &Path) -> Self {
        if !home::is_prepared_at(root) || prepare::is_complete(root) {
            return Self::default();
        }
        melon_base::warn!(
            "assets in {} incomplete (sounds missing): completing them",
            root.display()
        );
        let root = root.to_path_buf();
        let (tx, rx) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("asset-repair".to_owned())
            .spawn(move || {
                // Not a checkout's folder: the cache is shared with the launcher.
                let home = home::data_home();
                let log = |p: prepare::Progress| melon_base::info!("assets: {}", p.message);
                match prepare::complete(&home, &root, &log) {
                    Ok(report) if report.missing == Some(0) => {
                        melon_base::info!("assets complete");
                    }
                    Ok(report) => melon_base::warn!(
                        "assets still incomplete ({:?} missing): they are fetched next start",
                        report.missing
                    ),
                    Err(e) => melon_base::warn!("assets not completed: {e}"),
                }
                let _ = tx.send(());
            });
        if let Err(e) = spawned {
            melon_base::warn!("no thread to complete the assets: {e}");
            return Self::default();
        }
        Self { done: Some(rx) }
    }

    /// True once, the frame after the completion ended: what it added is
    /// then loaded.
    pub(super) fn finished(&mut self) -> bool {
        let ended = self
            .done
            .as_ref()
            .is_some_and(|rx| !matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)));
        if ended {
            self.done = None;
        }
        ended
    }
}

/// Downloads the songs the shared music folder lacks in the background, unless the launcher's
/// settings leave them to [`prepare::fetch_song`].
pub(super) fn download_music(root: &Path) {
    if LauncherSettings::load(&home::dir()).music_on_demand {
        return;
    }
    let root = root.to_path_buf();
    let spawned = std::thread::Builder::new()
        .name("music-download".to_owned())
        .spawn(move || {
            let say = |line: String| melon_base::info!("music: {line}");
            match prepare::fetch_music(&home::data_home(), &root, &say) {
                Ok(0) => {}
                Ok(songs) => melon_base::info!("music: {songs} songs added"),
                Err(e) => melon_base::warn!("music not complete: {e}"),
            }
        });
    if let Err(e) = spawned {
        melon_base::warn!("no thread to download the music: {e}");
    }
}
