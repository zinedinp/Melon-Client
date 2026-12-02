//! The terrain's solid and cutout multi-draws, expanded per visible section
//! on the GPU (`shaders/expand.comp`).
//!
//! Each section with quads keeps a record on the GPU, written when its
//! meshes change: where its quads are and where each facing group ends.
//! Per frame the CPU culls whole sections and hands over one 8-byte
//! [`crate::SectionDraw`] per visible layer: the record's slot, which facing groups
//! face the eye, and how many draws that makes ([`layer_draws`]).
//! `indirect.rs` places each layer's draws (grouped by quad block, near to
//! far within) and the shader writes them: the same commands, offsets and
//! bounds the CPU gathers from [`crate::ChunkDraw`]s, without building
//! ~10k of those every frame. `MELON_NO_EXPAND=1` gathers on the CPU again.

use ash::vk;
use majestix_vk::{
    Barriers, Binding, Buffer, BufferDesc, Descriptor, DescriptorSet, DescriptorSetLayout, Frame,
    MemoryBarrier, MemoryUse, Pipeline, PipelineLayout, Recording, Scope, Shader, Spirv, Staging,
    Write,
};
use melon_world::terrain::FACINGS;

use crate::memory::mesh_arena::QUADS_PER_DRAW;
use crate::{QuadMeshId, Renderer, SectionRecord};
use miraculix::cast::Cast;

const EXPAND_SPV: Spirv = melon_base::built_shader!("expand.comp");

/// Words of one record: the origin and bottom, then per layer its first
/// quad and its groups' ends.
pub(crate) const RECORD_WORDS: usize = 4 + 2 * (1 + FACINGS);
/// `expand.comp`'s threads per group.
const GROUP: u32 = 64;
/// Bytes of `expand.comp`'s push constants: an `ivec4` and a `uvec4`.
const PUSH_SIZE: u32 = 32;
/// Records the buffer has room for at first (2.5 MiB).
const MIN_SLOTS: usize = 1 << 15;

/// Whether the draws are expanded on the GPU: unless `MELON_NO_EXPAND=1`.
pub(crate) fn wanted() -> bool {
    std::env::var_os("MELON_NO_EXPAND").is_none_or(|v| v != "1")
}

/// The runs `shown` draws of a layer whose facing groups end at `ends`, in
/// order as `(first quad, end)`: shown groups next to each other, or with
/// only empty groups between, are one run.
pub fn layer_runs(ends: &[u32; FACINGS], shown: u32, mut run: impl FnMut(u32, u32)) {
    let mut start = 0;
    let mut open: Option<(u32, u32)> = None;
    for (group, &end) in ends.iter().enumerate() {
        if end > start {
            if shown >> group & 1 != 0 {
                open = Some((open.map_or(start, |(first, _)| first), end));
            } else if let Some((first, last)) = open.take() {
                run(first, last);
            }
        }
        start = end;
    }
    if let Some((first, last)) = open {
        run(first, last);
    }
}

/// How many draws a layer expands to (a run per `QUADS_PER_DRAW` quads),
/// and the quads they draw.
#[must_use]
pub fn layer_draws(ends: &[u32; FACINGS], shown: u32) -> (u32, u32) {
    let (mut draws, mut quads) = (0, 0);
    layer_runs(ends, shown, |first, end| {
        draws += (end - first).div_ceil(QUADS_PER_DRAW);
        quads += end - first;
    });
    (draws, quads)
}

/// The GPU's records and the pipeline that expands them.
pub(crate) struct Expand {
    device: majestix_vk::Device,
    set_layout: DescriptorSetLayout,
    pipeline_layout: PipelineLayout,
    pipeline: Pipeline,
    frames: Vec<FrameExpand>,
    /// The records on the GPU and how many they hold.
    records: Option<(Buffer, usize)>,
    /// The bytes copied up to the records.
    staging: Staging,
    /// Every record as the CPU last set it, by slot.
    mirror: Vec<[u32; RECORD_WORDS]>,
    /// Slots set since the last frame took them.
    dirty: Vec<u32>,
    /// The records buffer was made anew: every record goes up again.
    all_dirty: bool,
}

/// One frame slot's set (and the buffers it names) and the records it
/// copies up.
#[derive(Default)]
struct FrameExpand {
    set: Option<(DescriptorSet, [Buffer; 5])>,
    copies: Vec<vk::BufferCopy>,
    /// Where this frame's staged records are.
    from: Option<Buffer>,
}

/// The per-frame buffers `expand.comp` reads and writes (`indirect.rs`'s).
#[derive(Clone, Copy)]
pub(crate) struct ExpandBuffers {
    pub entries: Option<Buffer>,
    pub commands: Option<Buffer>,
    pub offsets: Option<Buffer>,
    pub bounds: Option<Buffer>,
}

impl Expand {
    /// The pipeline and its layouts; the records come with the first set.
    ///
    /// # Errors
    ///
    /// Out of memory.
    pub(crate) fn new(
        device: &majestix_vk::Device,
        frames: &majestix_vk::Frames,
    ) -> anyhow::Result<Self> {
        let bindings: Vec<Binding> = (0..5)
            .map(|binding| Binding {
                binding,
                ty: vk::DescriptorType::STORAGE_BUFFER,
                count: 1,
                stages: vk::ShaderStageFlags::COMPUTE,
            })
            .collect();
        let set_layout = device.create_descriptor_set_layout(&bindings)?;
        let pipeline_layout = device.create_pipeline_layout(
            &[set_layout],
            &[vk::PushConstantRange {
                stage_flags: vk::ShaderStageFlags::COMPUTE,
                offset: 0,
                size: PUSH_SIZE,
            }],
        )?;
        let module = device.create_shader(&EXPAND_SPV)?;
        let pipeline = device.create_compute_pipeline(pipeline_layout, Shader::main(module), None);
        device.retire(module);
        Ok(Self {
            device: device.clone(),
            set_layout,
            pipeline_layout,
            pipeline: pipeline?,
            frames: (0..frames.count())
                .map(|_| FrameExpand::default())
                .collect(),
            records: None,
            // Records set while a world loads; a few frames of them kept.
            staging: Staging::new(device, frames, 1 << 20, 64 * 1024),
            mirror: Vec::new(),
            dirty: Vec::new(),
            all_dirty: false,
        })
    }

    /// Keeps `words` as slot `slot`'s record, sent up with the next frame.
    pub(crate) fn set(&mut self, slot: u32, words: [u32; RECORD_WORDS]) {
        let at = slot as usize;
        if self.mirror.len() <= at {
            self.mirror.resize(at + 1, [0; RECORD_WORDS]);
        }
        self.mirror[at] = words;
        self.dirty.push(slot);
    }

    /// Makes room for every record, stages the ones set since the last
    /// frame and points `frame`'s set at `buffers`, once its slot's last
    /// frame is done.
    ///
    /// # Errors
    ///
    /// Out of memory.
    pub(crate) fn prepare(
        &mut self,
        frame: &Frame<'_>,
        buffers: ExpandBuffers,
    ) -> anyhow::Result<()> {
        let needed = self.mirror.len().max(1);
        if self.records.is_none_or(|(_, slots)| slots < needed) {
            // Only while a world loads, a few times at most; the old one
            // retires, so frames in flight keep reading it.
            let slots = needed.next_power_of_two().max(MIN_SLOTS);
            let buffer = self.device.create_buffer(&BufferDesc::new(
                (slots * RECORD_WORDS * 4) as u64,
                vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::TRANSFER_DST,
                MemoryUse::Device,
            ))?;
            if let Some((old, _)) = self.records.replace((buffer, slots)) {
                self.device.retire(old);
            }
            self.all_dirty = true;
        }
        self.stage(frame)?;
        let Some((records, _)) = self.records else {
            return Ok(());
        };
        let (Some(entries), Some(commands), Some(offsets), Some(bounds)) = (
            buffers.entries,
            buffers.commands,
            buffers.offsets,
            buffers.bounds,
        ) else {
            return Ok(());
        };
        let named = [records, entries, commands, offsets, bounds];
        let slot = &mut self.frames[frame.slot().index() as usize];
        let live = slot
            .set
            .as_ref()
            .is_some_and(|(set, was)| *was == named && self.device.is_live(set));
        if !live {
            let writes: Vec<Write> = (0..)
                .zip(named)
                .map(|(binding, buffer)| Write::new(binding, Descriptor::buffer(buffer)))
                .collect();
            let set = self
                .device
                .create_descriptor_set(self.set_layout, &writes)?;
            if let Some((old, _)) = slot.set.replace((set, named)) {
                self.device.retire(old);
            }
        }
        Ok(())
    }

    /// Copies the dirty records into `frame`'s staging buffer and lists the
    /// copies, runs of slots in a row as one.
    fn stage(&mut self, frame: &Frame<'_>) -> anyhow::Result<()> {
        let slot = &mut self.frames[frame.slot().index() as usize];
        slot.copies.clear();
        slot.from = None;
        if self.all_dirty {
            self.dirty.clear();
            self.dirty.extend(0..self.mirror.len().wrapping_as::<u32>());
            self.all_dirty = false;
        } else {
            self.dirty.sort_unstable();
            self.dirty.dedup();
        }
        let record = RECORD_WORDS * 4;
        self.staging.prepare(frame, self.dirty.len() * record)?;
        if self.dirty.is_empty() {
            return Ok(());
        }
        for &dirty in &self.dirty {
            let words = numerobis::elem::as_bytes(&self.mirror[dirty as usize]);
            let Some((from, src)) = self.staging.push(frame, words, 4) else {
                break;
            };
            slot.from = Some(from);
            let dst = (dirty as usize * record) as u64;
            match slot.copies.last_mut() {
                Some(copy)
                    if copy.dst_offset + copy.size == dst && copy.src_offset + copy.size == src =>
                {
                    copy.size += record as u64;
                }
                _ => slot.copies.push(vk::BufferCopy {
                    src_offset: src,
                    dst_offset: dst,
                    size: record as u64,
                }),
            }
        }
        self.dirty.clear();
        Ok(())
    }

    /// Copies the staged records up, then expands `entries` entries with
    /// the camera in block `eye`; with `bounds`, also writes the occlusion
    /// culling's boxes. Outside a render pass, before the draws.
    pub(crate) fn record(
        &self,
        frame: &Frame<'_>,
        rec: &mut Recording<'_>,
        (entries, eye, bounds): (u32, glam::IVec3, bool),
    ) {
        let Some((records, _)) = self.records else {
            return;
        };
        let compute = |access| Scope::new(vk::PipelineStageFlags2::COMPUTE_SHADER, access);
        let copy = |access| Scope::new(vk::PipelineStageFlags2::COPY, access);
        let barrier = |rec: &mut Recording<'_>, src, dst| {
            rec.barrier(&Barriers {
                memory: &[MemoryBarrier { src, dst }],
                ..Barriers::default()
            });
        };
        let slot = &self.frames[frame.slot().index() as usize];
        if let Some(from) = slot.from
            && !slot.copies.is_empty()
        {
            // Earlier frames' expansions read the records first.
            barrier(
                rec,
                compute(vk::AccessFlags2::NONE),
                copy(vk::AccessFlags2::TRANSFER_WRITE),
            );
            rec.copy_buffer(from, records, &slot.copies);
            barrier(
                rec,
                copy(vk::AccessFlags2::TRANSFER_WRITE),
                compute(vk::AccessFlags2::SHADER_READ),
            );
        }
        let Some((set, _)) = slot.set else {
            return;
        };
        if entries == 0 {
            return;
        }
        let mut push = [0u32; 8];
        push[..3].copy_from_slice(&eye.to_array().map(i32::cast_unsigned));
        push[4] = entries;
        push[5] = u32::from(bounds);
        rec.bind_compute_pipeline(self.pipeline);
        rec.bind_descriptor_sets(
            vk::PipelineBindPoint::COMPUTE,
            self.pipeline_layout,
            0,
            &[set],
            &[],
        );
        rec.push_constants(
            self.pipeline_layout,
            vk::ShaderStageFlags::COMPUTE,
            0,
            &push,
        );
        rec.dispatch(entries.div_ceil(GROUP), 1, 1);
        barrier(
            rec,
            compute(vk::AccessFlags2::SHADER_WRITE),
            Scope::new(
                vk::PipelineStageFlags2::DRAW_INDIRECT
                    | vk::PipelineStageFlags2::VERTEX_SHADER
                    | vk::PipelineStageFlags2::COMPUTE_SHADER,
                vk::AccessFlags2::INDIRECT_COMMAND_READ | vk::AccessFlags2::SHADER_READ,
            ),
        );
    }
}

/// `record`'s words, its layers' quads placed by `place`; a layer
/// without a mesh draws nothing.
fn record_words(
    record: &SectionRecord,
    place: impl Fn(QuadMeshId) -> Option<u32>,
) -> [u32; RECORD_WORDS] {
    let mut words = [0; RECORD_WORDS];
    let origin = record.origin.to_array().map(i32::cast_unsigned);
    words[..3].copy_from_slice(&origin);
    words[3] = record.bottom.cast_unsigned();
    for (layer, at) in record.layers.iter().zip([4, 5 + FACINGS]) {
        if let Some((mesh, ends)) = layer
            && let Some(base) = place(*mesh)
        {
            words[at] = base;
            words[at + 1..at + 1 + FACINGS].copy_from_slice(ends);
        }
    }
    words
}

impl<P: crate::OnVulkan> Renderer<P> {
    /// Whether the terrain's solid and cutout draws are expanded on the
    /// GPU: then [`crate::WorldDraw::sections`] holds them, from the
    /// records [`Self::set_section_record`] keeps.
    pub fn expands_terrain(&self) -> bool {
        self.cull.expand.is_some()
    }

    /// The quad block `quads` lies in, for its [`crate::SectionDraw`]s.
    pub fn quad_block(&self, quads: QuadMeshId) -> Option<u16> {
        let slot = self.memory.quad_meshes.slot(quads.0)?;
        u16::try_from(slot.place().0).ok()
    }

    /// Keeps `record` as slot `slot`'s, which [`crate::SectionDraw`]s expand from
    /// the next frame on; without the GPU expansion, nothing.
    pub fn set_section_record(&mut self, slot: u32, record: &SectionRecord) {
        let Some(expand) = &mut self.cull.expand else {
            return;
        };
        let meshes = &self.memory.quad_meshes;
        let place = |mesh: QuadMeshId| meshes.slot(mesh.0).map(|s| s.place().1);
        expand.set(slot, record_words(record, place));
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::SectionDraw;
    use crate::cull::indirect::{DrawCommand, corner_offset, quad_draws};

    /// What `expand.comp` writes for `entry` at its place `at`: commands,
    /// offsets and bounds, as the CPU path gathers them.
    pub(crate) fn expected(
        record: &[u32; RECORD_WORDS],
        entry: SectionDraw,
        at: u32,
        eye: glam::IVec3,
    ) -> Vec<(DrawCommand, [f32; 4], [f32; 4])> {
        let origin = glam::IVec3::from_array([0, 1, 2].map(|i| record[i].cast_signed()));
        let offset = (origin - eye).as_vec3();
        let bound = [
            offset.x,
            offset.y + record[3].cast_signed().nearest_as::<f32>(),
            offset.z,
            f32::from_bits(entry.slot()),
        ];
        let layer = 4 + usize::from(entry.cutout()) * (1 + FACINGS);
        let base = record[layer];
        let ends: [u32; FACINGS] = record[layer + 1..layer + 1 + FACINGS]
            .try_into()
            .expect("FACINGS ends");
        let mut out = Vec::new();
        layer_runs(&ends, entry.shown(), |first, end| {
            for (from, quads) in quad_draws(&(first..end), ends[FACINGS - 1]) {
                let index = at + out.len().wrapping_as::<u32>();
                out.push((
                    DrawCommand {
                        index_count: quads * 6,
                        instance_count: 1,
                        first_index: 0,
                        vertex_offset: corner_offset(base + from),
                        first_instance: index,
                    },
                    [offset.x, offset.y, offset.z, 0.0],
                    bound,
                ));
            }
        });
        out
    }

    #[test]
    fn runs_merge_across_empty_groups_and_split_at_hidden_ones() {
        let runs = |ends: [u32; FACINGS], shown: u32| {
            let mut out = Vec::new();
            layer_runs(&ends, shown, |a, b| out.push((a, b)));
            out
        };
        let ends = [2, 2, 5, 7, 7, 9, 12, 12, 12, 12, 12];
        // Group 1 is empty, so 0 and 2 join; 3 is hidden.
        assert_eq!(runs(ends, 0b111_0101), [(0, 5), (7, 12)]);
        assert_eq!(runs(ends, 0), []);
        assert_eq!(runs(ends, 0x7F), [(0, 12)]);
        assert_eq!(runs(ends, 0x7FF), [(0, 12)]);
        assert_eq!(layer_draws(&ends, 0b111_0101), (2, 10));
        let mut big = [0; FACINGS];
        big[FACINGS - 1] = QUADS_PER_DRAW * 2 + 1;
        assert_eq!(
            layer_draws(&big, 1 << (FACINGS - 1)),
            (3, QUADS_PER_DRAW * 2 + 1)
        );
    }

    #[test]
    fn a_section_draw_keeps_its_fields_apart() {
        let draw = SectionDraw::new(SectionDraw::SLOTS - 1, true, 0x55, 7, 3);
        assert_eq!(draw.slot(), SectionDraw::SLOTS - 1);
        assert!(draw.cutout());
        assert_eq!(draw.shown(), 0x55);
        let all = SectionDraw::new(SectionDraw::SLOTS - 1, true, (1 << FACINGS) - 1, 0, 1);
        assert_eq!((all.slot(), all.cutout()), (SectionDraw::SLOTS - 1, true));
        assert_eq!(all.shown(), (1 << FACINGS) - 1);
        assert!(!SectionDraw::new(5, false, 0x7F, 0, 1).cutout());
    }

    #[test]
    fn records_place_each_layer_and_skip_missing_meshes() {
        let record = SectionRecord {
            origin: glam::IVec3::new(-32, -64, 48),
            bottom: 80,
            layers: [
                Some((QuadMeshId(1), [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11])),
                Some((QuadMeshId(2), [7; FACINGS])),
            ],
        };
        let words = record_words(&record, |mesh| (mesh.0 == 1).then_some(100));
        assert_eq!(
            words[..4],
            [(-32i32).cast_unsigned(), (-64i32).cast_unsigned(), 48, 80]
        );
        assert_eq!(words[4..16], [100, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]);
        assert_eq!(words[16..], [0; 12], "the cutout mesh is gone");
    }
}
