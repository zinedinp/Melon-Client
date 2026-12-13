//! `FileDownload` (and `RealmsDownloadLatestWorldScreen`'s lock and size check): a slot's
//! world downloaded as `.tar.gz`, unpacked into a new folder of the saves directory, renamed,
//! and its resource pack fetched beside it.

use super::level_dat;
use super::tar::{EntryKind, TarReader, world_relative_path};
use super::temp_file;
use crate::realms::cancel::Cancellation;
use crate::realms::dto::WorldDownload;
use crate::realms::http::{HttpMethod, HttpRequest, HttpTransport, TransportError};
use flate2::read::GzDecoder;
use melon_base::util::crypto::hash::sha1_file;
use miraculix::cast::Cast;
use std::fmt;
use std::fs;
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError, TryLockError};
use std::time::{Duration, Instant};

/// `createClient`'s connect timeout and `createRequest`'s timeout: two minutes.
pub const TIMEOUT: Duration = Duration::from_secs(120);
/// `RealmsDownloadLatestWorldScreen`'s size past which the player is warned first (5 GiB,
/// `mco.download.confirmation.oversized`).
pub const DOWNLOAD_SIZE_WARNING: u64 = 5_368_709_120;
/// `LevelResource.MAP_RESOURCE_FILE`: where the world's resource pack goes.
pub const MAP_RESOURCE_FILE: &str = "resources.zip";
/// `FileDownload.INVALID_FILE_NAMES`.
const INVALID_FILE_NAMES: [&str; 24] = [
    "CON", "COM", "PRN", "AUX", "CLOCK$", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6",
    "COM7", "COM8", "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];
/// `FileUtil.ILLEGAL_FILE_CHARACTERS`.
pub const ILLEGAL_FILE_CHARACTERS: [char; 15] = [
    '/', '\n', '\r', '\t', '\0', '\u{c}', '`', '?', '*', '\\', '<', '>', '|', '"', ':',
];
/// The copy buffer, and so how often progress and cancellation are looked at.
const CHUNK: usize = 64 * 1024;

/// `RealmsDownloadLatestWorldScreen.DownloadStatus` plus `FileDownload.extracting`: shared
/// with the screen, which reads it each frame.
#[derive(Debug, Default)]
pub struct DownloadStatus {
    /// `bytesWritten` of the file being downloaded (the world, then the resource pack).
    pub bytes_written: AtomicU64,
    /// `totalBytes`: its `Content-Length`, 0 when unknown.
    pub total_bytes: AtomicU64,
    /// `extracting`: the world is being unpacked.
    pub extracting: AtomicBool,
}

impl DownloadStatus {
    /// Nothing yet.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// `bytesWritten`.
    #[must_use]
    pub fn bytes_written(&self) -> u64 {
        self.bytes_written.load(Ordering::Relaxed)
    }

    /// `totalBytes`.
    #[must_use]
    pub fn total_bytes(&self) -> u64 {
        self.total_bytes.load(Ordering::Relaxed)
    }

    /// `isExtracting`.
    #[must_use]
    pub fn is_extracting(&self) -> bool {
        self.extracting.load(Ordering::Relaxed)
    }

    /// The fraction downloaded, 0 to 1 (the screen's progress bar).
    #[must_use]
    pub fn progress(&self) -> f64 {
        let total = self.total_bytes();
        if total == 0 {
            0.0
        } else {
            let fraction = self.bytes_written().nearest_as::<f64>() / total.nearest_as::<f64>();
            fraction.clamp(0.0, 1.0)
        }
    }
}

/// A finished download.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DownloadedWorld {
    /// The new folder's name in the saves directory (vanilla's `finalName`).
    pub folder_name: String,
    /// The folder.
    pub path: PathBuf,
    /// `resourcePackPath` when a resource pack came with the world.
    pub resource_pack: Option<PathBuf>,
}

/// Why a download failed (vanilla sets `error` and logs).
#[derive(Debug)]
pub enum DownloadError {
    /// `cancel` was called.
    Cancelled,
    /// The server answered something other than 200.
    Status(u16),
    /// The request failed.
    Transport(TransportError),
    /// Fewer bytes came than `Content-Length` promised (vanilla skips the unpacking).
    Incomplete {
        /// `bytesWritten`.
        written: u64,
        /// `totalBytes`.
        total: u64,
    },
    /// The saves directory couldn't be listed (`Error getting level list`).
    LevelList(io::Error),
    /// Writing the download or unpacking it failed.
    Io(io::Error),
    /// The world arrived but its resource pack didn't (vanilla keeps the world too).
    ResourcePack {
        /// The world, unpacked.
        world: Box<DownloadedWorld>,
        /// What went wrong with the pack.
        error: Box<DownloadError>,
    },
    /// `Resourcepack had wrong hash`.
    ResourcePackHash {
        /// `resourcePackHash`.
        expected: String,
        /// What it was.
        actual: String,
    },
}

impl fmt::Display for DownloadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => f.write_str("download cancelled"),
            Self::Status(status) => write!(f, "download answered {status}"),
            Self::Transport(error) => write!(f, "download failed: {error}"),
            Self::Incomplete { written, total } => {
                write!(f, "download ended after {written} of {total} bytes")
            }
            Self::LevelList(error) => write!(f, "Error getting level list: {error}"),
            Self::Io(error) => write!(f, "Error extracting world: {error}"),
            Self::ResourcePack { error, .. } => write!(f, "resource pack: {error}"),
            Self::ResourcePackHash { expected, actual } => write!(
                f,
                "Resourcepack had wrong hash (expected {expected}, found {actual})"
            ),
        }
    }
}

impl std::error::Error for DownloadError {}

impl From<io::Error> for DownloadError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

static DOWNLOAD_LOCK: Mutex<()> = Mutex::new(());

/// `RealmsDownloadLatestWorldScreen.DOWNLOAD_LOCK`: one world download at a time.
pub struct DownloadLock {
    _guard: MutexGuard<'static, ()>,
}

impl fmt::Debug for DownloadLock {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DownloadLock")
    }
}

impl DownloadLock {
    /// `DOWNLOAD_LOCK.tryLock(1, SECONDS)` takes `Duration::from_secs(1)`; `None` (the screen
    /// shows `mco.download.failed`) when another download holds it that long.
    #[must_use]
    pub fn try_acquire(timeout: Duration) -> Option<Self> {
        let deadline = Instant::now() + timeout;
        loop {
            match DOWNLOAD_LOCK.try_lock() {
                Ok(guard) => return Some(Self { _guard: guard }),
                Err(TryLockError::Poisoned(poisoned)) => {
                    return Some(Self {
                        _guard: PoisonError::into_inner(poisoned),
                    });
                }
                Err(TryLockError::WouldBlock) => {}
            }
            if Instant::now() >= deadline {
                return None;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

/// `FileDownload.contentLength`: the download's size from a `HEAD`, `None` when it can't be
/// had. Blocks.
#[must_use]
pub fn content_length(transport: &dyn HttpTransport, url: &str) -> Option<u64> {
    let request = request(HttpMethod::Head, url);
    if let Ok(response) = transport.open(request) {
        response.header("content-length")?.trim().parse().ok()
    } else {
        melon_base::warn!("Unable to get content length for download");
        None
    }
}

fn request(method: HttpMethod, url: &str) -> HttpRequest<'static> {
    let mut request = HttpRequest::new(method, url);
    request.connect_timeout = Some(TIMEOUT);
    request.read_timeout = Some(TIMEOUT);
    // `HttpClient`'s default `Redirect.NEVER`.
    request.follow_redirects = false;
    request
}

/// `FileDownload.findAvailableFolderName`: `.`, `/` and `"` become `_`, and a reserved
/// Windows name is wrapped in `_`.
#[must_use]
pub fn find_available_folder_name(folder: &str) -> String {
    let mut folder: String = folder
        .chars()
        .map(|c| if matches!(c, '.' | '/' | '"') { '_' } else { c })
        .collect();
    for invalid in INVALID_FILE_NAMES {
        if folder.eq_ignore_ascii_case(invalid) {
            folder = format!("_{folder}_");
        }
    }
    folder
}

/// `LevelStorageSource.findLevelCandidates`: the folders of `saves_dir` with a `level.dat`
/// or `level.dat_old` (`saves_dir` made when missing).
///
/// # Errors
/// `saves_dir` can't be made or listed.
pub fn level_candidates(saves_dir: &Path) -> io::Result<Vec<String>> {
    if !saves_dir.exists() {
        fs::create_dir(saves_dir)?;
    }
    let mut names = Vec::new();
    for entry in fs::read_dir(saves_dir)? {
        let path = entry?.path();
        if path.is_dir()
            && (path.join(level_dat::LEVEL_DATA_FILE).is_file()
                || path.join(level_dat::OLD_LEVEL_DATA_FILE).is_file())
            && let Some(name) = path.file_name().and_then(|name| name.to_str())
        {
            names.push(name.to_owned());
        }
    }
    Ok(names)
}

/// `LevelStorageSource.isNewLevelIdAcceptable`: the folder can be made (and is removed again).
#[must_use]
pub fn is_new_level_id_acceptable(saves_dir: &Path, level_id: &str) -> bool {
    let path = saves_dir.join(level_id);
    if fs::create_dir(&path).is_err() {
        return false;
    }
    let _ = fs::remove_dir(&path);
    true
}

/// `untarGzipArchive`'s choice of folder for a world called `name`: illegal characters become
/// `_`, empty is `Realm`, then [`find_available_folder_name`]; then a `-N` suffix past the
/// highest of the existing worlds that start with the name, until the folder can be made.
///
/// # Errors
/// The saves directory couldn't be listed.
pub fn unique_level_name(saves_dir: &Path, name: &str) -> io::Result<String> {
    let mut name: String = name
        .chars()
        .map(|c| {
            if ILLEGAL_FILE_CHARACTERS.contains(&c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    if name.is_empty() {
        "Realm".clone_into(&mut name);
    }
    let name = find_available_folder_name(&name);
    let lower = name.to_lowercase();
    let mut number: i32 = 1;
    for level_id in level_candidates(saves_dir)? {
        if level_id.to_lowercase().starts_with(&lower) {
            match level_id.rsplit_once('-') {
                Some((_, digits))
                    if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) =>
                {
                    let parsed: i32 = digits.parse().map_err(|_| {
                        io::Error::new(io::ErrorKind::InvalidData, format!("bad number {digits}"))
                    })?;
                    number = number.max(parsed);
                }
                _ => number = number.saturating_add(1),
            }
        }
    }
    let with_number = |number: i32| {
        if number == 1 {
            name.clone()
        } else {
            format!("{name}-{number}")
        }
    };
    if number <= 1 && is_new_level_id_acceptable(saves_dir, &name) {
        return Ok(name);
    }
    let mut final_name = with_number(number);
    while !is_new_level_id_acceptable(saves_dir, &final_name) {
        number = number
            .checked_add(1)
            .ok_or_else(|| io::Error::new(io::ErrorKind::AlreadyExists, "no free folder name"))?;
        final_name = with_number(number);
    }
    Ok(final_name)
}

/// `FileDownload.download(downloadStatus, client, url, target)`: streams `url` into `target`,
/// counting into `status`.
fn fetch(
    transport: &dyn HttpTransport,
    url: &str,
    target: &Path,
    status: &DownloadStatus,
    cancel: &Cancellation,
) -> Result<(), DownloadError> {
    if cancel.is_cancelled() {
        return Err(DownloadError::Cancelled);
    }
    let response = transport
        .open(request(HttpMethod::Get, url))
        .map_err(DownloadError::Transport)?;
    if cancel.is_cancelled() {
        return Err(DownloadError::Cancelled);
    }
    if response.status != 200 {
        return Err(DownloadError::Status(response.status));
    }
    let total = response
        .header("content-length")
        .and_then(|length| length.trim().parse().ok())
        .unwrap_or(0);
    status.bytes_written.store(0, Ordering::Relaxed);
    status.total_bytes.store(total, Ordering::Relaxed);
    let mut body = response.body;
    let mut out = BufWriter::new(fs::File::create(target)?);
    let mut buffer = vec![0; CHUNK];
    loop {
        if cancel.is_cancelled() {
            return Err(DownloadError::Cancelled);
        }
        let read = match body.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(DownloadError::Io(error)),
        };
        out.write_all(&buffer[..read])?;
        status
            .bytes_written
            .fetch_add(read.saturating_as::<u64>(), Ordering::Relaxed);
    }
    out.flush()?;
    let written = status.bytes_written();
    if written < total {
        return Err(DownloadError::Incomplete { written, total });
    }
    Ok(())
}

/// `untarGzipArchive`'s unpacking: entries under `world/` go into `world_path`; others, and
/// any that would leave it, are skipped with a warning.
fn untar(archive: &Path, world_path: &Path, cancel: &Cancellation) -> Result<(), DownloadError> {
    fs::create_dir_all(world_path)?;
    let file = BufReader::new(fs::File::open(archive)?);
    let mut tar = TarReader::new(GzDecoder::new(file));
    while let Some(entry) = tar.next_entry()? {
        if cancel.is_cancelled() {
            return Err(DownloadError::Cancelled);
        }
        let Some(relative) = world_relative_path(&entry.name) else {
            melon_base::warn!("Unexpected entry in Realms world download: {}", entry.name);
            continue;
        };
        let dest = world_path.join(relative);
        match entry.kind {
            EntryKind::Directory => fs::create_dir_all(&dest)?,
            EntryKind::File => {
                if let Some(parent) = dest.parent() {
                    fs::create_dir_all(parent)?;
                }
                let mut out = BufWriter::new(fs::File::create(&dest)?);
                io::copy(&mut tar.data(), &mut out)?;
                out.flush()?;
            }
            EntryKind::Other => {
                melon_base::warn!(
                    "Skipping link or special entry in Realms world download: {}",
                    entry.name
                );
            }
        }
    }
    Ok(())
}

/// Deletes the temporary file when dropped (`tempFile.delete()` in vanilla's `finally`).
struct TempFile(PathBuf);

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// `FileDownload.download(worldDownload, worldName, downloadStatus, levelStorageSource)`:
/// downloads the world into a temporary `backup*.tar.gz`, unpacks it into a new folder of
/// `saves_dir` named after `world_name` (see [`unique_level_name`]), sets its `LevelName` and
/// drops the owner's player, then fetches and checks the resource pack into
/// `resources.zip`.
///
/// Blocks; run it on a worker thread while the screen watches `status`. [`Cancellation::cancel`]
/// stops it between chunks of the body (vanilla cancels the request itself).
///
/// # Errors
/// See [`DownloadError`]; the partial download is deleted.
pub fn download_world(
    transport: &dyn HttpTransport,
    download: &WorldDownload,
    world_name: &str,
    saves_dir: &Path,
    status: &DownloadStatus,
    cancel: &Cancellation,
) -> Result<DownloadedWorld, DownloadError> {
    let world = {
        let archive = TempFile(temp_file("backup", ".tar.gz")?);
        fetch(
            transport,
            &download.download_link,
            &archive.0,
            status,
            cancel,
        )?;
        if cancel.is_cancelled() {
            return Err(DownloadError::Cancelled);
        }
        status.extracting.store(true, Ordering::Relaxed);
        let name = world_name.trim();
        let folder_name = unique_level_name(saves_dir, name).map_err(DownloadError::LevelList)?;
        let path = saves_dir.join(&folder_name);
        let unpacked = untar(&archive.0, &path, cancel);
        drop(archive);
        if let Err(error) = level_dat::rename_and_drop_player(&path, &folder_name) {
            melon_base::warn!("Failed to modify unpacked realms level {folder_name}: {error}");
        }
        unpacked?;
        DownloadedWorld {
            folder_name,
            path,
            resource_pack: None,
        }
    };

    if download.resource_pack_url.is_empty() || download.resource_pack_hash.is_empty() {
        return Ok(world);
    }
    let target = world.path.join(MAP_RESOURCE_FILE);
    match fetch_resource_pack(transport, download, &target, status, cancel) {
        Ok(()) => Ok(DownloadedWorld {
            resource_pack: Some(target),
            ..world
        }),
        Err(DownloadError::Cancelled) => Err(DownloadError::Cancelled),
        Err(error) => {
            melon_base::warn!("Caught exception while downloading resource pack: {error}");
            Err(DownloadError::ResourcePack {
                world: Box::new(world),
                error: Box::new(error),
            })
        }
    }
}

/// `finishResourcePackDownload`: the pack is copied in only if its SHA-1 matches.
fn fetch_resource_pack(
    transport: &dyn HttpTransport,
    download: &WorldDownload,
    target: &Path,
    status: &DownloadStatus,
    cancel: &Cancellation,
) -> Result<(), DownloadError> {
    let temp = TempFile(temp_file("resources", ".tar.gz")?);
    fetch(
        transport,
        &download.resource_pack_url,
        &temp.0,
        status,
        cancel,
    )?;
    if cancel.is_cancelled() {
        return Err(DownloadError::Cancelled);
    }
    let actual = sha1_file(&temp.0)
        .ok_or_else(|| io::Error::other("couldn't read the downloaded resource pack"))?;
    if actual != download.resource_pack_hash {
        return Err(DownloadError::ResourcePackHash {
            expected: download.resource_pack_hash.clone(),
            actual,
        });
    }
    fs::copy(&temp.0, target)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::realms::testing::{FakeResponse, FakeTransport, TempDir};
    use crate::realms::transfer::tar::TarWriter;
    use flate2::Compression;
    use flate2::write::GzEncoder;
    use melon_base::util::crypto::hash::sha1_hex;

    fn make_level(saves: &Path, name: &str) {
        fs::create_dir_all(saves.join(name)).unwrap();
        fs::write(saves.join(name).join("level.dat"), b"").unwrap();
    }

    #[test]
    fn folder_names() {
        assert_eq!(find_available_folder_name("a.b/c\"d"), "a_b_c_d");
        assert_eq!(find_available_folder_name("con"), "_con_");
        assert_eq!(find_available_folder_name("LPT9"), "_LPT9_");
        assert_eq!(find_available_folder_name("CONSOLE"), "CONSOLE");
    }

    #[test]
    fn unique_level_names() {
        let dir = TempDir::new("unique-names");
        let saves = dir.0.join("saves");
        assert_eq!(
            unique_level_name(&saves, "My: World?").unwrap(),
            "My_ World_"
        );
        assert_eq!(unique_level_name(&saves, "").unwrap(), "Realm");
        make_level(&saves, "Realm");
        // One match without a number: `Realm-2`.
        assert_eq!(unique_level_name(&saves, "Realm").unwrap(), "Realm-2");
        make_level(&saves, "Realm-7");
        // The highest number wins, and `Realm-7` itself is taken.
        assert_eq!(unique_level_name(&saves, "Realm").unwrap(), "Realm-8");
        // Folders without level data don't count.
        fs::create_dir_all(saves.join("Other-5")).unwrap();
        assert_eq!(unique_level_name(&saves, "Other").unwrap(), "Other");
        // The name's own folder exists but isn't a world: it can't be made, so `-1` is skipped.
        fs::create_dir_all(saves.join("Busy")).unwrap();
        assert_eq!(unique_level_name(&saves, "Busy").unwrap(), "Busy-2");
    }

    fn world_archive() -> Vec<u8> {
        let mut level = GzEncoder::new(Vec::new(), Compression::default());
        level
            .write_all(&[10, 0, 0, 10, 0, 4, b'D', b'a', b't', b'a', 0, 0])
            .unwrap();
        let level = level.finish().unwrap();
        let mut tar = TarWriter::new(Vec::new());
        tar.append_dir("world", 0).unwrap();
        tar.append_file(
            "world/level.dat",
            level.len().saturating_as::<u64>(),
            0,
            &mut &level[..],
        )
        .unwrap();
        tar.append_dir("world/region", 0).unwrap();
        tar.append_file("world/region/r.0.0.mca", 3, 0, &mut &b"mca"[..])
            .unwrap();
        tar.append_file("world/../escape.txt", 1, 0, &mut &b"x"[..])
            .unwrap();
        tar.append_file("elsewhere.txt", 1, 0, &mut &b"x"[..])
            .unwrap();
        let mut gz = GzEncoder::new(Vec::new(), Compression::default());
        gz.write_all(&tar.finish().unwrap()).unwrap();
        gz.finish().unwrap()
    }

    fn transport(world: Vec<u8>, pack: &'static [u8]) -> FakeTransport {
        FakeTransport::binary(move |request| {
            let body = if request.url.ends_with("world.tar.gz") {
                world.clone()
            } else if request.url.ends_with("pack.zip") {
                pack.to_vec()
            } else {
                return Ok(FakeResponse {
                    status: 404,
                    headers: Vec::new(),
                    body: Vec::new(),
                });
            };
            Ok(FakeResponse {
                status: 200,
                headers: vec![("content-length".to_owned(), body.len().to_string())],
                body,
            })
        })
    }

    #[test]
    fn downloads_and_unpacks_a_world() {
        let dir = TempDir::new("download");
        let saves = dir.0.join("saves");
        let world = world_archive();
        let size = world.len().saturating_as::<u64>();
        let fake = transport(world, b"pack");
        let download = WorldDownload {
            download_link: "https://example.invalid/world.tar.gz".to_owned(),
            resource_pack_url: "https://example.invalid/pack.zip".to_owned(),
            resource_pack_hash: sha1_hex(b"pack"),
        };
        let status = DownloadStatus::new();
        let done = download_world(
            &fake,
            &download,
            " Realm / One ",
            &saves,
            &status,
            &Cancellation::new(),
        )
        .unwrap();
        assert_eq!(done.folder_name, "Realm _ One");
        assert_eq!(
            fs::read(done.path.join("region/r.0.0.mca")).unwrap(),
            b"mca"
        );
        assert!(!saves.join("escape.txt").exists());
        assert!(!done.path.join("elsewhere.txt").exists());
        assert_eq!(fs::read(done.resource_pack.unwrap()).unwrap(), b"pack");
        assert!(done.path.join("level.dat_old").is_file());
        assert!(status.is_extracting());
        // The last transfer was the pack.
        assert_eq!(status.total_bytes(), 4);
        assert!(size > 4);
        let requests = fake.requests();
        assert!(!requests[0].follow_redirects);
        assert_eq!(requests[0].connect_timeout, Some(TIMEOUT));
    }

    #[test]
    fn rejects_a_bad_pack_and_bad_status() {
        let dir = TempDir::new("download-bad");
        let saves = dir.0.join("saves");
        let fake = transport(world_archive(), b"pack");
        let mut download = WorldDownload {
            download_link: "https://example.invalid/world.tar.gz".to_owned(),
            resource_pack_url: "https://example.invalid/pack.zip".to_owned(),
            resource_pack_hash: "00".to_owned(),
        };
        let status = DownloadStatus::new();
        match download_world(&fake, &download, "W", &saves, &status, &Cancellation::new()) {
            Err(DownloadError::ResourcePack { world, error }) => {
                assert!(world.path.is_dir());
                assert!(matches!(*error, DownloadError::ResourcePackHash { .. }));
                assert!(!world.path.join(MAP_RESOURCE_FILE).exists());
            }
            other => panic!("{other:?}"),
        }
        download.download_link = "https://example.invalid/missing".to_owned();
        assert!(matches!(
            download_world(&fake, &download, "W", &saves, &status, &Cancellation::new()),
            Err(DownloadError::Status(404))
        ));
        let cancel = Cancellation::new();
        cancel.cancel();
        assert!(matches!(
            download_world(&fake, &download, "W", &saves, &status, &cancel),
            Err(DownloadError::Cancelled)
        ));
    }

    #[test]
    fn content_length_and_lock() {
        let fake = transport(vec![0; 10], b"");
        assert_eq!(
            content_length(&fake, "https://example.invalid/world.tar.gz"),
            Some(10)
        );
        assert_eq!(fake.requests()[0].method, HttpMethod::Head);
        let lock = DownloadLock::try_acquire(Duration::ZERO).unwrap();
        assert!(DownloadLock::try_acquire(Duration::from_millis(20)).is_none());
        drop(lock);
        assert!(DownloadLock::try_acquire(Duration::ZERO).is_some());
    }
}
