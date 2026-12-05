//! Vanilla `ServerList`: the multiplayer screen's saved servers, in order.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use melon_base::util::base64;

/// `ServerData.MAX_ICON_SIZE`.
const MAX_ICON_SIZE: i32 = 1024;

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct ServerEntry {
    pub name: String,
    /// `host[:port]`, as typed.
    pub ip: String,
    /// `ServerData.acceptTextures`.
    #[serde(
        rename = "acceptTextures",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub accept_textures: Option<bool>,
    /// `ServerData.iconBytes`: the last favicon the server sent, a PNG; base64 in the file.
    #[serde(default, deserialize_with = "read_icon")]
    pub icon: Option<Vec<u8>>,
}

/// `ServerData.write`: the icon as `ExtraCodecs.BASE64_STRING`, absent fields left out.
impl Serialize for ServerEntry {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Tag<'a> {
            name: &'a str,
            ip: &'a str,
            #[serde(skip_serializing_if = "Option::is_none")]
            icon: Option<String>,
            #[serde(rename = "acceptTextures", skip_serializing_if = "Option::is_none")]
            accept_textures: Option<bool>,
        }
        Tag {
            name: &self.name,
            ip: &self.ip,
            icon: self.icon.as_deref().map(base64::encode),
            accept_textures: self.accept_textures,
        }
        .serialize(serializer)
    }
}

/// `tag.read("icon", ExtraCodecs.BASE64_STRING)`: a value that isn't base64 reads as no icon.
fn read_icon<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Vec<u8>>, D::Error> {
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(value
        .as_ref()
        .and_then(serde_json::Value::as_str)
        .and_then(base64::decode))
}

/// `ServerData.validateIcon`: a PNG of at most 1024x1024, else no icon.
#[must_use]
pub fn validate_icon(bytes: Vec<u8>) -> Option<Vec<u8>> {
    let Some((width, height)) = png_size(&bytes) else {
        melon_base::warn!("Failed to decode server icon");
        return None;
    };
    (width <= MAX_ICON_SIZE && height <= MAX_ICON_SIZE).then_some(bytes)
}

/// `PngInfo.fromBytes`: the header's width and height, `None` where it throws.
fn png_size(bytes: &[u8]) -> Option<(i32, i32)> {
    const SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1A, b'\n'];
    const IHDR: i32 = 0x4948_4452;
    let int = |at: usize| -> Option<i32> {
        Some(i32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
    };
    if bytes.get(..8)? != SIGNATURE || int(8)? != 13 || int(12)? != IHDR {
        return None;
    }
    let (width, height) = (int(16)?, int(20)?);
    let (&bit_depth, &color_type) = (bytes.get(24)?, bytes.get(25)?);
    if !matches!(bit_depth, 1 | 2 | 4 | 8 | 16) || !matches!(color_type, 0 | 2 | 3 | 4 | 6) {
        return None;
    }
    // `validateBounds`: a 16-bit image's RGBA buffer must fit an int.
    let estimate = 4i64
        .wrapping_mul(i64::from(width))
        .wrapping_mul(i64::from(height))
        .wrapping_mul(2);
    (bit_depth != 16 || i32::try_from(estimate).is_ok()).then_some((width, height))
}

/// The saved server at `address`, if there is one.
#[must_use]
pub fn find(game_dir: &Path, address: &str) -> Option<ServerEntry> {
    load(game_dir).into_iter().find(|s| s.ip == address)
}

/// `ServerList.saveSingleServer` for the pack prompt's answer.
pub fn set_accept_textures(game_dir: &Path, address: &str, accept: Option<bool>) {
    let mut servers = load(game_dir);
    let mut changed = false;
    for server in servers.iter_mut().filter(|s| s.ip == address) {
        changed |= server.accept_textures != accept;
        server.accept_textures = accept;
    }
    if changed {
        save(game_dir, &servers);
    }
}

fn path(game_dir: &Path) -> PathBuf {
    game_dir.join("servers.json")
}

#[must_use]
pub fn load(game_dir: &Path) -> Vec<ServerEntry> {
    melon_base::json_file::load(&path(game_dir)).unwrap_or_default()
}

pub fn save(game_dir: &Path, servers: &[ServerEntry]) {
    if let Err(e) = melon_base::json_file::save(&path(game_dir), servers) {
        melon_base::warn!("Server list not saved: {e}");
    }
}

/// Adds a server, or replaces the one at `index` when editing; an edit keeps the icon
/// (`editServerCallback`).
pub fn upsert(game_dir: &Path, index: Option<usize>, entry: ServerEntry) {
    let mut servers = load(game_dir);
    match index.and_then(|i| servers.get_mut(i)) {
        Some(existing) => {
            let icon = existing.icon.take();
            *existing = ServerEntry { icon, ..entry };
        }
        None => servers.push(entry),
    }
    save(game_dir, &servers);
}

pub fn remove(game_dir: &Path, index: usize) {
    let mut servers = load(game_dir);
    if index < servers.len() {
        servers.remove(index);
        save(game_dir, &servers);
    }
}

/// `ServerList.swap`.
pub fn swap(game_dir: &Path, a: usize, b: usize) {
    let mut servers = load(game_dir);
    if a < servers.len() && b < servers.len() {
        servers.swap(a, b);
        save(game_dir, &servers);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A PNG's signature and `IHDR` chunk, all `PngInfo` reads.
    fn png_header(width: i32, height: i32, bit_depth: u8) -> Vec<u8> {
        let mut png = vec![0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1A, b'\n'];
        png.extend(13i32.to_be_bytes());
        png.extend(b"IHDR");
        png.extend(width.to_be_bytes());
        png.extend(height.to_be_bytes());
        png.extend([bit_depth, 6, 0, 0, 0]);
        png
    }

    fn server(name: &str, icon: Option<Vec<u8>>) -> ServerEntry {
        ServerEntry {
            name: name.to_owned(),
            ip: format!("{name}.example"),
            accept_textures: None,
            icon,
        }
    }

    /// A fresh game directory for one test.
    fn game_dir(test: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("melon-servers-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn icon_bytes_round_trip_as_base64() {
        let dir = game_dir("round-trip");
        let icon = png_header(64, 64, 8);
        save(&dir, &[server("a", Some(icon.clone())), server("b", None)]);
        let text = std::fs::read_to_string(path(&dir)).unwrap();
        assert!(text.contains(&format!("\"icon\": \"{}\"", base64::encode(&icon))));
        assert_eq!(text.matches("\"icon\"").count(), 1);
        let servers = load(&dir);
        assert_eq!(servers[0].icon.as_deref(), Some(&icon[..]));
        assert_eq!(servers[1].icon, None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_broken_icon_reads_as_none_and_keeps_the_server() {
        let servers: Vec<ServerEntry> = serde_json::from_str(
            r#"[{"name":"a","ip":"a.example","icon":"not base64!"},{"name":"b","ip":"b","icon":7}]"#,
        )
        .unwrap();
        assert_eq!(servers.len(), 2);
        assert!(servers.iter().all(|s| s.icon.is_none()));
    }

    #[test]
    fn editing_a_server_keeps_its_icon() {
        let dir = game_dir("edit");
        save(&dir, &[server("a", Some(vec![1, 2, 3]))]);
        upsert(&dir, Some(0), server("renamed", None));
        upsert(&dir, None, server("new", None));
        let servers = load(&dir);
        assert_eq!(servers[0].name, "renamed");
        assert_eq!(servers[0].icon.as_deref(), Some(&[1, 2, 3][..]));
        assert_eq!(servers[1].icon, None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn icons_must_be_pngs_up_to_1024() {
        let valid = |png: Vec<u8>| validate_icon(png).is_some();
        assert!(valid(png_header(64, 64, 8)));
        assert!(valid(png_header(1024, 1024, 8)));
        assert!(!valid(png_header(1025, 64, 8)));
        assert!(!valid(png_header(64, 64, 3)));
        assert!(!valid(png_header(30_000, 30_000, 16)));
        assert!(!valid(b"GIF89a, not a PNG at all".to_vec()));
        assert!(!valid(png_header(64, 64, 8)[..20].to_vec()));
    }
}
