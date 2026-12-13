//! World transfers: `FileDownload` and `RealmsWorldUpload` with what they need (the tar
//! format, `level.dat` renaming).
//!
//! Both block, so the screen runs them on a worker thread. Progress is shared through atomics
//! ([`download::DownloadStatus`], [`upload::UploadStatus`]) that the screen reads each frame,
//! and a [`Cancellation`](crate::realms::Cancellation) stops them: between chunks of a body,
//! between archive entries, and during retry sleeps.

pub mod download;
pub mod level_dat;
pub mod tar;
pub mod upload;

pub use download::{DownloadError, DownloadLock, DownloadStatus, DownloadedWorld, download_world};
pub use upload::{
    ContentV2Error, RealmsUploadError, RealmsWorldUpload, UploadPhase, UploadStatus,
    UploadStatusTracker,
};

use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// `File.createTempFile(prefix, suffix)`: a new empty file in the system temp directory.
pub(crate) fn temp_file(prefix: &str, suffix: &str) -> io::Result<PathBuf> {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.subsec_nanos());
    for _ in 0..100 {
        let path = dir.join(format!(
            "{prefix}{}{nanos}{}{suffix}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(_) => return Ok(path),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "no free temporary file name",
    ))
}
