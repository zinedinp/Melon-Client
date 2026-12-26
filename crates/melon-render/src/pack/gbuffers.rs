//! A pack's gbuffers on the GPU: the passes they draw into (before the
//! deferred passes and after, each with the buffers its programs write
//! and the depth, and the shadow pass with the shadowcolor buffers and
//! the shadow map), the pipelines per draw (`geometry.rs`), and per
//! dimension and flip start the targets and the programs' sampler sets.
//!
//! While a pack draws the world, the renderer's seams
//! (`world_pipeline`, `terrain_pipeline`) ask [`Gbuffers::drawing`] for
//! the pipeline of each draw; one with none isn't drawn.

use std::collections::{HashMap, VecDeque};

use majestix_core::backend::{Backend, Device as _, View};
use majestix_core::desc::{Format, LayoutEntry, Load, PassDesc, Store};
use melon_shaderpack::ir::CompiledPack;
use melon_shaderpack::optifine::programs;

use super::ShaderCode;
use super::geometry::{self, Attachment, Build, Key, SLOTS};
use super::prelude::DrawKind;
use super::targets::{Buffer, BufferFormat, Half};
use crate::RenderLayer;
use crate::pipeline::world::Mode;

/// Every attachment of a pass kept: what a pass leaves unwritten stays.
const KEEP: [(Load, Store); 16] = [(Load::Keep, Store::Keep); 16];

/// The loads and stores of a pass over `colors` colour attachments and a
/// depth: everything kept.
pub(crate) fn kept(colors: usize, depth: bool) -> PassDesc<'static> {
    PassDesc {
        colors: &KEEP[..colors],
        depth: depth.then_some((Load::Keep, Store::Keep)),
    }
}

/// A gbuffers pass: before the deferred passes or after.
pub(crate) struct PhasePass {
    /// The depth's format.
    pub depth: Format,
    /// The colour attachments, with their formats.
    pub attachments: Vec<Attachment>,
}

/// What lives as long as the pack.
pub(crate) struct Gbuffers<B: Backend> {
    /// Before the deferred passes, after them, and the shadow pass;
    /// `None` where no program draws.
    pub phases: [Option<PhasePass>; 3],
    /// By program, its samplers' set layout.
    programs: HashMap<usize, Vec<LayoutEntry>>,
    /// The pipelines' programs, for the sets a bound pipeline takes.
    by_pipeline: HashMap<B::Pipeline, usize>,
    pipelines: HashMap<Key, B::Pipeline>,
    /// By dimension and [`SLOTS`]' place: what draws it, in the gbuffers
    /// passes and in the shadow pass.
    slots: Vec<Vec<Option<Key>>>,
    shadow_slots: Vec<Vec<Option<Key>>>,
    pending: VecDeque<Key>,
}

/// The phase a pass index stands for.
pub(crate) const OPAQUE: usize = 0;
pub(crate) const TRANSLUCENT: usize = 1;
pub(crate) const SHADOW: usize = 2;

/// The kinds of draw the shadow pass makes: terrain one draw per run
/// (the shadow's own lists), block vertices, compact translucent quads (as
/// runs gathered for it) and models.
fn shadow_kind(kind: DrawKind) -> bool {
    matches!(
        kind,
        DrawKind::Terrain | DrawKind::Blocks | DrawKind::Compact | DrawKind::Models
    )
}

/// The formats of a pack's buffers: its colortex, its shadowcolor and the
/// depth both passes take.
pub(crate) struct Formats<'a> {
    pub colortex: &'a [Option<BufferFormat>],
    pub shadowcolor: &'a [Option<BufferFormat>],
    pub depth: Format,
}

impl<B: Backend> Gbuffers<B> {
    /// The passes and the pipelines to build for `pack`, whose buffers
    /// have `formats`.
    pub(crate) fn new(
        device: &B::Device,
        pack: &CompiledPack,
        formats: &Formats<'_>,
        max_attachments: u32,
    ) -> anyhow::Result<Self> {
        let mut made = Self {
            phases: [None, None, None],
            programs: HashMap::new(),
            by_pipeline: HashMap::new(),
            pipelines: HashMap::new(),
            slots: Vec::new(),
            shadow_slots: Vec::new(),
            pending: VecDeque::new(),
        };
        made.fill(device, pack, formats, max_attachments)?;
        Ok(made)
    }

    fn fill(
        &mut self,
        device: &B::Device,
        pack: &CompiledPack,
        formats: &Formats<'_>,
        max_attachments: u32,
    ) -> anyhow::Result<()> {
        let casts = casts_shadows(pack);
        for (phase, targets, buffers, name) in [
            (OPAQUE, &pack.opaque_targets, formats.colortex, "colortex"),
            (
                TRANSLUCENT,
                &pack.translucent_targets,
                formats.colortex,
                "colortex",
            ),
            (
                SHADOW,
                &pack.shadow_targets,
                formats.shadowcolor,
                "shadowcolor",
            ),
        ] {
            // The shadow pass may draw depth alone.
            let drawn = if phase == SHADOW {
                casts
            } else {
                !targets.is_empty()
            };
            if !drawn {
                continue;
            }
            anyhow::ensure!(
                targets.len() <= max_attachments as usize && targets.len() <= KEEP.len(),
                "{} buffers drawn at once, the device takes {max_attachments}",
                targets.len()
            );
            let mut attachments = Vec::new();
            for &t in targets {
                let format = buffers
                    .get(t as usize)
                    .copied()
                    .flatten()
                    .ok_or_else(|| anyhow::anyhow!("{name}{t} not made"))?;
                attachments.push(Attachment {
                    buffer: t,
                    numeric: format.numeric,
                    blends: device.can_blend(format.format),
                    format: format.format,
                });
            }
            self.phases[phase] = Some(PhasePass {
                depth: formats.depth,
                attachments,
            });
        }
        for dimension in &pack.dimensions {
            let mut slots = Vec::with_capacity(SLOTS.len());
            let mut shadow_slots = Vec::with_capacity(SLOTS.len());
            for &(layer, mode, kind, block) in &SLOTS {
                let gbuffers = geometry::gbuffers(layer, mode, block)
                    .map(|name| (name, usize::from(dimension.after_deferred(name))));
                let shadow = geometry::shadow(layer, mode, block)
                    .filter(|_| shadow_kind(kind))
                    .map(|name| (name, SHADOW));
                for (found, list) in [(gbuffers, &mut slots), (shadow, &mut shadow_slots)] {
                    let key = found.and_then(|(name, phase)| {
                        let program = dimension.drawing(name)?;
                        self.phases[phase].as_ref()?;
                        Some(Key {
                            program,
                            kind,
                            mode,
                            phase,
                        })
                    });
                    if let Some(key) = key {
                        self.programs.entry(key.program).or_insert_with(|| {
                            super::programs::sampler_layout(&pack.programs[key.program])
                        });
                        if !self.pending.contains(&key) {
                            self.pending.push_back(key);
                        }
                    }
                    list.push(key);
                }
            }
            self.slots.push(slots);
            self.shadow_slots.push(shadow_slots);
        }
        Ok(())
    }

    /// How many pipelines there are to build.
    pub(crate) fn jobs(&self) -> usize {
        self.pending.len() + self.pipelines.len()
    }

    pub(crate) fn pending(&self) -> usize {
        self.pending.len()
    }

    /// The stages of the pipelines still to build, in their order.
    pub(crate) fn pending_stages<'a>(
        &'a self,
        pack: &'a CompiledPack,
    ) -> impl Iterator<Item = geometry::Stages<'a>> {
        self.pending
            .iter()
            .filter_map(|&key| geometry::stages(pack, &pack.programs[key.program], key))
    }

    /// Builds the next pipeline, its stages made by `code`; whether one
    /// was left.
    pub(crate) fn build_next(
        &mut self,
        device: &B::Device,
        pack: &CompiledPack,
        code: ShaderCode<B>,
    ) -> anyhow::Result<bool> {
        let Some(key) = self.pending.pop_front() else {
            return Ok(false);
        };
        let samplers = &self.programs[&key.program];
        let phase = self.phases[key.phase]
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("no pass for {key:?}"))?;
        let pipeline = geometry::pipeline::<B>(
            &Build {
                device,
                phase,
                samplers,
                program: &pack.programs[key.program],
                code,
                pack,
            },
            key,
        )
        .map_err(|e| anyhow::anyhow!("{}: {e:#}", pack.programs[key.program].name))?;
        let program = &pack.programs[key.program];
        // Named for crash dumps and GPU debuggers.
        device.name_pipeline(
            pipeline,
            &format!(
                "pack {} ({}) {:?} {:?} pass {}",
                program.name, program.fragment_file, key.kind, key.mode, key.phase
            ),
        );
        self.by_pipeline.insert(pipeline, key.program);
        self.pipelines.insert(key, pipeline);
        Ok(true)
    }

    /// The slots of the passes of `phase`.
    fn slots_of(&self, phase: usize) -> &[Vec<Option<Key>>] {
        if phase == SHADOW {
            &self.shadow_slots
        } else {
            &self.slots
        }
    }

    /// The pipeline drawing `mode` in `layer` as `kind` (of block entities
    /// with `block`) in dimension `dimension`, if it draws in pass `phase`.
    pub(crate) fn drawing(
        &self,
        dimension: usize,
        slot: (RenderLayer, Mode, DrawKind, bool),
        phase: usize,
    ) -> Option<B::Pipeline> {
        let at = SLOTS.iter().position(|&s| s == slot)?;
        let key = (*self.slots_of(phase).get(dimension)?.get(at)?)?;
        if key.phase != phase {
            return None;
        }
        self.pipelines.get(&key).copied()
    }

    /// The program a bound pipeline is one of.
    pub(crate) fn program_of(&self, pipeline: B::Pipeline) -> Option<usize> {
        self.by_pipeline.get(&pipeline).copied()
    }

    /// The programs dimension `dimension` draws in pass `phase`.
    pub(crate) fn programs_in(&self, dimension: usize, phase: usize) -> Vec<usize> {
        let mut out: Vec<usize> = self
            .slots_of(phase)
            .get(dimension)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|k| k.phase == phase)
            .map(|k| k.program)
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// A program's sampler set layout.
    pub(crate) fn sampler_layout(&self, program: usize) -> Option<&[LayoutEntry]> {
        self.programs.get(&program).map(Vec::as_slice)
    }

    pub(crate) fn retire(self, device: &B::Device) {
        for pipeline in self.pipelines.into_values() {
            device.retire_pipeline(pipeline);
        }
    }
}

/// Whether some dimension of `pack` draws a shadow program.
pub(crate) fn casts_shadows(pack: &CompiledPack) -> bool {
    pack.dimensions.iter().any(|d| {
        programs::SHADOW
            .iter()
            .any(|(name, _)| d.drawing(name).is_some())
    })
}

/// A gbuffers pass's target for one dimension and flip start, and the
/// images it draws into.
pub(crate) struct PhaseTarget<B: Backend> {
    pub target: B::Target,
    pub colors: Vec<B::Texture>,
}

/// By dimension, start and phase: the copies before the pass, as (the
/// image drawn into, the other one).
type Snapshots<B> =
    HashMap<(usize, usize, usize), Vec<(<B as Backend>::Texture, <B as Backend>::Texture)>>;

/// What is sized with the swapchain.
pub(crate) struct GbuffersSized<B: Backend> {
    /// By dimension, start and phase (the gbuffers passes).
    pub targets: HashMap<(usize, usize, usize), PhaseTarget<B>>,
    /// The shadow pass's.
    pub shadow: Option<PhaseTarget<B>>,
    /// By program, dimension, start and phase: the program's samplers.
    pub sets: HashMap<(usize, usize, usize, usize), B::BindSet>,
    /// By dimension, start and phase: the buffers its programs read and
    /// its pass draws into, as (the image drawn into, the other one). The
    /// pass copies the first into the second before it begins, and its
    /// programs read the copy: the buffer as the pass found it (Sildur's
    /// water reflects the lit scene it draws over).
    pub snapshots: Snapshots<B>,
}

impl<B: Backend> Default for GbuffersSized<B> {
    fn default() -> Self {
        Self {
            targets: HashMap::new(),
            shadow: None,
            sets: HashMap::new(),
            snapshots: HashMap::new(),
        }
    }
}

impl<B: Backend> GbuffersSized<B> {
    /// The target of `phase`'s pass over `buffers`' images at `newer`
    /// (each buffer's image to draw into), with `depth`.
    pub(crate) fn target(
        device: &B::Device,
        phase: &PhasePass,
        buffers: &[Option<Buffer<B>>],
        newer: impl Fn(u32) -> usize,
        depth: B::Texture,
    ) -> anyhow::Result<PhaseTarget<B>> {
        let halves: Vec<&Half<B>> = phase
            .attachments
            .iter()
            .map(|a| {
                buffers
                    .get(a.buffer as usize)
                    .and_then(Option::as_ref)
                    .map(|b| &b.halves[newer(a.buffer)])
                    .ok_or_else(|| anyhow::anyhow!("colortex{} not made", a.buffer))
            })
            .collect::<anyhow::Result<_>>()?;
        Self::target_over(device, &halves, depth)
    }

    /// The target of a pass over `halves`, its attachments' images, and
    /// `depth`; its passes made.
    pub(crate) fn target_over(
        device: &B::Device,
        halves: &[&Half<B>],
        depth: B::Texture,
    ) -> anyhow::Result<PhaseTarget<B>> {
        let views: Vec<View<B>> = halves.iter().map(|h| View::whole(h.texture)).collect();
        let target = device.create_target(&views, Some(View::whole(depth)))?;
        if let Err(e) = device.prepare_pass(&target, &kept(views.len(), true)) {
            device.retire_target(target);
            return Err(e.into());
        }
        Ok(PhaseTarget {
            target,
            colors: halves.iter().map(|h| h.texture).collect(),
        })
    }

    pub(crate) fn retire(self, device: &B::Device) {
        for target in self.targets.into_values().chain(self.shadow) {
            device.retire_target(target.target);
        }
        for set in self.sets.into_values() {
            device.retire_bind_set(set);
        }
    }
}
