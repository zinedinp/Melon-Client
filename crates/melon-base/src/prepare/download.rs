//! HTTP from Mojang's public servers. No account and no login: the version
//! manifest and files (`piston-meta`), the client jar (`piston-data`) and
//! the asset objects (`resources.download.minecraft.net`) are what every
//! launcher reads before anyone signs in.

use super::hex;
use sha1::{Digest, Sha1};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

const UA: &str = concat!(
    "Melon/",
    env!("CARGO_PKG_VERSION"),
    " (https://github.com/zinedinp/Melon-Client)"
);
/// The asset objects' server: `<CDN>/<first two hex digits>/<sha1>`.
const CDN: &str = "https://resources.download.minecraft.net";
pub(super) const TIMEOUT: Duration = Duration::from_secs(60);
/// Parallel object downloads.
const WORKERS: usize = 6;
/// Tries per file: one reset connection must not cost a file.
const ATTEMPTS: u32 = 3;
/// Failed files after which the rest are not tried: the network is gone.
const GIVE_UP_AFTER: usize = 8;

/// `url`'s body, at most `limit` bytes.
pub(super) fn get(url: &str, limit: u64, timeout: Duration) -> Result<Vec<u8>, String> {
    let mut response = ureq::get(url)
        .header("User-Agent", UA)
        .config()
        .timeout_global(Some(timeout))
        .build()
        .call()
        .map_err(|e| format!("{url}: {e}"))?;
    response
        .body_mut()
        .with_config()
        .limit(limit)
        .read_to_vec()
        .map_err(|e| format!("{url}: {e}"))
}

fn sha1_bytes(bytes: &[u8]) -> String {
    hex(Sha1::digest(bytes).as_ref())
}

/// Writes through a temporary name, so an interrupted download never leaves a broken file.
fn store(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let part = path.with_extension("part");
    fs::write(&part, bytes).map_err(|e| format!("{}: {e}", part.display()))?;
    fs::rename(&part, path).map_err(|e| format!("{}: {e}", path.display()))
}

/// `url` into `path` unless a file with `sha1` is there; true when fetched.
fn fetch_once(url: &str, sha1: &str, path: &Path, limit: u64) -> Result<bool, String> {
    if super::sha1_file(path).is_some_and(|have| have.eq_ignore_ascii_case(sha1)) {
        return Ok(false);
    }
    let bytes = get(url, limit, TIMEOUT)?;
    if !sha1_bytes(&bytes).eq_ignore_ascii_case(sha1) {
        return Err(format!("{url}: SHA-1 mismatch"));
    }
    store(path, &bytes)?;
    Ok(true)
}

/// [`fetch_once`], tried again after a short wait when it fails.
pub(super) fn fetch_file(url: &str, sha1: &str, path: &Path, limit: u64) -> Result<bool, String> {
    let mut attempt = 1;
    loop {
        match fetch_once(url, sha1, path, limit) {
            Err(_) if attempt < ATTEMPTS => {
                std::thread::sleep(Duration::from_millis(500 * u64::from(attempt)));
                attempt += 1;
            }
            result => return result,
        }
    }
}

/// One asset object to fetch.
pub(super) struct Job {
    /// What the progress line names: `sounds/random/click_stereo.ogg`.
    pub name: String,
    pub hash: String,
    pub path: PathBuf,
}

/// What [`fetch_objects`] got done.
#[derive(Debug, Default)]
pub(super) struct Fetched {
    pub done: usize,
    /// The first error, and how many files failed or were not tried after it.
    pub failed: Option<(String, usize)>,
}

/// Fetches `jobs` from the object server, a few at once. A file that fails
/// does not stop the others; [`GIVE_UP_AFTER`] of them do.
pub(super) fn fetch_objects(jobs: &[Job], say: &dyn Fn(String)) -> Fetched {
    let total = jobs.len();
    if total == 0 {
        return Fetched::default();
    }
    let next = AtomicUsize::new(0);
    let done = AtomicUsize::new(0);
    let failures: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let given_up = || failures.lock().map_or(true, |f| f.len() >= GIVE_UP_AFTER);
    let (tx, rx) = std::sync::mpsc::channel::<(usize, String)>();
    std::thread::scope(|scope| {
        for _ in 0..WORKERS.min(total) {
            let tx = tx.clone();
            let (next, done, failures, given_up) = (&next, &done, &failures, &given_up);
            scope.spawn(move || {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(job) = jobs.get(i) else {
                        return;
                    };
                    if given_up() {
                        return;
                    }
                    let url = format!("{CDN}/{}/{}", &job.hash[..2], job.hash);
                    if let Err(e) = fetch_file(&url, &job.hash, &job.path, 256 << 20) {
                        if let Ok(mut f) = failures.lock() {
                            f.push(format!("{}: {e}", job.name));
                        }
                        continue;
                    }
                    let n = done.fetch_add(1, Ordering::Relaxed) + 1;
                    if n % 50 == 0 || n == total {
                        let _ = tx.send((n, job.name.clone()));
                    }
                }
            });
        }
        drop(tx);
        for (n, name) in rx {
            say(format!("Downloading assets {n}/{total} ({name})"));
        }
    });
    let done = done.into_inner();
    let failures = failures.into_inner().unwrap_or_default();
    Fetched {
        done,
        failed: failures.first().map(|first| (first.clone(), total - done)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_that_is_there_and_right_is_not_fetched_again() {
        let dir = std::env::temp_dir().join(format!("melon-dl-{}", std::process::id()));
        let path = dir.join("x");
        store(&path, b"hello").unwrap();
        let sha = sha1_bytes(b"hello");
        assert_eq!(
            fetch_once("http://127.0.0.1:1/x", &sha, &path, 10),
            Ok(false)
        );
        assert!(fetch_once("http://127.0.0.1:1/x", &"0".repeat(40), &path, 10).is_err());
        let _ = fs::remove_dir_all(dir);
    }
}
