//! Full HDR's frame statistics for the HDR10+ tone curve: a histogram of
//! `max(R, G, B)` over the scene image in PQ steps (`hdr_stats.comp`), read
//! back when its frame slot comes round again, and the curve keinbonus fits
//! to the smoothed result.

use ash::vk;
use keinbonus::hdr::formats::Hdr10Plus;
use keinbonus::transfer::Curve;
use majestix_vk::{
    Barriers, Binding, Descriptor, DescriptorSet, DescriptorSetLayout, Frame, Frames, ImageBarrier,
    Mapped, MemoryBarrier, MemoryUse, Pipeline, PipelineLayout, Recording, Sampler, Scope, Slot,
    Spirv, Write,
};
use miraculix::cast::Cast;

const SPV: Spirv = melon_base::built_shader!("hdr_stats.comp");
/// PQ steps of the histogram, as `hdr_stats.comp` counts them.
const BINS: usize = 128;
/// The peak, the count, then the bins.
const WORDS: usize = 2 + BINS;
/// Every `STRIDE`th pixel each way.
const STRIDE: u32 = 4;
/// How far the smoothed peak moves toward a frame's, per frame (in log light).
const SMOOTHING: f64 = 0.08;

pub(crate) struct HdrStats {
    device: majestix_vk::Device,
    set_layout: DescriptorSetLayout,
    layout: PipelineLayout,
    pipeline: Pipeline,
    sampler: Sampler,
    /// Each frame slot's counts.
    ring: Mapped<u32>,
    slots: Vec<Slot>,
    /// Each slot's set, made with the scene image.
    sets: Vec<DescriptorSet>,
    /// The smoothed scene peak, cd/m².
    peak: Option<f64>,
}

impl HdrStats {
    pub(crate) fn new(device: &majestix_vk::Device, frames: &Frames) -> anyhow::Result<Self> {
        let stages = vk::ShaderStageFlags::COMPUTE;
        let set_layout = device.create_descriptor_set_layout(&[
            Binding {
                binding: 0,
                ty: vk::DescriptorType::COMBINED_IMAGE_SAMPLER,
                count: 1,
                stages,
            },
            Binding {
                binding: 1,
                ty: vk::DescriptorType::STORAGE_BUFFER,
                count: 1,
                stages,
            },
        ])?;
        let layout = device.create_pipeline_layout(
            &[set_layout],
            &[vk::PushConstantRange {
                stage_flags: stages,
                offset: 0,
                size: 16,
            }],
        )?;
        let sampler = device.create_sampler(
            &vk::SamplerCreateInfo::default()
                .mag_filter(vk::Filter::NEAREST)
                .min_filter(vk::Filter::NEAREST)
                .address_mode_u(vk::SamplerAddressMode::CLAMP_TO_EDGE)
                .address_mode_v(vk::SamplerAddressMode::CLAMP_TO_EDGE)
                .address_mode_w(vk::SamplerAddressMode::CLAMP_TO_EDGE),
        )?;
        let module = device.create_shader(&SPV)?;
        let pipeline =
            device.create_compute_pipeline(layout, majestix_vk::Shader::main(module), None);
        device.retire(module);
        let ring = Mapped::new(
            device,
            frames,
            WORDS,
            vk::BufferUsageFlags::STORAGE_BUFFER,
            MemoryUse::Readback,
        )?;
        Ok(Self {
            device: device.clone(),
            set_layout,
            layout,
            pipeline: pipeline?,
            sampler,
            ring,
            slots: frames.slots().collect(),
            sets: Vec::new(),
            peak: None,
        })
    }

    /// Each slot's set on the scene image `scene` (after a resize).
    pub(crate) fn bind(&mut self, scene: majestix_vk::ImageView) -> anyhow::Result<()> {
        self.unbind();
        for &slot in &self.slots {
            let set = self.device.create_descriptor_set(
                self.set_layout,
                &[
                    Write::new(0, Descriptor::sampled(scene, self.sampler)),
                    Write::new(
                        1,
                        Descriptor::Buffer {
                            buffer: self.ring.buffer(),
                            offset: self.ring.offset(slot),
                            range: self.ring.bytes(),
                        },
                    ),
                ],
            )?;
            self.sets.push(set);
        }
        Ok(())
    }

    /// Gives up the sets; the scene image goes.
    pub(crate) fn unbind(&mut self) {
        for set in self.sets.drain(..) {
            self.device.retire(set);
        }
    }

    /// What the slot's last frame counted, as an HDR10+ curve for a display
    /// of `target` cd/m², the peak smoothed over frames; the slot cleared
    /// for this frame. `None` before anything was counted.
    pub(crate) fn read(&mut self, frame: &Frame<'_>, target: f64) -> Option<Hdr10Plus> {
        let counted = statistics(self.ring.get(frame));
        self.ring.get_mut(frame).fill(0);
        let Counted {
            peak,
            average,
            percentiles,
        } = counted?;
        let peak = peak.max(1.0);
        let smoothed = self.peak.map_or(peak, |last| {
            (last.ln() + (peak.ln() - last.ln()) * SMOOTHING).exp()
        });
        self.peak = Some(smoothed);
        let mut curve = Hdr10Plus::from_maxrgb(smoothed, average, &percentiles);
        curve.fit_basic_curve(target, crate::hdr::output::ANCHORS);
        Some(curve)
    }

    /// Counts the scene image (sampled, after the output pass read it) into
    /// the frame's slot, for the host to read once the frame is done.
    pub(crate) fn record(
        &self,
        rec: &mut Recording<'_>,
        frame: &Frame<'_>,
        scene: majestix_vk::Image,
        extent: vk::Extent2D,
        paper_white: f32,
    ) {
        let Some(&set) = self.sets.get(frame.slot().index() as usize) else {
            return;
        };
        let read = vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL;
        let counting = Scope::new(
            vk::PipelineStageFlags2::COMPUTE_SHADER,
            vk::AccessFlags2::SHADER_SAMPLED_READ,
        );
        rec.barrier(&Barriers {
            images: &[ImageBarrier::whole(
                scene,
                Scope::new(
                    vk::PipelineStageFlags2::ALL_COMMANDS,
                    vk::AccessFlags2::MEMORY_WRITE,
                ),
                counting,
                read,
                read,
            )],
            ..Barriers::default()
        });
        rec.bind_compute_pipeline(self.pipeline);
        rec.bind_descriptor_sets(vk::PipelineBindPoint::COMPUTE, self.layout, 0, &[set], &[]);
        rec.push_constants(
            self.layout,
            vk::ShaderStageFlags::COMPUTE,
            0,
            &[paper_white, STRIDE.nearest_as::<f32>(), 0.0, 0.0],
        );
        let groups = |n: u32| n.div_ceil(STRIDE).div_ceil(8);
        rec.dispatch(groups(extent.width), groups(extent.height), 1);
        // The counts to the host; the scene image's next frame draws over
        // it only once the counting read it.
        rec.barrier(&Barriers {
            memory: &[MemoryBarrier {
                src: Scope::new(
                    vk::PipelineStageFlags2::COMPUTE_SHADER,
                    vk::AccessFlags2::SHADER_STORAGE_WRITE,
                ),
                dst: Scope::new(vk::PipelineStageFlags2::HOST, vk::AccessFlags2::HOST_READ),
            }],
            images: &[ImageBarrier::whole(
                scene,
                Scope::new(
                    vk::PipelineStageFlags2::COMPUTE_SHADER,
                    vk::AccessFlags2::NONE,
                ),
                Scope::new(
                    vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT
                        | vk::PipelineStageFlags2::FRAGMENT_SHADER,
                    vk::AccessFlags2::NONE,
                ),
                read,
                read,
            )],
            ..Barriers::default()
        });
    }

    pub(crate) fn destroy(&mut self) {
        self.unbind();
        self.device.retire(self.pipeline);
        self.device.retire(self.layout);
        self.device.retire(self.set_layout);
        self.device.retire(self.sampler);
    }
}

/// A bin's upper edge, cd/m².
fn bin_nits(edge: f64) -> f64 {
    Curve::Pq.decode(edge.clamp(0.0, 1.0)) * 10_000.0
}

/// One frame's light, cd/m².
#[derive(Debug, PartialEq)]
pub(crate) struct Counted {
    /// The 99.9th percentile, so a few pixels don't move it.
    peak: f64,
    average: f64,
    /// The 50th, 90th and 99th.
    percentiles: Vec<(u8, f64)>,
}

/// What the counts say; `None` when nothing was counted.
pub(crate) fn statistics(words: &[u32]) -> Option<Counted> {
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
