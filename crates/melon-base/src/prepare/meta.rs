//! Mojang's version file: the client jar and the asset index a version is
//! made of, each with its SHA-1 and public URL. It is what everything else
//! in a prepare is checked against.

use super::download;
use crate::home::VERSION;
use serde::Deserialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

const MANIFEST: &str = "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";

#[derive(Deserialize)]
struct Manifest {
    versions: Vec<Entry>,
}

#[derive(Deserialize)]
struct Entry {
    id: String,
    url: String,
}

/// The parts of `<version>.json` a prepare needs.
#[derive(Clone, Debug, Deserialize)]
pub(super) struct Version {
    pub(super) downloads: Downloads,
    #[serde(rename = "assetIndex")]
    pub asset_index: Artifact,
}

#[derive(Clone, Debug, Deserialize)]
pub(super) struct Downloads {
    pub client: Artifact,
}

/// A file Mojang serves: where, and its SHA-1.
#[derive(Clone, Debug, Deserialize)]
pub(super) struct Artifact {
    /// The asset index's name (`"34"`); empty for the jar.
    #[serde(default)]
    pub id: String,
    pub url: String,
    pub sha1: String,
}

impl Version {
    fn parse(bytes: &[u8]) -> Option<Self> {
        let version: Self = serde_json::from_slice(bytes).ok()?;
        let hex40 = |s: &str| s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit());
        let safe_id = super::extract::contained(&version.asset_index.id).is_some();
        (hex40(&version.downloads.client.sha1) && hex40(&version.asset_index.sha1) && safe_id)
            .then_some(version)
    }
}

/// Mojang's file for `id` and its bytes; `Ok(None)` when Mojang lists no such version.
pub(super) fn fetch(id: &str, timeout: Duration) -> Result<Option<(Version, Vec<u8>)>, String> {
    let manifest: Manifest = serde_json::from_slice(&download::get(MANIFEST, 64 << 20, timeout)?)
        .map_err(|e| format!("version manifest: {e}"))?;
    let Some(entry) = manifest
        .versions
        .iter()
        .find(|v| v.id.eq_ignore_ascii_case(id))
    else {
        return Ok(None);
    };
    let bytes = download::get(&entry.url, 64 << 20, timeout)?;
    let version = Version::parse(&bytes).ok_or_else(|| format!("{id}.json: unreadable"))?;
    Ok(Some((version, bytes)))
}

/// Where a prepare keeps the version file it fetched.
fn cached(home: &Path) -> PathBuf {
    crate::home::minecraft_cache(home)
        .join("versions")
        .join(VERSION)
        .join(format!("{VERSION}.json"))
}

/// The version file an official layout keeps beside `jar` (`versions/26.3/26.3.{jar,json}`).
fn beside(jar: &Path) -> Option<PathBuf> {
    let stem = jar.file_stem()?.to_str()?;
    (stem == VERSION).then(|| jar.with_extension("json"))
}

/// The version file for [`VERSION`]: Mojang's, stored for next time, else
/// the one beside `jar` or stored before. `None` offline without either.
pub(super) fn resolve(home: &Path, jar: Option<&Path>, log: &dyn Fn(String)) -> Option<Version> {
    log(format!(
        "Asking Mojang what Minecraft {VERSION} is made of…"
    ));
    match fetch(VERSION, download::TIMEOUT) {
        Ok(Some((version, bytes))) => {
            let path = cached(home);
            if let Some(parent) = path.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let _ = fs::write(&path, bytes);
            return Some(version);
        }
        Ok(None) => log(format!("Mojang lists no version {VERSION}.")),
        Err(e) => log(format!("Mojang not reachable ({e}).")),
    }
    let local = jar
        .and_then(beside)
        .into_iter()
        .chain([cached(home)])
        .find_map(|path| Version::parse(&fs::read(path).ok()?));
    if local.is_some() {
        log(format!(
            "Using the {VERSION} version file on this computer."
        ));
    }
    local
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_version_file_needs_both_hashes_and_a_plain_index_name() {
        let file = |id: &str, sha: &str| {
            serde_json::json!({
                "downloads": {"client": {"url": "u", "sha1": "a".repeat(40)}},
                "assetIndex": {"id": id, "url": "u", "sha1": sha},
            })
            .to_string()
        };
        let ok = Version::parse(file("34", &"b".repeat(40)).as_bytes()).unwrap();
        assert_eq!(ok.asset_index.id, "34");
        assert!(Version::parse(file("34", "short").as_bytes()).is_none());
        assert!(Version::parse(file("../34", &"b".repeat(40)).as_bytes()).is_none());
        // A loader profile (`inheritsFrom`) names neither.
        assert!(Version::parse(br#"{"inheritsFrom":"26.3"}"#).is_none());
    }

    #[test]
    fn only_an_official_layout_has_the_file_beside_the_jar() {
        let official = Path::new("/x/versions")
            .join(VERSION)
            .join(format!("{VERSION}.jar"));
        assert_eq!(beside(&official), Some(official.with_extension("json")));
        assert_eq!(beside(Path::new("/home/me/Downloads/client.jar")), None);
    }
}
