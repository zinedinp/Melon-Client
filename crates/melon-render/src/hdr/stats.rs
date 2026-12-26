//! Full HDR's frame statistics for the HDR10+ tone curve: a histogram of
//! `max(R, G, B)` over the scene image in PQ steps (`hdr_stats.comp`), read
//! back when its frame slot comes round again, and the curve keinbonus fits
//! to the smoothed result.

use super::pass::ANCHORS;
use crate::shaders::{Code, Shader};
use keinbonus::hdr::formats::Hdr10Plus;
use keinbonus::transfer::Curve;
use majestix_core::backend::{
    self, Backend, Barrier, Commands as _, Compute, Device as _, Frame as _, Mapped as _,
    Recording as _, Resource, Texture as _,
};
use majestix_core::desc::{
    Access, BindingKind, BufferCopy, BufferDesc, BufferUsage, LayoutEntry, SamplerDesc,
};
use miraculix::cast::Cast;

/// PQ steps of the histogram, as `hdr_stats.comp` counts them.
const BINS: usize = 128;
/// The peak, the count, then the bins.
const WORDS: usize = 2 + BINS;
/// Bytes of them.
const BYTES: u64 = WORDS as u64 * 4;
/// Every `STRIDE`th pixel each way.
const STRIDE: u32 = 4;
/// How far the smoothed peak moves toward a frame's, per frame (in log light).
const SMOOTHING: f64 = 0.08;

/// The scene image, and the counts.
const LAYOUT: [LayoutEntry; 2] = [
    LayoutEntry {
        binding: 0,
        kind: BindingKind::SampledTexture,
    },
    LayoutEntry {
        binding: 1,
        kind: BindingKind::Storage,
    },
];

/// The frame statistics' pipeline and buffers.
pub struct HdrStats<B: Backend> {
    device: B::Device,
    pipeline: B::Pipeline,
    sampler: B::Sampler,
    /// Where the GPU counts, one frame after the other.
    counts: B::Buffer,
    /// Each frame slot's copy of its counts.
    ring: B::Mapped<u32>,
    /// The slots whose last frame counted.
    counted: Vec<bool>,
    /// Made with the scene image.
    set: Option<B::BindSet>,
    /// The smoothed scene peak, cd/m².
    peak: Option<f64>,
}

impl<B: Backend> HdrStats<B> {
    /// The statistics on `device` for `frames`, the shader from `code`.
    ///
    /// # Errors
    ///
    /// Out of memory, or a shader the driver refuses.
    pub fn new(device: &B::Device, frames: &B::Frames, code: Code<B>) -> anyhow::Result<Self> {
        use majestix_core::backend::Frames as _;
        let usage = BufferUsage::STORAGE | BufferUsage::COPY_SRC | BufferUsage::COPY_DST;
        Ok(Self {
            pipeline: device.create_compute_pipeline(&Compute {
                shader: backend::Shader::new(code(device, Shader::HdrStatsComp)),
                sets: &[&LAYOUT],
                push: 16,
            })?,
            sampler: device.create_sampler(&SamplerDesc::default())?,
            counts: device.create_buffer(&BufferDesc::new(BYTES, usage))?,
            ring: device.create_readback(frames, WORDS, BufferUsage::COPY_DST)?,
            counted: vec![false; frames.count() as usize],
            set: None,
            peak: None,
            device: device.clone(),
        })
    }

    /// Counts the scene image `scene` from now on (after a resize).
    ///
    /// # Errors
    ///
    /// Out of memory.
    pub fn bind(&mut self, scene: B::Texture) -> anyhow::Result<()> {
        self.unbind();
        let resources = [
            (
                0,
                Resource::Sampled {
                    texture: scene,
                    sampler: self.sampler,
                },
            ),
            (
                1,
                Resource::Storage {
                    buffer: self.counts,
                    offset: 0,
                    size: BYTES,
                },
            ),
        ];
        self.set = Some(self.device.create_bind_set(&LAYOUT, &resources)?);
        Ok(())
    }

    /// Gives up the set; the scene image goes.
    pub fn unbind(&mut self) {
        if let Some(set) = self.set.take() {
            self.device.retire_bind_set(set);
        }
    }

    /// What the slot's last frame counted, as an HDR10+ curve for a display
    /// of `target` cd/m², the peak smoothed over frames. `None` when it
    /// counted nothing.
    pub fn read(&mut self, frame: &B::Frame<'_>, target: f64) -> Option<Hdr10Plus> {
        let slot = frame.slot().index as usize;
        if !std::mem::take(self.counted.get_mut(slot)?) {
            return None;
        }
        let Counted {
            peak,
            average,
            percentiles,
        } = statistics(&self.ring.read(frame))?;
        let peak = peak.max(1.0);
        let smoothed = self.peak.map_or(peak, |last| {
            (last.ln() + (peak.ln() - last.ln()) * SMOOTHING).exp()
        });
        self.peak = Some(smoothed);
        let mut curve = Hdr10Plus::from_maxrgb(smoothed, average, &percentiles);
        curve.fit_basic_curve(target, ANCHORS);
        Some(curve)
    }

    /// Counts the scene image `scene` (sampled, after the output pass read
    /// it) for the frame's slot, for the host to read once the frame is done.
    pub fn record(
        &mut self,
        rec: &mut B::Recording<'_>,
        frame: &B::Frame<'_>,
        scene: B::Texture,
        paper_white: f32,
    ) {
        let slot = frame.slot();
        let (Some(set), Some(counted)) = (&self.set, self.counted.get_mut(slot.index as usize))
        else {
            return;
        };
        let counting = Access::STORAGE_READ | Access::STORAGE_WRITE;
        let counts = |before, after| [Barrier::buffer(self.counts, before, after)];
        rec.barrier(&counts(Access::COPY_READ, Access::COPY_WRITE));
        rec.fill_buffer(self.counts, 0, BYTES, 0);
        rec.barrier(&counts(Access::COPY_WRITE, counting));
        rec.bind_compute_pipeline(self.pipeline);
        rec.bind_set(0, set, &[]);
        rec.push(0, &[paper_white, STRIDE.nearest_as::<f32>(), 0.0, 0.0]);
        let groups = |n: u32| n.div_ceil(STRIDE).div_ceil(8);
        let extent = scene.extent();
        rec.dispatch(groups(extent.width), groups(extent.height), 1);
        rec.barrier(&counts(counting, Access::COPY_READ));
        let copy = BufferCopy {
            src_offset: 0,
            dst_offset: self.ring.offset(slot),
            size: BYTES,
        };
        rec.copy_buffer(self.counts, self.ring.buffer(), &[copy]);
        rec.barrier(&[Barrier::buffer(
            self.ring.buffer(),
            Access::COPY_WRITE,
            Access::HOST_READ,
        )]);
        *counted = true;
    }

    /// Gives up everything; its ring goes as this drops.
    pub fn destroy(&mut self) {
        self.unbind();
        self.device.retire_pipeline(self.pipeline);
        self.device.retire_sampler(self.sampler);
        self.device.retire_buffer(self.counts);
    }
}

/// A bin's upper edge, cd/m².
fn bin_nits(edge: f64) -> f64 {
    Curve::Pq.decode(edge.clamp(0.0, 1.0)) * 10_000.0
}

/// One frame's light, cd/m².
#[derive(Debug, PartialEq)]
struct Counted {
    /// The 99.9th percentile, so a few pixels don't move it.
    peak: f64,
    average: f64,
    /// The 50th, 90th and 99th.
    percentiles: Vec<(u8, f64)>,
}

/// What the counts say; `None` when nothing was counted.
fn statistics(words: &[u32]) -> Option<Counted> {
    let (&[peak, count], bins) = words.split_first_chunk::<2>()?;
    if count == 0 || bins.len() < BINS {
        return None;
    }
    let total = f64::from(count);
    let percentile = |share: f64| {
        let mut seen = 0.0;
        for (b, &n) in bins.iter().enumerate() {
            seen += f64::from(n);
            if seen >= share * total {
                return bin_nits((b + 1).nearest_as::<f64>() / BINS.nearest_as::<f64>());
            }
        }
        bin_nits(1.0)
    };
    let average = bins
        .iter()
        .enumerate()
        .map(|(b, &n)| {
            bin_nits((b.nearest_as::<f64>() + 0.5) / BINS.nearest_as::<f64>()) * f64::from(n)
        })
        .sum::<f64>()
        / total;
    let largest = bin_nits(f64::from(peak) / 65_535.0);
    Some(Counted {
        peak: percentile(0.999).min(largest.max(bin_nits(1.0 / BINS.nearest_as::<f64>()))),
        average,
        percentiles: vec![
            (50, percentile(0.5)),
            (90, percentile(0.9)),
            (99, percentile(0.99)),
        ],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statistics_read_the_percentiles_from_the_bins() {
        let mut words = vec![0u32; WORDS];
        // 999 pixels at bin 50, one far brighter at bin 120.
        words[2 + 50] = 999;
        words[2 + 120] = 1;
        words[1] = 1000;
        words[0] = (120.5 / 128.0 * 65_535.0).saturating_as::<u32>();
        let Counted {
            peak,
            average,
            percentiles,
        } = statistics(&words).expect("counted");
        let at = |b: f64| bin_nits(b / 128.0);
        assert!(
            (peak - at(51.0)).abs() < 1e-6,
            "the speck leaves the peak: {peak}"
        );
        assert!(average > at(50.0) && average < at(51.0) * 2.0, "{average}");
        assert_eq!(percentiles[0].1, at(51.0));
        assert_eq!(statistics(&vec![0; WORDS]), None);
    }
}
