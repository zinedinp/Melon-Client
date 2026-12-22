//! A pack compiled under chosen option values: its programs for every
//! dimension folder ([`crate::dimension`]), preprocessed, translated and compiled on all cores.

use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use anyhow::{Context as _, bail};

use crate::dimension::DimensionMap;
use crate::ir::{
    CompiledPack, CustomImage, CustomTexture, CustomUniform, Dimension, Kind, KindVertex, Program,
};
use crate::optifine::directives::{Consts, Settings, mipmapped, work_groups};
use crate::optifine::prelude;
use crate::optifine::programs::{self, ProgramSet};
use crate::optifine::samplers;
use crate::optifine::translate::{self, Emit, Interface, Link, Shader, Stage};
use crate::options::Values;
use crate::pack::ShaderPack;
use crate::report::{Report, Step};
use miraculix::cast::Cast;

/// Descriptor sets the translated programs use: samplers, the pack's
/// uniform block, and the prelude's draw block.
pub const SAMPLER_SET: u32 = 0;
pub const UNIFORM_SET: u32 = 1;

/// How the renderer feeds the gbuffers and shadow programs Melon's
/// vertex data: a vertex prelude per kind of draw it has (each program's
/// vertex stage is compiled once per kind), the fragment prelude, and
/// where the draw's texture and the pack's own sets go.
#[derive(Clone, Copy, Debug)]
pub struct Geometry<'a> {
    /// Each kind's name and prelude: declares Melon's inputs and
    /// `void _m_init()`, which fills the fixed-function globals.
    pub kinds: &'a [(&'a str, &'a str)],
    pub fragment: &'a str,
    /// Set and binding of the draw's own texture (`texture`, `gtexture`).
    pub texture: (u32, u32),
    /// The sets of the pack's samplers and of its uniform block.
    pub sampler_set: u32,
    pub uniform_set: u32,
    /// The Iris features the device has (`CUSTOM_IMAGES`,
    /// `COMPUTE_SHADERS`), defined where the pack asks for them.
    pub features: &'a [&'a str],
}

impl Geometry<'_> {
    /// What tells one apart from another, for the cache's key.
    #[must_use]
    pub fn fingerprint(&self) -> Vec<u8> {
        let mut out = Vec::new();
        for (name, prelude) in self.kinds {
            out.extend_from_slice(name.as_bytes());
            out.push(0);
            out.extend_from_slice(prelude.as_bytes());
            out.push(0);
        }
        out.extend_from_slice(self.fragment.as_bytes());
        for n in [
            self.texture.0,
            self.texture.1,
            self.sampler_set,
            self.uniform_set,
        ] {
            out.extend_from_slice(&n.to_le_bytes());
        }
        for feature in self.features {
            out.extend_from_slice(feature.as_bytes());
            out.push(0);
        }
        out
    }
}

/// How far a compile is, for a progress bar.
#[derive(Debug, Default)]
pub struct Progress {
    done: AtomicUsize,
    total: AtomicUsize,
    step: Mutex<String>,
    /// Set once the load is over: in use, or why not.
    outcome: Mutex<Option<Result<(), String>>>,
}

impl Progress {
    /// `0..=1`.
    pub fn fraction(&self) -> f32 {
        let total = self.total.load(Ordering::Relaxed);
        if total == 0 {
            return 0.0;
        }
        self.done.load(Ordering::Relaxed).nearest_as::<f32>() / total.nearest_as::<f32>()
    }

    /// What it is doing.
    pub fn step(&self) -> String {
        self.step.lock().map_or_default(|s| s.clone())
    }

    /// Ends the load: the pack is in use, or why it isn't.
    pub fn finish(&self, outcome: Result<(), String>) {
        if let Ok(mut o) = self.outcome.lock() {
            *o = Some(outcome);
        }
    }

    /// How the load ended, once it has.
    pub fn outcome(&self) -> Option<Result<(), String>> {
        self.outcome.lock().ok().and_then(|o| o.clone())
    }

    /// Sets what it is doing now.
    pub fn set(&self, step: &str) {
        if let Ok(mut s) = self.step.lock() {
            step.clone_into(&mut s);
        }
    }

    fn advance(&self) {
        self.done.fetch_add(1, Ordering::Relaxed);
    }

    /// How many steps are done, and how many there are.
    pub fn counts(&self) -> (usize, usize) {
        (
            self.done.load(Ordering::Relaxed),
            self.total.load(Ordering::Relaxed),
        )
    }

    /// Sets them: for steps after the compile (the renderer's pipelines).
    pub fn set_counts(&self, done: usize, total: usize) {
        self.total.store(total, Ordering::Relaxed);
        self.done.store(done, Ordering::Relaxed);
    }
}

/// Runs `work` for each of `items` on all cores, results in order.
fn parallel<T: Sync, R: Send>(items: &[T], work: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let threads = std::thread::available_parallelism()
        .map_or(4, std::num::NonZero::get)
        .min(items.len().max(1));
    let next = AtomicUsize::new(0);
    let results: Mutex<Vec<Option<R>>> = Mutex::new((0..items.len()).map(|_| None).collect());
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                loop {
                    let at = next.fetch_add(1, Ordering::Relaxed);
                    let Some(item) = items.get(at) else {
                        break;
                    };
                    let result = work(item);
                    if let Ok(mut all) = results.lock() {
                        all[at] = Some(result);
                    }
                }
            });
        }
    });
    results
        .into_inner()
        .unwrap_or_default()
        .into_iter()
        .map(|r| r.expect("every item ran"))
        .collect()
}

/// A stage analysed, and its preprocessed code.
type Analyzed = (Shader, String);

/// A program's stages analysed: vertex and fragment, or a compute
/// program's one.
type Stages = (Analyzed, Option<Analyzed>);

/// One program to build: its files and kind.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Job {
    name: String,
    /// The vertex stage's file; a compute program's one.
    vertex: String,
    fragment: String,
    kind: Kind,
}

/// How a stage of a program is put together: a full-screen one with the
/// pack's sets, a geometry one with the renderer's, its outputs to
/// `attachments` (its pass's buffers: colortex, or shadowcolor).
fn emit_of<'e>(
    prelude: &'e str,
    (fullscreen, geometry): (bool, &Geometry<'_>),
    attachments: &'e [u32],
    image_formats: &'e [(String, &'static str)],
) -> Emit<'e> {
    if fullscreen {
        Emit {
            prelude,
            alpha_test: None,
            sampler_set: SAMPLER_SET,
            uniform_set: UNIFORM_SET,
            texture: None,
            attachments: None,
            alpha_constant: false,
            image_formats,
        }
    } else {
        Emit {
            prelude,
            alpha_test: None,
            sampler_set: geometry.sampler_set,
            uniform_set: geometry.uniform_set,
            texture: Some(geometry.texture),
            attachments: Some(attachments),
            alpha_constant: true,
            image_formats,
        }
    }
}

/// Compiles `pack` under `values`; on failure, a [`Report`] of every
/// program that failed.
///
/// # Errors
///
/// When the pack's files can't be read or resolved, or it uses geometry shaders.
pub fn compile(
    pack: &mut ShaderPack,
    values: &Values,
    geometry: &Geometry<'_>,
    progress: &Progress,
) -> anyhow::Result<CompiledPack> {
    progress.set("Reading the pack");
    pack.take_features(geometry.features, values)?;
    let pack = &*pack;
    let mut report = Report::default();
    let props = report
        .check(
            "shaders/shaders.properties",
            Step::Read,
            pack.properties("shaders/shaders.properties", values),
        )
        .flatten();
    let ids = report
        .check("block, entity and item ids", Step::Read, pack.ids(values))
        .unwrap_or_default();
    let dimension_map = DimensionMap::read(pack, values)?;

    let (jobs, sets) = jobs_of(pack, values, props.as_ref(), &dimension_map)?;
    // Each program translated, its fragment stage compiled, and its vertex
    // stage once (full-screen) or per kind of draw.
    let steps: usize = jobs
        .iter()
        .map(|j| match j.kind {
            Kind::Fullscreen => 3,
            Kind::Compute => 2,
            Kind::Geometry => 3 + geometry.kinds.len(),
        })
        .sum();
    progress.total.store(steps, Ordering::Relaxed);

    progress.set("Translating");
    let analyzed = parallel(&jobs, |job| {
        let result = analyze(pack, values, job);
        progress.advance();
        result
    });
    // The programs that failed are reported; the others go on, so the
    // report has every failure.
    let shaders: Vec<Option<Stages>> = jobs
        .iter()
        .zip(analyzed)
        .map(|(job, result)| report.check(&job.name, Step::Translate, result))
        .collect();

    let mut consts = Consts::default();
    for ((_, vertex_code), fragment) in shaders.iter().flatten() {
        if let Some((_, fragment_code)) = fragment {
            consts.scan(fragment_code);
        }
        consts.scan(vertex_code);
    }
    let stages = || {
        shaders
            .iter()
            .flatten()
            .flat_map(|((v, _), f)| std::iter::once(v).chain(f.as_ref().map(|(f, _)| f)))
    };
    let samples_gdepth = stages()
        .flat_map(|s| &s.samplers)
        .any(|(_, name)| name == "gdepth");
    let settings = Settings::read(&consts, samples_gdepth);
    let interface = Interface::build(stages())?;
    let (phases, targets) = pass_targets(&jobs, &sets, &shaders);

    let (custom_uniforms, properties) = split_properties(props.as_ref());
    let images = custom_images(&properties);
    let image_formats = image_formats(&images);

    progress.set("Compiling");
    let work: Vec<Work<'_>> = jobs
        .iter()
        .zip(&shaders)
        .enumerate()
        .filter_map(|(at, (job, shader))| shader.as_ref().map(|(v, f)| (at, job, v, f.as_ref())))
        .collect();
    let watershadow = interface.samplers.iter().any(|(n, _)| n == "watershadow");
    let shared = Shared {
        interface: &interface,
        geometry,
        progress,
        phases: &phases,
        targets: &targets,
        watershadow,
        image_formats: &image_formats,
    };
    let compiled = parallel(&work, |item| compile_program(&shared, item));
    let programs: Vec<Program> = work
        .iter()
        .zip(compiled)
        .filter_map(|((_, job, _, _), result)| report.check(&job.name, Step::Compile, result))
        .collect();

    let textures = custom_textures(pack, &properties);
    progress.set("Done");
    report.into_result(|| CompiledPack {
        interface,
        settings,
        ids,
        custom_uniforms,
        properties,
        programs,
        dimensions: sets,
        dimension_map,
        opaque_targets: targets.opaque,
        translucent_targets: targets.translucent,
        shadow_targets: targets.shadow,
        textures,
        images,
    })
}

/// `job`'s stages preprocessed under `values` and analysed.
fn analyze(pack: &ShaderPack, values: &Values, job: &Job) -> anyhow::Result<Stages> {
    let stage = |file: &str, stage| -> anyhow::Result<Analyzed> {
        let out = pack.preprocess(file, values)?;
        let shader = Shader::analyze(stage, &out.code, out.version.as_deref())
            .with_context(|| file.to_owned())?;
        Ok((shader, out.code))
    };
    if job.kind == Kind::Compute {
        return stage(&job.vertex, Stage::Compute).map(|c| (c, None));
    }
    let vertex = stage(&job.vertex, Stage::Vertex)?;
    Ok((vertex, Some(stage(&job.fragment, Stage::Fragment)?)))
}

/// Every program the dimensions draw with, each once, and each dimension's
/// names and passes as indices into them.
fn jobs_of(
    pack: &ShaderPack,
    values: &Values,
    props: Option<&super::properties::Properties>,
    dimension_map: &DimensionMap,
) -> anyhow::Result<(Vec<Job>, Vec<Dimension>)> {
    let mut jobs: Vec<Job> = Vec::new();
    let mut sets = Vec::new();
    for folder in dimension_map.variants() {
        let set = ProgramSet::resolve(pack, folder.as_deref(), props, values)?;
        let mut job_of = |program: &programs::Program, kind: Kind| -> anyhow::Result<usize> {
            if program.geometry.is_some() {
                bail!("{}: geometry shaders aren't supported yet", program.name);
            }
            let job = match &program.compute {
                Some(compute) => Job {
                    name: program.name.clone(),
                    vertex: compute.clone(),
                    fragment: String::new(),
                    kind: Kind::Compute,
                },
                None => Job {
                    name: program.name.clone(),
                    vertex: program.vertex.clone().unwrap_or_default(),
                    fragment: program.fragment.clone().unwrap_or_default(),
                    kind,
                },
            };
            Ok(if let Some(at) = jobs.iter().position(|j| *j == job) {
                at
            } else {
                jobs.push(job);
                jobs.len() - 1
            })
        };
        let mut geometry = Vec::new();
        let mut names: Vec<&&str> = set.geometry.keys().collect();
        names.sort();
        for name in names {
            if let Some(program) = set.drawing(name) {
                geometry.push(((*name).to_owned(), job_of(program, Kind::Geometry)?));
            }
        }
        let passes = set
            .passes
            .iter()
            .map(|(phase, program)| Ok((*phase, job_of(program, Kind::Fullscreen)?)))
            .collect::<anyhow::Result<_>>()?;
        let has_deferred = set
            .passes
            .iter()
            .any(|(phase, _)| *phase == programs::Phase::Deferred);
        sets.push(Dimension {
            folder: set.folder.clone(),
            geometry,
            passes,
            order: programs::DrawOrder::read(props, has_deferred),
        });
    }
    Ok((jobs, sets))
}

/// The attachments each pass draws into.
struct Targets {
    opaque: Vec<u32>,
    translucent: Vec<u32>,
    shadow: Vec<u32>,
}

impl Targets {
    /// The attachments of the first pass a program draws in: the shadow
    /// pass's, else the one before the deferred passes unless only the
    /// one after draws it.
    fn first_pass(&self, shadow: bool, (opaque, late): (bool, bool)) -> &[u32] {
        if shadow {
            &self.shadow
        } else if opaque || !late {
            &self.opaque
        } else {
            &self.translucent
        }
    }
}

/// Per job whether a gbuffers name draws it before the deferred passes and
/// after (opaque, late), and the attachments of every pass.
fn pass_targets(
    jobs: &[Job],
    sets: &[Dimension],
    shaders: &[Option<Stages>],
) -> (Vec<(bool, bool)>, Targets) {
    // The gbuffers draw into two passes, before the deferred passes and
    // after: each attaches the buffers its programs write. A program a
    // gbuffers name of each reaches (by fallback) has a fragment stage for
    // each.
    let mut phases = vec![(false, false); jobs.len()];
    for dimension in sets {
        for (name, at) in &dimension.geometry {
            if name.starts_with("shadow") {
                continue;
            }
            if dimension.after_deferred(name) {
                phases[*at].1 = true;
            } else {
                phases[*at].0 = true;
            }
        }
    }
    let union = |translucent: bool| -> Vec<u32> {
        let mut targets: Vec<u32> = shaders
            .iter()
            .zip(&phases)
            .filter(|(_, (opaque, late))| if translucent { *late } else { *opaque })
            .filter_map(|(shader, _)| shader.as_ref()?.1.as_ref())
            .flat_map(|(f, _)| f.targets())
            .collect();
        targets.sort_unstable();
        targets.dedup();
        targets
    };
    let (opaque, translucent) = (union(false), union(true));
    // The shadow programs draw into one pass, every buffer one writes.
    let mut shadow: Vec<u32> = jobs
        .iter()
        .zip(shaders)
        .filter(|(job, _)| job.kind == Kind::Geometry && job.name.starts_with("shadow"))
        .filter_map(|(_, shader)| shader.as_ref()?.1.as_ref())
        .flat_map(|(f, _)| f.targets())
        .collect();
    shadow.sort_unstable();
    shadow.dedup();

    (
        phases,
        Targets {
            opaque,
            translucent,
            shadow,
        },
    )
}

/// What every program's compile shares.
struct Shared<'a> {
    interface: &'a Interface,
    geometry: &'a Geometry<'a>,
    progress: &'a Progress,
    phases: &'a [(bool, bool)],
    targets: &'a Targets,
    /// The pack samples `watershadow`, which moves `shadowtex0`.
    watershadow: bool,
    /// The pack's images' formats, by name.
    image_formats: &'a [(String, &'static str)],
}

/// A program to compile: its job's index, the job, its stages.
type Work<'a> = (usize, &'a Job, &'a Analyzed, Option<&'a Analyzed>);

/// One program translated and compiled: its fragment stage, and its vertex
/// stage once (full-screen) or per kind of draw.
fn compile_program(
    shared: &Shared<'_>,
    &(at, job, (v, vertex_code), f): &Work<'_>,
) -> anyhow::Result<Program> {
    let Shared {
        interface,
        geometry,
        progress,
        phases,
        targets,
        image_formats,
        ..
    } = *shared;
    let Some((f, fragment_code)) = f else {
        return compile_compute(shared, job, (v, vertex_code));
    };
    let link = Link::new(&[v, f])?;
    let fullscreen = job.kind == Kind::Fullscreen;
    let shadow = job.name.starts_with("shadow");
    let (opaque, late) = phases[at];
    let fullscreen_vertex = prelude::fullscreen_vertex(v.uses("_m_Fog"));
    let fullscreen_prelude = prelude::fullscreen_fragment(f.uses("_m_Fog"));
    // A vertex stage's outputs aren't attachments: either list does.
    let emit_for =
        |prelude, attachments| emit_of(prelude, (fullscreen, geometry), attachments, image_formats);
    let early = targets.first_pass(shadow, (opaque, late));
    let emit = |prelude| emit_for(prelude, early);
    let compile_vertex = |prelude| -> anyhow::Result<Vec<u32>> {
        let words = crate::compile::compile(
            &job.vertex,
            Stage::Vertex,
            &v.emit(interface, &link, &emit(prelude))?,
        )
        .with_context(|| job.vertex.clone())?;
        progress.advance();
        Ok(words)
    };
    let (vertex, kinds) = if fullscreen {
        (compile_vertex(&fullscreen_vertex)?, Vec::new())
    } else {
        let kinds = geometry
            .kinds
            .iter()
            .map(|&(kind, prelude)| {
                Ok(KindVertex {
                    kind: kind.to_owned(),
                    spirv: compile_vertex(prelude).with_context(|| format!("for {kind} draws"))?,
                })
            })
            .collect::<anyhow::Result<_>>()?;
        (Vec::new(), kinds)
    };
    let fragment_prelude = if fullscreen {
        &fullscreen_prelude
    } else {
        geometry.fragment
    };
    let fragment = crate::compile::compile(
        &job.fragment,
        Stage::Fragment,
        &f.emit(interface, &link, &emit(fragment_prelude))?,
    )
    .with_context(|| job.fragment.clone())?;
    progress.advance();
    let fragment_translucent = if !fullscreen && !shadow && opaque && late {
        crate::compile::compile(
            &job.fragment,
            Stage::Fragment,
            &f.emit(
                interface,
                &link,
                &emit_for(geometry.fragment, &targets.translucent),
            )?,
        )
        .with_context(|| job.fragment.clone())?
    } else {
        Vec::new()
    };
    if !fullscreen {
        progress.advance();
    }
    let samplers = program_samplers(shared, [v, f], fullscreen);
    Ok(Program {
        name: job.name.clone(),
        vertex_file: job.vertex.clone(),
        fragment_file: job.fragment.clone(),
        kind: job.kind,
        targets: f.targets(),
        samplers,
        uniforms: !v.uniforms.is_empty() || !f.uniforms.is_empty(),
        mipmaps: if fullscreen {
            mipmapped(fragment_code)
        } else {
            Vec::new()
        },
        work_groups: None,
        vertex,
        kinds,
        fragment,
        fragment_translucent,
    })
}

/// The samplers `v` and `f` read, by binding; a gbuffers program's own
/// texture is the draw's, bound with it.
fn program_samplers(
    shared: &Shared<'_>,
    stages: [&Shader; 2],
    fullscreen: bool,
) -> Vec<(u32, String, String)> {
    let mut samplers: Vec<(u32, String, String)> = stages
        .iter()
        .flat_map(|s| &s.samplers)
        .filter(|(_, name)| {
            fullscreen || samplers::source(name, shared.watershadow) != samplers::Source::Atlas
        })
        .filter_map(|(ty, name)| Some((shared.interface.binding(name)?, name.clone(), ty.clone())))
        .collect();
    samplers.sort();
    samplers.dedup();
    samplers
}

/// A compute program translated and compiled, with its work groups.
fn compile_compute(
    shared: &Shared<'_>,
    job: &Job,
    (c, code): (&Shader, &str),
) -> anyhow::Result<Program> {
    let link = Link::new(&[c])?;
    let prelude = prelude::fullscreen_fragment(c.uses("_m_Fog"));
    let emit = emit_of(&prelude, (true, shared.geometry), &[], shared.image_formats);
    let words = crate::compile::compile(
        &job.vertex,
        Stage::Compute,
        &c.emit(shared.interface, &link, &emit)?,
    )
    .with_context(|| job.vertex.clone())?;
    shared.progress.advance();
    Ok(Program {
        name: job.name.clone(),
        vertex_file: job.vertex.clone(),
        fragment_file: String::new(),
        kind: Kind::Compute,
        targets: Vec::new(),
        samplers: program_samplers(shared, [c, c], true),
        uniforms: !c.uniforms.is_empty(),
        mipmaps: Vec::new(),
        work_groups: Some(work_groups(code)),
        vertex: words,
        kinds: Vec::new(),
        fragment_translucent: Vec::new(),
        fragment: Vec::new(),
    })
}

/// The formats `layout()` names of `images` that have one, by name.
fn image_formats(images: &[CustomImage]) -> Vec<(String, &'static str)> {
    images
        .iter()
        .filter_map(|i| Some((i.name.clone(), translate::image_format(&i.format)?)))
        .collect()
}

/// shaders.properties' `image.*` entries.
fn custom_images(properties: &[(String, String)]) -> Vec<CustomImage> {
    let mut out: Vec<CustomImage> = Vec::new();
    for (key, value) in properties {
        let Some(image) = key
            .strip_prefix("image.")
            .and_then(|name| CustomImage::parse(name, value))
        else {
            continue;
        };
        // The last one of a name wins.
        out.retain(|i| i.name != image.name);
        out.push(image);
    }
    out
}

/// shaders.properties' `uniform.*` and `variable.*` entries, and the rest.
fn split_properties(
    props: Option<&super::properties::Properties>,
) -> (Vec<CustomUniform>, Vec<(String, String)>) {
    let mut custom_uniforms = Vec::new();
    let mut properties = Vec::new();
    for (key, value) in props
        .into_iter()
        .flat_map(super::properties::Properties::iter)
    {
        let custom = key
            .strip_prefix("uniform.")
            .map(|rest| (rest, false))
            .or_else(|| key.strip_prefix("variable.").map(|rest| (rest, true)));
        match custom.and_then(|(rest, variable)| {
            rest.split_once('.').map(|(ty, name)| (ty, name, variable))
        }) {
            Some((ty, name, variable)) => custom_uniforms.push(CustomUniform {
                ty: ty.to_owned(),
                name: name.to_owned(),
                expression: value.to_owned(),
                variable,
            }),
            None => properties.push((key.to_owned(), value.to_owned())),
        }
    }
    (custom_uniforms, properties)
}

/// The textures `properties` bring (`texture.noise`, `texture.<stage>.<sampler>`),
/// read from `pack`. Raw textures (a path with a format after it) and
/// resource locations aren't read yet.
fn custom_textures(pack: &ShaderPack, properties: &[(String, String)]) -> Vec<CustomTexture> {
    let mut out: Vec<CustomTexture> = Vec::new();
    for (key, value) in properties {
        // `customTexture.<sampler>`: read in every program.
        if let Some(sampler) = key.strip_prefix("customTexture.") {
            if let Some(texture) = custom_texture(pack, (None, sampler), value) {
                out.retain(|t| (t.stage.as_deref(), t.sampler.as_str()) != (None, sampler));
                out.push(texture);
            }
            continue;
        }
        let Some(rest) = key.strip_prefix("texture.") else {
            continue;
        };
        let (stage, sampler) = match rest.split_once('.') {
            None if rest == "noise" => (None, "noisetex"),
            Some((stage, sampler)) if CustomTexture::STAGES.contains(&stage) => {
                (Some(stage.to_owned()), sampler)
            }
            _ => continue,
        };
        let Some(texture) = custom_texture(pack, (stage, sampler), value) else {
            continue;
        };
        // The last one of a sampler and stage wins.
        out.retain(|t| {
            (t.stage.as_deref(), t.sampler.as_str()) != (texture.stage.as_deref(), sampler)
        });
        out.push(texture);
    }
    out
}

/// A PNG of the pack's at `value` (below `shaders/`) for `sampler` in
/// `stage`; raw and resource textures aren't read.
fn custom_texture(
    pack: &ShaderPack,
    (stage, sampler): (Option<String>, &str),
    value: &str,
) -> Option<CustomTexture> {
    let mut words = value.split_whitespace();
    let (Some(path), None) = (words.next(), words.next()) else {
        return None;
    };
    if path.contains(':') {
        return None;
    }
    let path = format!("shaders/{}", path.trim_start_matches('/'));
    let bytes = pack.source.read(&path).unwrap_or_default();
    Some(CustomTexture {
        stage,
        sampler: sampler.to_owned(),
        path,
        bytes,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// The pack in `MELON_SHADERPACK` (local only) compiles whole, and a
    /// second load comes from the cache.
    #[test]
    fn the_local_test_pack_loads_and_caches() {
        let Some(path) = std::env::var_os("MELON_SHADERPACK") else {
            eprintln!("MELON_SHADERPACK not set: skipped");
            return;
        };
        let start = std::time::Instant::now();
        let mut pack = ShaderPack::open(std::path::Path::new(&path)).unwrap();
        let values = Values::default();
        let progress = Progress::default();
        let compiled = compile(&mut pack, &values, &generic(), &progress).unwrap();
        let compile_time = start.elapsed();
        assert!((progress.fraction() - 1.0).abs() < 1e-6);
        let root = crate::source::tests::temp_dir("sildur-cache");
        let (hash, key) = (
            crate::cache::pack_hash(&pack.source),
            crate::cache::variant_key(&values, &crate::load::tests::generic()),
        );
        crate::cache::store(&root, &hash, &key, &compiled).unwrap();
        let start = std::time::Instant::now();
        let cached = crate::cache::load(&root, &hash, &key).unwrap();
        let load_time = start.elapsed();
        assert_eq!(cached, compiled);
        // Sildur's: its own clouds by default (`Clouds 3`), vanilla's off.
        if path.to_string_lossy().contains("Sildur") {
            assert_eq!(compiled.clouds(), Some(crate::ir::Clouds::Off));
        }
        let s = &compiled.settings;
        eprintln!(
            "{} programs in {compile_time:?}, cached load {load_time:?}; shadow {} at {}, sun path {}, colortex formats {:?}",
            compiled.programs.len(),
            s.shadow_map_resolution,
            s.shadow_distance,
            s.sun_path_rotation,
            s.colortex
                .iter()
                .map(|b| b.format.as_str())
                .collect::<Vec<_>>(),
        );
        for d in &compiled.dimensions {
            let passes: Vec<_> = d
                .passes
                .iter()
                .map(|(_, p)| compiled.programs[*p].name.as_str())
                .collect();
            let terrain = d
                .drawing("gbuffers_terrain")
                .map(|p| compiled.programs[p].name.as_str());
            eprintln!("{:?}: terrain by {terrain:?}, passes {passes:?}", d.folder);
        }
        let targets: Vec<_> = compiled
            .programs
            .iter()
            .filter(|p| p.vertex_file.starts_with("shaders/") && !p.vertex_file.contains("world"))
            .map(|p| (p.name.as_str(), p.targets.clone()))
            .collect();
        eprintln!("targets {targets:?}");
        eprintln!(
            "custom uniforms {:?}",
            compiled
                .custom_uniforms
                .iter()
                .map(|u| format!("{} {} = {}", u.ty, u.name, u.expression))
                .collect::<Vec<_>>()
        );
    }

    /// `flip.<pass>.<buffer>` as Iris takes it: `false` keeps a written
    /// buffer, `true` flips an unwritten one (and a written one back), a
    /// `_pre` flip turns the stage's first pass.
    #[test]
    fn explicit_flips_change_the_plan() {
        const VERTEX: &str = "#version 120\nvoid main() { gl_Position = ftransform(); }\n";
        const WRITES_0_1: &str = "#version 120\n/* DRAWBUFFERS:01 */\nvoid main() { gl_FragData[0] = vec4(1.0); gl_FragData[1] = vec4(1.0); }\n";
        let dir = crate::source::tests::temp_dir("explicit-flips");
        let path = dir.join("p.zip");
        crate::source::tests::write_zip(
            &path,
            &[
                (
                    "shaders/shaders.properties",
                    "flip.composite.colortex1=false\nflip.composite.gaux1=true\nflip.composite1.colortex0=true\nflip.composite_pre.colortex2=true\n",
                ),
                ("shaders/composite.vsh", VERTEX),
                ("shaders/composite.fsh", WRITES_0_1),
                ("shaders/composite1.vsh", VERTEX),
                ("shaders/composite1.fsh", WRITES_0_1),
                ("shaders/final.vsh", VERTEX),
                (
                    "shaders/final.fsh",
                    "#version 120\nuniform sampler2D colortex0;\nvoid main() { gl_FragColor = texture2D(colortex0, vec2(0.5)); }\n",
                ),
            ],
        );
        let mut pack = ShaderPack::open(&path).unwrap();
        let compiled = compile(
            &mut pack,
            &Values::default(),
            &generic(),
            &Progress::default(),
        )
        .unwrap();
        let plan = compiled.flip_plan(&compiled.dimensions[0]);
        let start = crate::optifine::flip::Parity::default();
        // composite: its pre flip of 2; then 0 flips, 1 stays, gaux1 (4) flips.
        assert_eq!(plan.before(start, 0).0, 0, "the gbuffers before");
        assert_eq!(plan.entering(start, 0).0, 0b100);
        assert_eq!(plan.before(start, 1).0, 0b1_0101);
        // composite1: 1 flips, 0 is written and `true`: twice, so not.
        assert_eq!(plan.before(start, 2).0, 0b1_0111);
    }

    /// `texture.*` lines name the textures the pack brings, by stage.
    #[test]
    fn custom_textures_by_stage() {
        let dir = crate::source::tests::temp_dir("custom-textures");
        let path = dir.join("p.zip");
        crate::source::tests::write_zip(
            &path,
            &[
                ("shaders/final.vsh", ""),
                ("shaders/final.fsh", ""),
                ("shaders/texture/noise.png", "png"),
                ("shaders/texture/blue.png", "blue"),
            ],
        );
        let pack = ShaderPack::open(&path).unwrap();
        let properties: Vec<(String, String)> = [
            ("texture.noise", "texture/noise.png"),
            ("texture.composite.colortex6", "/texture/blue.png"),
            (
                "texture.gbuffers.raw",
                "texture/raw.dat TEXTURE_3D RGBA8 64 64 64",
            ),
            ("texture.nonsense.x", "texture/blue.png"),
            ("customTexture.milkyWayTex", "texture/blue.png"),
            ("clouds", "off"),
        ]
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect();
        let textures = custom_textures(&pack, &properties);
        assert_eq!(textures.len(), 3, "{textures:?}");
        let milky = &textures[2];
        assert_eq!(
            (milky.stage.as_deref(), milky.sampler.as_str()),
            (None, "milkyWayTex")
        );
        assert!(
            milky.in_phase(crate::optifine::programs::Phase::Deferred) && milky.in_geometry(true)
        );
        assert_eq!(
            (textures[0].stage.as_deref(), textures[0].sampler.as_str()),
            (None, "noisetex")
        );
        assert_eq!(textures[0].bytes, b"png");
        let blue = &textures[1];
        assert_eq!(blue.bytes, b"blue");
        assert!(blue.in_phase(crate::optifine::programs::Phase::Final));
        assert!(!blue.in_phase(crate::optifine::programs::Phase::Deferred));
        assert!(!blue.in_geometry(false));
    }

    /// Every pack in the folder `MELON_SHADERPACKS` (local test inputs,
    /// never in the repository) loads under its defaults; a pack that
    /// doesn't prints its report's causes.
    #[test]
    fn every_local_pack_loads() {
        let Some(dir) = std::env::var_os("MELON_SHADERPACKS") else {
            eprintln!("MELON_SHADERPACKS not set: skipped");
            return;
        };
        let mut packs: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir() || p.extension().is_some_and(|e| e == "zip"))
            .collect();
        packs.sort();
        let mut failed = Vec::new();
        for path in &packs {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let result = ShaderPack::open(path).and_then(|mut pack| {
                compile(
                    &mut pack,
                    &Values::default(),
                    &generic(),
                    &Progress::default(),
                )
            });
            match result {
                Ok(compiled) => eprintln!("{name}: {} programs", compiled.programs.len()),
                Err(e) => {
                    match e.downcast_ref::<Report>() {
                        Some(report) => {
                            eprintln!("{name}: {} programs failed", report.failures.len());
                            for (cause, programs) in report.causes() {
                                eprintln!(
                                    "  {cause}  [{} programs: {}]",
                                    programs.len(),
                                    programs[0]
                                );
                            }
                        }
                        None => eprintln!("{name}: {e:#}"),
                    }
                    failed.push(name.into_owned());
                }
            }
        }
        assert!(failed.is_empty(), "{failed:?} failed");
    }

    /// The generic preludes as the one kind there is, for tests.
    pub(crate) fn generic() -> Geometry<'static> {
        let vertex: &'static str = Box::leak(prelude::generic_vertex().into_boxed_str());
        let fragment: &'static str = Box::leak(prelude::generic_fragment().into_boxed_str());
        let kinds: &'static [(&str, &str)] = Box::leak(Box::new([("generic", vertex)]));
        Geometry {
            kinds,
            fragment,
            texture: (3, 0),
            sampler_set: SAMPLER_SET,
            uniform_set: UNIFORM_SET,
            features: &["CUSTOM_IMAGES", "COMPUTE_SHADERS"],
        }
    }
}
