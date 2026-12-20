//! HTTP from Mojang's public servers. No account and no login: the version
//! manifest and files (`piston-meta`), the client jar (`piston-data`) and
//! the asset objects (`resources.download.minecraft.net`) are what every
//! launcher reads before anyone signs in.

use crate::util::crypto::hash::sha1_hex;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;
use ureq::Agent;
use ureq::http::header;

const UA: &str = concat!(
    "Melon/",
    env!("CARGO_PKG_VERSION"),
    " (https://github.com/zinedinp/Melon-Client)"
);
/// The asset objects' server: `<CDN>/<first two hex digits>/<sha1>`.
const CDN: &str = "https://resources.download.minecraft.net";
/// The longest the server may send nothing.
pub(super) const SILENCE: Duration = Duration::from_secs(60);
/// Parallel object downloads.
pub(super) const WORKERS: usize = 6;
/// Tries per file that bring nothing new: one reset connection must not cost a file.
const ATTEMPTS: u32 = 3;
/// Failed files after which the rest are not tried: the network is gone.
const GIVE_UP_AFTER: usize = 8;

/// One agent for all: its connections are kept, so thousands of small objects don't each wait
/// for a TLS handshake.
fn agent() -> &'static Agent {
    static AGENT: LazyLock<Agent> = LazyLock::new(|| {
        Agent::config_builder()
            .user_agent(UA)
            .max_idle_connections_per_host(WORKERS)
            .http_status_as_error(false)
            .build()
            .into()
    });
    &AGENT
}

/// Whether a failed request may work when tried again.
enum Failure {
    Passing(String),
    Final(String),
}

/// `url`'s body, at most `limit` bytes. `silence` is how long the server may send nothing; a
/// slow transfer may take as long as it needs.
pub(super) fn get(url: &str, limit: u64, silence: Duration) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    match receive(url, limit, silence, &mut bytes, &|_, _| {}) {
        Ok(()) => Ok(bytes),
        Err(Failure::Passing(e) | Failure::Final(e)) => Err(format!("{url}: {e}")),
    }
}

/// Adds the rest of `url`'s body to `bytes`, or the whole of it anew if the server gives no part.
fn receive(
    url: &str,
    limit: u64,
    silence: Duration,
    bytes: &mut Vec<u8>,
    progress: &dyn Fn(u64, Option<u64>),
) -> Result<(), Failure> {
    let passing = |e: &dyn std::fmt::Display| Failure::Passing(e.to_string());
    let have = bytes.len() as u64;
    let mut request = agent().get(url);
    if have > 0 {
        request = request.header(header::RANGE, format!("bytes={have}-"));
    }
    let response = request
        .config()
        .timeout_resolve(Some(silence))
        .timeout_connect(Some(silence))
        .timeout_per_read(Some(silence))
        .timeout_per_write(Some(silence))
        .build()
        .call()
        .map_err(|e| passing(&e))?;
    let status = response.status();
    let starts_at = format!("bytes {have}-");
    let continues = status.as_u16() == 206
        && response
            .headers()
            .get(header::CONTENT_RANGE)
            .and_then(|range| range.to_str().ok())
            .is_some_and(|range| range.starts_with(&starts_at));
    if !continues {
        let error = format!("http status: {}", status.as_u16());
        if status.is_server_error() || matches!(status.as_u16(), 408 | 429) {
            return Err(Failure::Passing(error));
        }
        bytes.clear();
        if status.as_u16() != 200 {
            // Refused with a range, it may still be given whole.
            return Err(if have > 0 {
                Failure::Passing(error)
            } else {
                Failure::Final(error)
            });
        }
    }
    let total = response
        .body()
        .content_length()
        .map(|rest| bytes.len() as u64 + rest);
    let mut body = response.into_body().into_reader();
    let mut buf = vec![0; 64 * 1024];
    loop {
        let n = body.read(&mut buf).map_err(|e| passing(&e))?;
        if n == 0 {
            break;
        }
        bytes.extend_from_slice(&buf[..n]);
        let done = bytes.len() as u64;
        if done > limit {
            return Err(Failure::Final(format!("more than {limit} bytes")));
        }
        progress(done, total);
    }
    if total.is_some_and(|total| (bytes.len() as u64) < total) {
        return Err(Failure::Passing("the connection closed early".into()));
    }
    Ok(())
}

/// Counts the temporary files, so each has its own name: a song may be fetched twice at once.
static PARTS: AtomicUsize = AtomicUsize::new(0);

/// Writes through a temporary name, so an interrupted download never leaves a broken file.
pub(super) fn store(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let n = PARTS.fetch_add(1, Ordering::Relaxed);
    let part = path.with_extension(format!("{}-{n}.part", std::process::id()));
    fs::write(&part, bytes).map_err(|e| format!("{}: {e}", part.display()))?;
    fs::rename(&part, path).map_err(|e| format!("{}: {e}", path.display()))
}

/// `url` into `path` unless a file with `sha1` is there; true when fetched. A transfer that
/// broke off goes on where it stopped; [`ATTEMPTS`] in a row that bring nothing new end it.
/// `progress` gets the bytes so far and in all.
pub(super) fn fetch_file(
    url: &str,
    sha1: &str,
    path: &Path,
    limit: u64,
    progress: &dyn Fn(u64, Option<u64>),
) -> Result<bool, String> {
    if super::sha1_file(path).is_some_and(|have| have.eq_ignore_ascii_case(sha1)) {
        return Ok(false);
    }
    let mut bytes = Vec::new();
    let mut furthest = 0;
    let mut failed = 0;
    loop {
        let error = match receive(url, limit, SILENCE, &mut bytes, progress) {
            Ok(()) if sha1_hex(&bytes).eq_ignore_ascii_case(sha1) => break,
            Ok(()) => {
                bytes.clear();
                "SHA-1 mismatch".to_owned()
            }
            Err(Failure::Final(e)) => return Err(format!("{url}: {e}")),
            Err(Failure::Passing(e)) => e,
        };
        if bytes.len() > furthest {
            furthest = bytes.len();
            failed = 0;
        }
        failed += 1;
        if failed >= ATTEMPTS {
            return Err(format!("{url}: {error}"));
        }
        std::thread::sleep(Duration::from_millis(500 * u64::from(failed)));
    }
    store(path, &bytes)?;
    Ok(true)
}

/// The asset object `hash` into `path`, from the object server.
pub(super) fn fetch_object(hash: &str, path: &Path) -> Result<bool, String> {
    let url = format!("{CDN}/{}/{hash}", &hash[..2]);
    fetch_file(&url, hash, path, 256 << 20, &|_, _| {})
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

/// Fetches `jobs` from the object server, `workers` at once. A file that fails
/// does not stop the others; [`GIVE_UP_AFTER`] of them do.
pub(super) fn fetch_objects(jobs: &[Job], workers: usize, say: &dyn Fn(String)) -> Fetched {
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
        for _ in 0..workers.min(total) {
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
                    if let Err(e) = fetch_object(&job.hash, &job.path) {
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
        let sha = sha1_hex(b"hello");
        let none = "http://127.0.0.1:1/x";
        assert_eq!(fetch_file(none, &sha, &path, 10, &|_, _| {}), Ok(false));
        assert!(get(none, 10, SILENCE).is_err());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_broken_transfer_goes_on_where_it_stopped() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/x", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let mut resumed = 0;
            for answer in [
                "HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhe",
                "HTTP/1.1 503 Busy\r\nContent-Length: 0\r\n\r\n",
                "HTTP/1.1 206 Partial Content\r\nContent-Length: 3\r\n\
                 Content-Range: bytes 2-4/5\r\n\r\nllo",
            ] {
                let (mut stream, _) = listener.accept().unwrap();
                for line in std::io::BufRead::lines(std::io::BufReader::new(&stream)) {
                    let line = line.unwrap();
                    resumed += u8::from(line.eq_ignore_ascii_case("range: bytes=2-"));
                    if line.is_empty() {
                        break;
                    }
                }
                std::io::Write::write_all(&mut stream, answer.as_bytes()).unwrap();
            }
            resumed
        });
        let dir = std::env::temp_dir().join(format!("melon-dl-part-{}", std::process::id()));
        let path = dir.join("x");
        let sha = sha1_hex(b"hello");
        assert_eq!(fetch_file(&url, &sha, &path, 10, &|_, _| {}), Ok(true));
        assert_eq!(fs::read(&path).unwrap(), b"hello");
        assert_eq!(server.join().unwrap(), 2);
        let _ = fs::remove_dir_all(dir);
    }
}
