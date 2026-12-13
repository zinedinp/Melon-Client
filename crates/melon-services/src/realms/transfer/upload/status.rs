//! `UploadStatus` and `RealmsWorldUploadStatusTracker`: what the upload screen shows.

use miraculix::cast::Cast;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::Instant;

/// `UploadStatus.previousTimeSnapshot` and friends.
#[derive(Debug)]
struct Rate {
    previous_time: Instant,
    previous_bytes: u64,
    bytes_per_second: u64,
}

impl Rate {
    fn new() -> Self {
        Self {
            previous_time: Instant::now(),
            previous_bytes: 0,
            bytes_per_second: 0,
        }
    }
}

/// `UploadStatus`: bytes read from the archive (`bytesWritten`), bytes the server has
/// (`bytesTransferred`), and the rate. Shared between the upload and the screen.
#[derive(Debug)]
pub struct UploadStatus {
    bytes_written: AtomicU64,
    bytes_transferred: AtomicU64,
    total_bytes: AtomicU64,
    rate: Mutex<Rate>,
}

impl Default for UploadStatus {
    fn default() -> Self {
        Self::new()
    }
}

impl UploadStatus {
    /// Nothing yet.
    #[must_use]
    pub fn new() -> Self {
        Self {
            bytes_written: AtomicU64::new(0),
            bytes_transferred: AtomicU64::new(0),
            total_bytes: AtomicU64::new(0),
            rate: Mutex::new(Rate::new()),
        }
    }

    /// `setTotalBytes`.
    pub fn set_total_bytes(&self, total_bytes: u64) {
        self.total_bytes.store(total_bytes, Ordering::Relaxed);
    }

    /// `restart`: back to zero for a retry.
    pub fn restart(&self) {
        self.bytes_written.store(0, Ordering::Relaxed);
        self.bytes_transferred.store(0, Ordering::Relaxed);
        *self.rate.lock().unwrap_or_else(PoisonError::into_inner) = Rate::new();
    }

    /// `getTotalBytes`.
    #[must_use]
    pub fn total_bytes(&self) -> u64 {
        self.total_bytes.load(Ordering::Relaxed)
    }

    /// `bytesWritten`.
    #[must_use]
    pub fn bytes_written(&self) -> u64 {
        self.bytes_written.load(Ordering::Relaxed)
    }

    /// `bytesTransferred`.
    #[must_use]
    pub fn bytes_transferred(&self) -> u64 {
        self.bytes_transferred.load(Ordering::Relaxed)
    }

    /// `onWrite`.
    pub fn on_write(&self, bytes_written: u64) {
        self.bytes_written.store(bytes_written, Ordering::Relaxed);
        self.on_progress(bytes_written);
    }

    /// `onProgress`: never goes backwards.
    pub fn on_progress(&self, bytes_transferred: u64) {
        self.bytes_transferred
            .fetch_max(bytes_transferred, Ordering::Relaxed);
    }

    /// `uploadStarted`.
    #[must_use]
    pub fn upload_started(&self) -> bool {
        self.bytes_transferred() > 0
    }

    /// `uploadCompleted`.
    #[must_use]
    pub fn upload_completed(&self) -> bool {
        self.bytes_written() >= self.total_bytes()
    }

    /// `getPercentage`: 0 to 1 (vanilla divides by zero to NaN before the total is known; this
    /// gives 0).
    #[must_use]
    pub fn percentage(&self) -> f64 {
        let total = self.total_bytes();
        if total == 0 {
            return 0.0;
        }
        (self.bytes_transferred().nearest_as::<f64>() / total.nearest_as::<f64>()).min(1.0)
    }

    /// `refreshBytesPerSecond`: at most once a second.
    pub fn refresh_bytes_per_second(&self) {
        let mut rate = self.rate.lock().unwrap_or_else(PoisonError::into_inner);
        let elapsed = rate
            .previous_time
            .elapsed()
            .as_millis()
            .saturating_as::<u64>();
        if elapsed >= 1000 {
            let bytes = self.bytes_transferred();
            rate.bytes_per_second =
                1000u64.saturating_mul(bytes.saturating_sub(rate.previous_bytes)) / elapsed;
            rate.previous_bytes = bytes;
            rate.previous_time = Instant::now();
        }
    }

    /// `getBytesPerSecond`.
    #[must_use]
    pub fn bytes_per_second(&self) -> u64 {
        self.rate
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .bytes_per_second
    }
}

/// The step `RealmsWorldUploadStatusTracker` reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum UploadPhase {
    /// Before any call: packing the world, asking for upload info.
    Preparing,
    /// `setUploading`.
    Uploading,
    /// `setCommitting`.
    Committing,
    /// `setProcessing`.
    Processing,
}

/// `RealmsWorldUploadStatusTracker`: the [`UploadStatus`] and the phase, for the screen to
/// poll.
#[derive(Debug, Default)]
pub struct UploadStatusTracker {
    status: UploadStatus,
    phase: AtomicU8,
}

impl UploadStatusTracker {
    /// Preparing, nothing sent (`noOp()` when nobody reads it).
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// `getUploadStatus`.
    #[must_use]
    pub fn upload_status(&self) -> &UploadStatus {
        &self.status
    }

    /// The current phase.
    #[must_use]
    pub fn phase(&self) -> UploadPhase {
        match self.phase.load(Ordering::Relaxed) {
            1 => UploadPhase::Uploading,
            2 => UploadPhase::Committing,
            3 => UploadPhase::Processing,
            _ => UploadPhase::Preparing,
        }
    }

    fn set(&self, phase: UploadPhase) {
        let value = match phase {
            UploadPhase::Preparing => 0,
            UploadPhase::Uploading => 1,
            UploadPhase::Committing => 2,
            UploadPhase::Processing => 3,
        };
        self.phase.store(value, Ordering::Relaxed);
    }

    /// `setUploading`.
    pub fn set_uploading(&self) {
        self.set(UploadPhase::Uploading);
    }

    /// `setCommitting`.
    pub fn set_committing(&self) {
        self.set(UploadPhase::Committing);
    }

    /// `setProcessing`.
    pub fn set_processing(&self) {
        self.set(UploadPhase::Processing);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_and_phases() {
        let status = UploadStatus::new();
        assert!((status.percentage() - 0.0).abs() < f64::EPSILON);
        status.set_total_bytes(200);
        status.on_progress(50);
        status.on_progress(20);
        assert_eq!(status.bytes_transferred(), 50);
        assert!(status.upload_started());
        assert!(!status.upload_completed());
        status.on_write(200);
        assert!(status.upload_completed());
        assert!((status.percentage() - 1.0).abs() < f64::EPSILON);
        status.restart();
        assert!(!status.upload_started());

        let tracker = UploadStatusTracker::new();
        assert_eq!(tracker.phase(), UploadPhase::Preparing);
        tracker.set_committing();
        assert_eq!(tracker.phase(), UploadPhase::Committing);
    }
}
