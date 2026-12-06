//! The JSON files extracted mods ship under `data/<namespace>/<kind>/`,
//! read the way the look rules are.

use serde_json::Value;
use std::path::{Path, PathBuf};

/// One file: its mod, its id and its JSON with live values resolved.
pub struct DataFile {
    /// The mod's id.
    pub owner: String,
    /// `namespace:path`, the path without `.json`.
    pub id: String,
    pub path: PathBuf,
    pub json: Value,
}

/// Every `data/*/<kind>/**.json` of the extracted mods, by mod then path.
#[must_use]
pub fn files(extracted: &[PathBuf], kind: &str) -> Vec<DataFile> {
    let mut out = Vec::new();
    for dir in extracted {
        let Some((owner, _, _)) = crate::look::mod_name(dir) else {
            continue;
        };
        for namespace in crate::look::namespaces(dir) {
            let root = dir.join("data").join(&namespace).join(kind);
            let mut paths = Vec::new();
            collect_json(&root, &mut paths);
            paths.sort();
            for path in paths {
                let Some(json) = read(&path) else { continue };
                let rel = path.strip_prefix(&root).unwrap_or(&path).with_extension("");
                let rel = rel.to_string_lossy().replace('\\', "/");
                out.push(DataFile {
                    owner: owner.clone(),
                    id: format!("{namespace}:{rel}"),
                    path,
                    json,
                });
            }
        }
    }
    out
}

/// `data/<namespace>/<name>` of the extracted mods; the first mod by id
/// wins, later ones are warned about (like `look_panel.json`).
#[must_use]
pub fn single(extracted: &[PathBuf], name: &str) -> Option<DataFile> {
    let mut found: Option<DataFile> = None;
    for dir in extracted {
        let Some((owner, _, _)) = crate::look::mod_name(dir) else {
            continue;
        };
        for namespace in crate::look::namespaces(dir) {
            let path = dir.join("data").join(&namespace).join(name);
            if !path.is_file() {
                continue;
            }
            let Some(json) = read(&path) else { continue };
            match &found {
                Some(first) if first.owner <= owner => {
                    melon_base::warn!(
                        "{}: the file of {} counts, this one not",
                        path.display(),
                        first.owner
                    );
                }
                _ => {
                    found = Some(DataFile {
                        owner: owner.clone(),
                        id: format!("{namespace}:{name}"),
                        path,
                        json,
                    });
                }
            }
        }
    }
    found
}

fn collect_json(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_json(&path, out);
        } else if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("json"))
        {
            out.push(path);
        }
    }
}

/// The file's JSON with `pumpkin_mod::live` values resolved, or a warning.
fn read(path: &Path) -> Option<Value> {
    let mut json = crate::look::rules::read_json(path)?;
    if let Err(e) = pumpkin_mod::live::resolve_file(path, &mut json) {
        melon_base::warn!("{}: {e}", path.display());
        return None;
    }
    Some(json)
}
