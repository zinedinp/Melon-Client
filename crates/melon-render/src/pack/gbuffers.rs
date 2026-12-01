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

use ash::vk;
use majestix_vk::{
    Attachment as PassAttachment, Binding, DescriptorSet, DescriptorSetLayout, Device, Image,
    ImageView, PipelineCache, PipelineLayout, Target,
};
use melon_shaderpack::ir::CompiledPack;
use melon_shaderpack::optifine::programs::{self, translucent};

use super::geometry::{self, Attachment, Build, Key, SLOTS, WorldLayouts};
use super::prelude::DrawKind;
use super::targets::{Buffer, BufferFormat, Half};
use crate::RenderLayer;
use crate::pipeline::world::Mode;

/// A gbuffers pass: before the deferred passes or after.
pub(crate) struct PhasePass {
    pub pass: majestix_vk::Pass,
    pub attachments: Vec<Attachment>,
}

/// A program's layouts: its samplers, and its pipeline layouts for
/// Melon's world sets and for the compact quads'.
struct ProgramLayouts {
    samplers: DescriptorSetLayout,
    standard: PipelineLayout,
    compact: PipelineLayout,
}

/// What lives as long as the pack.
pub(crate) struct Gbuffers {
    layouts: WorldLayouts,
    /// Before the deferred passes, after them, and the shadow pass;
    /// `None` where no program draws.
    pub phases: [Option<PhasePass>; 3],
    programs: HashMap<usize, ProgramLayouts>,
    /// The pipeline layouts' programs, for the sets a bound pipeline takes.
    by_layout: HashMap<PipelineLayout, usize>,
    pipelines: HashMap<Key, crate::pipeline::Pass>,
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
/// (the shadow's own lists), block vertices and models.
fn shadow_kind(kind: DrawKind) -> bool {
    matches!(
        kind,
        DrawKind::Terrain | DrawKind::Blocks | DrawKind::Models
    )
}

/// The formats of a pack's buffers: its colortex, its shadowcolor and the
/// depth both passes take.
pub(crate) struct Formats<'a> {
    pub colortex: &'a [Option<BufferFormat>],
    pub shadowcolor: &'a [Option<BufferFormat>],
    pub depth: vk::Format,
}

impl Gbuffers {
    /// The layouts, passes and the pipelines to build for `pack`, whose
    /// buffers have `formats`; `uniforms` is the pack's block's layout.
    pub(crate) fn new(
        device: &Device,
        pack: &CompiledPack,
        formats: &Formats<'_>,
        uniforms: DescriptorSetLayout,
        max_attachments: u32,
    ) -> anyhow::Result<Self> {
        let layouts = WorldLayouts::new(device)?;
        let mut made = Self {
            layouts,
            phases: [None, None, None],
            programs: HashMap::new(),
            by_layout: HashMap::new(),
            pipelines: HashMap::new(),
            slots: Vec::new(),
            shadow_slots: Vec::new(),
            pending: VecDeque::new(),
        };
        match made.fill(device, pack, formats, uniforms, max_attachments) {
            Ok(()) => Ok(made),
            Err(e) => {
                made.retire(device);
                Err(e)
            }
        }
    }

    fn fill(
        &mut self,
        device: &Device,
        pack: &CompiledPack,
        formats: &Formats<'_>,
        uniforms: DescriptorSetLayout,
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
                targets.len() <= max_attachments as usize,
                "{} buffers drawn at once, the device takes {max_attachments}",
                targets.len()
            );
            let mut colors = Vec::new();
            let mut attachments = Vec::new();
            for &t in targets {
                let format = buffers
                    .get(t as usize)
                    .copied()
                    .flatten()
                    .ok_or_else(|| anyhow::anyhow!("{name}{t} not made"))?;
                let blends = device
                    .format_properties(format.format)
                    .optimal_tiling_features
                    .contains(vk::FormatFeatureFlags::COLOR_ATTACHMENT_BLEND);
                colors.push(PassAttachment::loaded(format.format));
                attachments.push(Attachment {
                    buffer: t,
                    numeric: format.numeric,
                    blends,
                });
            }
            let pass = majestix_vk::Pass::new(
                device,
                &colors,
                Some(PassAttachment::loaded(formats.depth)),
            )?;
            self.phases[phase] = Some(PhasePass { pass, attachments });
        }
        for dimension in &pack.dimensions {
            let mut slots = Vec::with_capacity(SLOTS.len());
            let mut shadow_slots = Vec::with_capacity(SLOTS.len());
            for &(layer, mode, kind, block) in &SLOTS {
                let gbuffers = geometry::gbuffers(layer, mode, block)
                    .map(|name| (name, usize::from(translucent(name))));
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
                        if !self.programs.contains_key(&key.program) {
                            self.add_program(device, pack, key.program, uniforms)?;
                        }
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

    fn add_program(
        &mut self,
        device: &Device,
        pack: &CompiledPack,
        program: usize,
        uniforms: DescriptorSetLayout,
    ) -> anyhow::Result<()> {
        let bindings: Vec<Binding> = pack.programs[program]
            .samplers
            .iter()
            .map(|&(binding, _, _)| Binding {
                binding,
                ty: vk::DescriptorType::COMBINED_IMAGE_SAMPLER,
                count: 1,
                stages: vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT,
            })
            .collect();
        let samplers = device.create_descriptor_set_layout(&bindings)?;
        let standard =
            match self
                .layouts
                .pipeline_layout(device, DrawKind::Models, (samplers, uniforms))
            {
                Ok(l) => l,
                Err(e) => {
                    device.retire(samplers);
                    return Err(e);
                }
            };
        let compact =
            match self
                .layouts
                .pipeline_layout(device, DrawKind::Compact, (samplers, uniforms))
            {
                Ok(l) => l,
                Err(e) => {
                    device.retire(standard);
                    device.retire(samplers);
                    return Err(e);
                }
            };
        self.by_layout.insert(standard, program);
        self.by_layout.insert(compact, program);
        self.programs.insert(
            program,
            ProgramLayouts {
                samplers,
                standard,
                compact,
            },
        );
        Ok(())
    }

    /// How many pipelines there are to build.
    pub(crate) fn jobs(&self) -> usize {
        self.pending.len() + self.pipelines.len()
    }

    pub(crate) fn pending(&self) -> usize {
        self.pending.len()
    }

    /// Builds the next pipeline; whether one was left.
    pub(crate) fn build_next(
        &mut self,
        device: &Device,
        pack: &CompiledPack,
        cache: Option<PipelineCache>,
    ) -> anyhow::Result<bool> {
        let Some(key) = self.pending.pop_front() else {
            return Ok(false);
        };
        let layouts = &self.programs[&key.program];
        let layout = if key.kind == DrawKind::Compact {
            layouts.compact
        } else {
            layouts.standard
        };
        let phase = self.phases[key.phase]
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("no pass for {key:?}"))?;
        let pipeline = geometry::pipeline(
            &Build {
                device,
                pass: &phase.pass,
                layout,
                program: &pack.programs[key.program],
                attachments: &phase.attachments,
                cache,
                pack,
            },
            key,
        )
        .map_err(|e| anyhow::anyhow!("{}: {e:#}", pack.programs[key.program].name))?;
        let program = &pack.programs[key.program];
        // Named for crash dumps and GPU debuggers.
        device.name(
            &pipeline,
            &format!(
                "pack {} ({}) {:?} {:?} pass {}",
                program.name, program.fragment_file, key.kind, key.mode, key.phase
            ),
        )?;
        self.pipelines
            .insert(key, crate::pipeline::Pass { layout, pipeline });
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
    ) -> Option<&crate::pipeline::Pass> {
        let at = SLOTS.iter().position(|&s| s == slot)?;
        let key = (*self.slots_of(phase).get(dimension)?.get(at)?)?;
        if key.phase != phase {
            return None;
        }
        self.pipelines.get(&key)
    }

    /// The program a bound pipeline layout is one of.
    pub(crate) fn program_of(&self, layout: PipelineLayout) -> Option<usize> {
        self.by_layout.get(&layout).copied()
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
    pub(crate) fn sampler_layout(&self, program: usize) -> Option<DescriptorSetLayout> {
        self.programs.get(&program).map(|p| p.samplers)
    }

    pub(crate) fn retire(self, device: &Device) {
        for pass in self.pipelines.into_values() {
            device.retire(pass.pipeline);
        }
        for layouts in self.programs.into_values() {
            device.retire(layouts.standard);
            device.retire(layouts.compact);
            device.retire(layouts.samplers);
        }
        self.layouts.retire(device);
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
pub(crate) struct PhaseTarget {
    pub target: Target,
    pub colors: Vec<Image>,
}

/// What is sized with the swapchain.
#[derive(Default)]
pub(crate) struct GbuffersSized {
    /// By dimension, start and phase (the gbuffers passes).
    pub targets: HashMap<(usize, usize, usize), PhaseTarget>,
    /// The shadow pass's.
    pub shadow: Option<PhaseTarget>,
    /// By program, dimension, start and phase: the program's samplers.
    pub sets: HashMap<(usize, usize, usize, usize), DescriptorSet>,
    /// By dimension, start and phase: the buffers its programs read and
    /// its pass draws into, as (the image drawn into, the other one). The
    /// pass copies the first into the second before it begins, and its
    /// programs read the copy: the buffer as the pass found it (Sildur's
    /// water reflects the lit scene it draws over).
    pub snapshots: HashMap<(usize, usize, usize), Vec<(Image, Image)>>,
}

impl GbuffersSized {
    /// The target of `phase`'s pass over `buffers`' images at `newer`
    /// (each buffer's image to draw into), with `depth`.
    pub(crate) fn target(
        phase: &PhasePass,
        buffers: &[Option<Buffer>],
        newer: impl Fn(u32) -> usize,
        depth: ImageView,
    ) -> anyhow::Result<PhaseTarget> {
        let halves: Vec<&Half> = phase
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
        Self::target_over(phase, &halves, depth)
    }

    /// The target of `phase`'s pass over `halves`, its attachments' images.
    pub(crate) fn target_over(
        phase: &PhasePass,
        halves: &[&Half],
        depth: ImageView,
    ) -> anyhow::Result<PhaseTarget> {
        let views: Vec<ImageView> = halves.iter().map(|h| h.drawn).collect();
        Ok(PhaseTarget {
            target: Target::new(&phase.pass, &views, Some(depth))?,
            colors: halves.iter().map(|h| h.image).collect(),
        })
    }

    pub(crate) fn retire(self, device: &Device) {
        drop(self.targets);
        drop(self.shadow);
        for set in self.sets.into_values() {
            device.retire(set);
        }
    }
}
