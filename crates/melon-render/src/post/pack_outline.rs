//! A resource pack's `core/rendertype_outline`: Lumiere (and the like)

use std::path::Path;

use ash::vk;
use glam::Mat4;
use majestix_vk::{
    Binding, Descriptor, DescriptorSet, DescriptorSetLayout, Frames, Mapped, MemoryUse, Spirv,
    Write,
};

use crate::Renderer;
use crate::gui_blocks::{BLOCKS, DynamicTransforms, Globals, IDENTITY, STRIDE};
use crate::pipeline::{Pass, PipelineDesc, depth_disabled};
use melon_assets::assets::shaders::{self, Interface, Stage};
use melon_world::mesh::WorldVertex;
use miraculix::cast::Cast;

/// The glowing entities a frame draws with the pack's shader; the rest go without (logged once).
pub(crate) const MAX_ENTITIES: usize = 1024;

/// The blocks' stages.
const STAGES: vk::ShaderStageFlags = vk::ShaderStageFlags::from_raw(
    vk::ShaderStageFlags::VERTEX.as_raw() | vk::ShaderStageFlags::FRAGMENT.as_raw(),
);

/// Set 1: each entity's `DynamicTransforms` (at a dynamic offset), `Projection`, `Globals`.
const BINDINGS: [Binding; 3] = [
    Binding {
        binding: 0,
        ty: vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC,
        count: 1,
        stages: STAGES,
    },
    Binding {
        binding: 1,
        ty: vk::DescriptorType::UNIFORM_BUFFER,
        count: 1,
        stages: STAGES,
    },
    Binding {
        binding: 2,
        ty: vk::DescriptorType::UNIFORM_BUFFER,
        count: 1,
        stages: STAGES,
    },
];
const _: () = assert!(BLOCKS.len() == BINDINGS.len());

/// Where a slot's blocks sit in its range: the projection, the globals, then the entities.
const PROJECTION_AT: usize = 0;
const GLOBALS_AT: usize = 256;
const _: () = assert!(GLOBALS_AT as u64 == STRIDE);
const ENTITIES_AT: u64 = 2 * STRIDE;

/// Compiled pack shaders for the outline pass.
pub struct Shader {
    pub vert: Spirv<'static>,
    pub frag: Spirv<'static>,
    pub inputs: Vec<u32>,
}

/// The pack's outline pipeline and the uniform blocks it reads.
pub(crate) struct PackOutline {
    pub pass: Pass,
    /// The scene's entities [`Self::prepare`] wrote, in draw order.
    drawn: Vec<usize>,
    /// Whether a frame had more glowing entities than [`MAX_ENTITIES`].
    warned: bool,
    /// majestix-vk's part; given up in [`Self::destroy`], before the device goes.
    own: Option<Own>,
}

struct Own {
    device: majestix_vk::Device,
    layout: DescriptorSetLayout,
    /// Per frame slot: the blocks, as [`PROJECTION_AT`] and the rest say.
    ring: Mapped<u8>,
    /// By slot index.
    sets: Vec<DescriptorSet>,
}

/// `core/rendertype_outline` from the active packs, when a pack ships it.
///
/// # Errors
///
/// When the pack's shader doesn't compile.
pub fn compile(assets_root: &Path) -> anyhow::Result<Option<Shader>> {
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
        crate::post::shader::compile_spirv(
            assets_root,
            "core/rendertype_outline",
            stage,
            source,
            &[],
            &interface,
        )
    };
    let vert = compile(Stage::Vertex, &vert)?;
    Ok(Some(Shader {
        inputs: shaders::input_locations(&vert.words()),
        vert,
        frag: compile(Stage::Fragment, &frag)?,
    }))
}

impl PackOutline {
    /// The pipeline for `color_pass` and a set per slot of `frames`.
    ///
    /// # Errors
    ///
    /// Out of memory, or shaders the driver refuses.
    pub(crate) fn create(
        layer: &majestix_vk::Device,
        frames: &Frames,
        color_pass: &majestix_vk::Pass,
        texture_layout: DescriptorSetLayout,
        shader: &Shader,
    ) -> anyhow::Result<Self> {
        let layout = layer.create_descriptor_set_layout(&BINDINGS)?;
        let made = Mapped::<u8>::new(
            layer,
            frames,
            (ENTITIES_AT + STRIDE * MAX_ENTITIES as u64).wrapping_as::<usize>(),
            vk::BufferUsageFlags::UNIFORM_BUFFER,
            MemoryUse::Upload,
        )
        .map_err(anyhow::Error::from)
        .and_then(|ring| Ok((sets(layer, layout, &ring, frames)?, ring)));
        let (sets, ring) = match made {
            Ok(made) => made,
            Err(e) => {
                layer.retire(layout);
                return Err(e);
            }
        };
        let own = Own {
            device: layer.clone(),
            layout,
            ring,
            sets,
        };
        match create_pass(layer, color_pass, texture_layout, layout, shader) {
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
        frame: &majestix_vk::Frame<'_>,
        proj: Mat4,
        globals: &Globals,
        entities: impl Iterator<Item = (usize, Mat4, [f32; 4])>,
    ) {
        let own = self.own.as_mut().expect("pack outline used after destroy");
        own.ring.write(frame, PROJECTION_AT, &proj.to_cols_array());
        own.ring.write(frame, GLOBALS_AT, globals);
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
            own.ring.write(frame, at, &transforms);
            self.drawn.push(index);
        }
    }

    /// The scene's entities [`Self::prepare`] wrote, each with its dynamic offset.
    pub(crate) fn drawn(&self) -> impl Iterator<Item = (usize, u32)> + '_ {
        self.drawn
            .iter()
            .enumerate()
            .map(|(i, &index)| (index, (i as u64 * STRIDE).wrapping_as::<u32>()))
    }

    /// Frame slot `slot`'s set.
    pub(crate) fn set(&self, slot: usize) -> majestix_vk::DescriptorSet {
        self.own
            .as_ref()
            .expect("pack outline used after destroy")
            .sets[slot]
    }

    /// Retires the pipeline, the ring, the sets and the layout: frames in
    /// flight still draw with them.
    pub(crate) fn destroy(mut self) {
        if let Some(own) = self.own.take() {
            self.pass.retire(&own.device);
            own.retire();
        }
    }
}

impl Own {
    fn retire(self) {
        for set in self.sets {
            self.device.retire(set);
        }
        self.device.retire(self.layout);
    }
}

/// A set per slot of `frames`: its entity range (dynamic), projection and globals.
fn sets(
    layer: &majestix_vk::Device,
    layout: DescriptorSetLayout,
    ring: &Mapped<u8>,
    frames: &Frames,
) -> anyhow::Result<Vec<DescriptorSet>> {
    let mut sets = Vec::with_capacity(frames.count() as usize);
    for slot in frames.slots() {
        let start = ring.offset(slot);
        let block = |binding, offset| {
            Write::new(
                binding,
                Descriptor::Buffer {
                    buffer: ring.buffer(),
                    offset: start + offset,
                    range: STRIDE,
                },
            )
        };
        let writes = [
            block(0, ENTITIES_AT),
            block(1, PROJECTION_AT as u64),
            block(2, GLOBALS_AT as u64),
        ];
        match layer.create_descriptor_set(layout, &writes) {
            Ok(set) => sets.push(set),
            Err(e) => {
                for set in sets {
                    layer.retire(set);
                }
                return Err(e.into());
            }
        }
    }
    Ok(sets)
}

fn create_pass(
    device: &majestix_vk::Device,
    color_pass: &majestix_vk::Pass,
    texture_layout: DescriptorSetLayout,
    blocks_layout: DescriptorSetLayout,
    shader: &Shader,
) -> anyhow::Result<Pass> {
    let attributes = [
        (vk::Format::R32G32B32_SFLOAT, 0),
        (
            vk::Format::R32G32_SFLOAT,
            (std::mem::offset_of!(WorldVertex, uv)).wrapping_as::<u32>(),
        ),
        (
            vk::Format::R8G8B8A8_UNORM,
            (std::mem::offset_of!(WorldVertex, color)).wrapping_as::<u32>(),
        ),
        (
            vk::Format::R8G8_UINT,
            (std::mem::offset_of!(WorldVertex, light)).wrapping_as::<u32>(),
        ),
    ];
    PipelineDesc {
        vert: &shader.vert,
        frag: &shader.frag,
        push_constant_size: 0,
        push_stages: vk::ShaderStageFlags::VERTEX,
        vertex_stride: (std::mem::size_of::<WorldVertex>()).wrapping_as::<u32>(),
        attributes: &attributes,
        instance: None,
        used_locations: Some(&shader.inputs),
        cull: vk::CullModeFlags::NONE,
        depth: depth_disabled(),
        blend: vk::PipelineColorBlendAttachmentState::default()
            .color_write_mask(vk::ColorComponentFlags::RGBA)
            .blend_enable(false),
        extra_sets: &[blocks_layout],
        depth_bias: None,
    }
    .build(device, color_pass, texture_layout)
}

impl<P: crate::OnVulkan> Renderer<P> {
    /// The pack's outline shaders from now on, or Melon's flat colour when `None`.
    ///
    /// # Panics
    ///
    /// When called while a frame is recording (the ring is out).
    pub fn set_outline_pack_shader(&mut self, shader: Option<&Shader>) -> Option<anyhow::Error> {
        // What is replaced retires: frames in flight still draw with it.
        if let Some(pack) = self.pack_outline.take() {
            pack.destroy();
        }
        let shader = shader?;
        let frames = self
            .ring
            .as_ref()
            .expect("the frame ring is back between frames");
        match PackOutline::create(
            &self.layer.device,
            frames,
            &self.post.color_pass,
            self.pipelines.layout,
            shader,
        ) {
            Ok(pack) => {
                self.pack_outline = Some(pack);
                None
            }
            Err(e) => Some(e),
        }
    }
}
