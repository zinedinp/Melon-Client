//! Music and records: 290 of the index's 490 MB, and the same songs in every version. One
//! folder beside the versions' trees holds them for all, and no prepare waits for them.

use super::index::{Index, Object, Stores};
use super::{download, expected_version, folder_release, meta, prepared_jar, sources};
use crate::home;
use std::fs;
use std::path::{Path, PathBuf};

const FOLDERS: [&str; 2] = ["sounds/music/", "sounds/records/"];
/// Few: the game plays meanwhile.
const WORKERS: usize = 2;

/// Whether the index's file `rel` is a song.
pub(super) fn is_music(rel: &str) -> bool {
    FOLDERS.iter().any(|folder| rel.starts_with(folder))
}

/// The songs' folder for the tree in `assets_dir`: `music/` beside the versions' folders.
fn folder(assets_dir: &Path) -> PathBuf {
    let base = folder_release(assets_dir).and_then(|_| assets_dir.parent());
    base.unwrap_or(assets_dir).join("music")
}

/// Where the song `rel` (`sounds/music/game/ebb.ogg`) is for the tree in `assets_dir`; `None`
/// for a file that is no song.
#[must_use]
pub fn music_file(assets_dir: &Path, rel: &str) -> Option<PathBuf> {
    is_music(rel).then(|| folder(assets_dir).join(rel))
}

/// The asset index of the version in `assets_dir`, and where its objects may be.
fn open(home: &Path, assets_dir: &Path, say: &dyn Fn(String)) -> Result<(Stores, PathBuf), String> {
    let id = expected_version(assets_dir);
    let jar = prepared_jar(assets_dir);
    let version = meta::local(home, id, jar.as_deref(), say)
        .or_else(|| meta::online(home, id, say).ok().flatten())
        .ok_or_else(|| format!("no version file for {id}"))?;
    let stores = Stores::new(
        home::minecraft_cache(home).join("assets"),
        sources::asset_dirs(None),
    );
    let index = stores
        .index(&version.asset_index, say)
        .ok_or("no asset index")?;
    Ok((stores, index))
}

/// Copies `object` to `path` from a launcher's store; false when none has it.
fn copy(stores: &Stores, object: &Object, path: &Path) -> Result<bool, String> {
    let Some(found) = stores.find(object) else {
        return Ok(false);
    };
    let bytes = fs::read(&found).map_err(|e| format!("{}: {e}", found.display()))?;
    download::store(path, &bytes)?;
    Ok(true)
}

/// Brings the one song `rel`, from a launcher here, else Mojang.
///
/// # Errors
///
/// When Mojang is needed and can't be reached, the index has no such song, or it can't be
/// written.
pub fn fetch_song(home: &Path, assets_dir: &Path, rel: &str) -> Result<(), String> {
    let path = music_file(assets_dir, rel).ok_or("no music")?;
    let (stores, index) = open(home, assets_dir, &|line| crate::info!("music: {line}"))?;
    let object = Index::find(&index, rel)?.ok_or("not in the asset index")?;
    if !copy(&stores, &object, &path)? {
        download::fetch_object(&object.hash, &path)?;
    }
    Ok(())
}

/// Brings every song the folder lacks; how many it got. A stopped run goes on at the next.
///
/// # Errors
///
/// When Mojang is needed and can't be reached, or a song can't be written.
pub fn fetch_music(home: &Path, assets_dir: &Path, say: &dyn Fn(String)) -> Result<usize, String> {
    let (stores, index) = open(home, assets_dir, say)?;
    let (copied, jobs) = copy_music(&stores, &Index::music(&index)?, &folder(assets_dir))?;
    let fetched = download::fetch_objects(&jobs, WORKERS, say);
    match fetched.failed {
        Some((first, left)) => Err(format!("{left} songs are still missing ({first})")),
        None => Ok(copied + fetched.done),
    }
}

/// Copies what `folder` lacks of `index` from the stores: how many, and what is left to fetch.
pub(super) fn copy_music(
    stores: &Stores,
    index: &Index,
    folder: &Path,
) -> Result<(usize, Vec<download::Job>), String> {
    let (mut copied, mut jobs) = (0, Vec::new());
    for object in &index.objects {
        let path = folder.join(&object.rel);
        if fs::metadata(&path).is_ok_and(|m| m.len() == object.size) {
            continue;
        }
        if copy(stores, object, &path)? {
            copied += 1;
        } else {
            jobs.push(download::Job {
                name: object.rel.to_string_lossy().into_owned(),
                hash: object.hash.clone(),
                path,
            });
        }
    }
    Ok((copied, jobs))
}
