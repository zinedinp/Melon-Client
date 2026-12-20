//! Melon's tree of Minecraft's assets, gathered from a legal client and
//! checked against Mojang's own hashes: each version in its own folder,
//! made from that version's client only. The game reads [`VERSION`]'s tree
//! alone; the launcher prepares older versions' trees for the older Melon
//! builds that read them ([`gather_version`]). Another version's tree or jar
//! never stands in for one.
//!
//! The client jar holds the textures, models, shaders and English; the
//! sounds, the other languages and the real title panoramas (the jar's are
//! 1x1 placeholders) are only in the asset index, whose files Mojang serves
//! to anyone: no Microsoft account is needed to gather them, only to play
//! online. [`gather_version`] runs the steps:
//!
//! 1. [`meta`]: Mojang's version file, naming the jar and the index by SHA-1
//!    (else one kept on this computer, when Mojang is not reachable),
//! 2. the jar: the chosen one, else one a launcher here has, else Mojang's;
//!    one that is not Mojang's is replaced by Mojang's, one that names
//!    another version is not used,
//! 3. [`index`]: the asset index, from a launcher here or Mojang,
//! 4. its objects: whole copies from launchers here, the rest from Mojang,
//! 5. [`extract`]: the jar's `assets/minecraft/` with the objects over it.
//!    A tree from the same jar is kept and only completed.

use crate::home::{self, VERSION};
use std::fs;
use std::path::{Path, PathBuf};

mod binaries;
mod download;
mod extract;
pub mod hashes;
mod index;
mod meta;
mod sources;

pub use binaries::{Binary, is_game_name, scan as scan_binaries};
pub use extract::extract_jar_assets;
pub use sources::{Found, from_jar, local_releases, scan, scan_for, scan_release};

use index::{Index, Located, Stores};

/// The client jar may be large; anything past this is not a client jar.
const JAR_LIMIT: u64 = 512 * 1024 * 1024;

/// Progress of a prepare: files done of how many, plus a line for the UI.
#[derive(Clone, Debug)]
pub struct Progress {
    pub done: usize,
    pub total: usize,
    pub message: String,
}

/// What a finished prepare used.
#[derive(Clone, Debug)]
pub struct Report {
    pub source: String,
    pub jar: PathBuf,
    /// The Minecraft version prepared: always the one asked for.
    pub version: String,
    /// The folder the tree went to: the one asked for, or its sibling for `version`.
    pub assets: PathBuf,
    /// Index objects the tree still lacks; `None` without an index.
    pub missing: Option<usize>,
}

/// [`gather_version`] of [`VERSION`], the version this client reads.
///
/// # Errors
///
/// As [`gather_version`].
pub fn gather(
    home: &Path,
    assets_dir: &Path,
    chosen: Option<Found>,
    log: &dyn Fn(Progress),
) -> Result<Report, String> {
    gather_version(home, assets_dir, VERSION, chosen, log)
}

/// Prepares Minecraft `version`'s tree in `assets_dir` (`<assets base>/<version>`, see
/// [`home::version_assets`]) from `chosen`, else a `version` client found on this computer,
/// else Mojang's: the steps in the module documentation. When `assets_dir` is named for another
/// release, the tree goes to `version`'s sibling folder instead; the other versions' folders
/// are left as they are. A jar that names another version is not used.
///
/// # Errors
///
/// When `version` is no folder name, there is no `version` client here and Mojang can't be
/// reached, the jar is not Mojang's and Mojang's can't be fetched, or a file can't be written.
pub fn gather_version(
    home: &Path,
    assets_dir: &Path,
    version: &str,
    chosen: Option<Found>,
    log: &dyn Fn(Progress),
) -> Result<Report, String> {
    let say = |message: String| {
        log(Progress {
            done: 0,
            total: 3,
            message,
        });
    };
    let id = home::version_folder(version)
        .ok_or_else(|| format!("\"{version}\" is no Minecraft version Melon can prepare."))?;
    let assets_dir = &version_dir(assets_dir, id);
    let candidate = of_version(chosen, id, &say).or_else(|| scan_release(home, id));
    let jar = candidate.as_ref().map(|f| f.jar.clone());
    let meta = meta::resolve(home, id, jar.as_deref(), &say);
    let stores = Stores::new(
        home::minecraft_cache(home).join("assets"),
        sources::asset_dirs(candidate.as_ref()),
    );
    let fallback_index = candidate.as_ref().and_then(|f| f.asset_index.clone());
    let (found, jar_sha1) = settle_jar(home, candidate, id, meta.as_ref(), &say)?;
    let (index, located) = index_and_objects(&stores, meta.as_ref(), fallback_index, log);
    let missing = finish(
        &found.jar,
        &jar_sha1,
        id,
        index.as_ref(),
        &located,
        assets_dir,
        log,
    )?;
    Ok(Report {
        source: found.label,
        jar: found.jar,
        version: id.to_owned(),
        assets: assets_dir.clone(),
        missing,
    })
}

/// `candidate` when it may be Minecraft `version`: it names `version`, or no version at all
/// (its hash then decides). A jar of another version is never prepared as this one.
fn of_version(candidate: Option<Found>, version: &str, say: &dyn Fn(String)) -> Option<Found> {
    let found = candidate?;
    match found.version.as_deref().filter(|named| !named.is_empty()) {
        Some(named) if named != version => {
            say(format!(
                "{} is Minecraft {named}, not {version}: not used.",
                found.jar.display()
            ));
            None
        }
        _ => Some(found),
    }
}

/// `assets_dir`, or its sibling for `id` when it is named for another release
/// (one Melon reads or not): trees of different versions are never mixed.
fn version_dir(assets_dir: &Path, id: &str) -> PathBuf {
    match (folder_release(assets_dir), assets_dir.parent()) {
        (Some(named), Some(base)) if named != id => home::version_assets(base, id),
        _ => assets_dir.to_path_buf(),
    }
}

/// The release the folder `assets_dir` is named for (`…/26.3`); `None` for a folder of
/// another name.
fn folder_release(assets_dir: &Path) -> Option<&str> {
    assets_dir
        .file_name()
        .and_then(|name| name.to_str())
        .and_then(home::release_folder)
}

/// The version the tree in `assets_dir` must be: the release its folder is named for, else
/// [`VERSION`] (a folder named for no release is the one this client reads).
fn expected_version(assets_dir: &Path) -> &str {
    folder_release(assets_dir).unwrap_or(VERSION)
}

/// Adds what the asset index has and the prepared tree in `assets_dir`
/// lacks (sounds, languages, panoramas): from launchers here, else Mojang.
/// Nothing is unzipped, replaced or removed, so a running game can call it;
/// a tree from a jar that is not Mojang's is left alone. The tree is the
/// release its folder is named for (any, not only [`VERSION`]), and only
/// that release's index fills it.
///
/// # Errors
///
/// When the tree is not prepared, is another version's than its folder's, is
/// not from Mojang's jar, or a file can't be written.
pub fn complete(home: &Path, assets_dir: &Path, log: &dyn Fn(Progress)) -> Result<Report, String> {
    let say = |message: String| {
        log(Progress {
            done: 0,
            total: 3,
            message,
        });
    };
    let marker = read_marker(assets_dir)
        .filter(|_| home::is_prepared_at(assets_dir))
        .ok_or_else(|| format!("{} is not prepared.", assets_dir.display()))?;
    let jar_sha1 = marker["sha1"].as_str().unwrap_or_default().to_owned();
    let jar = PathBuf::from(marker["jar"].as_str().unwrap_or_default());
    let id = expected_version(assets_dir);
    let prepared = marker["version"].as_str().unwrap_or_default();
    if prepared != id {
        return Err(format!(
            "{} holds Minecraft {prepared}'s assets, not {id}'s: prepare it again.",
            assets_dir.display()
        ));
    }
    let candidate = prepared_jar(assets_dir)
        .map(from_jar)
        .or_else(|| scan_for(home, id));
    let version = meta::resolve(home, id, candidate.as_ref().map(|f| f.jar.as_path()), &say);
    if let Some(version) = &version
        && !version
            .downloads
            .client
            .sha1
            .eq_ignore_ascii_case(&jar_sha1)
    {
        return Err(format!(
            "{} was not made from Mojang's {id} client: prepare it again.",
            assets_dir.display()
        ));
    }
    let stores = Stores::new(
        home::minecraft_cache(home).join("assets"),
        sources::asset_dirs(candidate.as_ref()),
    );
    let fallback_index = candidate.and_then(|f| f.asset_index);
    let (index, located) = index_and_objects(&stores, version.as_ref(), fallback_index, log);
    let dest = assets_dir.join("minecraft");
    let missing = match &index {
        Some(index) => Some(overlay(index, &located, &dest, true, &say)?),
        None => None,
    };
    write_marker(assets_dir, &jar, &jar_sha1, id, missing)?;
    Ok(Report {
        source: "prepared tree".into(),
        jar,
        version: id.to_owned(),
        assets: assets_dir.to_path_buf(),
        missing,
    })
}

/// Adds the one file `rel` (`sounds/music/game/ebb.ogg`) to the tree in `assets_dir`, also
/// one a prepare leaves out, from a launcher here, else Mojang.
///
/// # Errors
///
/// When Mojang is needed and can't be reached, the index has no such file, or it can't be
/// written.
pub fn fetch_object(home: &Path, assets_dir: &Path, rel: &str) -> Result<(), String> {
    let log = |line: String| crate::info!("assets: {line}");
    let id = expected_version(assets_dir);
    let jar = prepared_jar(assets_dir);
    let version = meta::local(home, id, jar.as_deref(), &log)
        .or_else(|| meta::online(home, id, &log).ok().flatten())
        .ok_or_else(|| format!("no version file for {id}"))?;
    let stores = Stores::new(
        home::minecraft_cache(home).join("assets"),
        sources::asset_dirs(None),
    );
    let index = stores
        .index(&version.asset_index, &log)
        .ok_or("no asset index")?;
    let object = Index::find(&index, rel)?.ok_or("not in the asset index")?;
    let path = stores.obtain(&object)?;
    let bytes = fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    download::store(&assets_dir.join("minecraft").join(&object.rel), &bytes)
}

/// Steps 3 and 4: the asset index (Mojang's by SHA-1, else `fallback`, the
/// one beside the jar, unchecked) and whole copies of its objects, the missing
/// ones fetched.
fn index_and_objects(
    stores: &Stores,
    version: Option<&meta::Version>,
    fallback: Option<PathBuf>,
    log: &dyn Fn(Progress),
) -> (Option<Index>, Located) {
    let say = |message: String| {
        log(Progress {
            done: 1,
            total: 3,
            message,
        });
    };
    let path = match version {
        Some(version) => stores.index(&version.asset_index, &say),
        // Not the newest index in the cache: without the version file naming
        // it, that is another version's (its panoramas and sounds are not this one's).
        None => fallback,
    };
    let Some(index) = path.and_then(|path| Index::read(&path).map_err(&say).ok()) else {
        return (None, Located::new());
    };
    let mut located = stores.locate(&index);
    stores.complete(&index, &mut located, log);
    (Some(index), located)
}

/// The jar to use and its SHA-1: `candidate` when it is Mojang's `id` (or
/// can't be checked), else Mojang's, fetched into the cache.
fn settle_jar(
    home: &Path,
    candidate: Option<Found>,
    id: &str,
    version: Option<&meta::Version>,
    say: &dyn Fn(String),
) -> Result<(Found, String), String> {
    let Some(client) = version.map(|v| &v.downloads.client) else {
        let found = candidate.ok_or_else(|| {
            format!(
                "No Minecraft {id} client on this computer and Mojang is not reachable. \
                 Put {id}.jar next to Melon, choose a jar, or install the official launcher."
            )
        })?;
        let sha1 =
            sha1_file(&found.jar).ok_or_else(|| format!("{}: unreadable", found.jar.display()))?;
        say(format!(
            "Using {} ({}) unchecked: Mojang is not reachable.",
            found.label,
            found.jar.display()
        ));
        return Ok((found, sha1));
    };
    if let Some(found) = candidate {
        match sha1_file(&found.jar) {
            Some(sha1) if sha1.eq_ignore_ascii_case(&client.sha1) => {
                say(format!(
                    "Using {} ({}): Mojang's {id} client.",
                    found.label,
                    found.jar.display()
                ));
                return Ok((found, sha1));
            }
            _ => say(format!(
                "{} is not Mojang's {id} client: using Mojang's instead.",
                found.jar.display()
            )),
        }
    }
    let jar = home::minecraft_cache(home)
        .join("versions")
        .join(id)
        .join(format!("{id}.jar"));
    say(format!("Downloading the {id} client jar…"));
    let told = std::cell::Cell::new(0);
    let progress = |done: u64, total: Option<u64>| {
        let Some(total) = total.filter(|total| *total > 0) else {
            return;
        };
        let tenth = done * 10 / total;
        if tenth > told.replace(tenth) {
            say(format!("Downloading the {id} client jar… {}%", tenth * 10));
        }
    };
    download::fetch_file(&client.url, &client.sha1, &jar, JAR_LIMIT, &progress)?;
    let found = Found {
        label: "Mojang download".into(),
        jar,
        version: Some(id.into()),
        asset_index: None,
        objects: PathBuf::new(),
    };
    Ok((found, client.sha1.to_ascii_lowercase()))
}

/// Builds the tree of version `id` and writes its marker; how many index objects it lacks.
fn finish(
    jar: &Path,
    jar_sha1: &str,
    id: &str,
    index: Option<&Index>,
    located: &Located,
    assets_dir: &Path,
    log: &dyn Fn(Progress),
) -> Result<Option<usize>, String> {
    let missing = assemble(jar, jar_sha1, id, index, located, assets_dir, log)?;
    write_marker(assets_dir, jar, jar_sha1, id, missing)?;
    log(Progress {
        done: 3,
        total: 3,
        message: match missing {
            Some(0) => "Ready.".into(),
            Some(n) => format!("Ready, but {n} assets (sounds among them) are missing."),
            None => {
                "Ready, but without the asset index: no panorama and most sounds missing.".into()
            }
        },
    });
    Ok(missing)
}

/// The jar's `assets/minecraft/` with the located objects over it. A tree
/// already made from this jar for version `id` is kept: only the objects it
/// lacks are copied.
fn assemble(
    jar: &Path,
    jar_sha1: &str,
    id: &str,
    index: Option<&Index>,
    located: &Located,
    assets_dir: &Path,
    log: &dyn Fn(Progress),
) -> Result<Option<usize>, String> {
    let say = |message: String| {
        log(Progress {
            done: 2,
            total: 3,
            message,
        });
    };
    let dest = assets_dir.join("minecraft");
    let keep = home::is_prepared_at(assets_dir) && !is_stale(assets_dir, id, Some(jar_sha1));
    if keep {
        say("The tree from this jar is kept; only what it lacks is added.".into());
    } else {
        if dest.exists() {
            fs::remove_dir_all(&dest).map_err(|e| format!("{}: {e}", dest.display()))?;
        }
        fs::create_dir_all(&dest).map_err(|e| format!("{}: {e}", dest.display()))?;
        let icon = home::vanilla_icon(assets_dir);
        let _ = fs::remove_file(&icon);
        extract::unzip_minecraft_assets(jar, &dest, Some(&icon), log)?;
    }
    index
        .map(|index| overlay(index, located, &dest, keep, &say))
        .transpose()
}

/// Copies the located objects of `index` into `dest`; with `keep`, a file
/// already there at the right size stays. How many no store had.
fn overlay(
    index: &Index,
    located: &Located,
    dest: &Path,
    keep: bool,
    say: &dyn Fn(String),
) -> Result<usize, String> {
    let (mut copied, mut absent) = (0, 0);
    for object in &index.objects {
        let out = dest.join(&object.rel);
        if keep && fs::metadata(&out).is_ok_and(|m| m.len() == object.size) {
            continue;
        }
        let Some(src) = located.get(&object.hash) else {
            absent += 1;
            continue;
        };
        if let Some(parent) = out.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        fs::copy(src, &out).map_err(|e| format!("{}: {e}", out.display()))?;
        copied += 1;
    }
    say(format!(
        "Copied {copied} assets of the index into the tree."
    ));
    Ok(absent)
}

/// The marker, with how many index objects the tree lacks (`null` without an
/// index): a download that stopped half way leaves a playable but mostly
/// silent tree.
fn write_marker(
    assets_dir: &Path,
    jar: &Path,
    jar_sha1: &str,
    id: &str,
    missing: Option<usize>,
) -> Result<(), String> {
    let marker = home::prepared_marker(assets_dir);
    if let Some(parent) = marker.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let body = serde_json::json!({
        "version": id,
        "jar": jar.to_string_lossy(),
        "sha1": jar_sha1,
        "missing": missing,
    });
    fs::write(&marker, body.to_string()).map_err(|e| format!("{}: {e}", marker.display()))
}

fn read_marker(assets_dir: &Path) -> Option<serde_json::Value> {
    let text = fs::read_to_string(home::prepared_marker(assets_dir)).ok()?;
    serde_json::from_str(&text).ok()
}

/// Whether `assets_dir` holds another version's tree than the release its folder is named for
/// (any release; [`VERSION`] for a folder named for none), or one from a jar other than the one
/// hashing to `jar_sha1`.
#[must_use]
pub fn is_stale_for(assets_dir: &Path, jar_sha1: Option<&str>) -> bool {
    is_stale(assets_dir, expected_version(assets_dir), jar_sha1)
}

/// Whether `assets_dir` holds no tree of version `id` from the jar hashing to `jar_sha1`.
fn is_stale(assets_dir: &Path, id: &str, jar_sha1: Option<&str>) -> bool {
    if !home::prepared_marker(assets_dir).is_file() {
        return home::is_prepared_at(assets_dir);
    }
    let Some(marker) = read_marker(assets_dir) else {
        return true;
    };
    let version_ok = marker["version"].as_str() == Some(id);
    let sha_ok = marker["sha1"]
        .as_str()
        .is_some_and(|saved| jar_sha1.is_some_and(|sha| saved.eq_ignore_ascii_case(sha)));
    !version_ok || !sha_ok
}

/// Whether the tree in `assets_dir` has every sound and panorama: false
/// after a download that stopped half way, a prepare without the asset index,
/// or by a Melon that did not record it. [`gather`] again fetches only what
/// is missing.
#[must_use]
pub fn is_complete(assets_dir: &Path) -> bool {
    read_marker(assets_dir).is_some_and(|marker| marker["missing"].as_u64() == Some(0))
}

/// The Minecraft version the tree in `assets_dir` was prepared for, by its marker; `None`
/// without a marker that names one.
#[must_use]
pub fn prepared_version(assets_dir: &Path) -> Option<String> {
    let marker = read_marker(assets_dir)?;
    marker["version"]
        .as_str()
        .filter(|version| !version.is_empty())
        .map(str::to_owned)
}

/// Whether `assets_dir` holds a prepared tree of Minecraft `version`: an unmarked or
/// another version's tree is not one.
#[must_use]
pub fn is_prepared_for(assets_dir: &Path, version: &str) -> bool {
    home::is_prepared_at(assets_dir) && prepared_version(assets_dir).as_deref() == Some(version)
}

/// The jar the tree in `assets_dir` was prepared from, when it is still there.
#[must_use]
pub fn prepared_jar(assets_dir: &Path) -> Option<PathBuf> {
    let marker = read_marker(assets_dir)?;
    let jar = PathBuf::from(marker["jar"].as_str()?);
    jar.is_file().then_some(jar)
}

pub use crate::util::crypto::hash::sha1_file;

#[cfg(test)]
mod tests;
