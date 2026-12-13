//! `SkinManager`'s skins on disk, shared by the launcher and the client: fetched in the
//! background once per profile, polled by the UI thread.
//!
//! Under the folder the caller gives ([`dir`]), skin files sit as vanilla's `assets/skins` keeps
//! them (`<xx>/<sha1>`, for good: a texture's name changes with its content). Vanilla asks for
//! the profile again after ten idle minutes (`ProfileResolver.Cached`) and keeps the answer in
//! memory only; Melon also writes it to `profiles/<session host>/<uuid>.json`, trusted for the
//! cache's freshness window and the fallback when asking fails, so heads and menus work offline.

use super::{DownloadedSkin, SkinSource, decode_skin};
use crate::util::crypto::hash::{Digest, Sha1, hex};
use anyhow::Context;
use image::RgbaImage;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::hash::Hash;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// How long the client trusts a profile's record: `ProfileResolver.Cached`'s ten minutes.
pub const CLIENT_FRESH: Duration = Duration::from_mins(10);

/// `<home>/cache/skins`, the folder the launcher and the client share.
#[must_use]
pub fn dir(home: &Path) -> PathBuf {
    home.join("cache").join("skins")
}

/// A profile's skin: `MinecraftProfileTexture` for `SKIN`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkinTexture {
    pub url: String,
    pub slim: bool,
}

/// What the cache asks the network.
pub trait Fetcher: Send + Sync {
    /// `MinecraftSessionService.fetchProfile` plus `unpackTextures`: `None` without a skin.
    ///
    /// # Errors
    ///
    /// When the profile can't be fetched or read.
    fn skin_texture(&self, source: &SkinSource, uuid: &str) -> anyhow::Result<Option<SkinTexture>>;

    /// `SkinTextureDownloader.downloadSkin`'s request: the file at `url`.
    ///
    /// # Errors
    ///
    /// When the file can't be fetched.
    fn download(&self, url: &str) -> anyhow::Result<Vec<u8>>;
}

/// The session servers and texture hosts, over HTTP.
pub struct Web;

impl Fetcher for Web {
    fn skin_texture(&self, source: &SkinSource, uuid: &str) -> anyhow::Result<Option<SkinTexture>> {
        super::fetch_skin_texture(source, uuid)
    }

    fn download(&self, url: &str) -> anyhow::Result<Vec<u8>> {
        super::download(url)
    }
}

/// A profile at a service: what one fetch is for.
#[derive(Clone, PartialEq, Eq, Hash)]
struct ProfileKey {
    source: SkinSource,
    /// Lowercase, without dashes.
    uuid: String,
}

/// A profile's fetch.
enum Fetch {
    Running,
    /// The skin, or `None` when it has none or it could not be had.
    Done(Option<DownloadedSkin>),
}

type Arrival = (ProfileKey, Option<DownloadedSkin>);

/// `SkinManager`: skins under the caller's keys `K`, each profile fetched once.
pub struct SkinCache<K> {
    store: Arc<Store>,
    asked: HashMap<K, ProfileKey>,
    fetches: HashMap<ProfileKey, Fetch>,
    /// The keys each running fetch settles.
    waiting: HashMap<ProfileKey, Vec<K>>,
    /// Keys settled since the last [`SkinCache::poll`].
    settled: Vec<K>,
    send: Sender<Arrival>,
    arrived: Receiver<Arrival>,
}

impl<K: Clone + Eq + Hash> SkinCache<K> {
    /// A cache over `dir` that trusts profile records younger than `fresh`.
    #[must_use]
    pub fn new(dir: PathBuf, fresh: Duration) -> Self {
        Self::with_fetcher(dir, fresh, Arc::new(Web))
    }

    /// [`SkinCache::new`] asking `fetcher` instead of the network.
    #[must_use]
    pub fn with_fetcher(dir: PathBuf, fresh: Duration, fetcher: Arc<dyn Fetcher>) -> Self {
        let (send, arrived) = channel();
        Self {
            store: Arc::new(Store {
                dir,
                fresh,
                fetcher,
            }),
            asked: HashMap::new(),
            fetches: HashMap::new(),
            waiting: HashMap::new(),
            settled: Vec::new(),
            send,
            arrived,
        }
    }

    /// Whether `key` was asked for.
    #[must_use]
    pub fn contains(&self, key: &K) -> bool {
        self.asked.contains_key(key)
    }

    /// Asks once per key for the skin of `uuid` at `source`; [`SkinCache::poll`] reports it.
    pub fn request(&mut self, key: K, source: &SkinSource, uuid: &str) {
        if self.asked.contains_key(&key) {
            return;
        }
        let profile = ProfileKey {
            source: source.clone(),
            uuid: uuid.replace('-', "").to_ascii_lowercase(),
        };
        match self.fetches.get(&profile) {
            Some(Fetch::Done(_)) => self.settled.push(key.clone()),
            Some(Fetch::Running) => self
                .waiting
                .entry(profile.clone())
                .or_default()
                .push(key.clone()),
            None => {
                self.fetches.insert(profile.clone(), Fetch::Running);
                self.waiting
                    .entry(profile.clone())
                    .or_default()
                    .push(key.clone());
                self.spawn(profile.clone());
            }
        }
        self.asked.insert(key, profile);
    }

    /// Hands `f` each key settled since the last call: its skin, or `None` for the default one.
    pub fn poll(&mut self, mut f: impl FnMut(&K, Option<&DownloadedSkin>)) {
        while let Ok((profile, skin)) = self.arrived.try_recv() {
            if let Some(keys) = self.waiting.remove(&profile) {
                self.settled.extend(keys);
            }
            self.fetches.insert(profile, Fetch::Done(skin));
        }
        let mut settled = std::mem::take(&mut self.settled);
        for key in &settled {
            f(key, self.get(key));
        }
        settled.clear();
        self.settled = settled;
    }

    /// The skin of `key`, once it is in.
    #[must_use]
    pub fn get(&self, key: &K) -> Option<&DownloadedSkin> {
        match self.fetches.get(self.asked.get(key)?)? {
            Fetch::Done(skin) => skin.as_ref(),
            Fetch::Running => None,
        }
    }

    /// Every key's skin that is in: what to upload again when the textures are gone.
    pub fn skins(&self) -> impl Iterator<Item = (&K, &DownloadedSkin)> {
        self.asked
            .iter()
            .filter_map(|(key, profile)| match self.fetches.get(profile)? {
                Fetch::Done(Some(skin)) => Some((key, skin)),
                Fetch::Done(None) | Fetch::Running => None,
            })
    }

    /// Fetches `profile` on a thread of its own.
    fn spawn(&self, profile: ProfileKey) {
        let store = Arc::clone(&self.store);
        let send = self.send.clone();
        let fetched = profile.clone();
        let spawned = std::thread::Builder::new()
            .name("Skin fetch".into())
            .spawn(move || {
                let skin = store
                    .load(&fetched)
                    .map_err(|e| crate::warn!("Skin of {} not loaded: {e:#}", fetched.uuid))
                    .ok()
                    .flatten();
                let _ = send.send((fetched, skin));
            });
        if let Err(e) = spawned {
            crate::warn!("Skin of {} not fetched: {e}", profile.uuid);
            let _ = self.send.send((profile, None));
        }
    }
}

/// The folder and how it is filled, shared with the fetch threads.
struct Store {
    dir: PathBuf,
    fresh: Duration,
    fetcher: Arc<dyn Fetcher>,
}

/// Which skin a profile wore when last asked, and when (Unix seconds).
#[derive(Serialize, Deserialize)]
struct Record {
    fetched: u64,
    skin: Option<SkinTexture>,
}

impl Store {
    /// `SkinManager.get` through `registerTextures`: the profile's skin, `None` without one.
    fn load(&self, profile: &ProfileKey) -> anyhow::Result<Option<DownloadedSkin>> {
        anyhow::ensure!(
            profile.uuid.len() == 32 && profile.uuid.bytes().all(|b| b.is_ascii_hexdigit()),
            "not a profile id: {}",
            profile.uuid
        );
        let file = self.record_file(profile);
        let record: Option<Record> = crate::json_file::load(&file);
        let texture = match record {
            Some(record) if unix_now().saturating_sub(record.fetched) < self.fresh.as_secs() => {
                record.skin
            }
            record => match self.fetcher.skin_texture(&profile.source, &profile.uuid) {
                Ok(skin) => {
                    let fresh = Record {
                        fetched: unix_now(),
                        skin,
                    };
                    let _ = write_file(&file, &serde_json::to_vec(&fresh)?);
                    fresh.skin
                }
                Err(e) => record.ok_or(e)?.skin,
            },
        };
        let Some(texture) = texture else {
            return Ok(None);
        };
        Ok(Some(DownloadedSkin {
            image: self.texture(&texture.url)?,
            slim: texture.slim,
        }))
    }

    /// `SkinTextureDownloader.downloadSkin`: the file on disk, else downloaded and kept.
    fn texture(&self, url: &str) -> anyhow::Result<RgbaImage> {
        let file = self.dir.join(texture_path(url));
        if let Some(image) = std::fs::read(&file).ok().and_then(|b| decode_skin(&b).ok()) {
            return Ok(image);
        }
        let bytes = self.fetcher.download(url)?;
        let image = decode_skin(&bytes).with_context(|| format!("skin at {url}"))?;
        if let Err(e) = write_file(&file, &bytes) {
            crate::warn!("Failed to cache texture {url} in {}: {e}", file.display());
        }
        Ok(image)
    }

    /// `profiles/<session host>/<uuid>.json`.
    fn record_file(&self, profile: &ProfileKey) -> PathBuf {
        self.dir
            .join("profiles")
            .join(service_folder(&profile.source))
            .join(format!("{}.json", profile.uuid))
    }
}

/// `SkinManager.TextureCache.registerTexture`'s file: the SHA-1 of the texture hash's UTF-16
/// chars, under its first two digits. Only for Mojang's hosts is that hash the file name, as
/// vanilla's `getHash`; for other services it is the whole URL, so two services' `skin.png`
/// stay apart.
fn texture_path(url: &str) -> PathBuf {
    let name = if super::allowed_texture_url(url, &[]) {
        texture_hash(url)
    } else {
        url
    };
    let mut sha = Sha1::new();
    for unit in name.encode_utf16() {
        sha.update(unit.to_le_bytes());
    }
    let hash = hex(&sha.finalize());
    PathBuf::from(&hash[..2]).join(hash)
}

/// `MinecraftProfileTexture.getHash`: the URL's file name without its extension.
fn texture_hash(url: &str) -> &str {
    let name = url.rsplit(['/', '\\']).next().unwrap_or(url);
    name.rsplit_once('.').map_or(name, |(base, _)| base)
}

/// The session server's host and port as a folder name.
fn service_folder(source: &SkinSource) -> String {
    let session = source.session.as_str();
    let rest = session.split_once("://").map_or(session, |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let name: String = authority
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    if name.bytes().all(|b| b == b'.') {
        "_".to_owned()
    } else {
        name
    }
}

/// Writes under a name of its own, then renames it over: the launcher and the client share
/// the folder.
fn write_file(file: &Path, bytes: &[u8]) -> std::io::Result<()> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut name = file.file_name().unwrap_or_default().to_owned();
    name.push(format!(
        ".{}-{}.tmp",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let temp = file.with_file_name(name);
    let result = std::fs::write(&temp, bytes).and_then(|()| std::fs::rename(&temp, file));
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;
    use std::time::Instant;

    const RED: [u8; 4] = [200, 0, 0, 255];
    const BLUE: [u8; 4] = [0, 0, 200, 255];
    const UUID: &str = "069a79f4-44e9-4726-a5be-fca90e38aaf5";
    const SIMPLE: &str = "069a79f444e94726a5befca90e38aaf5";
    const HASH: &str = "1a4af718455d4aab528e7a61f86fa25e6a369d1768dcb13f7df319a713eb810b";

    /// What the fake network says about the profile.
    enum Answer {
        Skin(SkinTexture),
        NoSkin,
        Offline,
    }

    struct Fake {
        answer: Answer,
        files: HashMap<String, Vec<u8>>,
        profiles: AtomicUsize,
        downloads: AtomicUsize,
    }

    impl Fake {
        fn new(answer: Answer, files: &[(&str, [u8; 4])]) -> Arc<Self> {
            Arc::new(Self {
                answer,
                files: files
                    .iter()
                    .map(|(url, color)| ((*url).to_owned(), png(*color)))
                    .collect(),
                profiles: AtomicUsize::new(0),
                downloads: AtomicUsize::new(0),
            })
        }
    }

    impl Fetcher for Fake {
        fn skin_texture(&self, _: &SkinSource, uuid: &str) -> anyhow::Result<Option<SkinTexture>> {
            assert_eq!(uuid, SIMPLE);
            self.profiles.fetch_add(1, Ordering::Relaxed);
            match &self.answer {
                Answer::Skin(texture) => Ok(Some(texture.clone())),
                Answer::NoSkin => Ok(None),
                Answer::Offline => anyhow::bail!("offline"),
            }
        }

        fn download(&self, url: &str) -> anyhow::Result<Vec<u8>> {
            self.downloads.fetch_add(1, Ordering::Relaxed);
            self.files.get(url).cloned().context("offline")
        }
    }

    fn png(color: [u8; 4]) -> Vec<u8> {
        let mut bytes = Vec::new();
        RgbaImage::from_pixel(64, 64, Rgba(color))
            .write_to(
                &mut std::io::Cursor::new(&mut bytes),
                image::ImageFormat::Png,
            )
            .unwrap();
        bytes
    }

    fn mojang_url(hash: &str) -> String {
        format!("https://textures.minecraft.net/texture/{hash}")
    }

    fn skin(url: &str) -> Answer {
        Answer::Skin(SkinTexture {
            url: url.to_owned(),
            slim: false,
        })
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("melon-skins-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn open_cache(dir: &Path, fake: &Arc<Fake>) -> SkinCache<&'static str> {
        let fetcher: Arc<dyn Fetcher> = fake.clone();
        SkinCache::with_fetcher(dir.to_path_buf(), Duration::from_secs(3600), fetcher)
    }

    /// Polls until `count` keys settled: each key with the face colour of its skin.
    fn settle(
        cache: &mut SkinCache<&'static str>,
        count: usize,
    ) -> Vec<(&'static str, Option<[u8; 4]>)> {
        let start = Instant::now();
        let mut settled = Vec::new();
        while settled.len() < count && start.elapsed() < Duration::from_secs(10) {
            cache.poll(|key, skin| settled.push((*key, skin.map(|s| s.image.get_pixel(8, 8).0))));
            std::thread::sleep(Duration::from_millis(5));
        }
        settled.sort_unstable();
        settled
    }

    fn record_path(dir: &Path) -> PathBuf {
        dir.join("profiles")
            .join("sessionserver.mojang.com")
            .join(format!("{SIMPLE}.json"))
    }

    fn write_record(dir: &Path, fetched: u64, url: &str) {
        let record = Record {
            fetched,
            skin: Some(SkinTexture {
                url: url.to_owned(),
                slim: true,
            }),
        };
        write_file(&record_path(dir), &serde_json::to_vec(&record).unwrap()).unwrap();
    }

    #[test]
    fn a_fetched_skin_is_kept_under_vanillas_file_name() {
        let dir = scratch("kept");
        let url = mojang_url(HASH);
        let online = Fake::new(skin(&url), &[(&url, RED)]);
        let mut first = open_cache(&dir, &online);
        first.request("a", &SkinSource::mojang(), UUID);
        assert_eq!(settle(&mut first, 1), [("a", Some(RED))]);
        let file = dir
            .join("29")
            .join("29d9616a12264dfaf2fc388ad2124a0e0f0b4663");
        assert_eq!(std::fs::read(file).unwrap(), png(RED));
        assert!(record_path(&dir).is_file());

        let offline = Fake::new(Answer::Offline, &[]);
        let mut second = open_cache(&dir, &offline);
        second.request("a", &SkinSource::mojang(), SIMPLE);
        assert_eq!(settle(&mut second, 1), [("a", Some(RED))]);
        assert_eq!(
            offline.profiles.load(Ordering::Relaxed),
            0,
            "a fresh record is trusted"
        );
        assert_eq!(offline.downloads.load(Ordering::Relaxed), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_stale_record_is_the_fallback_when_asking_fails() {
        let dir = scratch("stale");
        let url = mojang_url(HASH);
        write_record(&dir, 0, &url);
        write_file(&dir.join(texture_path(&url)), &png(RED)).unwrap();
        let offline = Fake::new(Answer::Offline, &[]);
        let mut cache = open_cache(&dir, &offline);
        cache.request("a", &SkinSource::mojang(), UUID);
        assert_eq!(settle(&mut cache, 1), [("a", Some(RED))]);
        assert_eq!(offline.profiles.load(Ordering::Relaxed), 1);
        assert!(cache.get(&"a").is_some_and(|skin| skin.slim));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_stale_record_is_replaced_when_asking_works() {
        let dir = scratch("replaced");
        let (old, new) = (mojang_url("old"), mojang_url("new"));
        write_record(&dir, 0, &old);
        write_file(&dir.join(texture_path(&old)), &png(RED)).unwrap();
        let online = Fake::new(skin(&new), &[(&new, BLUE)]);
        let mut cache = open_cache(&dir, &online);
        cache.request("a", &SkinSource::mojang(), UUID);
        assert_eq!(settle(&mut cache, 1), [("a", Some(BLUE))]);
        let record: Record = crate::json_file::load(&record_path(&dir)).unwrap();
        assert_eq!(record.skin.map(|skin| skin.url), Some(new));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn each_profile_is_fetched_once() {
        let dir = scratch("once");
        let url = mojang_url(HASH);
        let online = Fake::new(skin(&url), &[(&url, RED)]);
        let mut cache = open_cache(&dir, &online);
        cache.request("a", &SkinSource::mojang(), UUID);
        cache.request("b", &SkinSource::mojang(), SIMPLE);
        cache.request("a", &SkinSource::mojang(), UUID);
        assert_eq!(settle(&mut cache, 2), [("a", Some(RED)), ("b", Some(RED))]);
        cache.request("c", &SkinSource::mojang(), UUID);
        assert_eq!(settle(&mut cache, 1), [("c", Some(RED))]);
        assert_eq!(online.profiles.load(Ordering::Relaxed), 1);
        assert_eq!(online.downloads.load(Ordering::Relaxed), 1);
        assert_eq!(cache.skins().count(), 3);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn no_skin_or_no_answer_settles_to_the_default() {
        let dir = scratch("none");
        let mut cache = open_cache(&dir, &Fake::new(Answer::NoSkin, &[]));
        cache.request("a", &SkinSource::mojang(), UUID);
        cache.request("bad", &SkinSource::mojang(), "../../evil");
        assert_eq!(settle(&mut cache, 2), [("a", None), ("bad", None)]);
        let record: Record = crate::json_file::load(&record_path(&dir)).unwrap();
        assert!(record.skin.is_none());
        let _ = std::fs::remove_dir_all(&dir);

        let dir = scratch("offline");
        let mut cache = open_cache(&dir, &Fake::new(Answer::Offline, &[]));
        cache.request("a", &SkinSource::mojang(), UUID);
        assert_eq!(settle(&mut cache, 1), [("a", None)]);
        assert!(!record_path(&dir).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn other_services_name_files_by_url_and_host() {
        assert_eq!(
            texture_hash("https://textures.minecraft.net/texture/ab.png"),
            "ab"
        );
        assert_eq!(
            texture_path("https://skins.example/t/a.png"),
            Path::new("b3").join("b3680f206e60c66cc6db03e9a61f7d43a046a756")
        );
        let source = |session: &str| SkinSource {
            session: session.to_owned(),
            names: None,
            domains: Vec::new(),
        };
        assert_eq!(
            service_folder(&SkinSource::mojang()),
            "sessionserver.mojang.com"
        );
        assert_eq!(
            service_folder(&source("http://LocalHost:25585/x")),
            "localhost_25585"
        );
        assert_eq!(service_folder(&source("https://../x")), "_");
    }
}
