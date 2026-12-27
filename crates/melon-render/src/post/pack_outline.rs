//! A resource pack's `core/rendertype_outline`: Lumiere (and the like)

use std::path::Path;

use glam::Mat4;
use majestix_core::backend::{Backend, Device as _, Frames as _, Mapped as _, Resource, Slot};
use majestix_core::desc::{BindingKind, BufferUsage, Format, LayoutEntry};
use numerobis::elem::as_bytes;

use crate::Renderer;
use crate::gui_blocks::{BLOCKS, DynamicTransforms, Globals, IDENTITY, STRIDE};
use melon_assets::assets::shaders::{self, Interface, Stage};
use melon_base::gfx::pipeline::{Formats, PipelineDesc};
use melon_world::mesh::WorldVertex;
use miraculix::cast::Cast;

/// The glowing entities a frame draws with the pack's shader; the rest go without (logged once).
pub(crate) const MAX_ENTITIES: usize = 1024;

/// Set 1: each entity's `DynamicTransforms` (at a dynamic offset), `Projection`, `Globals`.
const LAYOUT: [LayoutEntry; 3] = [
    LayoutEntry {
        binding: 0,
        kind: BindingKind::UniformDynamic,
    },
    LayoutEntry {
        binding: 1,
        kind: BindingKind::Uniform,
    },
    LayoutEntry {
        binding: 2,
        kind: BindingKind::Uniform,
    },
];
const _: () = assert!(BLOCKS.len() == LAYOUT.len());

/// Where a slot's blocks sit in its range: the projection, the globals, then the entities.
const PROJECTION_AT: usize = 0;
const GLOBALS_AT: usize = 256;
const _: () = assert!(GLOBALS_AT as u64 == STRIDE);
const ENTITIES_AT: u64 = 2 * STRIDE;

/// Compiled pack shaders for the outline pass.
pub struct Shader<B: Backend> {
    pub vert: Box<B::ShaderCode>,
    pub frag: Box<B::ShaderCode>,
    pub inputs: Vec<u32>,
}

/// The pack's outline pipeline and the uniform blocks it reads.
pub(crate) struct PackOutline<B: Backend> {
    pub pass: B::Pipeline,
    /// The scene's entities [`Self::prepare`] wrote, in draw order.
    drawn: Vec<usize>,
    /// Whether a frame had more glowing entities than [`MAX_ENTITIES`].
    warned: bool,
    /// The device's part; given up in [`Self::destroy`], before the device goes.
    own: Option<Own<B>>,
}

struct Own<B: Backend> {
    device: B::Device,
    /// Per frame slot: the blocks, as [`PROJECTION_AT`] and the rest say.
    ring: B::Mapped<u8>,
    /// By slot index: the set, and where the slot's entities start in the
    /// ring (the dynamic offset's base).
    sets: Vec<(B::BindSet, u32)>,
}

/// `core/rendertype_outline` from the active packs, when a pack ships it.
///
/// # Errors
///
/// When the pack's shader doesn't compile.
pub fn compile<B: Backend>(
    assets_root: &Path,
    build: super::shader::Build<B>,
) -> anyhow::Result<Option<Shader<B>>> {
    let vert = shaders::core_source(assets_root, "rendertype_outline", Stage::Vertex);
    let frag = shaders::core_source(assets_root, "rendertype_outline", Stage::Fragment);
    let from_pack =
        |source: &Option<(String, bool)>| source.as_ref().is_some_and(|(_, pack)| *pack);
    if !from_pack(&vert) && !from_pack(&frag) {
        return Ok(None);
    }
    let missing = |stage: &str| anyhow::anyhow!("core/rendertype_outline has no {stage}");
    let (vert, _) = vert.ok_or_else(|| missing("vertex shader"))?;
    let (frag, _) = frag.ok_or_else(|| missing("fragment shader"))?;
    let interface = Interface {
        inputs: &[("Position", 0), ("UV0", 1), ("Color", 2)],
        resources: &[
            ("Sampler0", 0, 0),
            ("DynamicTransforms", 1, 0),
            ("Projection", 1, 1),
            ("Globals", 1, 2),
        ],
    };
    let compile = |stage, source: &str| {
        build(&super::shader::PackSource {
            assets_root,
            name: "core/rendertype_outline",
            stage,
            source,
            defines: &[],
            interface: &interface,
        })
    };
    let vert = compile(Stage::Vertex, &vert)?;
    Ok(Some(Shader {
        inputs: vert.inputs,
        vert: vert.code,
        frag: compile(Stage::Fragment, &frag)?.code,
    }))
}

impl<B: Backend> PackOutline<B> {
    /// The pipeline for `formats` and a set per slot of `frames`.
    ///
    /// # Errors
    ///
    /// Out of memory, or shaders the driver refuses.
    pub(crate) fn create(
        device: &B::Device,
        frames: &B::Frames,
        formats: Formats,
        shader: &Shader<B>,
    ) -> anyhow::Result<Self> {
        let ring = device.create_mapped::<u8>(
            frames,
            (ENTITIES_AT + STRIDE * MAX_ENTITIES as u64).wrapping_as::<usize>(),
            BufferUsage::UNIFORM,
        )?;
        let own = Own {
            sets: sets::<B>(device, &ring, frames)?,
            device: device.clone(),
            ring,
        };
        match create_pass::<B>(device, formats, shader) {
            Ok(pass) => Ok(Self {
                pass,
                drawn: Vec::new(),
                warned: false,
                own: Some(own),
            }),
            Err(e) => {
                own.retire();
                Err(e)
            }
        }
    }

    /// Writes the frame's projection and globals, and each glowing entity's transforms, the
    /// first [`MAX_ENTITIES`] of `entities` (scene index, model-view, colour) in order.
    pub(crate) fn prepare(
        &mut self,
        frame: &B::Frame<'_>,
        proj: Mat4,
        globals: &Globals,
        entities: impl Iterator<Item = (usize, Mat4, [f32; 4])>,
    ) {
        let own = self.own.as_mut().expect("pack outline used after destroy");
        let mut out = own.ring.write(frame);
        let mut put = |at: usize, bytes: &[u8]| out[at..at + bytes.len()].copy_from_slice(bytes);
        put(PROJECTION_AT, as_bytes(&proj.to_cols_array()));
        put(GLOBALS_AT, as_bytes(std::slice::from_ref(globals)));
        self.drawn.clear();
        for (index, model_view, colour) in entities {
            if self.drawn.len() == MAX_ENTITIES {
                if !std::mem::replace(&mut self.warned, true) {
                    melon_base::warn!(
                        "More than {MAX_ENTITIES} glowing entities: the rest skip the pack's outline shader"
                    );
                }
                break;
            }
            let transforms = DynamicTransforms {
                model_view: model_view.to_cols_array(),
                texture: IDENTITY,
                color_modulator: colour,
                model_offset: [0.0; 4],
            };
            let at = ENTITIES_AT.wrapping_as::<usize>()
                + self.drawn.len() * STRIDE.wrapping_as::<usize>();
            put(at, as_bytes(std::slice::from_ref(&transforms)));
            self.drawn.push(index);
        }
    }

    /// The scene's entities [`Self::prepare`] wrote, each with its dynamic
    /// offset from the slot's base.
    pub(crate) fn drawn(&self) -> impl Iterator<Item = (usize, u32)> + '_ {
        self.drawn
            .iter()
            .enumerate()
            .map(|(i, &index)| (index, (i as u64 * STRIDE).wrapping_as::<u32>()))
    }

    /// Frame slot `slot`'s set and the base of its dynamic offsets.
    pub(crate) fn set(&self, slot: usize) -> (&B::BindSet, u32) {
        let (set, base) = &self
            .own
            .as_ref()
            .expect("pack outline used after destroy")
            .sets[slot];
        (set, *base)
    }

    /// Retires the pipeline, the ring, and the sets: frames in
    /// flight still draw with them.
    pub(crate) fn destroy(mut self) {
        if let Some(own) = self.own.take() {
            own.device.retire_pipeline(self.pass);
            own.retire();
        }
    }
}

impl<B: Backend> Own<B> {
    fn retire(self) {
        for (set, _) in self.sets {
            self.device.retire_bind_set(set);
        }
    }
}

/// A set per slot of `frames`: the entities (at a dynamic offset from the
/// slot's base), projection and globals.
fn sets<B: Backend>(
    device: &B::Device,
    ring: &B::Mapped<u8>,
    frames: &B::Frames,
) -> anyhow::Result<Vec<(B::BindSet, u32)>> {
    let count = frames.count();
    let mut sets = Vec::with_capacity(count as usize);
    for index in 0..count {
        let start = ring.offset(Slot { index, count });
        let block = |offset| Resource::Uniform {
            buffer: ring.buffer(),
            offset: start + offset,
            size: STRIDE,
        };
        let resources = [
            (
                0,
                Resource::UniformDynamic {
                    buffer: ring.buffer(),
                    size: STRIDE,
                },
            ),
            (1, block(PROJECTION_AT as u64)),
            (2, block(GLOBALS_AT as u64)),
        ];
        match device.create_bind_set(&LAYOUT, &resources) {
            Ok(set) => sets.push((set, (start + ENTITIES_AT).wrapping_as::<u32>())),
            Err(e) => {
                for (set, _) in sets {
                    device.retire_bind_set(set);
                }
                return Err(e.into());
            }
        }
    }
    Ok(sets)
}

fn create_pass<B: Backend>(
    device: &B::Device,
    formats: Formats,
    shader: &Shader<B>,
) -> anyhow::Result<B::Pipeline> {
    let attributes = [
        (Format::Rgb32Sfloat, 0),
        (
            Format::Rg32Sfloat,
            (std::mem::offset_of!(WorldVertex, uv)).wrapping_as::<u32>(),
        ),
        (
            Format::Rgba8Unorm,
            (std::mem::offset_of!(WorldVertex, color)).wrapping_as::<u32>(),
        ),
        (
            Format::Rg8Uint,
            (std::mem::offset_of!(WorldVertex, light)).wrapping_as::<u32>(),
        ),
    ];
    let desc = PipelineDesc::<B> {
        vertex_stride: (std::mem::size_of::<WorldVertex>()).wrapping_as::<u32>(),
        attributes: &attributes,
        used_locations: Some(&shader.inputs),
        ..PipelineDesc::new(
            &*shader.vert,
            &*shader.frag,
            &[&melon_base::gfx::texture::LAYOUT, &LAYOUT],
        )
    };
    desc.create(device, formats)
}

impl<P: crate::Platform> Renderer<P> {
    /// The pack's outline shaders from now on, or Melon's flat colour when `None`.
    ///
    /// # Panics
    ///
    /// When called while a frame is recording (the ring is out).
    pub fn set_outline_pack_shader(
        &mut self,
        shader: Option<&Shader<P::B>>,
    ) -> Option<anyhow::Error> {
        // What is replaced retires: frames in flight still draw with it.
        if let Some(pack) = self.pack_outline.take() {
            pack.destroy();
        }
        let shader = shader?;
        let frames = self
            .ring
            .as_ref()
            .expect("the frame ring is back between frames");
        let formats = Formats {
            color: self.swapchain.format,
            depth: None,
            samples: 1,
        };
        let made = PackOutline::<P::B>::create(&self.device, frames, formats, shader);
        match made {
            Ok(pack) => {
                self.pack_outline = Some(pack);
                None
            }
            Err(e) => Some(e),
        }
    }
}
