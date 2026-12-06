//! GPU memory running short: another program took VRAM (the driver's
//! budget shrank) or an allocation failed. Whoever notices reports it; the
//! renderer gives memory back before its next frame.

use std::sync::atomic::{AtomicBool, Ordering};

static SHORT: AtomicBool = AtomicBool::new(false);

/// GPU memory ran short.
pub fn report() {
    SHORT.store(true, Ordering::Relaxed);
}

/// Whether memory ran short since the last call.
#[must_use]
pub fn take() -> bool {
    SHORT.swap(false, Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_is_taken_once() {
        report();
        assert!(take());
        assert!(!take());
    }
}
