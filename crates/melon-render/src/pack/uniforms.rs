//! The pack's uniform block, one per frame in flight: every uniform the
//! pack declares at its offset ([`Interface`]), from the values the frame
//! has; one it lacks is its declaration's initializer, or 0.

use glam::Mat4;
use majestix_core::backend::{Backend, Device as _, Frames as _, Mapped as _, Resource};
use majestix_core::desc::{BindingKind, BufferUsage, LayoutEntry};
use majestix_vk::Vulkan;
use melon_shaderpack::optifine::translate::{Interface, Slot};
use miraculix::cast::Cast;

/// A uniform's value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Value {
    Float(f32),
    Int(i32),
    Vec2([f32; 2]),
    Vec3([f32; 3]),
    Vec4([f32; 4]),
    IVec2([i32; 2]),
    IVec3([i32; 3]),
    Mat4(Mat4),
}

impl Value {
    fn floats(self) -> Vec<f32> {
        match self {
            Self::Float(v) => vec![v],
            Self::Int(v) => vec![v.nearest_as::<f32>()],
            Self::Vec2(v) => v.to_vec(),
            Self::Vec3(v) => v.to_vec(),
            Self::Vec4(v) => v.to_vec(),
            Self::IVec2(v) => v.iter().map(|&c| c.nearest_as::<f32>()).collect(),
            Self::IVec3(v) => v.iter().map(|&c| c.nearest_as::<f32>()).collect(),
            Self::Mat4(m) => m.to_cols_array().to_vec(),
        }
    }

    fn ints(self) -> Vec<i32> {
        match self {
            Self::Int(v) => vec![v],
            Self::IVec2(v) => v.to_vec(),
            Self::IVec3(v) => v.to_vec(),
            other => other
                .floats()
                .into_iter()
                .map(miraculix::cast::Cast::saturating_as::<i32>)
                .collect(),
        }
    }
}

/// `text`, a declaration's initializer, if it is a plain number.
fn initializer(text: &str) -> Option<Value> {
    let text = text.trim().trim_end_matches(['f', 'F']);
    if let Ok(v) = text.parse::<i32>() {
        return Some(Value::Int(v));
    }
    match text {
        "true" => Some(Value::Int(1)),
        "false" => Some(Value::Int(0)),
        _ => text.parse().ok().map(Value::Float),
    }
}

/// Writes `value` as the slot's type at its offset in `out`.
fn put(slot: &Slot, value: Value, out: &mut [u8]) {
    let at = slot.offset as usize;
    let ty = slot.uniform.ty.as_str();
    let mut write = |i: usize, bytes: [u8; 4]| {
        if let Some(dst) = out.get_mut(at + i * 4..at + i * 4 + 4) {
            dst.copy_from_slice(&bytes);
        }
    };
    match ty {
        "int" | "bool" | "ivec2" | "ivec3" | "ivec4" | "bvec2" | "bvec3" | "bvec4" | "uint" => {
            let count = match ty.as_bytes().last() {
                Some(b'2') => 2,
                Some(b'3') => 3,
                Some(b'4') => 4,
                _ => 1,
            };
            for (i, c) in value.ints().into_iter().take(count).enumerate() {
                write(i, c.to_le_bytes());
            }
        }
        "mat2" | "mat3" | "mat4" => {
            // std140: every column a vec4.
            let n = usize::from(ty.as_bytes()[3] - b'0');
            let cols = match value {
                Value::Mat4(m) => m.to_cols_array_2d(),
                _ => return,
            };
            for (c, col) in cols.iter().take(n).enumerate() {
                for (r, v) in col.iter().take(n).enumerate() {
                    write(c * 4 + r, v.to_le_bytes());
                }
            }
        }
        _ => {
            for (i, c) in value.floats().into_iter().enumerate().take(4) {
                write(i, c.to_le_bytes());
            }
        }
    }
}

/// Fills `out` (the block, zeroed first) from `value`.
pub(crate) fn fill(interface: &Interface, out: &mut [u8], value: impl Fn(&str) -> Option<Value>) {
    out.fill(0);
    for slot in &interface.slots {
        if slot.uniform.array.is_some() {
            continue;
        }
        let v = value(&slot.uniform.name)
            .or_else(|| slot.uniform.default.as_deref().and_then(initializer));
        if let Some(v) = v {
            put(slot, v, out);
        }
    }
}

/// The uniforms of `interface` nothing gives: not `known`, without an
/// initializer, or arrays. They read zero.
pub(crate) fn unfilled(interface: &Interface, known: impl Fn(&str) -> bool) -> Vec<&str> {
    interface
        .slots
        .iter()
        .filter(|s| {
            s.uniform.array.is_some() || (!known(&s.uniform.name) && s.uniform.default.is_none())
        })
        .map(|s| s.uniform.name.as_str())
        .collect()
}

/// Where Melon's frame block starts after the pack's: past any
/// `minUniformBufferOffsetAlignment` (at most 256).
const FRAME_ALIGN: usize = 256;

/// The blocks' set: the pack's block, then Melon's frame block.
pub(crate) const LAYOUT: [LayoutEntry; 2] = [
    LayoutEntry {
        binding: 0,
        kind: BindingKind::Uniform,
    },
    LayoutEntry {
        binding: 1,
        kind: BindingKind::Uniform,
    },
];

/// The blocks' buffer, a range per frame in flight, and their sets:
/// the pack's block (binding 0), then Melon's frame block for the
/// gbuffers' preludes (binding 1, [`super::prelude::FrameBlock`]).
pub(crate) struct Uniforms<B: Backend = Vulkan> {
    ring: B::Mapped<u8>,
    sets: Vec<B::BindSet>,
    /// The pack's block's size and where the frame block starts.
    size: usize,
    frame_at: usize,
}

impl<B: Backend> Uniforms<B> {
    pub(crate) fn new(device: &B::Device, frames: &B::Frames, size: u32) -> anyhow::Result<Self> {
        let size = size.max(16) as usize;
        let frame_at = size.div_ceil(FRAME_ALIGN) * FRAME_ALIGN;
        let ring = device.create_mapped::<u8>(
            frames,
            frame_at + super::prelude::FRAME_BLOCK_SIZE,
            BufferUsage::UNIFORM,
        )?;
        let mut made = Self {
            ring,
            sets: Vec::new(),
            size,
            frame_at,
        };
        let count = frames.count();
        for index in 0..count {
            let slot = majestix_core::backend::Slot { index, count };
            let (buffer, at) = (made.ring.buffer(), made.ring.offset(slot));
            let set = device.create_bind_set(
                &LAYOUT,
                &[
                    (
                        0,
                        Resource::Uniform {
                            buffer,
                            offset: at,
                            size: size as u64,
                        },
                    ),
                    (
                        1,
                        Resource::Uniform {
                            buffer,
                            offset: at + frame_at as u64,
                            size: super::prelude::FRAME_BLOCK_SIZE as u64,
                        },
                    ),
                ],
            );
            match set {
                Ok(set) => made.sets.push(set),
                Err(e) => {
                    made.retire(device);
                    return Err(e.into());
                }
            }
        }
        Ok(made)
    }

    /// Fills the frame's blocks with `fill`: the pack's, and Melon's frame
    /// block.
    pub(crate) fn write(&mut self, frame: &B::Frame<'_>, fill: impl FnOnce(&mut [u8], &mut [u8])) {
        let (size, frame_at) = (self.size, self.frame_at);
        let mut all = self.ring.write(frame);
        let (pack, rest) = all.split_at_mut(frame_at);
        fill(&mut pack[..size], rest);
    }

    pub(crate) fn set(&self, slot: usize) -> &B::BindSet {
        &self.sets[slot]
    }

    /// Retires the sets; the ring retires its buffer as it drops.
    pub(crate) fn retire(self, device: &B::Device) {
        for set in self.sets {
            device.retire_bind_set(set);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use melon_shaderpack::optifine::translate::Uniform;

    fn slot(ty: &str, name: &str, offset: u32, default: Option<&str>) -> Slot {
        Slot {
            uniform: Uniform {
                ty: ty.to_owned(),
                name: name.to_owned(),
                array: None,
                default: default.map(str::to_owned),
            },
            offset,
            size: 0,
        }
    }

    #[test]
    fn values_land_at_their_offsets_in_their_types() {
        let interface = Interface {
            slots: vec![
                slot("mat3", "m", 0, None),
                slot("float", "viewWidth", 48, None),
                slot("int", "frameCounter", 52, None),
                slot("vec3", "cameraPosition", 64, None),
                slot("float", "unset", 76, Some("0.5")),
            ],
            size: 80,
            samplers: Vec::new(),
        };
        let mut out = vec![0xAB; 80];
        fill(&interface, &mut out, |name| match name {
            "m" => Some(Value::Mat4(Mat4::from_cols_array(&[
                1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0, 11.0, 12.0, 13.0, 14.0, 15.0,
                16.0,
            ]))),
            "viewWidth" => Some(Value::Int(640)),
            "frameCounter" => Some(Value::Float(7.9)),
            "cameraPosition" => Some(Value::Vec3([1.0, 2.0, 3.0])),
            _ => None,
        });
        let f = |at: usize| f32::from_le_bytes(out[at..at + 4].try_into().unwrap());
        let i = |at: usize| i32::from_le_bytes(out[at..at + 4].try_into().unwrap());
        assert_eq!(
            [f(0), f(4), f(8), f(12)],
            [1.0, 2.0, 3.0, 0.0],
            "a column, padded"
        );
        assert_eq!([f(16), f(32), f(40)], [5.0, 9.0, 11.0]);
        assert_eq!(f(48), 640.0);
        assert_eq!(i(52), 7);
        assert_eq!([f(64), f(68), f(72)], [1.0, 2.0, 3.0]);
        assert_eq!(f(76), 0.5, "the initializer");
    }
}
