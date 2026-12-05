//! 2D pipelines: blended textured quads in GUI pixel coordinates.

use majestix_core::backend::{Backend, Device};
use majestix_core::desc::{Blend, Factor, Format, LayoutEntry};
use miraculix::cast::Cast;

use super::shaders::{UiShader, UiShaders};
use super::uniforms;
use crate::gfx::pipeline::{Formats, PipelineDesc, added};
use crate::gfx::quad::{BlendMode, Program, Vertex};
use crate::gfx::texture;

/// Every blend mode, in [`BlendMode`] order.
pub const BLENDS: [BlendMode; 4] = [
    BlendMode::Alpha,
    BlendMode::Invert,
    BlendMode::Additive,
    BlendMode::Vignette,
];

/// The sets: the texture a draw samples, then the GUI's uniform blocks.
pub const SETS: [&[LayoutEntry]; 2] = [&texture::LAYOUT, &uniforms::LAYOUT];

/// `vec2 viewport_size` (GUI coordinate system of the vertices).
pub const PUSH_CONSTANT_SIZE: u32 = 8;

/// A vertex and a fragment shader.
pub struct Shaders<'a, B: Backend> {
    pub vert: &'a B::ShaderCode,
    pub frag: &'a B::ShaderCode,
    /// The vertex attribute locations the vertex shader reads; `None` for Melon's own shaders.
    pub inputs: Option<&'a [u32]>,
}

impl<B: UiShaders> Shaders<'static, B> {
    /// Melon's own UI shaders.
    #[must_use]
    pub fn built_in(device: &B::Device) -> Self {
        Self::own(device, UiShader::Fragment)
    }

    /// Item icons with the enchantment glint, alpha-blended.
    #[must_use]
    pub fn glint(device: &B::Device) -> Self {
        Self::own(device, UiShader::GlintFragment)
    }

    fn own(device: &B::Device, frag: UiShader) -> Self {
        Self {
            vert: B::ui_shader(device, UiShader::Vertex),
            frag: B::ui_shader(device, frag),
            inputs: None,
        }
    }
}

/// The UI's pipelines.
pub struct UiPipelines<B: Backend> {
    /// One per blend mode.
    built_in: [B::Pipeline; 4],
    /// A resource pack's, by [`Program::index`].
    pack: [Option<[B::Pipeline; 4]>; 3],
    /// Item icons with the enchantment glint (`Program::Glint`).
    glint: B::Pipeline,
}

impl<B: UiShaders> UiPipelines<B> {
    /// Melon's own, for every target of `formats`.
    ///
    /// # Errors
    ///
    /// Out of memory, or shaders the driver refuses.
    pub fn new(device: &B::Device, formats: Formats) -> anyhow::Result<Self> {
        Ok(Self {
            built_in: create_all(device, formats, &Shaders::<B>::built_in(device))?,
            pack: [None; 3],
            glint: create(
                device,
                formats,
                BlendMode::Alpha,
                &Shaders::<B>::glint(device),
            )?,
        })
    }
}

impl<B: Backend> UiPipelines<B> {
    /// What draws `program`'s quads with `blend`.
    #[must_use]
    pub fn get(&self, program: Program, blend: BlendMode) -> B::Pipeline {
        if program == Program::Glint {
            return self.glint;
        }
        self.pack[program.index()]
            .as_ref()
            .unwrap_or(&self.built_in)[blend as usize]
    }

    /// Draws `program`'s quads with a resource pack's `shaders`.
    ///
    /// # Errors
    ///
    /// Out of memory, or shaders the driver refuses; nothing changed then.
    pub fn set_pack(
        &mut self,
        device: &B::Device,
        formats: Formats,
        program: Program,
        shaders: &Shaders<'_, B>,
    ) -> anyhow::Result<()> {
        let new = create_all(device, formats, shaders)?;
        if let Some(old) = self.pack[program.index()].replace(new) {
            retire(device, old);
        }
        Ok(())
    }

    /// Retires the pack's pipelines: frames in flight still draw with them.
    pub fn clear_pack(&mut self, device: &B::Device) {
        for pipelines in self.pack.iter_mut().filter_map(Option::take) {
            retire(device, pipelines);
        }
    }

    /// Retires them all.
    pub fn retire(mut self, device: &B::Device) {
        self.clear_pack(device);
        retire(device, self.built_in);
        retire(device, [self.glint]);
    }
}

fn retire<D: Device<B>, B: Backend<Device = D>>(
    device: &D,
    pipelines: impl IntoIterator<Item = B::Pipeline>,
) {
    for pipeline in pipelines {
        device.retire_pipeline(pipeline);
    }
}

/// `shaders` once per blend mode, for every target of `formats`.
///
/// # Errors
///
/// Out of memory, or shaders the driver refuses.
pub fn create_all<B: Backend>(
    device: &B::Device,
    formats: Formats,
    shaders: &Shaders<'_, B>,
) -> anyhow::Result<[B::Pipeline; 4]> {
    let mut built = Vec::with_capacity(BLENDS.len());
    for blend in BLENDS {
        match create(device, formats, blend, shaders) {
            Ok(pipeline) => built.push(pipeline),
            Err(e) => {
                for pipeline in built {
                    device.retire_pipeline(pipeline);
                }
                return Err(e);
            }
        }
    }
    Ok(built
        .try_into()
        .unwrap_or_else(|_| unreachable!("one pipeline per blend mode")))
}

/// Same vertex format, shaders and layout for every [`BlendMode`]; only the blend differs.
///
/// # Errors
///
/// Out of memory, or shaders the driver refuses.
pub fn create<B: Backend>(
    device: &B::Device,
    formats: Formats,
    blend: BlendMode,
    shaders: &Shaders<'_, B>,
) -> anyhow::Result<B::Pipeline> {
    use Factor as F;
    let blend = match blend {
        BlendMode::Alpha => Blend::ALPHA,
        BlendMode::Invert => added(
            (F::OneMinusDstColor, F::OneMinusSrcColor),
            (F::One, F::Zero),
        ),
        // Alpha kept: the HDR output's UI layer stays premultiplied, so
        // the scene shows through as it does under the SDR image's add.
        BlendMode::Additive => added((F::One, F::One), (F::Zero, F::One)),
        BlendMode::Vignette => added((F::Zero, F::OneMinusSrcColor), (F::Zero, F::One)),
    };
    let desc = PipelineDesc::<B> {
        push: PUSH_CONSTANT_SIZE,
        vertex_stride: size_of::<Vertex>().wrapping_as::<u32>(),
        attributes: &[
            (Format::Rg32Sfloat, 0),
            (Format::Rg32Sfloat, 8),
            (Format::Rgba8Unorm, 16),
        ],
        used_locations: shaders.inputs,
        blend: Some(blend),
        ..PipelineDesc::new(shaders.vert, shaders.frag, &SETS)
    };
    desc.create(device, formats)
}
