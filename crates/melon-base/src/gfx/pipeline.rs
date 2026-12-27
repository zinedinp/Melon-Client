//! What sets one of Melon's pipelines apart from the others, on any API.

use majestix_core::backend::{Backend, Device, Graphics, Shader};
use majestix_core::desc::{
    Blend, BlendComponent, BlendOp, ColorMask, ColorTarget, Cull, DepthBias, DepthTest, Factor,
    Format, LayoutEntry, Rate, VertexAttribute, VertexBinding,
};
use miraculix::cast::Cast;

/// The attachments a pipeline draws into.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Formats {
    pub color: Format,
    pub depth: Option<Format>,
    /// The samples per texel of the attachments: 1 unless they are
    /// multisampled.
    pub samples: u32,
}

/// An attribute's format and its offset in the vertex or instance.
pub type Attribute = (Format, u32);

/// Colour and alpha each `src * s + dst * d`, by their `(s, d)` factors.
#[must_use]
pub const fn added(color: (Factor, Factor), alpha: (Factor, Factor)) -> Blend {
    const fn component((src, dst): (Factor, Factor)) -> BlendComponent {
        BlendComponent {
            src,
            dst,
            op: BlendOp::Add,
        }
    }
    Blend {
        color: component(color),
        alpha: component(alpha),
    }
}

/// `data` as push-constant bytes.
///
/// # Panics
///
/// When `data` isn't `size` bytes.
#[must_use]
pub fn push_constant_bytes(data: &[f32], size: u32) -> &[u8] {
    let bytes = numerobis::elem::as_bytes(data);
    assert_eq!(bytes.len(), size as usize);
    bytes
}

/// A pipeline of one colour attachment, or a few alike; triangles,
/// counter-clockwise in front.
pub struct PipelineDesc<'a, B: Backend> {
    pub vert: &'a B::ShaderCode,
    pub frag: &'a B::ShaderCode,
    /// Bytes of push constants.
    pub push: u32,
    pub vertex_stride: u32,
    /// At locations `0..`.
    pub attributes: &'a [Attribute],
    /// A second binding read per instance: its stride and its attributes,
    /// at the locations after [`Self::attributes`]'.
    pub instance: Option<(u32, &'a [Attribute])>,
    /// The locations the vertex shader reads of [`Self::attributes`], when
    /// not all of them.
    pub used_locations: Option<&'a [u32]>,
    pub cull: Cull,
    pub depth: Option<DepthTest>,
    /// Depth bias, constant and by slope (vanilla's `DepthStencilState`).
    pub depth_bias: Option<(f32, f32)>,
    pub blend: Option<Blend>,
    pub mask: ColorMask,
    /// How many colour attachments of [`Formats::color`] it draws into,
    /// each blended and masked alike (at most [`MAX_TARGETS`]).
    pub targets: usize,
    /// The set layouts, in set order.
    pub sets: &'a [&'a [LayoutEntry]],
}

/// The most colour attachments a [`PipelineDesc`] draws into.
pub const MAX_TARGETS: usize = 4;

impl<'a, B: Backend> PipelineDesc<'a, B> {
    /// `vert` and `frag` with `sets`: no vertex input, push constants,
    /// culling, depth test or blending.
    #[must_use]
    pub const fn new(
        vert: &'a B::ShaderCode,
        frag: &'a B::ShaderCode,
        sets: &'a [&'a [LayoutEntry]],
    ) -> Self {
        Self {
            vert,
            frag,
            push: 0,
            vertex_stride: 0,
            attributes: &[],
            instance: None,
            used_locations: None,
            cull: Cull::None,
            depth: None,
            depth_bias: None,
            blend: None,
            mask: ColorMask::ALL,
            targets: 1,
            sets,
        }
    }

    /// The pipeline, for every target of `formats`.
    ///
    /// # Errors
    ///
    /// Out of memory, or shaders the driver refuses.
    pub fn create(&self, device: &B::Device, formats: Formats) -> anyhow::Result<B::Pipeline> {
        let mut bindings = Vec::new();
        if !self.attributes.is_empty() {
            bindings.push(VertexBinding {
                binding: 0,
                stride: self.vertex_stride,
                rate: Rate::Vertex,
            });
        }
        let attribute = |binding, location, &(format, offset): &Attribute| VertexAttribute {
            location,
            binding,
            format,
            offset,
        };
        let mut attributes: Vec<_> = (0u32..)
            .zip(self.attributes)
            .filter(|(location, _)| {
                self.used_locations
                    .is_none_or(|used| used.contains(location))
            })
            .map(|(location, a)| attribute(0, location, a))
            .collect();
        if let Some((stride, instanced)) = self.instance {
            bindings.push(VertexBinding {
                binding: 1,
                stride,
                rate: Rate::Instance,
            });
            let first = self.attributes.len().wrapping_as::<u32>();
            attributes.extend((first..).zip(instanced).map(|(l, a)| attribute(1, l, a)));
        }
        Ok(device.create_graphics_pipeline(&Graphics {
            push: self.push,
            sets: self.sets,
            vertex_bindings: &bindings,
            vertex_attributes: &attributes,
            cull: self.cull,
            depth: self.depth,
            depth_bias: self.depth_bias.map(|(constant, slope)| DepthBias {
                constant,
                slope,
                clamp: 0.0,
            }),
            colors: &[ColorTarget {
                format: formats.color,
                blend: self.blend,
                mask: self.mask,
            }; MAX_TARGETS][..self.targets.clamp(1, MAX_TARGETS)],
            depth_format: formats.depth,
            samples: formats.samples,
            ..Graphics::new(Shader::new(self.vert), Some(Shader::new(self.frag)))
        })?)
    }
}
