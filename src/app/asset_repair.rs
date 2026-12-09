//! The sounds, languages and panoramas a prepare left out (a download that
//! stopped half way), added while the game runs. The launcher does it before
//! it starts the game; a game started without it (`cargo run`) needs this.
//! `prepare::complete` only adds files, so nothing the game reads changes
//! under it.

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
        use melon_base::prepare;
        if !melon_base::home::is_prepared_at(root) || prepare::is_complete(root) {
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
                let home = melon_base::home::data_home();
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
