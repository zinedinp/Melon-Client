//! The world's `icon.png` (vanilla's `GameRenderer.tryTakeScreenshotIfNeeded`).

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use melon_world::level::MeshStats;

use crate::game::InWorld;

/// `GameRenderer.lastScreenshotAttempt`: at most one attempt a second.
const RETRY: Duration = Duration::from_secs(1);
/// `takeAutoScreenshot`: more drawn sections than this (`countRenderedSections() > 10`).
const MIN_SECTIONS: usize = 10;
/// `FaviconTexture`'s size.
const SIZE: u32 = 64;

pub(super) struct WorldIcon {
    next_attempt: Instant,
}

impl WorldIcon {
    pub(super) fn new() -> Self {
        Self {
            next_attempt: Instant::now(),
        }
    }

    /// `tryTakeScreenshotIfNeeded`: where the icon goes, if this frame is the one to copy out.
    pub(super) fn due(
        &mut self,
        world: &InWorld,
        now: Instant,
        sections_drawn: usize,
    ) -> Option<PathBuf> {
        if now < self.next_attempt {
            return None;
        }
        self.next_attempt = now + RETRY;
        let path = world.missing_icon()?;
        view_ready(sections_drawn, world.mesh_stats()).then_some(path)
    }
}

/// `takeAutoScreenshot`'s check: enough sections drawn and `hasRenderedAllSections`.
///
/// Vanilla only asks for an empty compile queue; Melon also waits for the jobs on the
/// workers, so the icon has no holes where a section was still being built.
fn view_ready(sections_drawn: usize, mesh: MeshStats) -> bool {
    sections_drawn > MIN_SECTIONS && mesh.waiting == 0 && mesh.in_flight == 0
}

/// `takeAutoScreenshot`: the middle square of `frame`, scaled to 64x64.
pub(super) fn save(path: &Path, frame: &image::RgbaImage) {
    let (width, height) = frame.dimensions();
    let side = width.min(height);
    let view =
        image::imageops::crop_imm(frame, (width - side) / 2, (height - side) / 2, side, side);
    let icon = image::imageops::resize(&*view, SIZE, SIZE, image::imageops::FilterType::Triangle);
    if let Err(e) = icon.save_with_format(path, image::ImageFormat::Png) {
        melon_base::warn!("World icon not saved ({}): {e}", path.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_icon_waits_for_a_drawn_and_meshed_view() {
        let idle = MeshStats::default();
        let busy = |waiting, in_flight| MeshStats { waiting, in_flight };
        assert!(view_ready(11, idle));
        assert!(!view_ready(10, idle));
        assert!(!view_ready(500, busy(1, 0)));
        assert!(!view_ready(500, busy(0, 1)));
    }

    #[test]
    fn the_icon_is_the_middle_square_at_64_pixels() {
        let mut frame = image::RgbaImage::new(300, 100);
        for (x, _, pixel) in frame.enumerate_pixels_mut() {
            *pixel = match x {
                0..100 => image::Rgba([255, 0, 0, 255]),
                100..200 => image::Rgba([0, 255, 0, 255]),
                _ => image::Rgba([0, 0, 255, 255]),
            };
        }
        let dir = std::env::temp_dir().join(format!("melon-icon-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("icon.png");
        save(&path, &frame);
        let icon = image::open(&path).unwrap().into_rgba8();
        assert_eq!(icon.dimensions(), (64, 64));
        assert_eq!(*icon.get_pixel(32, 32), image::Rgba([0, 255, 0, 255]));
        assert_eq!(*icon.get_pixel(1, 1), image::Rgba([0, 255, 0, 255]));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
