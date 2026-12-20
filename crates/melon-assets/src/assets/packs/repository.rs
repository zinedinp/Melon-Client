//! The packs to pick from: the built-in ones (`ClientPackSource`) and the `resourcepacks`
//! folder (`FolderRepositorySource`).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::{Compatibility, Pack, PackSource, ResourceStack};

/// `BuiltInPackSource.VANILLA_ID`: the default resources, at the bottom unless moved up.
pub const VANILLA_ID: &str = "vanilla";
/// `ClientPackSource.HIGH_CONTRAST_PACK`.
pub const HIGH_CONTRAST_ID: &str = "high_contrast";
/// The vanilla pack's description (`ClientPackSource.VERSION_METADATA_SECTION`).
pub const VANILLA_DESCRIPTION: &str = "resourcePack.vanilla.description";

/// `ClientPackSource.SPECIAL_PACK_NAMES` plus the vanilla pack's name: id and title key.
pub const TITLES: [(&str, &str); 3] = [
    (VANILLA_ID, "resourcePack.vanilla.name"),
    ("programmer_art", "resourcePack.programmer_art.name"),
    (HIGH_CONTRAST_ID, "resourcePack.high_contrast.name"),
];

/// `ClientPackSource.getPackTitle`: a built-in pack's title key; others show their id.
#[must_use]
pub fn title_key(id: &str) -> Option<&'static str> {
    TITLES.iter().find(|(i, _)| *i == id).map(|(_, key)| *key)
}

/// The vanilla pack's `pack.png`, as prepare put it beside the assets tree.
#[must_use]
pub fn vanilla_icon(assets_root: &Path) -> Option<Vec<u8>> {
    std::fs::read(melon_base::home::vanilla_icon(assets_root)).ok()
}

/// Whether the built-in pack `id` is there, without reading it.
#[must_use]
pub fn has_builtin(assets_root: &Path, id: &str) -> bool {
    let dir = assets_root.join("minecraft").join("resourcepacks");
    dir.join(id).is_dir() || dir.join(format!("{id}.zip")).is_file()
}

/// `BuiltInPackSource.listBundledPacks`: the zips and folders in `minecraft/resourcepacks`
/// (Programmer Art, High Contrast), by id: the name without `.zip`.
#[must_use]
pub fn builtin(assets_root: &Path) -> Vec<Arc<Pack>> {
    let Ok(entries) = std::fs::read_dir(assets_root.join("minecraft").join("resourcepacks")) else {
        return Vec::new();
    };
    let mut packs: Vec<Arc<Pack>> = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let name = entry.file_name().into_string().ok()?;
            let id = if path.is_dir() {
                name
            } else if path.is_file() {
                name.strip_suffix(".zip")?.to_owned()
            } else {
                return None;
            };
            match Pack::open(id.clone(), id.clone(), &path) {
                Ok(mut pack) => {
                    pack.source = PackSource::BuiltIn;
                    Some(Arc::new(pack))
                }
                Err(e) => {
                    melon_base::warn!("Built-in pack {id} skipped: {e:#}");
                    None
                }
            }
        })
        .collect();
    packs.sort_by(|a, b| a.id.cmp(&b.id));
    packs
}

/// `PackRepository.discoverAvailable`: the built-in packs and the folder's, by id.
#[must_use]
pub fn available(assets_root: &Path, game_dir: &Path) -> Vec<Arc<Pack>> {
    let mut packs = builtin(assets_root);
    packs.extend(discover(game_dir));
    packs.sort_by(|a, b| a.id.cmp(&b.id));
    packs
}

/// `<game dir>/resourcepacks`.
#[must_use]
pub fn folder(game_dir: &Path) -> PathBuf {
    game_dir.join("resourcepacks")
}

/// Every pack in the folder, by id.
#[must_use]
pub fn discover(game_dir: &Path) -> Vec<Arc<Pack>> {
    let dir = folder(game_dir);
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut packs: Vec<Arc<Pack>> = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let name = entry.file_name().into_string().ok()?;
            let is_zip = path.is_file() && name.to_ascii_lowercase().ends_with(".zip");
            if !(is_zip || path.is_dir()) {
                return None;
            }
            match Pack::open(format!("file/{name}"), name.clone(), &path) {
                Ok(pack) => Some(Arc::new(pack)),
                Err(e) => {
                    melon_base::warn!("Resource pack {name} skipped: {e:#}");
                    None
                }
            }
        })
        .collect();
    packs.sort_by(|a, b| a.id.cmp(&b.id));
    packs
}

/// Extracted zip-mods as resource packs (`assets/` under `mods/.cache`).
#[must_use]
pub fn discover_mods(game_dir: &Path) -> Vec<Arc<Pack>> {
    pumpkin_mod::extracted_mods(&game_dir.join("mods").join(".cache"))
        .into_iter()
        .map(|path| {
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("mod")
                .to_owned();
            Arc::new(Pack::open_mod(format!("mod/{name}"), name, &path))
        })
        .collect()
}

/// `Options.loadSelectedResourcePacks`, at startup: drops from `selected` the packs that are
/// gone and the incompatible ones `incompatible` does not hold (the pack screen confirmed
/// those), and from `incompatible` the ones that are compatible again. An id from before the
/// `file/` prefix gets it.
pub fn load_selected(
    available: &[Arc<Pack>],
    selected: &mut Vec<String>,
    incompatible: &mut Vec<String>,
) {
    let find = |id: &str| available.iter().find(|p| p.id == id);
    let mut kept: Vec<String> = Vec::with_capacity(selected.len());
    for id in selected.drain(..) {
        let pack_id = if id == VANILLA_ID {
            id.clone()
        } else {
            let pack = find(&id).or_else(|| {
                (!id.starts_with("file/"))
                    .then(|| find(&format!("file/{id}")))
                    .flatten()
            });
            let Some(pack) = pack else {
                melon_base::warn!(
                    "Removed resource pack {id} from options because it doesn't seem to exist anymore"
                );
                continue;
            };
            let compatible = pack.meta.compatibility() == Compatibility::Compatible;
            let confirmed = incompatible.contains(&id);
            if !compatible && !confirmed {
                melon_base::warn!(
                    "Removed resource pack {id} from options because it is no longer compatible"
                );
                continue;
            }
            if compatible && confirmed {
                melon_base::info!(
                    "Removed resource pack {id} from incompatibility list because it's now compatible"
                );
                incompatible.retain(|i| *i != id);
            }
            pack.id.clone()
        };
        if !kept.contains(&pack_id) {
            kept.push(pack_id);
        }
    }
    *selected = kept;
}

/// The packs of `selected` (ids, lowest first, as `options.txt` keeps them), with the server's
/// on top. Vanilla goes where `selected` lists it, else at the bottom.
#[must_use]
pub fn stack(available: &[Arc<Pack>], selected: &[String], server: &[Arc<Pack>]) -> ResourceStack {
    let mut packs = Vec::new();
    let mut vanilla_at = 0;
    for id in selected {
        if id == VANILLA_ID {
            vanilla_at = packs.len();
        } else if let Some(pack) = available.iter().find(|p| &p.id == id) {
            packs.push(pack.clone());
        }
    }
    packs.extend(server.iter().cloned());
    ResourceStack { packs, vanilla_at }
}
