//! A world scene's constants for the whole frame, in a uniform buffer the world shaders read.

use ash::vk;
use glam::Mat4;

use super::frame::WorldDraw;
use majestix_vk::{
    Binding, Descriptor, DescriptorSet, DescriptorSetLayout, Frames, Mapped, MemoryUse,
    Simple as _, Write,
};
use melon_world::fog::FogData;
use melon_world::lightmap::{self, LightmapParams};
use numerobis::elem::Pod;

/// `Globals` in `globals.glsl`, std140: nine `vec4`s, the lightmap and full
/// HDR's block light gain.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Globals {
    /// The fog's colour; alpha 0 without fog.
    pub fog_color: [f32; 4],
    /// Environmental start and end, render distance start and end.
    pub fog_env: [f32; 4],
    /// The sky's end, the clouds' end, the aspect ratio.
    pub fog_sky: [f32; 4],
    pub cardinal_a: [f32; 4],
    pub cardinal_b: [f32; 4],
    /// The world's up in view space.
    pub view_up: [f32; 4],
    /// x: `Util.getMillis() * glintSpeed * 8`, y: `GlintAlpha`.
    pub glint: [f32; 4],
    /// xy: the size of the frame in pixels (vanilla `ScreenSize`).
    pub screen: [f32; 4],
    /// Full HDR's light groups on the encoded colour ([`LightGains`]).
    pub light_gain: [f32; 4],
    /// [`lightmap_table`].
    pub lightmap: [[u32; 4]; 64],
    /// [`block_gain_table`].
    pub block_gain: [[u32; 4]; 32],
}

const _: () = assert!(std::mem::size_of::<Globals>() == 9 * 16 + 1024 + 512);

/// Full HDR's light groups, each a factor on its SDR light (1: as SDR).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LightGains {
    /// The sky's colour and the sunrise glow.
    pub sky: f32,
    /// The sun, the moon and the stars.
    pub celestial: f32,
    /// Block light: lit surfaces near light sources, and the sources.
    pub block: f32,
    /// Lightning and additive glowing parts (eyes).
    pub glow: f32,
    pub particles: f32,
}

impl Default for LightGains {
    fn default() -> Self {
        Self {
            sky: 1.0,
            celestial: 1.0,
            block: 1.0,
            glow: 1.0,
            particles: 1.0,
        }
    }
}

/// A light factor as one on the encoded colour the shaders write.
fn encoded(gain: f32) -> f32 {
    gain.max(0.0).powf(1.0 / 2.2)
}

/// Every [`block_gain_table`] entry 1.
const NO_BLOCK_GAIN: [[u32; 4]; 32] = [[0x3C00_3C00; 4]; 32];
// SAFETY: `repr(C)`, every field `Pod`, and the size above is the fields' sum: no padding.
unsafe impl Pod for Globals {}

impl Globals {
    /// No fog and the overworld's light: the title screen, menus.
    pub fn plain() -> Self {
        Self::of(
            &FogData::NONE,
            &LightmapParams::overworld([1.0; 3], 0.0),
            [1.0; 6],
            1.0,
            Mat4::IDENTITY,
        )
    }

    /// The globals of a world frame.
    pub fn for_world(world: &WorldDraw, aspect: f32) -> Self {
        Self::of(
            &world.fog,
            &world.lightmap,
            world.cardinal,
            aspect,
            world.view,
        )
    }

    fn of(
        fog: &FogData,
        light: &LightmapParams,
        cardinal: [f32; 6],
        aspect: f32,
        view: Mat4,
    ) -> Self {
        let on = fog.color[3];
        let up = view.y_axis.truncate();
        let [down, top, north, south, west, east] = cardinal;
        Self {
            fog_color: [fog.color[0], fog.color[1], fog.color[2], on],
            fog_env: [
                fog.environmental_start,
                fog.environmental_end,
                fog.render_distance_start,
                fog.render_distance_end,
            ],
            fog_sky: [fog.sky_end, fog.cloud_end, aspect, 0.0],
            cardinal_a: [down, top, north, south],
            cardinal_b: [west, east, 1.0, 1.0],
            view_up: [up.x, up.y, up.z, 0.0],
            glint: [melon_world::glint::millis(), 1.0, 0.0, 0.0],
            screen: [1.0, 1.0, 0.0, 0.0],
            light_gain: [1.0; 4],
            lightmap: lightmap_table(light),
            block_gain: NO_BLOCK_GAIN,
        }
    }

    /// Full HDR's light groups on top of `light`.
    pub fn with_gains(&mut self, gains: &LightGains, light: &LightmapParams) {
        self.light_gain = [
            encoded(gains.sky),
            encoded(gains.celestial),
            encoded(gains.glow),
            encoded(gains.particles),
        ];
        self.block_gain = block_gain_table(light, gains.block);
    }
}

/// Full HDR's block light: a factor per lightmap entry (as
/// [`lightmap_table`] lays them out), half floats, eight to an element.
/// `gain` lifts the block light's share of the entry's light, more toward
/// level 15: nights and caves, not daylight.
pub fn block_gain_table(light: &LightmapParams, gain: f32) -> [[u32; 4]; 32] {
    if gain == 1.0 {
        return NO_BLOCK_GAIN;
    }
    let luma = |c: [f32; 3]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
    let mut table = [[0; 4]; 32];
    for sky in 0..16u8 {
        for block in 0..16u8 {
            let total = luma(lightmap::sample(block, sky, light));
            let without = luma(lightmap::sample(0, sky, light));
            let share = if total > 0.0 {
                ((total - without) / total).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let ramp = (f32::from(block) / 15.0).powi(2);
            let factor = encoded(1.0 + (gain - 1.0) * share * ramp);
            let half = u32::from(keinbonus::half::from_f64(f64::from(factor)));
            let at = usize::from(sky) * 16 + usize::from(block);
            table[at / 8][(at / 2) % 4] |= half << (16 * (at % 2));
        }
    }
    table
}

/// Vanilla's lightmap texture (`lightmap.fsh` into an RGBA8 target): the
/// colour of each block and sky level, at `block + 16 * sky`, four to an
/// element.
pub fn lightmap_table(light: &LightmapParams) -> [[u32; 4]; 64] {
    let mut table = [[0; 4]; 64];
    for sky in 0..16u8 {
        for block in 0..16u8 {
            let [r, g, b] = lightmap::sample(block, sky, light).map(melon_world::mesh::unorm8);
            let at = usize::from(sky) * 16 + usize::from(block);
            table[at / 4][at % 4] = u32::from_le_bytes([r, g, b, u8::MAX]);
        }
    }
    table
}

/// The projection's `1 / m00` and `1 / m11`, which `world.vert` uses for its view rays.
pub fn inverse_scale(projection: &Mat4) -> [f32; 2] {
    [1.0 / projection.x_axis.x, 1.0 / projection.y_axis.y]
}

/// World up in view space, for tests.
#[cfg(test)]
pub fn up_in_view(view: &Mat4) -> glam::Vec3 {
    view.y_axis.truncate()
}

/// The globals' binding: one uniform buffer, for both shader stages.
const TYPE: vk::DescriptorType = vk::DescriptorType::UNIFORM_BUFFER;
const STAGES: vk::ShaderStageFlags = vk::ShaderStageFlags::from_raw(
    vk::ShaderStageFlags::VERTEX.as_raw() | vk::ShaderStageFlags::FRAGMENT.as_raw(),
);

/// A range per frame slot and the set binding it.
pub(super) struct GlobalBuffers {
    /// majestix-vk's part; given up in [`Self::destroy`], before the device goes.
    own: Option<Own>,
}

struct Own {
    device: majestix_vk::Device,
    layout: DescriptorSetLayout,
    ring: Mapped<Globals>,
    /// Each slot's set, naming its range.
    sets: Vec<DescriptorSet>,
}

/// The set layout, made apart from the renderer for the headless check.
#[cfg(test)]
pub(super) unsafe fn create_layout(
    device: &ash::Device,
) -> anyhow::Result<vk::DescriptorSetLayout> {
    let bindings = [vk::DescriptorSetLayoutBinding::default()
        .binding(0)
        .descriptor_type(TYPE)
        .descriptor_count(1)
        .stage_flags(STAGES)];
    // SAFETY: `device` is live, and the infos name only its own live handles.
    Ok(unsafe {
        device.create_descriptor_set_layout(
            &vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings),
            None,
        )
    }?)
}

impl GlobalBuffers {
    pub fn new(layer: &majestix_vk::Device, frames: &Frames) -> anyhow::Result<Self> {
        let layout = layer.create_descriptor_set_layout(&[Binding {
            binding: 0,
            ty: TYPE,
            count: 1,
            stages: STAGES,
        }])?;
        let ring = match Mapped::new(
            layer,
            frames,
            1,
            vk::BufferUsageFlags::UNIFORM_BUFFER,
            MemoryUse::Upload,
        ) {
            Ok(ring) => ring,
            Err(e) => {
                layer.retire(layout);
                return Err(e.into());
            }
        };
        let mut sets = Vec::with_capacity(frames.count() as usize);
        for slot in frames.slots() {
            let set = layer.create_descriptor_set(
                layout,
                &[Write::new(
                    0,
                    Descriptor::Buffer {
                        buffer: ring.buffer(),
                        offset: ring.offset(slot),
                        range: ring.bytes(),
                    },
                )],
            );
            match set {
                Ok(set) => sets.push(set),
                Err(e) => {
                    for set in sets {
                        layer.retire(set);
                    }
                    layer.retire(layout);
                    return Err(e.into());
                }
            }
        }
        Ok(Self {
            own: Some(Own {
                device: layer.clone(),
                layout,
                ring,
                sets,
            }),
        })
    }

    /// Set 3 of the world pipelines.
    pub fn layout(&self) -> vk::DescriptorSetLayout {
        self.own().layout.raw()
    }

    /// Writes the frame's globals.
    pub fn write(&mut self, frame: &majestix_vk::Frame<'_>, globals: &Globals) {
        let own = self.own.as_mut().expect("globals written after destroy");
        own.ring.get_mut(frame)[0] = *globals;
    }

    /// Frame slot `slot`'s set.
    pub fn set(&self, slot: usize) -> vk::DescriptorSet {
        self.own().sets[slot].raw()
    }

    /// Retires the buffer, the sets and the layout.
    pub fn destroy(&mut self) {
        if let Some(own) = self.own.take() {
            for set in own.sets {
                own.device.retire(set);
            }
            own.device.retire(own.layout);
        }
    }

    fn own(&self) -> &Own {
        self.own.as_ref().expect("globals used after destroy")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use melon_core::math::angle::Rotation;

    #[test]
    fn the_blocks_size_is_nine_vec4s_the_lightmap_and_the_block_gain() {
        assert_eq!(std::mem::size_of::<Globals>(), 9 * 16 + 64 * 16 + 32 * 16);
    }

    #[test]
    fn block_gain_lifts_torch_light_at_night_not_daylight() {
        let light = LightmapParams::overworld([1.0; 3], 0.5);
        let table = block_gain_table(&light, 4.0);
        let entry = |block: usize, sky: usize| {
            let at = sky * 16 + block;
            let word = table[at / 8][(at / 2) % 4] >> (16 * (at % 2));
            keinbonus::half::to_f64(word as u16)
        };
        assert!(entry(15, 0) > 1.5, "a torch at night: {}", entry(15, 0));
        assert!((entry(15, 15) - 1.0).abs() < 0.01, "daylight: {}", entry(15, 15));
        assert!((entry(0, 0) - 1.0).abs() < 1e-3, "darkness");
        assert_eq!(block_gain_table(&light, 1.0), NO_BLOCK_GAIN);
    }

    #[test]
    fn the_lightmap_runs_block_across_and_sky_down() {
        let light = LightmapParams::overworld([1.0; 3], 0.5);
        let table = lightmap_table(&light);
        let entry = |block: u8, sky: u8| {
            let at = usize::from(sky) * 16 + usize::from(block);
            table[at / 4][at % 4].to_le_bytes()
        };
        for (block, sky) in [(0, 0), (15, 0), (0, 15), (7, 3), (15, 15)] {
            let want = lightmap::sample(block, sky, &light).map(melon_world::mesh::unorm8);
            assert_eq!(
                entry(block, sky),
                [want[0], want[1], want[2], 255],
                "{block} {sky}"
            );
        }
        assert_eq!(entry(15, 15), [255; 4], "daylight is white");
    }

    #[test]
    fn no_fog_clears_the_fog_alpha() {
        assert_eq!(Globals::plain().fog_color[3], 0.0);
        let mut fog = FogData::NONE;
        fog.color = [0.2, 0.3, 0.4, 1.0];
        let light = LightmapParams::overworld([1.0; 3], 0.0);
        let globals = Globals::of(&fog, &light, [1.0; 6], 1.0, Mat4::IDENTITY);
        assert_eq!(globals.fog_color, [0.2, 0.3, 0.4, 1.0]);
    }

    #[test]
    fn up_is_a_unit_vector_and_the_scales_undo_the_projection() {
        let view = Mat4::rot_x(-0.7) * Mat4::rot_y(2.0);
        assert!((up_in_view(&view).length() - 1.0).abs() < 1e-6);
        let projection = melon_world::projection::world_projection(90.0, 2.0, 100.0);
        let [x, y] = inverse_scale(&projection);
        assert!((x - 2.0).abs() < 1e-5, "{x}");
        assert!((y.abs() - 1.0).abs() < 1e-5, "{y}");
    }
}
